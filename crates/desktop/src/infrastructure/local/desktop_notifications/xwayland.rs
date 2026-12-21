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
    ui::notifications::notification_palette,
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
    avatar: Option<String>,
    preview_enabled: bool,
    is_message: bool,
    test_notice: bool,
    actions: Vec<(String, String)>,
    position: &'static str,
    background: String,
    input_background: String,
    border: String,
    text: String,
    muted: String,
    reply_placeholder: String,
    incoming_label: String,
    dismiss_label: String,
    gnome_wait_ms: Option<u64>,
    call: bool,
}

enum HelperCommand {
    Show(HelperNotice),
    Close(String),
    ReplyFailed(String, String),
    GnomeQuiet(bool),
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
        avatar: Option<String>,
        test_notice: bool,
        reply_placeholder: &str,
        incoming_label: &str,
        dismiss_label: &str,
        gnome_budget: Option<Duration>,
    ) -> Result<(), ()> {
        let Some(position) = position_name(position) else {
            return Err(());
        };
        let palette = notification_palette(theme);
        let helper_notice = HelperNotice {
            id: notice.id.clone(),
            title: notice.title.clone(),
            body: notice.body.clone(),
            sender: notice.sender_name.clone().unwrap_or_default(),
            avatar,
            preview_enabled: notice.preview_enabled,
            is_message: notice.is_message,
            test_notice,
            actions: notice
                .actions
                .iter()
                .map(|(action, label)| ((*action).to_owned(), label.clone()))
                .collect(),
            position,
            background: color(palette.card),
            input_background: color(palette.reply),
            border: color(palette.border),
            text: color(palette.text),
            muted: color(palette.muted),
            reply_placeholder: reply_placeholder.to_owned(),
            incoming_label: incoming_label.to_owned(),
            dismiss_label: dismiss_label.to_owned(),
            gnome_wait_ms: gnome_budget.map(|budget| budget.as_millis() as u64),
            call: notice.call,
        };
        self.commands
            .try_send(HelperCommand::Show(helper_notice))
            .map_err(|_| ())
    }

    pub fn close(&self, id: &str) {
        let _ = self.commands.try_send(HelperCommand::Close(id.to_owned()));
    }

    pub fn reply_failed(&self, id: &str, issue: String) {
        let _ = self
            .commands
            .try_send(HelperCommand::ReplyFailed(id.to_owned(), issue));
    }

    pub fn set_gnome_quiet(&self, quiet: bool) {
        let _ = self.commands.try_send(HelperCommand::GnomeQuiet(quiet));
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
        let executable = std::env::current_exe()
            .map_err(|error| format!("could not locate Superior Teams executable: {error}"))?;
        let mut command = Command::new(executable);
        command
            .arg("--superior-teams-xwayland-notification-helper")
            .env("GDK_BACKEND", "x11")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let child = command.spawn().map_err(|error| {
            format!("could not start Rust XWayland notification helper: {error}")
        })?;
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
            let reason = ready
                .as_deref()
                .and_then(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .and_then(|value| {
                    (value.get("event").and_then(serde_json::Value::as_str)
                        == Some("startup_failed"))
                    .then(|| {
                        value
                            .get("reason")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("unknown")
                            .to_owned()
                    })
                })
                .unwrap_or_else(|| "helper did not report readiness".to_owned());
            return Err(format!(
                "Rust XWayland notification helper failed: {reason}"
            ));
        }
        tracing::info!(
            target: "superior_teams::notification",
            event = "custom_helper_ready",
            backend = "gtk3_xwayland_rust",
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

    async fn terminate(mut self) {
        let _ = self.child.kill().await;
    }
}

async fn run_helper(
    mut commands: mpsc::Receiver<HelperCommand>,
    events: mpsc::UnboundedSender<DesktopEvent>,
) {
    let mut helper: Option<HelperProcess> = None;
    let mut pending = HashMap::new();
    let mut shown = HashSet::new();
    let mut gnome = HashSet::new();
    let mut closing: Option<Instant> = None;

    loop {
        if gnome.is_empty() {
            closing = None;
        }
        let command = if let Some(process) = helper.as_mut() {
            tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => Some(command),
                    None => break,
                },
                line = process.stdout.next_line() => {
                    match line {
                        Ok(Some(line)) => {
                            handle_helper_event(&line, &events, &mut pending, &mut shown, &mut gnome);
                            continue;
                        }
                        Ok(None) => {
                            if let Some(process) = helper.take() {
                                process.terminate().await;
                            }
                            fail_pending(&events, &mut pending, &mut gnome);
                            finish_gnome(&events, &mut gnome, &mut shown);
                            close_shown(&events, &mut shown);
                            continue;
                        }
                        Err(error) => {
                            tracing::warn!(
                                target: "superior_teams::notification",
                                event = "custom_helper_output_failed",
                                backend = "gtk3_xwayland_rust",
                                reason = %error,
                            );
                            if let Some(process) = helper.take() {
                                process.terminate().await;
                            }
                            fail_pending(&events, &mut pending, &mut gnome);
                            finish_gnome(&events, &mut gnome, &mut shown);
                            close_shown(&events, &mut shown);
                            continue;
                        }
                    }
                }
                _ = tokio::time::sleep_until(closing.unwrap_or_else(Instant::now)), if closing.is_some() => {
                    if let Some(process) = helper.take() {
                        process.terminate().await;
                    }
                    fail_pending(&events, &mut pending, &mut gnome);
                    finish_gnome(&events, &mut gnome, &mut shown);
                    close_shown(&events, &mut shown);
                    continue;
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
                    if expired.iter().any(|id| gnome.contains(id)) {
                        if let Some(process) = helper.take() {
                            process.terminate().await;
                        }
                        fail_pending(&events, &mut pending, &mut gnome);
                        finish_gnome(&events, &mut gnome, &mut shown);
                        close_shown(&events, &mut shown);
                        continue;
                    }
                    for id in expired {
                        pending.remove(&id);
                        tracing::warn!(
                            target: "superior_teams::notification",
                            event = "custom_helper_delivery_timeout",
                            backend = "gtk3_xwayland_rust",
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
                            backend = "gtk3_xwayland_rust",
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
                if notice.gnome_wait_ms.is_some() {
                    gnome.insert(id.clone());
                }
                (id, serde_json::json!({"command":"show", "notice":notice}))
            }
            HelperCommand::Close(id) => {
                (id.clone(), serde_json::json!({"command":"close", "id":id}))
            }
            HelperCommand::ReplyFailed(id, issue) => (
                id.clone(),
                serde_json::json!({"command":"reply_failed", "id":id,"issue":issue}),
            ),
            HelperCommand::GnomeQuiet(quiet) => (
                String::new(),
                serde_json::json!({"command":"gnome_quiet","quiet":quiet}),
            ),
        };
        if let Err(error) = process.send(&payload).await {
            tracing::info!(
                target: "superior_teams::notification",
                event = "custom_helper_write_failed",
                backend = "gtk3_xwayland_rust",
                reason = %error,
            );
            if let Some(process) = helper.take() {
                process.terminate().await;
            }
            pending.remove(&id);
            if payload["command"] == "show" {
                gnome.remove(&id);
                let _ = events.send(DesktopEvent::CustomUnavailable(id));
            }
            fail_pending(&events, &mut pending, &mut gnome);
            finish_gnome(&events, &mut gnome, &mut shown);
            close_shown(&events, &mut shown);
        } else if payload["command"] == "show" {
            pending.insert(id, Instant::now() + HELPER_DELIVERY_TIMEOUT);
        } else if payload["command"] == "close" {
            pending.remove(&id);
            if gnome.contains(&id) {
                closing = Some(Instant::now() + HELPER_DELIVERY_TIMEOUT);
            } else {
                shown.remove(&id);
            }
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
    gnome: &mut HashSet<String>,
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
        "accepted" if gnome.contains(&id) => {
            pending.remove(&id);
        }
        "draft" if gnome.contains(&id) => {
            if let Some(in_progress) = value["in_progress"].as_bool() {
                let _ = events.send(DesktopEvent::GnomeDraftChanged { id, in_progress });
            }
        }
        "finished" if gnome.remove(&id) => {
            pending.remove(&id);
            shown.remove(&id);
            let _ = events.send(DesktopEvent::GnomeFinished(id));
        }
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
            gnome.remove(&id);
            pending.remove(&id);
            shown.remove(&id);
            tracing::warn!(
                target: "superior_teams::notification",
                event = "custom_helper_notification_failed",
                backend = "gtk3_xwayland_rust",
                reason = value
                    .get("reason")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown"),
            );
            let _ = events.send(DesktopEvent::CustomUnavailable(id));
        }
        "action" => {
            pending.remove(&id);
            if !gnome.contains(&id) {
                shown.remove(&id);
            }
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

fn finish_gnome(
    events: &mpsc::UnboundedSender<DesktopEvent>,
    gnome: &mut HashSet<String>,
    shown: &mut HashSet<String>,
) {
    for id in gnome.drain() {
        let event = if shown.remove(&id) {
            DesktopEvent::GnomeFinished(id)
        } else {
            DesktopEvent::CustomUnavailable(id)
        };
        let _ = events.send(event);
    }
}

fn fail_pending(
    events: &mpsc::UnboundedSender<DesktopEvent>,
    pending: &mut HashMap<String, Instant>,
    gnome: &mut HashSet<String>,
) {
    for (id, _) in pending.drain() {
        gnome.remove(&id);
        let _ = events.send(DesktopEvent::CustomUnavailable(id));
    }
}

fn close_shown(events: &mpsc::UnboundedSender<DesktopEvent>, shown: &mut HashSet<String>) {
    for id in shown.drain() {
        let _ = events.send(DesktopEvent::Closed(id));
    }
}
