use std::{
    collections::{HashMap, HashSet},
    process::Stdio,
    time::Duration,
};

use serde::Serialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::mpsc,
    time::{Instant, timeout},
};

use crate::{
    application::notifications::{DesktopEvent, Notice},
    ui::theme::Theme,
    ui::windowing::notification_policy::NotificationPosition,
};

const HELPER_START_TIMEOUT: Duration = Duration::from_secs(5);
const HELPER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const HELPER_WRITE_TIMEOUT: Duration = Duration::from_secs(1);
const HELPER_DELIVERY_TIMEOUT: Duration = Duration::from_secs(3);
const HELPER_QUEUE_CAPACITY: usize = 64;

#[derive(Clone, Serialize)]
struct HelperNotice {
    id: String,
    title: String,
    body: String,
    sender: String,
    actions: Vec<(String, String)>,
    position: &'static str,
    background: String,
    input_background: String,
    border: String,
    text: String,
    muted: String,
    brand: String,
    reply_placeholder: String,
}

enum HelperCommand {
    Show(HelperNotice),
    Close(String),
}

pub(crate) struct XWaylandNotifications {
    commands: mpsc::Sender<HelperCommand>,
}

impl XWaylandNotifications {
    pub fn new(events: mpsc::UnboundedSender<DesktopEvent>) -> Self {
        let (commands, receiver) = mpsc::channel(HELPER_QUEUE_CAPACITY);
        crate::app_backend::runtime_handle().spawn(run_helper(receiver, events));
        Self { commands }
    }

    pub fn show(
        &self,
        notice: &Notice,
        position: NotificationPosition,
        theme: Theme,
        reply_placeholder: &str,
    ) -> Result<(), ()> {
        let Some(position) = position_name(position) else {
            return Err(());
        };
        let helper_notice = HelperNotice {
            id: notice.id.clone(),
            title: notice.title.clone(),
            body: notice.body.clone(),
            sender: notice.sender_name.clone().unwrap_or_default(),
            actions: notice
                .actions
                .iter()
                .map(|(action, label)| ((*action).to_owned(), label.clone()))
                .collect(),
            position,
            background: color(theme.surface2),
            input_background: color(theme.surface),
            border: color(theme.line),
            text: color(theme.text),
            muted: color(theme.muted),
            brand: color(theme.brand),
            reply_placeholder: reply_placeholder.to_owned(),
        };
        self.commands
            .try_send(HelperCommand::Show(helper_notice))
            .map_err(|_| ())
    }

    pub fn close(&self, id: &str) {
        let _ = self.commands.try_send(HelperCommand::Close(id.to_owned()));
    }
}

fn color(value: u32) -> String {
    format!("#{value:06x}")
}

fn position_name(position: NotificationPosition) -> Option<&'static str> {
    Some(match position {
        NotificationPosition::TopLeft => "top_left",
        NotificationPosition::TopCenter => "top_center",
        NotificationPosition::TopRight => "top_right",
        NotificationPosition::BottomLeft => "bottom_left",
        NotificationPosition::BottomCenter => "bottom_center",
        NotificationPosition::BottomRight => "bottom_right",
        NotificationPosition::NearNotificationWidget | NotificationPosition::SystemManaged => {
            return None;
        }
    })
}

struct HelperProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
}

impl HelperProcess {
    async fn start() -> Result<Self, String> {
        let script = include_str!("xwayland_notification_helper.py");
        let mut command = Command::new("/usr/bin/python3");
        command
            .arg("-u")
            .arg("-c")
            .arg(script)
            .env("GDK_BACKEND", "x11")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let child = match command.spawn() {
            Ok(child) => child,
            Err(system_python_error) => {
                let mut fallback = Command::new("python3");
                fallback
                    .arg("-u")
                    .arg("-c")
                    .arg(script)
                    .env("GDK_BACKEND", "x11")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .kill_on_drop(true);
                fallback.spawn().map_err(|fallback_error| {
                    format!(
                        "could not start system Python ({system_python_error}) or python3 ({fallback_error})"
                    )
                })?
            }
        };
        let mut child = child;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "XWayland helper stdin was unavailable".to_owned())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "XWayland helper stdout was unavailable".to_owned())?;
        let mut stdout = BufReader::new(stdout).lines();
        let ready = timeout(HELPER_START_TIMEOUT, stdout.next_line())
            .await
            .map_err(|_| "XWayland helper startup timed out".to_owned())?
            .map_err(|error| format!("could not read XWayland helper startup: {error}"))?;
        if ready.as_deref() != Some(r#"{"event":"ready"}"#) {
            return Err("GTK4 XWayland helper did not report readiness".to_owned());
        }
        tracing::info!(
            target: "superior_teams::notification",
            event = "custom_helper_ready",
            backend = "gtk4_xwayland",
        );
        Ok(Self {
            child,
            stdin,
            stdout,
        })
    }

    async fn send(&mut self, value: &impl Serialize) -> Result<(), String> {
        let mut line = serde_json::to_vec(value)
            .map_err(|error| format!("could not encode XWayland notification: {error}"))?;
        line.push(b'\n');
        timeout(HELPER_WRITE_TIMEOUT, self.stdin.write_all(&line))
            .await
            .map_err(|_| "sending notification to XWayland helper timed out".to_owned())?
            .map_err(|error| format!("could not send notification to XWayland helper: {error}"))
    }

    async fn shutdown(mut self) {
        let _ = self.stdin.shutdown().await;
        if timeout(HELPER_SHUTDOWN_TIMEOUT, self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
        }
    }
}

async fn run_helper(
    mut commands: mpsc::Receiver<HelperCommand>,
    events: mpsc::UnboundedSender<DesktopEvent>,
) {
    let mut helper: Option<HelperProcess> = None;
    let mut pending = HashMap::new();
    let mut shown = HashSet::new();

    loop {
        let command = if let Some(process) = helper.as_mut() {
            tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => Some(command),
                    None => break,
                },
                line = process.stdout.next_line() => {
                    match line {
                        Ok(Some(line)) => {
                            handle_helper_event(&line, &events, &mut pending, &mut shown);
                            continue;
                        }
                        Ok(None) => {
                            helper = None;
                            fail_pending(&events, &mut pending);
                            close_shown(&events, &mut shown);
                            continue;
                        }
                        Err(error) => {
                            tracing::warn!(
                                target: "superior_teams::notification",
                                event = "custom_helper_output_failed",
                                backend = "gtk4_xwayland",
                                reason = %error,
                            );
                            helper = None;
                            fail_pending(&events, &mut pending);
                            close_shown(&events, &mut shown);
                            continue;
                        }
                    }
                }
                _ = tokio::time::sleep_until(
                    pending.values().copied().min().unwrap_or_else(Instant::now)
                ), if !pending.is_empty() => {
                    let now = Instant::now();
                    let expired = pending
                        .iter()
                        .filter(|(_, deadline)| **deadline <= now)
                        .map(|(id, _)| id.clone())
                        .collect::<Vec<_>>();
                    for id in expired {
                        pending.remove(&id);
                        tracing::warn!(
                            target: "superior_teams::notification",
                            event = "custom_helper_delivery_timeout",
                            backend = "gtk4_xwayland",
                        );
                        if let Some(process) = helper.as_mut() {
                            let close = serde_json::json!({"command":"close", "id":id});
                            let _ = process.send(&close).await;
                        }
                        let _ = events.send(DesktopEvent::CustomUnavailable(id));
                    }
                    continue;
                }
            }
        } else {
            match commands.recv().await {
                Some(command) => Some(command),
                None => break,
            }
        };

        let Some(command) = command else { continue };
        if let HelperCommand::Show(notice) = &command {
            if helper.is_none() {
                match HelperProcess::start().await {
                    Ok(process) => helper = Some(process),
                    Err(error) => {
                        tracing::info!(
                            target: "superior_teams::notification",
                            event = "custom_helper_unavailable",
                            backend = "gtk4_xwayland",
                            reason = %error,
                        );
                        let _ = events.send(DesktopEvent::CustomUnavailable(notice.id.clone()));
                        continue;
                    }
                }
            }
        }
        let Some(process) = helper.as_mut() else {
            continue;
        };
        let (id, payload) = match command {
            HelperCommand::Show(notice) => {
                let id = notice.id.clone();
                (id, serde_json::json!({"command":"show", "notice":notice}))
            }
            HelperCommand::Close(id) => {
                (id.clone(), serde_json::json!({"command":"close", "id":id}))
            }
        };
        if let Err(error) = process.send(&payload).await {
            tracing::info!(
                target: "superior_teams::notification",
                event = "custom_helper_write_failed",
                backend = "gtk4_xwayland",
                reason = %error,
            );
            helper = None;
            let was_shown = shown.remove(&id);
            pending.remove(&id);
            if payload["command"] == "show" && !was_shown {
                let _ = events.send(DesktopEvent::CustomUnavailable(id));
            }
            fail_pending(&events, &mut pending);
            close_shown(&events, &mut shown);
        } else if payload["command"] == "show" {
            pending.insert(id, Instant::now() + HELPER_DELIVERY_TIMEOUT);
        } else {
            pending.remove(&id);
            shown.remove(&id);
        }
    }

    if let Some(helper) = helper.take() {
        helper.shutdown().await;
    }
}

fn handle_helper_event(
    line: &str,
    events: &mpsc::UnboundedSender<DesktopEvent>,
    pending: &mut HashMap<String, Instant>,
    shown: &mut HashSet<String>,
) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return;
    };
    let Some(event) = value.get("event").and_then(serde_json::Value::as_str) else {
        return;
    };
    let Some(id) = value.get("id").and_then(serde_json::Value::as_str) else {
        return;
    };
    let id = id.to_owned();
    match event {
        "shown" => {
            pending.remove(&id);
            shown.insert(id.clone());
            let _ = events.send(DesktopEvent::Shown(id));
        }
        "closed" => {
            pending.remove(&id);
            shown.remove(&id);
            let _ = events.send(DesktopEvent::Closed(id));
        }
        "failed" => {
            pending.remove(&id);
            shown.remove(&id);
            let _ = events.send(DesktopEvent::CustomUnavailable(id));
        }
        "action" => {
            pending.remove(&id);
            shown.remove(&id);
            let action = value
                .get("action")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("default")
                .to_owned();
            let reply = value
                .get("reply")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            let _ = events.send(DesktopEvent::Action { id, action, reply });
        }
        "timeout_paused" => {
            if let Some(paused) = value.get("paused").and_then(serde_json::Value::as_bool) {
                let _ = events.send(DesktopEvent::TimeoutPaused { id, paused });
            }
        }
        _ => {}
    }
}

fn fail_pending(
    events: &mpsc::UnboundedSender<DesktopEvent>,
    pending: &mut HashMap<String, Instant>,
) {
    for (id, _) in pending.drain() {
        let _ = events.send(DesktopEvent::CustomUnavailable(id));
    }
}

fn close_shown(events: &mpsc::UnboundedSender<DesktopEvent>, shown: &mut HashSet<String>) {
    for id in shown.drain() {
        let _ = events.send(DesktopEvent::Closed(id));
    }
}
