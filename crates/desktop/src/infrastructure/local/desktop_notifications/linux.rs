use std::{collections::HashMap, time::Duration};

use futures_util::StreamExt;
use tokio::sync::mpsc;
use zbus::{Connection, Proxy, proxy::CacheProperties, zvariant::Value};

use super::DESKTOP_APP_ID;

use crate::application::notifications::{DesktopEvent, Notice};

enum Command {
    Show(Notice),
    Close(String),
    Badge(usize, bool),
}

pub(crate) struct DesktopNotifications {
    commands: mpsc::UnboundedSender<Command>,
}

impl DesktopNotifications {
    pub fn new(events: mpsc::UnboundedSender<DesktopEvent>) -> Self {
        let (commands, receiver) = mpsc::unbounded_channel();
        crate::app_backend::runtime_handle().spawn(run(receiver, events));
        Self { commands }
    }

    pub fn show(&mut self, notice: Notice) {
        let _ = self.commands.send(Command::Show(notice));
    }

    pub fn close(&mut self, id: &str) {
        let _ = self.commands.send(Command::Close(id.to_owned()));
    }

    pub fn badge(&self, count: usize, _: Option<usize>, attention: bool) {
        let _ = self.commands.send(Command::Badge(count, attention));
    }
}

async fn run(
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<DesktopEvent>,
) {
    let result = connect(&mut commands, &events).await;
    if let Err(error) = result {
        eprintln!("[desktop-notifications] {error}");
        while let Some(command) = commands.recv().await {
            if let Command::Show(notice) = command {
                let _ = events.send(DesktopEvent::Closed(notice.id));
            }
        }
    }
}

async fn connect(
    commands: &mut mpsc::UnboundedReceiver<Command>,
    events: &mpsc::UnboundedSender<DesktopEvent>,
) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    let proxy: Proxy<'_> = zbus::proxy::Builder::new(&connection)
        .destination("org.freedesktop.Notifications")?
        .path("/org/freedesktop/Notifications")?
        .interface("org.freedesktop.Notifications")?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    // One subscription preserves the daemon's ordering of action and close signals.
    let mut signals = proxy.receive_all_signals().await?;
    let capabilities = proxy
        .call::<_, _, Vec<String>>("GetCapabilities", &())
        .await
        .unwrap_or_default();
    let inline_reply = capabilities.iter().any(|item| item == "inline-reply");
    let mut ids = HashMap::<u32, String>::new();
    let mut ring = None;
    let mut sound_job: Option<tokio::task::JoinHandle<()>> = None;
    let mut next_ring = tokio::time::Instant::now();

    loop {
        tokio::select! {
            // The timer is enabled only while an incoming call is ringing.
            _ = tokio::time::sleep_until(next_ring), if ring.is_some() => {
                if !inhibited(&proxy).await {
                    play_sound(&mut sound_job, true);
                }
                next_ring = tokio::time::Instant::now() + Duration::from_secs(3);
            }
            command = commands.recv() => match command {
                Some(Command::Show(notice)) => {
                    if inhibited(&proxy).await {
                        let _ = events.send(DesktopEvent::Closed(notice.id));
                        continue;
                    }
                    let mut action_pairs = vec!["default", ""];
                    for (key, label) in &notice.actions {
                        action_pairs.push(if *key == "reply" && inline_reply { "inline-reply" } else { key });
                        action_pairs.push(label.as_str());
                    }
                    let hints = HashMap::from([
                        ("desktop-entry", Value::from(DESKTOP_APP_ID)),
                        ("suppress-sound", Value::from(true)),
                        ("urgency", Value::from(if notice.call { 2_u8 } else { 1_u8 })),
                        ("category", Value::from(if notice.call { "call.incoming" } else { "im.received" })),
                    ]);
                    let timeout = if notice.call { 0 } else { 7_000 };
                    let summary = if notice.title.is_empty() { "Superior Teams".to_owned() } else { notice.title };
                    let body = notice.body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                    let result: zbus::Result<u32> = proxy.call("Notify", &(
                        "Superior Teams", 0_u32, if notice.call { "call-start-symbolic" } else { "mail-unread-symbolic" }, summary, body, action_pairs, hints, timeout,
                    )).await;
                    match result {
                        Ok(id) => {
                            if notice.call && notice.sound {
                                ring = Some(id);
                                next_ring = tokio::time::Instant::now();
                            } else if notice.sound {
                                play_sound(&mut sound_job, false);
                            }
                            ids.insert(id, notice.id.clone());
                            let _ = events.send(DesktopEvent::Shown(notice.id));
                        }
                        Err(error) => {
                            eprintln!("[desktop-notifications] Notify: {error}");
                            let _ = events.send(DesktopEvent::Closed(notice.id));
                        }
                    }
                }
                Some(Command::Close(key)) => {
                    if let Some(id) = ids.iter().find_map(|(id, value)| (value == &key).then_some(*id)) {
                        ids.remove(&id);
                        if ring == Some(id) { ring = None; }
                        let _: zbus::Result<()> = proxy.call("CloseNotification", &(id,)).await;
                    }
                }
                Some(Command::Badge(count, attention)) => {
                    let fields = HashMap::from([
                        ("count", Value::from(count as i64)),
                        ("count-visible", Value::from(count != 0)),
                        ("urgent", Value::from(attention)),
                    ]);
                    let _ = connection.emit_signal(None::<&str>, "/com/superiorteams/SuperiorTeams",
                        "com.canonical.Unity.LauncherEntry", "Update",
                        &(format!("application://{DESKTOP_APP_ID}.desktop"), fields)).await;
                }
                None => break,
            },
            message = signals.next() => {
                let Some(message) = message else { break };
                match message.header().member().map(|member| member.as_str()) {
                    Some("ActionInvoked") => {
                        if let Ok((id, action)) = message.body().deserialize::<(u32, String)>()
                            && action != "inline-reply" && let Some(key) = ids.get(&id) {
                            if ring == Some(id) && action != "default" { ring = None; }
                            let _ = events.send(DesktopEvent::Action { id: key.clone(), action, reply: None });
                        }
                    }
                    Some("NotificationReplied") => {
                        if let Ok((id, reply)) = message.body().deserialize::<(u32, String)>()
                            && let Some(key) = ids.get(&id) {
                            let _ = events.send(DesktopEvent::Action { id: key.clone(), action: "reply".into(), reply: Some(reply) });
                        }
                    }
                    Some("NotificationClosed") => {
                        if let Ok((id, reason)) = message.body().deserialize::<(u32, u32)>() {
                            if ring == Some(id) { ring = None; }
                            // Expiry can leave the notice and its actions in desktop history.
                            if reason != 1 && let Some(key) = ids.remove(&id) {
                                let _ = events.send(DesktopEvent::Closed(key));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

async fn inhibited(proxy: &Proxy<'_>) -> bool {
    proxy
        .get_property::<bool>("Inhibited")
        .await
        .unwrap_or(false)
}

fn play_sound(job: &mut Option<tokio::task::JoinHandle<()>>, ring: bool) {
    if job.as_ref().is_some_and(|task| !task.is_finished()) {
        return;
    }
    *job = Some(tokio::task::spawn_blocking(move || {
        if let Err(error) = superiorteams_media_engine::NativeMediaEngine::for_host()
            .audio()
            .play_notification_tone(ring, None)
        {
            eprintln!("[desktop-notifications] audio: {error}");
        }
    }));
}
