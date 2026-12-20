use std::collections::HashMap;

use tokio::sync::mpsc;
use zbus::{Connection, zvariant::Value};

use super::{DESKTOP_APP_ID, native::NativeNotifications, xwayland::XWaylandNotifications};
use crate::application::notifications::{DesktopEvent, Notice};
use crate::ui::windowing::notification_policy::NotificationPosition;

enum Command {
    Badge(usize, bool),
}

pub(crate) struct DesktopNotifications {
    commands: mpsc::UnboundedSender<Command>,
    events: mpsc::UnboundedSender<DesktopEvent>,
    native: Option<NativeNotifications>,
    xwayland: XWaylandNotifications,
}

impl DesktopNotifications {
    pub fn new(events: mpsc::UnboundedSender<DesktopEvent>) -> Self {
        let (commands, receiver) = mpsc::unbounded_channel();
        crate::app_backend::runtime_handle().spawn(run_badges(receiver));
        let xwayland = XWaylandNotifications::new(events.clone());
        Self {
            commands,
            events,
            native: None,
            xwayland,
        }
    }

    pub fn show_xwayland_custom(
        &self,
        notice: &Notice,
        position: NotificationPosition,
        theme: crate::ui::theme::Theme,
        reply_placeholder: &str,
    ) -> Result<(), ()> {
        self.xwayland
            .show(notice, position, theme, reply_placeholder)
    }

    pub fn show(&mut self, notice: Notice) {
        if self.native.is_none() {
            match NativeNotifications::new(self.events.clone()) {
                Ok(native) => self.native = Some(native),
                Err(error) => {
                    eprintln!("[notification] native backend initialization failed: {error}");
                    let _ = self.events.send(DesktopEvent::Closed(notice.id));
                    return;
                }
            }
        }
        if let Some(native) = &mut self.native {
            native.show(notice);
        }
    }

    pub fn close(&mut self, id: &str) {
        self.xwayland.close(id);
        if let Some(native) = &mut self.native {
            native.close(id);
        }
    }

    pub fn badge(&self, count: usize, _: Option<usize>, attention: bool) {
        let _ = self.commands.send(Command::Badge(count, attention));
    }
}

async fn run_badges(mut commands: mpsc::UnboundedReceiver<Command>) {
    let connection = match Connection::session().await {
        Ok(connection) => connection,
        Err(error) => {
            eprintln!(
                "[desktop-notifications] session bus unavailable for launcher badge: {error}"
            );
            return;
        }
    };
    while let Some(Command::Badge(count, attention)) = commands.recv().await {
        let fields = HashMap::from([
            ("count", Value::from(count as i64)),
            ("count-visible", Value::from(count != 0)),
            ("urgent", Value::from(attention)),
        ]);
        let result = connection
            .emit_signal(
                None::<&str>,
                "/com/superiorteams/SuperiorTeams",
                "com.canonical.Unity.LauncherEntry",
                "Update",
                &(format!("application://{DESKTOP_APP_ID}.desktop"), fields),
            )
            .await;
        if let Err(error) = result {
            eprintln!("[desktop-notifications] launcher badge update failed: {error}");
        }
    }
}
