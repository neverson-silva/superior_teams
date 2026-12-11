//! Ações da conta atual (presença, mensagem de status e local de trabalho).
//!
//! Segue o padrão dos outros casos de uso: a intenção da UI chega por aqui, o
//! trabalho de rede acontece no runtime Tokio e o resultado volta para a UI
//! por fila, sem tocar em estado da thread de interface.

use std::{pin::Pin, sync::Arc};

use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::{
    TOKIO_HANDLE,
    backend_model::{AppBackend, UiDispatcher},
};
use crate::infrastructure::remote::graph_presence_write;

type UserIdSlot = Arc<Mutex<Option<String>>>;

fn account_snapshot(object: &AppBackend) -> Value {
    serde_json::from_str(object.rust().account_presence_json.as_str()).unwrap_or_else(|_| json!({}))
}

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

fn finish_error(dispatcher: &UiDispatcher, issue: String, presence: Option<String>) {
    let _ = dispatcher.queue(move |mut object| {
        object.as_mut().set_account_action_busy(false);
        object.as_mut().set_account_action_issue(issue);
        if let Some(value) = presence {
            object.as_mut().set_account_presence_json(value);
        }
    });
}

fn no_runtime(mut this: Pin<&mut AppBackend>, issue: &str) {
    this.as_mut().set_account_action_busy(false);
    this.as_mut().set_account_action_issue(issue.to_owned());
}

async fn user_id(slot: &UserIdSlot) -> String {
    slot.lock().await.clone().unwrap_or_default()
}

pub(super) fn set_presence(mut this: Pin<&mut AppBackend>, availability: String, duration: String) {
    if this.rust().account_action_busy || this.rust().busy {
        return;
    }
    let previous = this.rust().account_presence_json.clone();
    let user_slot = this.rust().current_user_id.clone();
    let mut optimistic = account_snapshot(&*this);
    let activity = if availability.eq_ignore_ascii_case("offline") {
        "OffWork"
    } else {
        &availability
    };
    optimistic["availability"] = json!(availability);
    optimistic["activity"] = json!(activity);
    this.as_mut()
        .set_account_presence_json(optimistic.to_string());
    let (dispatcher, auth) = begin(this.as_mut());
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        no_runtime(this, "o runtime de rede não está disponível");
        return;
    };
    runtime.spawn(async move {
        let id = user_id(&user_slot).await;
        let result = graph_presence_write::set_presence(&auth, &id, &availability, &duration).await;
        match result {
            Ok(()) => finish_ok(&dispatcher, None),
            Err(error) => finish_error(&dispatcher, error, Some(previous)),
        }
    });
}

pub(super) fn set_status_message(
    mut this: Pin<&mut AppBackend>,
    message: String,
    duration: String,
) {
    if this.rust().account_action_busy || this.rust().busy {
        return;
    }
    let user_slot = this.rust().current_user_id.clone();
    let previous = this.rust().account_presence_json.clone();
    let (dispatcher, auth) = begin(this.as_mut());
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        no_runtime(this, "o runtime de rede não está disponível");
        return;
    };
    let optimistic_message = message.clone();
    runtime.spawn(async move {
        let id = user_id(&user_slot).await;
        let result =
            graph_presence_write::set_status_message(&auth, &id, &message, &duration).await;
        match result {
            Ok(()) => {
                let mut snapshot: Value =
                    serde_json::from_str(&previous).unwrap_or_else(|_| json!({}));
                snapshot["statusMessage"] = json!(optimistic_message);
                finish_ok(&dispatcher, Some(snapshot.to_string()));
            }
            Err(error) => finish_error(&dispatcher, error, None),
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
    let (dispatcher, auth) = begin(this.as_mut());
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        no_runtime(this, "o runtime de rede não está disponível");
        return;
    };
    runtime.spawn(async move {
        let result =
            graph_presence_write::set_work_location(&auth, &location, ends_at.as_deref()).await;
        match result {
            Ok(()) => finish_ok(&dispatcher, None),
            Err(error) => finish_error(&dispatcher, error, None),
        }
    });
}
