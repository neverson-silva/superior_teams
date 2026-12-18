//! Ações da conta atual (presença, mensagem de status e local de trabalho).
//!
//! Segue o padrão dos outros casos de uso: a intenção da UI chega por aqui, o
//! trabalho de rede acontece no runtime Tokio e o resultado volta para a UI
//! por fila, sem tocar em estado da thread de interface.

use std::{
    pin::Pin,
    sync::{Arc, atomic::Ordering},
};

use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::{
    AUTHENTICATED, TOKIO_HANDLE,
    backend_model::{AppBackend, UiDispatcher},
};
use crate::infrastructure::remote::graph_presence_write;

type UserIdSlot = Arc<Mutex<Option<String>>>;

fn begin(mut this: Pin<&mut AppBackend>) -> (UiDispatcher, super::AuthService) {
    this.as_mut().set_account_action_issue(String::new());
    this.as_mut().set_account_action_busy(true);
    (this.ui_dispatcher(), this.rust().auth.clone())
}

fn finish_ok(dispatcher: &UiDispatcher, presence: Option<String>) {
    let _ = dispatcher.queue(move |mut object| {
        object.as_mut().set_account_action_busy(false);
        object.as_mut().set_account_action_issue(String::new());
        if let Some(value) = presence {
            object.as_mut().set_account_presence_json(value);
        }
        let revision = object.rust().account_action_revision.wrapping_add(1);
        object.as_mut().set_account_action_revision(revision);
    });
}

fn finish_error(dispatcher: &UiDispatcher, issue: String) {
    let _ = dispatcher.queue(move |mut object| {
        object.as_mut().set_account_action_busy(false);
        object.as_mut().set_account_action_issue(issue);
    });
}

fn no_runtime(mut this: Pin<&mut AppBackend>, issue: &str) {
    this.as_mut().set_account_action_busy(false);
    this.as_mut().set_account_action_issue(issue.to_owned());
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn user_id(slot: &UserIdSlot) -> String {
    slot.lock().await.clone().unwrap_or_default()
}

pub(super) fn set_presence(
    mut this: Pin<&mut AppBackend>,
    availability: String,
    duration: String,
) -> bool {
    if this.rust().account_action_busy || this.rust().busy || *this.auth_state() != AUTHENTICATED {
        return false;
    }
    const ISSUE: &str = "⟪i18n:top-bar.changePresenceFailed⟫";
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        no_runtime(this, ISSUE);
        return false;
    };
    let user_slot = this.rust().current_user_id.clone();
    let engine_slot = this.rust().message_engine.clone();
    let generation = this.rust().startup_generation.clone();
    let expected_generation = generation.load(Ordering::Acquire);
    let (dispatcher, auth) = begin(this.as_mut());
    runtime.spawn(async move {
        let id = user_id(&user_slot).await;
        let engine = engine_slot.lock().await.clone();
        if generation.load(Ordering::Acquire) != expected_generation {
            return;
        }
        let (snapshot, issue) =
            match graph_presence_write::set_presence(&auth, &id, &availability, &duration).await {
                Ok(snapshot) => (Some(snapshot), ""),
                Err(error) => {
                    eprintln!("[teams-presence] status change failed: {}", error.reason);
                    (error.observed, ISSUE)
                }
            };
        let updates = snapshot.as_ref().map(|snapshot| {
            crate::startup_data::presence_updates_json(std::slice::from_ref(snapshot))
        });
        let _ = dispatcher.queue(move |mut object| {
            if object.rust().startup_generation.load(Ordering::Acquire) != expected_generation {
                return;
            }
            if let Some(updates) = updates {
                object.as_mut().queue_chat_presence_updates(updates);
            }
            object.as_mut().set_account_action_busy(false);
            object.as_mut().set_account_action_issue(issue.into());
            if issue.is_empty() {
                let revision = object.rust().account_action_revision.wrapping_add(1);
                object.as_mut().set_account_action_revision(revision);
            }
        });
        if let (Some(engine), Some(snapshot)) = (engine, snapshot)
            && generation.load(Ordering::Acquire) == expected_generation
            && let Err(error) = engine.save_interactive_presence(vec![snapshot]).await
        {
            eprintln!("[teams-presence] status cache write failed: {}", error.code);
        }
    });
    true
}

pub(super) fn set_status_message(
    mut this: Pin<&mut AppBackend>,
    message: String,
    duration: String,
    show_when_messaged: bool,
) {
    if this.rust().account_action_busy || this.rust().busy {
        return;
    }
    let user_slot = this.rust().current_user_id.clone();
    let engine_slot = this.rust().message_engine.clone();
    let previous = this.rust().account_presence_json.clone();
    let (dispatcher, auth) = begin(this.as_mut());
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        no_runtime(this, "o runtime de rede não está disponível");
        return;
    };
    let optimistic_message = message.clone();
    runtime.spawn(async move {
        let id = user_id(&user_slot).await;
        let result = graph_presence_write::set_status_message(
            &auth,
            &id,
            &message,
            &duration,
            show_when_messaged,
        )
        .await;
        match result {
            Ok(()) => {
                let mut snapshot: Value =
                    serde_json::from_str(&previous).unwrap_or_else(|_| json!({}));
                snapshot["id"] = json!(id);
                snapshot["statusMessage"] = json!(optimistic_message);
                snapshot["showWhenPeopleMessageMe"] = json!(show_when_messaged);
                let serialized = snapshot.to_string();
                if let Some(engine) = engine_slot.lock().await.clone()
                    && let Err(error) = engine.save_profile_card(id, serialized.clone()).await
                {
                    eprintln!(
                        "[teams-presence] status message cache write failed: {}",
                        error.code
                    );
                }
                finish_ok(&dispatcher, Some(serialized));
            }
            Err(error) => finish_error(&dispatcher, error),
        }
    });
}

pub(super) fn set_work_location(
    mut this: Pin<&mut AppBackend>,
    location: String,
    ends_at: Option<String>,
) {
    if this.rust().account_action_busy || this.rust().busy {
        return;
    }
    let user_slot = this.rust().current_user_id.clone();
    let engine_slot = this.rust().message_engine.clone();
    let previous = this.rust().account_presence_json.clone();
    let (dispatcher, auth) = begin(this.as_mut());
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        no_runtime(this, "o runtime de rede não está disponível");
        return;
    };
    runtime.spawn(async move {
        let id = user_id(&user_slot).await;
        let result =
            graph_presence_write::set_work_location(&auth, &location, ends_at.as_deref()).await;
        match result {
            Ok(()) => {
                let mut snapshot: Value =
                    serde_json::from_str(&previous).unwrap_or_else(|_| json!({}));
                snapshot["id"] = json!(id);
                snapshot["workLocation"] = match location.as_str() {
                    "office" => json!("Office"),
                    "remote" => json!("Remote"),
                    _ => Value::Null,
                };
                let serialized = snapshot.to_string();
                if let Some(engine) = engine_slot.lock().await.clone()
                    && let Err(error) = engine.save_profile_card(id, serialized.clone()).await
                {
                    eprintln!(
                        "[teams-presence] work location cache write failed: {}",
                        error.code
                    );
                }
                finish_ok(&dispatcher, Some(serialized));
            }
            Err(error) => finish_error(&dispatcher, error),
        }
    });
}
