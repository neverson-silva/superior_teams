use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use chatsvc::{EventKind, Realtime, RealtimeConfig, RealtimeEvent, StatusKind, TrouterEndpoint};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::{Mutex, oneshot};

use crate::{
    errors::AppError,
    infrastructure::{
        local::database::{CachedPresence, Database},
        security::auth_service::AuthService,
    },
};

const REALTIME_EVENT: &str = "teams-realtime";

#[derive(Clone, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum RealtimeSignal {
    Status {
        state: RealtimeState,
    },
    Typing {
        conversation_id: String,
        user_id: String,
        display_name: String,
        active: bool,
    },
    ConversationChanged {
        conversation_id: String,
        refresh_list: bool,
    },
    PinsChanged {
        conversation_id: String,
    },
    MessageReceived {
        conversation_id: String,
        message_id: String,
        received_at: u64,
    },
    MessageLoss,
    Presence {
        user_id: String,
        availability: String,
        activity: Option<String>,
        out_of_office: Option<bool>,
        observed_at: u64,
    },
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum RealtimeState {
    Connecting,
    Connected,
    Disconnected,
    Degraded,
}

struct RunningRealtime {
    stop: oneshot::Sender<()>,
    task: tauri::async_runtime::JoinHandle<()>,
    status: Arc<Mutex<RealtimeState>>,
}

#[derive(Default)]
struct PresenceWatchState {
    user_ids: Vec<String>,
    endpoint: Option<TrouterEndpoint>,
    subscribed_key: Option<String>,
}

/// Owns the optional live Trouter connection for the visible chat feature.
/// The managed Teams session remains the only source of scoped access tokens.
pub struct TeamsRealtime {
    auth: Arc<AuthService>,
    database: Database,
    running: Mutex<Option<RunningRealtime>>,
    generation: AtomicU64,
    presence_watch: Arc<Mutex<PresenceWatchState>>,
    presence_subscription_gate: Arc<Mutex<()>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceSnapshotSummary {
    requested: usize,
    returned: usize,
    cached: usize,
    fetched: usize,
    elapsed_ms: u64,
    availability: std::collections::BTreeMap<String, usize>,
    presence: Vec<CachedPresence>,
}

impl TeamsRealtime {
    pub fn new(auth: Arc<AuthService>, database: Database) -> Self {
        Self {
            auth,
            database,
            running: Mutex::new(None),
            generation: AtomicU64::new(0),
            presence_watch: Arc::new(Mutex::new(PresenceWatchState::default())),
            presence_subscription_gate: Arc::new(Mutex::new(())),
        }
    }

    pub async fn watch_presence(
        &self,
        app: AppHandle,
        user_ids: Vec<String>,
        update_subscription: bool,
    ) -> Result<PresenceSnapshotSummary, AppError> {
        let status = self.auth.status().await?;
        if !status.authenticated {
            return Err(AppError::new(
                "teams_realtime_session_required",
                "Conecte a sessão Teams antes de consultar presença.",
            ));
        }
        let mut users = normalize_user_ids(user_ids).into_iter().collect::<Vec<_>>();
        users.sort_unstable();
        if update_subscription {
            let mut watch = self.presence_watch.lock().await;
            if watch.user_ids != users {
                watch.user_ids.clone_from(&users);
                watch.subscribed_key = None;
            }
        }
        if users.is_empty() {
            return Ok(PresenceSnapshotSummary {
                requested: 0,
                returned: 0,
                cached: 0,
                fetched: 0,
                elapsed_ms: 0,
                availability: std::collections::BTreeMap::new(),
                presence: Vec::new(),
            });
        }
        let watched = users;
        let valid_cache = self
            .database
            .cached_presence(watched.clone(), 5 * 60 * 1000)
            .await?;
        let cached_ids = valid_cache
            .iter()
            .map(|entry| {
                normalize_user_ids(vec![entry.user_id.clone()])
                    .into_iter()
                    .next()
            })
            .flatten()
            .collect::<HashSet<_>>();
        let lookup_users = watched
            .iter()
            .filter(|id| !cached_ids.contains(*id))
            .cloned()
            .collect::<Vec<_>>();
        let request_started_at = chrono::Utc::now().timestamp_millis().max(0) as u64;
        let snapshots = if lookup_users.is_empty() {
            Vec::new()
        } else {
            let session = self.auth.session().await?;
            chatsvc::PresenceLookup::new(&session)
                .presences(&lookup_users)
                .await
                .map_err(|_| {
                    AppError::new(
                        "teams_presence_lookup",
                        "Não foi possível consultar o status pela sessão do Teams.",
                    )
                })?
        };
        let response_received_at = chrono::Utc::now().timestamp_millis().max(0) as u64;
        let fetched_count = snapshots.len();
        let fetched_any = fetched_count > 0;
        if snapshots.is_empty() && valid_cache.is_empty() {
            return Err(AppError::new(
                "presence_not_returned",
                "O Teams não retornou status para os participantes consultados.",
            ));
        }
        let mut availability_counts = std::collections::BTreeMap::new();
        for person in &valid_cache {
            *availability_counts
                .entry(person.availability.to_lowercase())
                .or_insert(0usize) += 1;
        }
        for person in &snapshots {
            *availability_counts
                .entry(person.availability.to_lowercase())
                .or_insert(0usize) += 1;
        }
        let returned = snapshots.len() + valid_cache.len();
        #[cfg(debug_assertions)]
        {
            eprintln!(
                "[presence] snapshot request_started_at={request_started_at}, response_received_at={response_received_at}, elapsed_ms={}, requested={}, returned={}, availability={availability_counts:?}",
                response_received_at.saturating_sub(request_started_at),
                watched.len(),
                returned,
            );
        }
        let mut presence = valid_cache.clone();
        presence.extend(
            snapshots
                .iter()
                .map(|person| CachedPresence {
                    user_id: person.user_id.clone(),
                    availability: person.availability.clone(),
                    activity: person.activity.clone(),
                    out_of_office: person.out_of_office,
                    observed_at: response_received_at,
                })
                .collect::<Vec<_>>(),
        );
        if let Err(error) = self.database.save_presence(presence.clone()).await {
            #[cfg(debug_assertions)]
            eprintln!("[presence] cache-write-failed code={}", error.code);
        }
        for person in snapshots {
            let _ = app.emit(
                REALTIME_EVENT,
                RealtimeSignal::Presence {
                    user_id: person.user_id,
                    availability: person.availability,
                    activity: person.activity,
                    out_of_office: Some(person.out_of_office),
                    observed_at: response_received_at,
                },
            );
        }
        // The startup barrier needs the initial snapshot, not completion of the
        // realtime handshake. Keep subscription setup alive in the background.
        if update_subscription {
            let auth = self.auth.clone();
            let presence_watch = self.presence_watch.clone();
            let subscription_gate = self.presence_subscription_gate.clone();
            tauri::async_runtime::spawn(async move {
                if subscribe_current_presence(auth, presence_watch, subscription_gate)
                    .await
                    .is_err()
                {
                    #[cfg(debug_assertions)]
                    eprintln!(
                        "[presence] live subscription was not confirmed; retaining the last confirmed presence state"
                    );
                }
            });
        }
        if !fetched_any && !valid_cache.is_empty() {
            #[cfg(debug_assertions)]
            eprintln!(
                "[presence] initial-snapshot served from account-scoped Turso cache; live subscription retained"
            );
        }
        Ok(PresenceSnapshotSummary {
            requested: watched.len(),
            returned,
            cached: valid_cache.len(),
            fetched: fetched_count,
            elapsed_ms: response_received_at.saturating_sub(request_started_at),
            availability: availability_counts,
            presence,
        })
    }

    pub async fn cached_presence(
        &self,
        user_ids: Vec<String>,
    ) -> Result<Vec<CachedPresence>, AppError> {
        self.database.cached_presence(user_ids, 5 * 60 * 1000).await
    }

    pub async fn start(&self, app: AppHandle) -> Result<(), AppError> {
        let requested_generation = self.generation.load(Ordering::Acquire);
        let mut running = self.running.lock().await;
        if let Some(current) = running.as_ref() {
            if !current.task.inner().is_finished() {
                let state = *current.status.lock().await;
                let _ = app.emit(REALTIME_EVENT, RealtimeSignal::Status { state });
                return Ok(());
            }
        }
        if let Some(current) = running.take() {
            let _ = current.stop.send(());
            let _ = current.task.await;
        }

        let status = self.auth.status().await?;
        if !status.authenticated {
            return Err(AppError::new(
                "teams_realtime_session_required",
                "Conecte a sessão Teams antes de iniciar as atualizações em tempo real.",
            ));
        }

        {
            let mut watch = self.presence_watch.lock().await;
            watch.endpoint = None;
            watch.subscribed_key = None;
        }

        let session = self.auth.session().await?;
        let realtime = Realtime::start_with(
            &session,
            RealtimeConfig {
                native: true,
                ..RealtimeConfig::default()
            },
        )
        .await
        .map_err(|_| {
            AppError::new(
                "teams_realtime_start",
                "Não foi possível iniciar as atualizações em tempo real. A sincronização periódica continuará ativa.",
            )
        })?;

        if self.generation.load(Ordering::Acquire) != requested_generation {
            realtime.stop().await;
            return Ok(());
        }

        let status = Arc::new(Mutex::new(RealtimeState::Connecting));
        let task_status = status.clone();
        let task_app = app.clone();
        let task_auth = self.auth.clone();
        let task_presence_watch = self.presence_watch.clone();
        let task_subscription_gate = self.presence_subscription_gate.clone();
        let (stop, mut stop_signal) = oneshot::channel();
        let task = tauri::async_runtime::spawn(async move {
            let mut realtime = realtime;
            loop {
                tokio::select! {
                    event = realtime.recv() => {
                        let Some(event) = event else { break };
                        if let RealtimeEvent::Presence(updates) = &event {
                            for update in updates {
                                let _ = task_app.emit(REALTIME_EVENT, RealtimeSignal::Presence {
                                    user_id: update.user_id.clone(),
                                    availability: update.availability.clone(),
                                    activity: update.activity.clone(),
                                    out_of_office: Some(update.activity.as_deref().is_some_and(|activity| activity.eq_ignore_ascii_case("OutOfOffice"))),
                                    observed_at: chrono::Utc::now().timestamp_millis().max(0) as u64,
                                });
                            }
                        } else if let RealtimeEvent::Endpoint(endpoint) = &event {
                            {
                                let mut watch = task_presence_watch.lock().await;
                                watch.endpoint = Some(endpoint.clone());
                                watch.subscribed_key = None;
                            }
                            let auth = task_auth.clone();
                            let presence_watch = task_presence_watch.clone();
                            let subscription_gate = task_subscription_gate.clone();
                            tauri::async_runtime::spawn(async move {
                                if subscribe_current_presence(auth, presence_watch, subscription_gate).await.is_err() {
                                    #[cfg(debug_assertions)]
                                    eprintln!("[presence] could not subscribe after endpoint registration");
                                }
                            });
                        } else if let Some(signal) = realtime_signal(event) {
                            if let RealtimeSignal::Status { state } = signal {
                                *task_status.lock().await = state;
                                let _ = task_app.emit(REALTIME_EVENT, RealtimeSignal::Status { state });
                                if matches!(state, RealtimeState::Connected) {
                                    task_presence_watch.lock().await.subscribed_key = None;
                                    let auth = task_auth.clone();
                                    let presence_watch = task_presence_watch.clone();
                                    let subscription_gate = task_subscription_gate.clone();
                                    tauri::async_runtime::spawn(async move {
                                        if subscribe_current_presence(auth, presence_watch, subscription_gate).await.is_err() {
                                            #[cfg(debug_assertions)]
                                            eprintln!("[presence] could not restore live subscription");
                                        }
                                    });
                                }
                            } else {
                                let _ = task_app.emit(REALTIME_EVENT, signal);
                            }
                        }
                    }
                    _ = &mut stop_signal => break,
                }
            }
            realtime.stop().await;
        });
        let _ = app.emit(
            REALTIME_EVENT,
            RealtimeSignal::Status {
                state: RealtimeState::Connecting,
            },
        );
        *running = Some(RunningRealtime { stop, task, status });
        Ok(())
    }

    pub async fn stop(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if let Some(current) = self.running.lock().await.take() {
            let _ = current.stop.send(());
            let _ = current.task.await;
        }
    }
}

async fn subscribe_current_presence(
    auth: Arc<AuthService>,
    presence_watch: Arc<Mutex<PresenceWatchState>>,
    subscription_gate: Arc<Mutex<()>>,
) -> Result<(), AppError> {
    let _gate = subscription_gate.lock().await;
    for retry_delay in [0, 1, 5, 15] {
        if retry_delay > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(retry_delay)).await;
        }
        let (endpoint, user_ids, key) = {
            let watch = presence_watch.lock().await;
            let Some(endpoint) = watch.endpoint.clone() else {
                return Ok(());
            };
            if watch.user_ids.is_empty() {
                return Ok(());
            }
            let key = format!("{}|{}", endpoint.endpoint_id, watch.user_ids.join(","));
            if watch.subscribed_key.as_deref() == Some(key.as_str()) {
                return Ok(());
            }
            (endpoint, watch.user_ids.clone(), key)
        };

        let session = auth.session().await?;
        let result = chatsvc::PresenceLookup::new(&session)
            .subscribe(
                &endpoint.endpoint_id,
                &endpoint.trouter_uri,
                &user_ids,
                true,
            )
            .await;
        if result.is_err() {
            continue;
        }

        let mut watch = presence_watch.lock().await;
        if watch.endpoint.as_ref() == Some(&endpoint) && watch.user_ids == user_ids {
            watch.subscribed_key = Some(key);
            return Ok(());
        }
    }
    Err(AppError::new(
        "teams_presence_subscribe",
        "Não foi possível assinar as atualizações de presença do Teams.",
    ))
}

fn normalize_user_ids(user_ids: Vec<String>) -> HashSet<String> {
    user_ids
        .into_iter()
        .map(|id| {
            id.trim()
                .trim_start_matches("8:orgid:")
                .to_ascii_lowercase()
        })
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .collect()
}

fn realtime_signal(event: RealtimeEvent) -> Option<RealtimeSignal> {
    match event {
        RealtimeEvent::Typing(typing) => Some(RealtimeSignal::Typing {
            conversation_id: typing.conversation_id,
            user_id: typing.user_id,
            display_name: typing.display_name,
            active: typing.active,
        }),
        RealtimeEvent::Status(status) => match status.kind {
            StatusKind::Connected => Some(RealtimeSignal::Status {
                state: RealtimeState::Connected,
            }),
            StatusKind::Disconnected => Some(RealtimeSignal::Status {
                state: RealtimeState::Disconnected,
            }),
            StatusKind::Error => Some(RealtimeSignal::Status {
                state: RealtimeState::Degraded,
            }),
            StatusKind::MessageLoss => Some(RealtimeSignal::MessageLoss),
        },
        RealtimeEvent::Message(message) => {
            if message.kind == EventKind::PinsChanged {
                return message
                    .conversation_id
                    .map(|conversation_id| RealtimeSignal::PinsChanged { conversation_id });
            }
            if message.kind == EventKind::NewMessage {
                if let (Some(conversation_id), Some(message_id)) =
                    (message.conversation_id.clone(), message.message_id.clone())
                {
                    return Some(RealtimeSignal::MessageReceived {
                        conversation_id,
                        message_id,
                        received_at: message.received_at.timestamp_millis().max(0) as u64,
                    });
                }
            }
            let refresh_list = match message.kind {
                EventKind::NewMessage | EventKind::MessageUpdate | EventKind::ThreadUpdate => true,
                EventKind::PinsChanged
                | EventKind::ThreadActivity
                | EventKind::ReadReceipt
                | EventKind::Typing
                | EventKind::Control
                | EventKind::Other => return None,
            };
            message
                .conversation_id
                .map(|conversation_id| RealtimeSignal::ConversationChanged {
                    conversation_id,
                    refresh_list,
                })
        }
        RealtimeEvent::Presence(_) | RealtimeEvent::Endpoint(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::{RealtimeSignal, normalize_user_ids, realtime_signal};
    use chatsvc::{EventKind, MessageEvent, RealtimeEvent};

    #[test]
    fn only_new_message_events_become_notification_candidates() {
        let event = |kind| {
            RealtimeEvent::Message(MessageEvent {
                resource_type: "NewMessage".into(),
                kind,
                conversation_id: Some("chat-1".into()),
                message_id: Some("message-1".into()),
                received_at: Utc::now(),
            })
        };
        assert!(matches!(
            realtime_signal(event(EventKind::NewMessage)),
            Some(RealtimeSignal::MessageReceived { .. })
        ));
        assert!(matches!(
            realtime_signal(event(EventKind::MessageUpdate)),
            Some(RealtimeSignal::ConversationChanged { .. })
        ));
        assert!(matches!(
            realtime_signal(event(EventKind::ThreadUpdate)),
            Some(RealtimeSignal::ConversationChanged { .. })
        ));
    }

    #[test]
    fn pinned_items_changes_are_emitted_as_chat_invalidation() {
        let event = RealtimeEvent::Message(MessageEvent {
            resource_type: "NewMessage".into(),
            kind: EventKind::PinsChanged,
            conversation_id: Some("chat-1".into()),
            message_id: None,
            received_at: Utc::now(),
        });
        let value = serde_json::to_value(realtime_signal(event).expect("pin signal available"))
            .expect("pin signal serializes");
        assert_eq!(value["kind"], "pinsChanged");
        assert_eq!(value["conversationId"], "chat-1");
    }

    #[test]
    fn presence_snapshot_keeps_only_deduplicated_entra_object_ids() {
        let ids = normalize_user_ids(vec![
            "8:orgid:11111111-1111-4111-8111-111111111111".into(),
            "11111111-1111-4111-8111-111111111111".into(),
            "person@example.com".into(),
            "28:bot-id".into(),
        ]);
        assert_eq!(ids.len(), 1);
        assert!(ids.contains("11111111-1111-4111-8111-111111111111"));
    }

    #[test]
    fn serializes_realtime_variant_fields_as_camel_case() {
        let presence = serde_json::to_value(RealtimeSignal::Presence {
            user_id: "peer-1".to_string(),
            availability: "Available".to_string(),
            activity: None,
            out_of_office: Some(false),
            observed_at: 1_700_000_000_000,
        })
        .expect("presence event serializes");
        assert_eq!(presence["kind"], "presence");
        assert_eq!(presence["userId"], "peer-1");
        assert!(presence.get("user_id").is_none());

        let change = serde_json::to_value(RealtimeSignal::ConversationChanged {
            conversation_id: "chat-1".to_string(),
            refresh_list: true,
        })
        .expect("conversation event serializes");
        assert_eq!(change["conversationId"], "chat-1");
        assert_eq!(change["refreshList"], true);

        let message = serde_json::to_value(RealtimeSignal::MessageReceived {
            conversation_id: "chat-1".to_string(),
            message_id: "message-9".to_string(),
            received_at: 1_700_000_000_000,
        })
        .expect("message event serializes");
        assert_eq!(message["kind"], "messageReceived");
        assert_eq!(message["conversationId"], "chat-1");
        assert_eq!(message["messageId"], "message-9");
        assert_eq!(message["receivedAt"], 1_700_000_000_000u64);
    }
}
