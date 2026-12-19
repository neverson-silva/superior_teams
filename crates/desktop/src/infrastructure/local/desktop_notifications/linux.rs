use std::collections::HashMap;

use tokio::sync::mpsc;
use zbus::{Connection, zvariant::Value};

use super::DESKTOP_APP_ID;
use crate::application::notifications::DesktopEvent;

enum Command {
    Badge(usize, bool),
}

pub(crate) struct DesktopNotifications {
    commands: mpsc::UnboundedSender<Command>,
}

impl DesktopNotifications {
    pub fn new(_events: mpsc::UnboundedSender<DesktopEvent>) -> Self {
        let (commands, receiver) = mpsc::unbounded_channel();
        crate::app_backend::runtime_handle().spawn(run(receiver));
        Self { commands }
    }

    pub fn close(&mut self, _id: &str) {}

    pub fn badge(&self, count: usize, _: Option<usize>, attention: bool) {
        let _ = self.commands.send(Command::Badge(count, attention));
    }
}

async fn run(mut commands: mpsc::UnboundedReceiver<Command>) {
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
        let _ = connection
            .emit_signal(
                None::<&str>,
                "/com/superiorteams/SuperiorTeams",
                "com.canonical.Unity.LauncherEntry",
                "Update",
                &(format!("application://{DESKTOP_APP_ID}.desktop"), fields),
            )
            .await;
    }
}
