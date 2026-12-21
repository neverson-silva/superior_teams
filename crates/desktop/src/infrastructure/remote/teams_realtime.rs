//! Unified cross-platform Teams Trouter v4 real-time hub (`TeamsRealtimeHub`).
//!
//! Multiplexes **all** real-time push domains over a single persistent WebSocket:
//! - Chat & Channel messages (`path == "messaging"`, preserving inline payloads,
//!   edits, reactions, typing, read receipts, pins, and meeting activity).
//! - Unified Presence Service (`path == "unifiedPresenceService"`), including
//!   dynamic `subscriptionsToAdd`/`subscriptionsToRemove`, 30-min lease renewal,
//!   and real `user.activity` (`active` / `inactive`) reporting.
//! - Incoming calls (`evt: 107 / 109` via dual ringable `SkypeSpacesWeb_2.6`
//!   registration) and active-call `callAgent/*` signaling callbacks with
//!   custom HTTP-over-WS replies (`callAcceptanceAcknowledgement` + MS-CV).
//! - Calendar invalidation triggers (`48:notifications`, `19:meeting_*`, and
//!   `Event/Call` / `Meeting` pushes).
//!
//! 100% pure Rust (`tokio` + `tokio-tungstenite` + `reqwest` + `flate2`), zero
//! platform-specific assumptions (runs identically on macOS, Windows, and Linux).

// Telemetry macro arguments disappear in non-profiling builds by design.
#![cfg_attr(
    not(feature = "dev-profiling"),
    allow(unused_variables, unused_assignments)
)]

use crate::startup_trace::TraceHttpRequest as _;
use std::{
    collections::HashMap,
    future::Future,
    io::Read,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use flate2::read::GzDecoder;
use futures_util::{SinkExt, StreamExt};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    sync::{Notify, mpsc, oneshot, watch},
    time::{MissedTickBehavior, interval, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls_with_config,
    tungstenite::{Error as WebSocketError, Message},
};

use crate::{
    application::other_device_call::{EVT_OTHER_DEVICE_CALL_END, EVT_OTHER_DEVICE_CALL_START},
    auth::AuthService,
    infrastructure::remote::teams::{
        AuthzRegionCache,
        incoming_call::{
            EVT_GROUP_VIDEO_CALL, EVT_TEAMS_CALL, build_acceptance_acknowledgement,
            decode_push_envelope, decompress_zlib_or_gzip,
        },
        transport::{TeamsTransportCredential, acquire_transport_credential, transport_origin},
    },
};

const REGISTRAR: &str = "https://teams.cloud.microsoft/registrar/prod/V2/registrations";
const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";
const DEFAULT_HOST: &str = "go-eu.trouter.teams.microsoft.com";
const UI_VERSION: &str = "1415/26091712213";
const CLIENT_VERSION: &str = "2026.36.01.1";
const PING_EVERY: Duration = Duration::from_secs(30);
const SILENCE_LIMIT: Duration = Duration::from_secs(100);
const REREGISTER_AFTER: Duration = Duration::from_secs(40 * 60);
const PRESENCE_LEASE_RENEW: Duration = Duration::from_secs(30 * 60);
const PRESENCE_DELTA_DEBOUNCE: Duration = Duration::from_millis(300);
const DIRECT_ACTIVITY_FALLBACK_AFTER: Duration = Duration::from_secs(120);
const ACTIVITY_DEBOUNCE: Duration = Duration::from_secs(1);
const ACTIVITY_ACK_TIMEOUT: Duration = Duration::from_secs(10);
const CALLBACK_REPLY_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const ADDRESS_TIMEOUT: Duration = Duration::from_secs(5);
const FRESH_FRAME_FOR_LIVENESS: Duration = Duration::from_secs(3);
const LIVENESS_PROOF_TIMEOUT: Duration = Duration::from_secs(4);
const SLEEP_RESUME_GAP: Duration = Duration::from_secs(60);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const MAX_PRESENCE_ENTRIES: usize = 1000;
const MAX_FIELD: usize = 256;
#[cfg(test)]
const TROUTER_DOMAIN: &str = ".trouter.teams.microsoft.com";
const EVENT_QUEUE_CAPACITY: usize = 256;
const COMMAND_QUEUE_CAPACITY: usize = 256;
const MAX_INFLATED_BYTES: usize = 8 * 1024 * 1024;
const ACTIVITY_FEED_CONVERSATION: &str = "48:notifications";
const NOTES_STREAM_PREFIX: &str = "19:teamsstream_notes_";
const NOTES_CONVERSATION_ID: &str = "48:notes";

#[cfg(feature = "dev-profiling")]
macro_rules! realtime_profile {
    ($level:ident, $($fields:tt)*) => {
        tracing::$level!(target: "superior_teams::realtime", $($fields)*);
    };
}

#[cfg(not(feature = "dev-profiling"))]
macro_rules! realtime_profile {
    ($level:ident, $($fields:tt)*) => {};
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub type RealtimeInboxPersistFuture =
    Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'static>>;
pub type RealtimeInboxWriter =
    Arc<dyn Fn(RealtimeEvent) -> RealtimeInboxPersistFuture + Send + Sync + 'static>;

/// Custom response for an incoming Trouter `3:::` `callAgent/*` callback.
#[derive(Debug, Clone)]
pub struct TrouterCallbackReply {
    pub status: u16,
    pub body: String,
    pub extra_headers: HashMap<String, String>,
}

impl Default for TrouterCallbackReply {
    fn default() -> Self {
        Self {
            status: 200,
            body: String::new(),
            extra_headers: HashMap::new(),
        }
    }
}

/// Incoming `callAgent/*` callback forwarded to a registered call controller.
#[derive(Debug)]
pub struct TrouterCallCallback {
    pub id: i64,
    pub path: String,
    pub surl: String,
    pub headers: Value,
    pub body: Value,
    pub reply: Option<oneshot::Sender<TrouterCallbackReply>>,
}

/// Commands accepted by the running [`TeamsRealtimeHub`] without polling.
#[derive(Debug)]
pub enum RealtimeCommand {
    /// Immediately starts a new socket attempt, bypassing reconnect backoff.
    ReconnectNow,
    /// Probes socket liveness if no frame arrived recently; reconnects immediately
    /// without backoff if the server fails to respond within 4s.
    CheckLiveness,
    /// Updates real user activity (`active` / `inactive`) transmitted over
    /// Trouter `user.activity` (debounced by 1s).
    SetUserActivity(bool),
    /// Dynamically adds or removes UPS presence subscriptions without
    /// reconnecting Trouter.
    UpdatePresenceSubscriptions {
        add: Vec<String>,
        remove: Vec<String>,
    },
    /// Registers a callback sink for a `callAgent/{call_id}/` path prefix so
    /// active/ringing calls multiplex on the single persistent Trouter socket.
    RegisterCallRoute {
        prefix: String,
        sender: mpsc::Sender<TrouterCallCallback>,
    },
    OpenCallRoute {
        prefix: String,
        sender: mpsc::Sender<TrouterCallCallback>,
        reply: oneshot::Sender<Option<(String, String)>>,
    },
    /// Unregisters a previously registered `callAgent/` callback prefix.
    UnregisterCallRoute { prefix: String },
    /// Queries the currently active `(endpoint_id, surl)` if connected.
    GetEndpoint {
        reply: oneshot::Sender<Option<(String, String)>>,
    },
}

/// Cloneable control handle for interacting with the active `TeamsRealtimeHub`.
#[derive(Clone)]
pub struct RealtimeHubHandle {
    commands: mpsc::Sender<RealtimeCommand>,
}

impl RealtimeHubHandle {
    pub fn reconnect_now(&self) -> bool {
        self.commands
            .try_send(RealtimeCommand::ReconnectNow)
            .is_ok()
    }

    pub fn check_liveness(&self) -> bool {
        self.commands
            .try_send(RealtimeCommand::CheckLiveness)
            .is_ok()
    }

    pub fn set_user_activity(&self, active: bool) {
        let queued = self
            .commands
            .try_send(RealtimeCommand::SetUserActivity(active))
            .is_ok();
        realtime_profile!(
            debug,
            stage = "command_enqueued",
            command = "set_user_activity",
            queued,
            queue_capacity = self.commands.capacity(),
            "realtime command submitted"
        );
    }

    pub fn update_presence_subscriptions(&self, add: Vec<String>, remove: Vec<String>) {
        if add.is_empty() && remove.is_empty() {
            return;
        }
        let added_count = add.len();
        let removed_count = remove.len();
        let queued = self
            .commands
            .try_send(RealtimeCommand::UpdatePresenceSubscriptions { add, remove })
            .is_ok();
        realtime_profile!(
            debug,
            stage = "command_enqueued",
            command = "presence_subscription_delta",
            added = added_count,
            removed = removed_count,
            queued,
            queue_capacity = self.commands.capacity(),
            "realtime command submitted"
        );
    }

    pub fn register_call_route(
        &self,
        prefix: impl Into<String>,
        sender: mpsc::Sender<TrouterCallCallback>,
    ) {
        let queued = self
            .commands
            .try_send(RealtimeCommand::RegisterCallRoute {
                prefix: prefix.into(),
                sender,
            })
            .is_ok();
        realtime_profile!(
            debug,
            stage = "command_enqueued",
            command = "register_call_route",
            queued,
            queue_capacity = self.commands.capacity(),
            "realtime command submitted"
        );
    }

    pub fn unregister_call_route(&self, prefix: impl Into<String>) {
        let queued = self
            .commands
            .try_send(RealtimeCommand::UnregisterCallRoute {
                prefix: prefix.into(),
            })
            .is_ok();
        realtime_profile!(
            debug,
            stage = "command_enqueued",
            command = "unregister_call_route",
            queued,
            queue_capacity = self.commands.capacity(),
            "realtime command submitted"
        );
    }

    /// Reserves a callback route and reads its endpoint in the same hub turn.
    /// Call setup can switch to a dedicated connection if the hub is busy.
    pub(crate) async fn open_call_route(
        &self,
        prefix: String,
        sender: mpsc::Sender<TrouterCallCallback>,
    ) -> Option<(String, String)> {
        const ROUTE_TIMEOUT: Duration = Duration::from_secs(2);
        let (reply, endpoint) = oneshot::channel();
        self.commands
            .try_send(RealtimeCommand::OpenCallRoute {
                prefix,
                sender,
                reply,
            })
            .ok()?;
        tokio::time::timeout(ROUTE_TIMEOUT, endpoint)
            .await
            .ok()?
            .ok()?
    }

    pub async fn active_endpoint(&self) -> Option<(String, String)> {
        #[cfg(feature = "dev-profiling")]
        let started = Instant::now();
        let (tx, rx) = oneshot::channel();
        if self
            .commands
            .send(RealtimeCommand::GetEndpoint { reply: tx })
            .await
            .is_err()
        {
            realtime_profile!(
                debug,
                stage = "endpoint_query",
                outcome = "command_channel_closed",
                elapsed_us = started.elapsed().as_micros() as u64,
                "realtime endpoint query completed"
            );
            return None;
        }
        let endpoint = rx.await.ok().flatten();
        realtime_profile!(
            debug,
            stage = "endpoint_query",
            connected = endpoint.is_some(),
            elapsed_us = started.elapsed().as_micros() as u64,
            "realtime endpoint query completed"
        );
        endpoint
    }
}

/// Bounded bridge from the socket reader to the application event consumer,
/// using a zero-polling [`Notify`] instead of a 250ms overflow poll timer.
#[derive(Clone)]
pub struct RealtimeEventPublisher {
    sender: mpsc::Sender<RealtimeEvent>,
    inbox_writer: Option<RealtimeInboxWriter>,
    overflowed: Arc<AtomicBool>,
    overflow_notify: Arc<Notify>,
}

impl RealtimeEventPublisher {
    pub fn channel() -> (
        Self,
        mpsc::Receiver<RealtimeEvent>,
        Arc<AtomicBool>,
        Arc<Notify>,
    ) {
        Self::channel_with_optional_inbox_writer(None)
    }

    pub fn channel_with_inbox_writer(
        writer: RealtimeInboxWriter,
    ) -> (
        Self,
        mpsc::Receiver<RealtimeEvent>,
        Arc<AtomicBool>,
        Arc<Notify>,
    ) {
        Self::channel_with_optional_inbox_writer(Some(writer))
    }

    fn channel_with_optional_inbox_writer(
        inbox_writer: Option<RealtimeInboxWriter>,
    ) -> (
        Self,
        mpsc::Receiver<RealtimeEvent>,
        Arc<AtomicBool>,
        Arc<Notify>,
    ) {
        let (sender, receiver) = mpsc::channel(EVENT_QUEUE_CAPACITY);
        let overflowed = Arc::new(AtomicBool::new(false));
        let overflow_notify = Arc::new(Notify::new());
        (
            Self {
                sender,
                inbox_writer,
                overflowed: overflowed.clone(),
                overflow_notify: overflow_notify.clone(),
            },
            receiver,
            overflowed,
            overflow_notify,
        )
    }

    async fn send_durable(&self, event: RealtimeEvent) -> bool {
        self.send(event);
        !self.is_closed()
    }

    fn send(&self, event: RealtimeEvent) {
        #[cfg(feature = "dev-profiling")]
        let category = realtime_event_category(&event);
        #[cfg(feature = "dev-profiling")]
        let capacity_before = self.sender.capacity();
        let recoverable = matches!(
            event,
            RealtimeEvent::Message { .. }
                | RealtimeEvent::MessageLoss
                | RealtimeEvent::CalendarInvalidated { .. }
        );
        if let Err(error) = self.sender.try_send(event)
            && recoverable
            && matches!(error, mpsc::error::TrySendError::Full(_))
            && !self.overflowed.swap(true, Ordering::AcqRel)
        {
            realtime_profile!(
                warn,
                stage = "event_queue_overflow",
                event_category = category,
                capacity_before,
                queue_capacity = self.sender.max_capacity(),
                "recoverable realtime queue overflow triggered reconciliation"
            );
            eprintln!("[teams-realtime] event queue full; waking immediate reconciliation");
            self.overflow_notify.notify_one();
        }
    }

    async fn closed(&self) {
        self.sender.closed().await;
    }

    fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RealtimeEvent {
    Status {
        state: String,
        detail: String,
        reconnected: bool,
        downtime_ms: u64,
    },
    EndpointConnected {
        endpoint_id: String,
        surl: String,
        reconnected: bool,
    },
    Message {
        conversation_id: String,
        message_id: Option<String>,
        kind: String,
        received_at: u64,
        resource_type: String,
        message_type: String,
        inline_resource: Option<Value>,
    },
    IncomingCallPush {
        evt: i64,
        body: Value,
        headers: Value,
        surl: String,
        received_at: u64,
    },
    OtherDeviceCallPush {
        evt: i64,
        body: Value,
        received_at: u64,
    },
    CalendarInvalidated {
        source: String,
        thread_id: Option<String>,
    },
    MessageLoss,
    Typing {
        conversation_id: String,
        user_id: String,
        display_name: String,
        active: bool,
        event_timestamp_ms: Option<i64>,
    },
    Presence {
        user_id: String,
        availability: String,
        activity: Option<String>,
        out_of_office: bool,
    },
}

#[cfg(feature = "dev-profiling")]
fn realtime_event_category(event: &RealtimeEvent) -> &'static str {
    match event {
        RealtimeEvent::Status { .. } => "status",
        RealtimeEvent::EndpointConnected { .. } => "endpoint_connected",
        RealtimeEvent::Message { .. } => "message",
        RealtimeEvent::IncomingCallPush { .. } => "incoming_call",
        RealtimeEvent::OtherDeviceCallPush { .. } => "other_device_call",
        RealtimeEvent::CalendarInvalidated { .. } => "calendar_invalidation",
        RealtimeEvent::MessageLoss => "message_loss",
        RealtimeEvent::Typing { .. } => "typing",
        RealtimeEvent::Presence { .. } => "presence",
    }
}

struct Connection {
    socket: Socket,
    credential: TeamsTransportCredential,
    account_kind: crate::domain::account::AccountKind,
    endpoint_id: String,
    calling_registration_id: String,
    registrar_url: String,
    surl: String,
    ready: bool,
    last_frame: Instant,
    registered_at: Option<Instant>,
    presence_lease_renewed_at: Option<Instant>,
    pending_presence_add: Vec<String>,
    pending_presence_remove: Vec<String>,
    presence_delta_debounce_due: Option<tokio::time::Instant>,
    ack_id: u64,
    activity_ack_id: u64,
    activity_resend_due: Option<tokio::time::Instant>,
    user_active: bool,
    activity_debounce_due: Option<tokio::time::Instant>,
    call_routes: HashMap<String, mpsc::Sender<TrouterCallCallback>>,
    reconnect_requested: bool,
    proof_due: Option<tokio::time::Instant>,
}

/// Runs until the owner sends `true` or drops the stop channel. Connection
/// failures are reported and retried with bounded backoff.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub async fn run(
    auth: AuthService,
    authz_cache: AuthzRegionCache,
    events: RealtimeEventPublisher,
    mut stop: watch::Receiver<bool>,
    mut commands: mpsc::Receiver<RealtimeCommand>,
    initial_presence_user_ids: Vec<String>,
) {
    let client = crate::infrastructure::remote::shared_http_client();
    let mut retry = 0u32;
    let mut ever_connected = false;
    let mut disconnected_since: Option<Instant> = None;
    let mut direct_fallback_endpoint_id: Option<String> = None;
    let mut watched_presence_ids = initial_presence_user_ids;
    let mut desired_user_active = true;
    let mut persisted_call_routes: HashMap<String, mpsc::Sender<TrouterCallCallback>> =
        HashMap::new();

    loop {
        if *stop.borrow() || events.is_closed() {
            realtime_profile!(
                info,
                stage = "hub_stopped",
                stop_requested = *stop.borrow(),
                event_consumer_closed = events.is_closed(),
                reconnect_attempts = retry,
                "realtime hub loop stopped"
            );
            break;
        }
        #[cfg(feature = "dev-profiling")]
        let attempt = retry.saturating_add(1);
        #[cfg(feature = "dev-profiling")]
        let connect_started = Instant::now();
        realtime_profile!(
            info,
            stage = "connect_attempt_started",
            attempt,
            watched_presence_users = watched_presence_ids.len(),
            call_routes = persisted_call_routes.len(),
            "realtime connection attempt started"
        );
        events.send(RealtimeEvent::Status {
            state: "connecting".into(),
            detail: String::new(),
            reconnected: false,
            downtime_ms: 0,
        });
        let connected = connect(
            &auth,
            &authz_cache,
            desired_user_active,
            persisted_call_routes.clone(),
        )
        .await;
        match connected {
            Ok(mut connection) => {
                realtime_profile!(
                    info,
                    stage = "connect_attempt_finished",
                    attempt,
                    outcome = "connected",
                    elapsed_us = connect_started.elapsed().as_micros() as u64,
                    "realtime connection established"
                );
                if let Some(fallback_id) = direct_fallback_endpoint_id.take() {
                    let cleanup_auth = auth.clone();
                    tokio::spawn(async move {
                        crate::infrastructure::remote::teams_presence::unregister_endpoint(
                            &cleanup_auth,
                            &fallback_id,
                        )
                        .await;
                    });
                }
                let was_connected = ever_connected;
                let downtime_ms = disconnected_since
                    .map(|since| since.elapsed().as_millis().min(u64::MAX as u128) as u64)
                    .unwrap_or(0);
                #[cfg(feature = "dev-profiling")]
                let drive_started = Instant::now();
                let ended = drive(
                    &auth,
                    &client,
                    &events,
                    &mut connection,
                    &mut stop,
                    &mut commands,
                    &mut watched_presence_ids,
                    was_connected,
                    downtime_ms,
                )
                .await;
                let reconnect_requested = connection.reconnect_requested;
                realtime_profile!(
                    info,
                    stage = "connection_cycle_finished",
                    attempt,
                    was_ready = connection.ready,
                    owner_ended = ended,
                    connected_for_us = drive_started.elapsed().as_micros() as u64,
                    "realtime connection cycle finished"
                );
                if connection.ready {
                    retry = 0;
                    ever_connected = true;
                    disconnected_since = Some(Instant::now());
                }
                desired_user_active = connection.user_active;
                persisted_call_routes = connection.call_routes.clone();
                persisted_call_routes.retain(|_, sender| !sender.is_closed());
                if connection.registered_at.is_some() {
                    unregister(&client, &connection).await;
                }
                if connection.ready {
                    crate::infrastructure::remote::teams_presence::unregister_endpoint(
                        &auth,
                        &connection.endpoint_id,
                    )
                    .await;
                }
                if ended {
                    break;
                }
                if reconnect_requested {
                    retry = 0;
                    continue;
                }
            }
            Err(detail) => {
                realtime_profile!(
                    warn,
                    stage = "connect_attempt_finished",
                    attempt,
                    outcome = "failed",
                    elapsed_us = connect_started.elapsed().as_micros() as u64,
                    "realtime connection attempt failed"
                );
                if ever_connected && disconnected_since.is_none() {
                    disconnected_since = Some(Instant::now());
                }
                if should_activate_direct_activity_fallback(
                    disconnected_since,
                    direct_fallback_endpoint_id.is_some(),
                ) {
                    let fallback_id = uuid::Uuid::new_v4().to_string();
                    if crate::infrastructure::remote::teams_presence::register_endpoint(
                        &auth,
                        &fallback_id,
                        "Direct",
                    )
                    .await
                    .is_ok()
                    {
                        let _ =
                            crate::infrastructure::remote::teams_presence::report_direct_activity(
                                &auth,
                                &fallback_id,
                                desired_user_active,
                            )
                            .await;
                        direct_fallback_endpoint_id = Some(fallback_id);
                    }
                }
                events.send(RealtimeEvent::Status {
                    state: "disconnected".into(),
                    detail,
                    reconnected: false,
                    downtime_ms: 0,
                });
            }
        }

        retry = retry.saturating_add(1);
        let delay = Duration::from_secs(1u64 << retry.min(5)).min(MAX_BACKOFF);
        realtime_profile!(
            info,
            stage = "reconnect_backoff_started",
            retry,
            delay_ms = delay.as_millis() as u64,
            watched_presence_users = watched_presence_ids.len(),
            pending_call_routes = persisted_call_routes.len(),
            "realtime reconnect backoff started"
        );
        let backoff_until = tokio::time::Instant::now() + delay;
        loop {
            let now_mono = tokio::time::Instant::now();
            let left = backoff_until.saturating_duration_since(now_mono);
            if left.is_zero() {
                break;
            }
            let slice = left.min(Duration::from_secs(30));
            let wall_before = SystemTime::now();
            tokio::select! {
                _ = tokio::time::sleep(slice) => {
                    let wall_elapsed = SystemTime::now()
                        .duration_since(wall_before)
                        .unwrap_or_default();
                    if wall_elapsed > slice + SLEEP_RESUME_GAP {
                        // System resumed from sleep: network likely changed, drop backoff.
                        retry = 0;
                        break;
                    }
                }
                Some(cmd) = commands.recv() => {
                    match cmd {
                        RealtimeCommand::ReconnectNow | RealtimeCommand::CheckLiveness => {
                            retry = 0;
                            break;
                        }
                        cmd => {
                            let activity_changed = matches!(cmd, RealtimeCommand::SetUserActivity(a) if a != desired_user_active);
                            apply_offline_command(cmd, &mut desired_user_active, &mut watched_presence_ids, &mut persisted_call_routes);
                            if activity_changed && let Some(ref fallback_id) = direct_fallback_endpoint_id {
                                let _ = crate::infrastructure::remote::teams_presence::report_direct_activity(
                                    &auth,
                                    fallback_id,
                                    desired_user_active,
                                )
                                .await;
                            }
                        }
                    }
                }
                changed = stop.changed() => {
                    if changed.is_err() || *stop.borrow() {
                        realtime_profile!(info,
                            stage = "hub_stopped",
                            stop_channel_closed = changed.is_err(),
                            reconnect_attempts = retry,
                            "realtime hub stopped during reconnect backoff"
                        );
                        return;
                    }
                }
                _ = events.closed() => {
                    realtime_profile!(info,
                        stage = "hub_stopped",
                        event_consumer_closed = true,
                        reconnect_attempts = retry,
                        "realtime event consumer closed during reconnect backoff"
                    );
                    return;
                },
            }
        }
    }
    if let Some(fallback_id) = direct_fallback_endpoint_id.take() {
        crate::infrastructure::remote::teams_presence::unregister_endpoint(&auth, &fallback_id)
            .await;
    }
    events.send(RealtimeEvent::Status {
        state: "disconnected".into(),
        detail: "stopped".into(),
        reconnected: false,
        downtime_ms: 0,
    });
}

/// Spawns a paired bounded command channel for controlling [`run`].
pub fn command_channel() -> (RealtimeHubHandle, mpsc::Receiver<RealtimeCommand>) {
    let (tx, rx) = mpsc::channel(COMMAND_QUEUE_CAPACITY);
    (RealtimeHubHandle { commands: tx }, rx)
}

fn apply_offline_command(
    cmd: RealtimeCommand,
    desired_user_active: &mut bool,
    watched_presence_ids: &mut Vec<String>,
    call_routes: &mut HashMap<String, mpsc::Sender<TrouterCallCallback>>,
) {
    match cmd {
        RealtimeCommand::ReconnectNow | RealtimeCommand::CheckLiveness => {}
        RealtimeCommand::SetUserActivity(active) => *desired_user_active = active,
        RealtimeCommand::UpdatePresenceSubscriptions { add, remove } => {
            merge_watched_ids(watched_presence_ids, &add, &remove);
        }
        RealtimeCommand::RegisterCallRoute { prefix, sender } => {
            call_routes.retain(|_, existing| !existing.is_closed());
            call_routes.insert(prefix, sender);
        }
        RealtimeCommand::UnregisterCallRoute { prefix } => {
            call_routes.remove(&prefix);
        }
        RealtimeCommand::GetEndpoint { reply } | RealtimeCommand::OpenCallRoute { reply, .. } => {
            let _ = reply.send(None);
        }
    }
}

fn merge_watched_ids(watched: &mut Vec<String>, add: &[String], remove: &[String]) {
    if !remove.is_empty() {
        let remove_norm: std::collections::HashSet<String> = remove
            .iter()
            .map(|id| crate::infrastructure::remote::teams_presence::normalize_id(id))
            .collect();
        watched.retain(|id| {
            let norm = crate::infrastructure::remote::teams_presence::normalize_id(id);
            !remove_norm.contains(&norm)
        });
    }
    let mut existing_set: std::collections::HashSet<String> = watched
        .iter()
        .map(|existing| crate::infrastructure::remote::teams_presence::normalize_id(existing))
        .collect();
    for id in add {
        let norm = crate::infrastructure::remote::teams_presence::normalize_id(id);
        if !norm.is_empty() && existing_set.insert(norm.clone()) {
            watched.push(norm);
        }
    }
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn connect(
    auth: &AuthService,
    authz_cache: &AuthzRegionCache,
    user_active: bool,
    call_routes: HashMap<String, mpsc::Sender<TrouterCallCallback>>,
) -> Result<Connection, String> {
    #[cfg(feature = "dev-profiling")]
    let token_started = Instant::now();
    let account_kind = auth.account_kind();
    let mut credential =
        match acquire_transport_credential(auth, authz_cache, IC3_RESOURCE, IC3_SCOPE, false, None)
            .await
        {
            Ok(credential) => {
                realtime_profile!(
                    debug,
                    stage = "connection_token_ready",
                    elapsed_us = token_started.elapsed().as_micros() as u64,
                    outcome = "ok",
                    "realtime access token prepared"
                );
                credential
            }
            Err(error) => {
                realtime_profile!(
                    warn,
                    stage = "connection_token_ready",
                    elapsed_us = token_started.elapsed().as_micros() as u64,
                    outcome = "error",
                    error_code = error.code,
                    "realtime access token request failed"
                );
                return Err(format!("token:{}: {}", error.code, short(&error.message)));
            }
        };
    #[cfg(feature = "dev-profiling")]
    let authz_started = Instant::now();
    let authz = authz_cache.get(auth).await.ok();
    realtime_profile!(
        debug,
        stage = "connection_region_lookup",
        cache_hit = authz.is_some(),
        elapsed_us = authz_started.elapsed().as_micros() as u64,
        "realtime region lookup finished"
    );
    let host = authz
        .as_ref()
        .and_then(|snap| snap.calling_trouter_host.clone())
        .unwrap_or_else(|| DEFAULT_HOST.into());
    let registrar_url = authz
        .as_ref()
        .and_then(|snap| snap.registrar_url.clone())
        .unwrap_or_else(|| REGISTRAR.to_owned());
    let endpoint_id = uuid::Uuid::new_v4().to_string();
    let calling_registration_id = uuid::Uuid::new_v4().to_string();
    let url = socket_url(
        &host,
        &endpoint_id,
        &uuid::Uuid::new_v4().to_string(),
        now_ms() as u128,
    );
    #[cfg(feature = "dev-profiling")]
    let socket_started = Instant::now();
    let attempt = timeout(CONNECT_TIMEOUT, open_socket(&host, &url))
        .await
        .map_err(|_| "connect timed out".to_owned())?
        .map_err(|error| {
            (
                websocket_http_status(error.as_ref()),
                short(&error.to_string()),
            )
        });
    let socket = match attempt {
        Ok(socket) => socket,
        Err((Some(401 | 403), _)) => {
            realtime_profile!(
                warn,
                stage = "websocket_handshake_rejected",
                auth_status_rejected = true,
                elapsed_us = socket_started.elapsed().as_micros() as u64,
                "realtime handshake requested token renewal"
            );
            // Try renewal before concluding that the existing session cannot
            // reconnect. A second service rejection remains an access error.
            #[cfg(feature = "dev-profiling")]
            let refresh_started = Instant::now();
            credential = match acquire_transport_credential(
                auth,
                authz_cache,
                IC3_RESOURCE,
                IC3_SCOPE,
                true,
                None,
            )
            .await
            {
                Ok(credential) => {
                    realtime_profile!(
                        debug,
                        stage = "connection_token_refresh",
                        elapsed_us = refresh_started.elapsed().as_micros() as u64,
                        outcome = "ok",
                        "realtime access token refreshed"
                    );
                    credential
                }
                Err(error) => {
                    realtime_profile!(
                        warn,
                        stage = "connection_token_refresh",
                        elapsed_us = refresh_started.elapsed().as_micros() as u64,
                        outcome = "error",
                        error_code = error.code,
                        "realtime access token refresh failed"
                    );
                    return Err(format!("token:{}", error.code));
                }
            };
            #[cfg(feature = "dev-profiling")]
            let retry_started = Instant::now();
            let retry_socket = timeout(CONNECT_TIMEOUT, open_socket(&host, &url))
                .await
                .map_err(|_| "connect timed out".to_owned())?
                .map_err(|error| {
                    if let Some(status) = websocket_http_status(error.as_ref()) {
                        note_realtime_auth_rejection(auth, status, "websocket_handshake");
                    }
                    format!("connect: {}", short(&error.to_string()))
                })?;
            realtime_profile!(
                info,
                stage = "websocket_handshake_retry_finished",
                elapsed_us = retry_started.elapsed().as_micros() as u64,
                outcome = "ok",
                "realtime websocket handshake succeeded after token renewal"
            );
            retry_socket
        }
        Err((_, detail)) => {
            realtime_profile!(
                warn,
                stage = "websocket_handshake_finished",
                elapsed_us = socket_started.elapsed().as_micros() as u64,
                outcome = "error",
                "realtime websocket handshake failed"
            );
            return Err(format!("connect: {detail}"));
        }
    };
    realtime_profile!(
        info,
        stage = "websocket_handshake_finished",
        elapsed_us = socket_started.elapsed().as_micros() as u64,
        outcome = "ok",
        "realtime websocket transport established"
    );
    Ok(Connection {
        socket,
        credential,
        account_kind,
        endpoint_id,
        calling_registration_id,
        registrar_url,
        surl: String::new(),
        ready: false,
        last_frame: Instant::now(),
        registered_at: None,
        presence_lease_renewed_at: None,
        pending_presence_add: Vec::new(),
        pending_presence_remove: Vec::new(),
        presence_delta_debounce_due: None,
        ack_id: 0,
        activity_ack_id: 0,
        activity_resend_due: None,
        user_active,
        activity_debounce_due: None,
        call_routes,
        reconnect_requested: false,
        proof_due: None,
    })
}

#[allow(clippy::too_many_arguments)]
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn drive(
    auth: &AuthService,
    client: &reqwest::Client,
    events: &RealtimeEventPublisher,
    connection: &mut Connection,
    stop: &mut watch::Receiver<bool>,
    commands: &mut mpsc::Receiver<RealtimeCommand>,
    watched_presence_ids: &mut Vec<String>,
    reconnected: bool,
    downtime_ms: u64,
) -> bool {
    #[cfg(feature = "dev-profiling")]
    let connection_started = Instant::now();
    #[cfg(feature = "dev-profiling")]
    let mut stats_started = Instant::now();
    #[cfg(feature = "dev-profiling")]
    let mut text_frames = 0u64;
    #[cfg(feature = "dev-profiling")]
    let mut text_bytes = 0u64;
    #[cfg(feature = "dev-profiling")]
    let mut other_frames = 0u64;
    #[cfg(feature = "dev-profiling")]
    let mut protocol_events = 0u64;
    #[cfg(feature = "dev-profiling")]
    let mut protocol_pings = 0u64;
    #[cfg(feature = "dev-profiling")]
    let mut malformed_frames = 0u64;
    #[cfg(feature = "dev-profiling")]
    let mut commands_processed = 0u64;
    let mut ping = interval(PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping.tick().await;
    let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
    let far_future = tokio::time::Instant::now() + Duration::from_secs(365 * 24 * 60 * 60);
    let mut last_wall_check = SystemTime::now();
    let mut last_mono_check = Instant::now();

    loop {
        tokio::select! {
            incoming = connection.socket.next() => {
                let message = match incoming {
                    Some(Ok(message)) => message,
                    Some(Err(error)) => {
                        events.send(RealtimeEvent::Status {
                            state: "disconnected".into(),
                            detail: format!("realtime_transport_error: {}", short(&error.to_string())),
                            reconnected: false,
                            downtime_ms: 0,
                        });
                        return false;
                    }
                    None => {
                        events.send(RealtimeEvent::Status {
                            state: "disconnected".into(),
                            detail: "realtime_socket_closed".into(),
                            reconnected: false,
                            downtime_ms: 0,
                        });
                        return false;
                    }
                };
                connection.last_frame = Instant::now();
                connection.proof_due = None;
                let text = match message {
                    Message::Text(text) => text.to_string(),
                    Message::Ping(payload) => {
                        let _ = connection.socket.send(Message::Pong(payload)).await;
                        continue;
                    }
                    Message::Close(_) => {
                        events.send(RealtimeEvent::Status {
                            state: "disconnected".into(),
                            detail: "realtime_socket_closed".into(),
                            reconnected: false,
                            downtime_ms: 0,
                        });
                        return false;
                    }
                    _ => {
                        #[cfg(feature = "dev-profiling")]
                        {
                            other_frames = other_frames.saturating_add(1);
                        }
                        continue;
                    },
                };
                #[cfg(feature = "dev-profiling")]
                {
                text_frames = text_frames.saturating_add(1);
                text_bytes = text_bytes.saturating_add(text.len() as u64);
                match parse_frame(&text).map(|(kind, _)| kind) {
                    Some('5') => protocol_events = protocol_events.saturating_add(1),
                    Some('2') | Some('3') => protocol_pings = protocol_pings.saturating_add(1),
                    Some(_) => {},
                    None => malformed_frames = malformed_frames.saturating_add(1),
                }
                }
                if !on_frame(
                    auth,
                    client,
                    events,
                    connection,
                    &text,
                    watched_presence_ids,
                    reconnected,
                    downtime_ms,
                ).await {
                    return false;
                }
            }
            Some(cmd) = commands.recv() => {
                #[cfg(feature = "dev-profiling")]
                {
                    commands_processed = commands_processed.saturating_add(1);
                }
                match cmd {
                    RealtimeCommand::ReconnectNow => {
                        connection.reconnect_requested = true;
                        events.send(RealtimeEvent::Status {
                            state: "reconnecting".into(),
                            detail: "manual_reconnect".into(),
                            reconnected: false,
                            downtime_ms: 0,
                        });
                        return false;
                    }
                    RealtimeCommand::CheckLiveness => {
                        if connection.ready
                            && connection.last_frame.elapsed() >= FRESH_FRAME_FOR_LIVENESS
                            && connection.proof_due.is_none()
                        {
                            transmit_activity(connection, connection.user_active, true).await;
                            connection.proof_due =
                                Some(tokio::time::Instant::now() + LIVENESS_PROOF_TIMEOUT);
                        }
                    }
                    cmd => handle_live_command(auth, connection, watched_presence_ids, cmd).await,
                }
            }
            _ = tokio::time::sleep_until(connection.proof_due.unwrap_or(far_future)), if connection.proof_due.is_some() => {
                connection.proof_due = None;
                connection.reconnect_requested = true;
                events.send(RealtimeEvent::Status {
                    state: "reconnecting".into(),
                    detail: "liveness_probe_timeout".into(),
                    reconnected: false,
                    downtime_ms: 0,
                });
                return false;
            }
            _ = tokio::time::sleep_until(deadline), if !connection.ready => {
                events.send(RealtimeEvent::Status {
                    state: "disconnected".into(),
                    detail: "trouter_handshake_timeout".into(),
                    reconnected: false,
                    downtime_ms: 0,
                });
                return false;
            }
            _ = ping.tick() => {
                realtime_profile!(info,
                    stage = "connection_interval",
                    interval_us = stats_started.elapsed().as_micros() as u64,
                    connection_age_us = connection_started.elapsed().as_micros() as u64,
                    ready = connection.ready,
                    text_frames,
                    text_bytes,
                    other_frames,
                    protocol_events,
                    protocol_pings,
                    malformed_frames,
                    commands_processed,
                    command_queue_depth = commands.len(),
                    event_queue_capacity = events.sender.capacity(),
                    watched_presence_users = watched_presence_ids.len(),
                    pending_presence_add = connection.pending_presence_add.len(),
                    pending_presence_remove = connection.pending_presence_remove.len(),
                    last_frame_age_ms = connection.last_frame.elapsed().as_millis() as u64,
                    "realtime connection interval metrics"
                );
                #[cfg(feature = "dev-profiling")]
                {
                stats_started = Instant::now();
                text_frames = 0;
                text_bytes = 0;
                other_frames = 0;
                protocol_events = 0;
                protocol_pings = 0;
                malformed_frames = 0;
                commands_processed = 0;
                }
                let wall_elapsed = SystemTime::now()
                    .duration_since(last_wall_check)
                    .unwrap_or_default();
                let mono_elapsed = last_mono_check.elapsed();
                last_wall_check = SystemTime::now();
                last_mono_check = Instant::now();
                if wall_elapsed > mono_elapsed + SLEEP_RESUME_GAP
                    && connection.ready
                    && connection.proof_due.is_none()
                {
                    // System resumed from sleep: probe liveness immediately (4s timeout)
                    // instead of waiting up to SILENCE_LIMIT (100s).
                    transmit_activity(connection, connection.user_active, true).await;
                    connection.proof_due =
                        Some(tokio::time::Instant::now() + LIVENESS_PROOF_TIMEOUT);
                }
                if connection.last_frame.elapsed() > SILENCE_LIMIT {
                    realtime_profile!(warn,
                        stage = "connection_liveness",
                        outcome = "silence_timeout",
                        silence_ms = connection.last_frame.elapsed().as_millis() as u64,
                        connection_age_us = connection_started.elapsed().as_micros() as u64,
                        "realtime socket exceeded silence limit"
                    );
                    events.send(RealtimeEvent::Status {
                        state: "disconnected".into(),
                        detail: "realtime_silence_timeout".into(),
                        reconnected: false,
                        downtime_ms: 0,
                    });
                    return false;
                }
                #[cfg(feature = "dev-profiling")]
                let ping_started = Instant::now();
                send_event(connection, "ping", json!([])).await;
                realtime_profile!(debug,
                    stage = "heartbeat_sent",
                    send_elapsed_us = ping_started.elapsed().as_micros() as u64,
                    silence_ms = connection.last_frame.elapsed().as_millis() as u64,
                    "realtime heartbeat sent"
                );
                if connection.ready && connection.registered_at.is_some_and(|at| at.elapsed() > REREGISTER_AFTER) {
                    realtime_profile!(info,
                        stage = "registrar_lease_renewal_started",
                        connection_age_us = connection_started.elapsed().as_micros() as u64,
                        "realtime registrar lease renewal started"
                    );
                    if let Err(error) = register_dual(auth, client, connection).await {
                        realtime_profile!(warn,
                            stage = "registrar_lease_renewal_finished",
                            outcome = "error",
                            "realtime registrar lease renewal failed"
                        );
                        events.send(RealtimeEvent::Status {
                            state: "degraded".into(),
                            detail: format!("registrar renewal failed: {error}"),
                            reconnected: false,
                            downtime_ms: 0,
                        });
                        return false;
                    }
                    realtime_profile!(info,
                        stage = "registrar_lease_renewal_finished",
                        outcome = "ok",
                        "realtime registrar lease renewal finished"
                    );
                }
                if connection.ready
                    && connection
                        .presence_lease_renewed_at
                        .is_some_and(|at| at.elapsed() >= PRESENCE_LEASE_RENEW)
                {
                    connection.presence_lease_renewed_at = Some(Instant::now());
                    realtime_profile!(info,
                        stage = "presence_lease_renewal_started",
                        watched_presence_users = watched_presence_ids.len(),
                        "realtime presence lease renewal started"
                    );
                    spawn_presence_subscribe_full(auth, connection, watched_presence_ids);
                }
            }
            _ = tokio::time::sleep_until(connection.presence_delta_debounce_due.unwrap_or(far_future)), if connection.presence_delta_debounce_due.is_some() => {
                connection.presence_delta_debounce_due = None;
                realtime_profile!(debug,
                    stage = "presence_delta_debounce_elapsed",
                    additions = connection.pending_presence_add.len(),
                    removals = connection.pending_presence_remove.len(),
                    "presence subscription debounce elapsed"
                );
                flush_pending_presence_delta(auth, connection);
            }
            _ = tokio::time::sleep_until(connection.activity_debounce_due.unwrap_or(far_future)), if connection.activity_debounce_due.is_some() => {
                connection.activity_debounce_due = None;
                if connection.ready {
                    transmit_activity(connection, connection.user_active, false).await;
                }
            }
            _ = tokio::time::sleep_until(connection.activity_resend_due.unwrap_or(far_future)), if connection.activity_resend_due.is_some() => {
                transmit_activity(connection, connection.user_active, true).await;
            }
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    let _ = connection.socket.close(None).await;
                    return true;
                }
            }
            _ = events.closed() => {
                let _ = connection.socket.close(None).await;
                return true;
            }
        }
    }
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn handle_live_command(
    _auth: &AuthService,
    connection: &mut Connection,
    watched_presence_ids: &mut Vec<String>,
    cmd: RealtimeCommand,
) {
    let command = match &cmd {
        RealtimeCommand::ReconnectNow => "reconnect_now",
        RealtimeCommand::CheckLiveness => "check_liveness",
        RealtimeCommand::SetUserActivity(_) => "set_user_activity",
        RealtimeCommand::UpdatePresenceSubscriptions { .. } => "presence_subscription_delta",
        RealtimeCommand::RegisterCallRoute { .. } => "register_call_route",
        RealtimeCommand::OpenCallRoute { .. } => "open_call_route",
        RealtimeCommand::UnregisterCallRoute { .. } => "unregister_call_route",
        RealtimeCommand::GetEndpoint { .. } => "get_endpoint",
    };
    #[cfg(feature = "dev-profiling")]
    let watched_before = watched_presence_ids.len();
    match cmd {
        RealtimeCommand::ReconnectNow | RealtimeCommand::CheckLiveness => {}
        RealtimeCommand::SetUserActivity(active) => {
            if connection.user_active != active {
                connection.user_active = active;
                if connection.ready {
                    connection.activity_debounce_due =
                        Some(tokio::time::Instant::now() + ACTIVITY_DEBOUNCE);
                }
            }
        }
        RealtimeCommand::UpdatePresenceSubscriptions { add, remove } => {
            merge_watched_ids(watched_presence_ids, &add, &remove);
            if connection.ready && !connection.surl.is_empty() {
                for id in add {
                    let norm = crate::infrastructure::remote::teams_presence::normalize_id(&id);
                    connection.pending_presence_remove.retain(|x| x != &norm);
                    if !norm.is_empty() && !connection.pending_presence_add.contains(&norm) {
                        connection.pending_presence_add.push(norm);
                    }
                }
                for id in remove {
                    let norm = crate::infrastructure::remote::teams_presence::normalize_id(&id);
                    connection.pending_presence_add.retain(|x| x != &norm);
                    if !norm.is_empty() && !connection.pending_presence_remove.contains(&norm) {
                        connection.pending_presence_remove.push(norm);
                    }
                }
                if connection.presence_delta_debounce_due.is_none() {
                    connection.presence_delta_debounce_due =
                        Some(tokio::time::Instant::now() + PRESENCE_DELTA_DEBOUNCE);
                }
            }
        }
        RealtimeCommand::RegisterCallRoute { prefix, sender } => {
            connection
                .call_routes
                .retain(|_, existing| !existing.is_closed());
            connection.call_routes.insert(prefix, sender);
        }
        RealtimeCommand::OpenCallRoute {
            prefix,
            sender,
            reply,
        } => {
            if connection.ready && !connection.endpoint_id.is_empty() && !connection.surl.is_empty()
            {
                // The actor processes callbacks only after this command returns.
                // Skip the insertion when the join has already moved on.
                let endpoint = (connection.endpoint_id.clone(), connection.surl.clone());
                if reply.send(Some(endpoint)).is_ok() {
                    connection
                        .call_routes
                        .retain(|_, existing| !existing.is_closed());
                    connection.call_routes.insert(prefix, sender);
                }
            } else {
                let _ = reply.send(None);
            }
        }
        RealtimeCommand::UnregisterCallRoute { prefix } => {
            connection.call_routes.remove(&prefix);
        }
        RealtimeCommand::GetEndpoint { reply } => {
            let value = connection
                .ready
                .then(|| (connection.endpoint_id.clone(), connection.surl.clone()));
            let _ = reply.send(value);
        }
    }
    realtime_profile!(
        debug,
        stage = "command_applied",
        command,
        ready = connection.ready,
        watched_before,
        watched_after = watched_presence_ids.len(),
        pending_add = connection.pending_presence_add.len(),
        pending_remove = connection.pending_presence_remove.len(),
        active_call_routes = connection.call_routes.len(),
        command_debounce_pending = connection.presence_delta_debounce_due.is_some(),
        "realtime command applied"
    );
}

fn trouter_trace_enabled() -> bool {
    std::env::var_os("SUPERIOR_TROUTER_TRACE").is_some()
}

pub(crate) fn should_activate_direct_activity_fallback(
    disconnected_since: Option<Instant>,
    already_active: bool,
) -> bool {
    !already_active
        && disconnected_since.is_some_and(|since| since.elapsed() >= DIRECT_ACTIVITY_FALLBACK_AFTER)
}

fn websocket_http_status(error: &(dyn std::error::Error + 'static)) -> Option<u16> {
    match error.downcast_ref::<WebSocketError>()? {
        WebSocketError::Http(response) => Some(response.status().as_u16()),
        _ => None,
    }
}

fn note_realtime_auth_rejection(auth: &AuthService, status: u16, source: &str) {
    if !matches!(status, 401 | 403) {
        return;
    }
    // Realtime access can be denied by policy or a stale audience token even
    // when the Microsoft refresh credential remains valid.
    auth.note_unrecovered_auth_status(reqwest::StatusCode::from_u16(status).unwrap());

    eprintln!(
        "[teams-realtime] authorization_rejected source={source} status={status} reauth_required={}",
        auth.reauth_required()
    );
}

fn flush_pending_presence_delta(auth: &AuthService, connection: &mut Connection) {
    let add = std::mem::take(&mut connection.pending_presence_add);
    let remove = std::mem::take(&mut connection.pending_presence_remove);
    if (add.is_empty() && remove.is_empty()) || connection.surl.is_empty() {
        realtime_profile!(
            debug,
            stage = "presence_delta_dispatch_skipped",
            additions = add.len(),
            removals = remove.len(),
            endpoint_ready = !connection.surl.is_empty(),
            "presence subscription delta had nothing dispatchable"
        );
        return;
    }
    realtime_profile!(
        info,
        stage = "presence_delta_dispatch_started",
        additions = add.len(),
        removals = remove.len(),
        "presence subscription delta dispatched"
    );
    let subscription_auth = auth.clone();
    let endpoint_id = connection.endpoint_id.clone();
    let trouter_uri = trouter_subpath(&connection.surl, "unifiedPresenceService");
    tokio::spawn(async move {
        if let Err(error) = crate::infrastructure::remote::teams_presence::subscribe_delta(
            &subscription_auth,
            &endpoint_id,
            &trouter_uri,
            &add,
            &remove,
        )
        .await
        {
            eprintln!("[teams-presence] dynamic delta subscribe failed: {error}");
        }
    });
}

fn spawn_presence_subscribe_full(
    auth: &AuthService,
    connection: &Connection,
    watched_presence_ids: &[String],
) {
    if watched_presence_ids.is_empty() || connection.surl.is_empty() {
        realtime_profile!(
            debug,
            stage = "presence_full_subscribe_skipped",
            watched_presence_users = watched_presence_ids.len(),
            endpoint_ready = !connection.surl.is_empty(),
            "presence full subscription skipped"
        );
        return;
    }
    realtime_profile!(
        info,
        stage = "presence_full_subscribe_started",
        watched_presence_users = watched_presence_ids.len(),
        "presence full subscription dispatched"
    );
    let subscription_auth = auth.clone();
    let endpoint_id = connection.endpoint_id.clone();
    let user_ids = watched_presence_ids.to_vec();
    let trouter_uri = trouter_subpath(&connection.surl, "unifiedPresenceService");
    tokio::spawn(async move {
        if let Err(error) = crate::infrastructure::remote::teams_presence::subscribe(
            &subscription_auth,
            &endpoint_id,
            &trouter_uri,
            &user_ids,
        )
        .await
        {
            eprintln!("[teams-presence] subscription failed: {error}");
        }
    });
}

#[allow(clippy::too_many_arguments)]
#[cfg_attr(
    feature = "dev-profiling",
    tracing::instrument(skip_all, fields(frame_kind = tracing::field::Empty, event_kind = tracing::field::Empty))
)]
async fn on_frame(
    auth: &AuthService,
    client: &reqwest::Client,
    events: &RealtimeEventPublisher,
    connection: &mut Connection,
    text: &str,
    watched_presence_ids: &[String],
    reconnected: bool,
    downtime_ms: u64,
) -> bool {
    let Some((kind, data)) = parse_frame(text) else {
        realtime_profile!(
            debug,
            stage = "websocket_frame_ignored",
            reason = "unrecognized_protocol_frame",
            "realtime websocket frame ignored"
        );
        return true;
    };
    #[cfg(feature = "dev-profiling")]
    let _frame_kind = match kind {
        '0' => "open",
        '1' => "connect",
        '2' => "ping",
        '3' => "pong",
        '4' => "message",
        '5' => "event",
        '6' => "ack",
        '7' => "error",
        '8' => "close",
        _ => "other",
    };
    #[cfg(feature = "dev-profiling")]
    tracing::Span::current().record("frame_kind", _frame_kind);
    match kind {
        '1' => {
            let headers = match &connection.credential {
                TeamsTransportCredential::CommercialBearer(token) => json!({
                    "X-Ms-Test-User": "False",
                    "Authorization": format!("Bearer {token}"),
                    "X-MS-Migration": "True"
                }),
                TeamsTransportCredential::ConsumerSkypeToken(token) => json!({
                    "X-Ms-Test-User": "False",
                    "X-Skypetoken": token
                }),
            };
            let authenticate = json!({"name":"user.authenticate","args":[{"headers":headers}]});
            send(connection, format!("5:::{authenticate}")).await;
        }
        '2' => send(connection, "2::".into()).await,
        '6' => {
            let acknowledged_activity = data
                .split('+')
                .next()
                .and_then(|value| value.parse::<u64>().ok())
                == Some(connection.activity_ack_id);
            if acknowledged_activity {
                connection.activity_resend_due = None;
                realtime_profile!(
                    debug,
                    stage = "user_activity_acknowledged",
                    elapsed_ack_pending = true,
                    "realtime user activity acknowledgement received"
                );
            }
        }
        '5' => {
            let Ok(event) = serde_json::from_str::<Value>(data) else {
                return true;
            };
            #[cfg(feature = "dev-profiling")]
            let _service_event = match event.get("name").and_then(Value::as_str) {
                Some("trouter.connected") => "connected",
                Some("trouter.message_loss") => "message_loss",
                Some("messaging") => "messaging",
                Some("unifiedPresenceService") => "presence",
                Some("callAgent") => "call_agent",
                Some("user.activity") => "user_activity",
                _ => "other",
            };
            #[cfg(feature = "dev-profiling")]
            tracing::Span::current().record("event_kind", _service_event);
            realtime_profile!(
                debug,
                stage = "websocket_event_decoded",
                event_kind = _service_event,
                "realtime websocket service event decoded"
            );
            match event.get("name").and_then(Value::as_str) {
                Some("trouter.connected") => {
                    connection.surl = event
                        .pointer("/args/0/surl")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    #[cfg(feature = "dev-profiling")]
                    let registration_started = Instant::now();
                    if let Err(err) = register_dual(auth, client, connection).await {
                        realtime_profile!(
                            warn,
                            stage = "trouter_registration_finished",
                            outcome = "error",
                            elapsed_us = registration_started.elapsed().as_micros() as u64,
                            "realtime Trouter registration failed"
                        );
                        eprintln!("[teams-realtime] registrar failed: {err}");
                        events.send(RealtimeEvent::Status {
                            state: "degraded".into(),
                            detail: format!("registrar request failed: {err}"),
                            reconnected: false,
                            downtime_ms: 0,
                        });
                        return false;
                    }
                    realtime_profile!(
                        info,
                        stage = "trouter_registration_finished",
                        outcome = "ok",
                        elapsed_us = registration_started.elapsed().as_micros() as u64,
                        "realtime Trouter registration finished"
                    );
                    connection.ready = true;
                    connection.presence_lease_renewed_at = Some(Instant::now());
                    let endpoint = trouter_subpath(&connection.surl, "unifiedPresenceService");
                    if auth.capabilities().enterprise_presence {
                        spawn_presence_subscribe_full(auth, connection, watched_presence_ids);
                    }
                    events.send(RealtimeEvent::EndpointConnected {
                        endpoint_id: connection.endpoint_id.clone(),
                        surl: connection.surl.clone(),
                        reconnected,
                    });
                    events.send(RealtimeEvent::Status {
                        state: "connected".into(),
                        detail: endpoint,
                        reconnected,
                        downtime_ms,
                    });
                    realtime_profile!(
                        info,
                        stage = "trouter_ready",
                        reconnected,
                        downtime_ms,
                        watched_presence_users = watched_presence_ids.len(),
                        "realtime Trouter session is ready"
                    );
                    transmit_activity(connection, connection.user_active, false).await;
                }
                Some("trouter.message_loss") => {
                    let args = event.get("args").cloned().unwrap_or(Value::Null);
                    send_event(connection, "trouter.processed_message_loss", args).await;
                    events.send(RealtimeEvent::MessageLoss);
                    if !connection.surl.is_empty() {
                        let rereg_client = client.clone();
                        let registrar_url = connection.registrar_url.clone();
                        let credential = connection.credential.clone();
                        let account_kind = connection.account_kind;
                        let body =
                            build_cdl_registration_body(&connection.endpoint_id, &connection.surl);
                        tokio::spawn(async move {
                            let _ = registration_request(
                                &rereg_client,
                                &registrar_url,
                                &credential,
                                account_kind,
                                &body,
                            )
                            .await;
                        });
                    }
                }
                _ => {}
            }
        }
        '3' => {
            let Ok(request) = serde_json::from_str::<Value>(data) else {
                return true;
            };
            let Some(id) = request.get("id").and_then(Value::as_i64) else {
                return true;
            };
            let headers = request.get("headers").cloned().unwrap_or(Value::Null);
            let body_text = match request.get("body") {
                Some(Value::String(value)) => value.clone(),
                Some(Value::Null) | None => "null".into(),
                Some(value) => value.to_string(),
            };
            let raw_url = request.get("url").and_then(Value::as_str).unwrap_or("");
            let path = request_path(raw_url);
            let decoded_body = decode_trouter_body(&body_text, &headers);

            // 1. Multiplexed `callAgent/*` callback (supports custom reply within 5s).
            if path.starts_with("callAgent/") {
                let body_val = decoded_body.unwrap_or(Value::Null);
                let is_roster_update = path
                    .trim_end_matches('/')
                    .ends_with("/conversation/rosterUpdate");
                if is_roster_update {
                    crate::startup_trace::meeting_event(
                        "meeting_callback_transport",
                        crate::startup_trace::generation(),
                        "teams-realtime",
                        "kind=roster_update outcome=received_from_trouter",
                    );
                }
                let matched_sender = connection
                    .call_routes
                    .iter()
                    .find(|(prefix, _)| path.starts_with(prefix.as_str()))
                    .map(|(_, tx)| tx.clone());
                let reply = if let Some(sender) = matched_sender {
                    let (reply_tx, reply_rx) = oneshot::channel();
                    let cb = TrouterCallCallback {
                        id,
                        path: path.clone(),
                        surl: connection.surl.clone(),
                        headers: headers.clone(),
                        body: body_val,
                        reply: Some(reply_tx),
                    };
                    let callback_result = timeout(CALLBACK_REPLY_TIMEOUT, async {
                        sender.send(cb).await.map_err(|_| "route_closed")?;
                        if is_roster_update {
                            crate::startup_trace::meeting_event(
                                "meeting_callback_transport",
                                crate::startup_trace::generation(),
                                "teams-realtime",
                                "kind=roster_update outcome=queued_for_call",
                            );
                        }
                        reply_rx.await.map_err(|_| "reply_closed")
                    })
                    .await;
                    match callback_result {
                        Ok(Ok(reply)) => reply,
                        Ok(Err(reason)) => {
                            if is_roster_update {
                                crate::startup_trace::meeting_event(
                                    "meeting_callback_transport",
                                    crate::startup_trace::generation(),
                                    "teams-realtime",
                                    &format!("kind=roster_update outcome={reason}"),
                                );
                            }
                            default_call_agent_reply(&path, &connection.surl)
                        }
                        Err(_) => {
                            if is_roster_update {
                                crate::startup_trace::meeting_event(
                                    "meeting_callback_transport",
                                    crate::startup_trace::generation(),
                                    "teams-realtime",
                                    "kind=roster_update outcome=callback_deadline_elapsed",
                                );
                            }
                            default_call_agent_reply(&path, &connection.surl)
                        }
                    }
                } else {
                    if is_roster_update {
                        crate::startup_trace::meeting_event(
                            "meeting_callback_transport",
                            crate::startup_trace::generation(),
                            "teams-realtime",
                            "kind=roster_update outcome=no_call_route",
                        );
                    }
                    default_call_agent_reply(&path, &connection.surl)
                };
                let ack_headers = build_callback_reply_headers(&headers, &reply.extra_headers);
                let frame = json!({
                    "id": id,
                    "status": reply.status,
                    "headers": ack_headers,
                    "body": reply.body
                });
                send(connection, format!("3:::{frame}")).await;
                return true;
            }

            // Acknowledge HTTP-over-WS `3:::` delivery immediately before local
            // persistence/dispatch so Trouter does not stall subsequent pushes.
            let frame = json!({"id": id, "status": 200, "headers": {}, "body": ""});
            send(connection, format!("3:::{frame}")).await;

            // Incoming calls are ephemeral, queue them immediately.
            if let Some(ref body_val) = decoded_body
                && let Some(evt) = body_val.get("evt").and_then(Value::as_i64)
            {
                if evt == EVT_TEAMS_CALL || evt == EVT_GROUP_VIDEO_CALL {
                    events.send(RealtimeEvent::IncomingCallPush {
                        evt,
                        body: body_val.clone(),
                        headers,
                        surl: connection.surl.clone(),
                        received_at: now_ms().max(0) as u64,
                    });
                    return true;
                }
                if (evt == EVT_OTHER_DEVICE_CALL_START || evt == EVT_OTHER_DEVICE_CALL_END)
                    && let Some(payload) = decode_other_device_call_payload(body_val)
                {
                    events.send(RealtimeEvent::OtherDeviceCallPush {
                        evt,
                        body: payload,
                        received_at: now_ms().max(0) as u64,
                    });
                    return true;
                }
            }

            let mapped = notification_events(&path, decoded_body.as_ref(), now_ms());
            if mapped.is_empty() && trouter_trace_enabled() {
                let resource_type = decoded_body
                    .as_ref()
                    .and_then(|value| value.get("resourceType"))
                    .and_then(Value::as_str)
                    .unwrap_or("-");
                let message_type = decoded_body
                    .as_ref()
                    .and_then(|value| value.get("resource"))
                    .and_then(|resource| {
                        resource
                            .get("messagetype")
                            .or_else(|| resource.get("messageType"))
                    })
                    .and_then(Value::as_str)
                    .unwrap_or("-");
                eprintln!(
                    "[teams-realtime][trace] unhandled_3_frame path={path} resource_type={resource_type} message_type={message_type} raw_url={raw_url}"
                );
            }
            for event in mapped {
                let sent = if matches!(event, RealtimeEvent::Message { .. }) {
                    events.send_durable(event).await
                } else {
                    events.send(event);
                    true
                };
                if !sent {
                    return false;
                }
            }
        }
        _ => {}
    }
    true
}

pub(super) fn default_call_agent_reply(path: &str, surl: &str) -> TrouterCallbackReply {
    if path.ends_with("/call/acceptance/") || path.ends_with("/call/acceptance") {
        TrouterCallbackReply {
            status: 200,
            body: build_acceptance_acknowledgement(path, surl).to_string(),
            extra_headers: HashMap::new(),
        }
    } else {
        TrouterCallbackReply::default()
    }
}

pub fn decode_other_device_call_payload(body: &Value) -> Option<Value> {
    if body.get("correlationId").is_some() {
        return Some(body.clone());
    }
    if let Some(decoded) = decode_push_envelope(body) {
        return Some(decoded);
    }
    for key in ["gp", "payload", "content"] {
        if let Some(raw) = body.get(key).and_then(Value::as_str)
            && let Ok(parsed) = serde_json::from_str::<Value>(raw)
        {
            return Some(parsed);
        }
    }
    None
}

pub(super) fn build_callback_reply_headers(
    incoming_headers: &Value,
    extra: &HashMap<String, String>,
) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("Trouter-Responder".into(), Value::String("Client".into()));
    if let Some(obj) = incoming_headers.as_object() {
        for (k, v) in obj {
            let Some(val) = v.as_str() else { continue };
            if k.eq_ignore_ascii_case("X-Microsoft-Skype-Chain-ID") {
                map.insert(
                    "X-Microsoft-Skype-Chain-ID".into(),
                    Value::String(val.to_owned()),
                );
            } else if k.eq_ignore_ascii_case("trouter-request") {
                map.insert("trouter-request".into(), Value::String(val.to_owned()));
            } else if k.eq_ignore_ascii_case("MS-CV") {
                map.insert("MS-CV".into(), Value::String(format!("{val}.0")));
            }
        }
    }
    for (k, v) in extra {
        map.insert(k.clone(), Value::String(v.clone()));
    }
    Value::Object(map)
}

/// Decodes a Trouter `3:::` body handling plain JSON as well as base64+gzip
/// (`X-Microsoft-Skype-Content-Encoding: gzip`) or zlib/gzip `cp`/`gp` wrappers.
pub fn decode_trouter_body(body_text: &str, headers: &Value) -> Option<Value> {
    let is_gzip = headers.as_object().is_some_and(|obj| {
        obj.iter().any(|(k, v)| {
            (k.eq_ignore_ascii_case("X-Microsoft-Skype-Content-Encoding")
                || k.eq_ignore_ascii_case("Content-Encoding"))
                && v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("gzip"))
        })
    });
    if is_gzip && let Ok(bytes) = BASE64.decode(body_text.trim()) {
        let mut decoded = String::new();
        if GzDecoder::new(&bytes[..])
            .take((MAX_INFLATED_BYTES as u64).saturating_add(1))
            .read_to_string(&mut decoded)
            .is_ok()
            && decoded.len() <= MAX_INFLATED_BYTES
            && let Ok(val) = serde_json::from_str::<Value>(&decoded)
        {
            return Some(val);
        }
        if let Some(decoded) = decompress_zlib_or_gzip(&bytes)
            && let Ok(val) = serde_json::from_str::<Value>(&decoded)
        {
            return Some(val);
        }
    }
    serde_json::from_str::<Value>(body_text).ok()
}

/// Registers both the Chat/Presence worker (`TeamsCDLWebWorker_2.6`) on the
/// exact `surl` (preserving trailing `/`) and the secondary ringable calling
/// endpoint (`SkypeSpacesWeb_2.6`) on a distinct `calling/` subpath so it never
/// conflicts with or overwrites the chat/presence worker registration.
#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn register_dual(
    auth: &AuthService,
    client: &reqwest::Client,
    connection: &mut Connection,
) -> Result<(), String> {
    let cdl_body = build_cdl_registration_body(&connection.endpoint_id, &connection.surl);
    post_registration(auth, client, connection, &cdl_body).await?;

    // Best-effort secondary ringable registration (`SkypeSpacesWeb_2.6`) on a
    // dedicated subpath so incoming calls (`evt: 107 / 109`) arrive without
    // interfering with `TeamsCDLWebWorker_2.6` chat pushes.
    let calling_surl = format!("{}/calling/", connection.surl.trim_end_matches('/'));
    let calling_body =
        build_calling_registration_body(&connection.calling_registration_id, &calling_surl);
    if let Err(err) = post_registration(auth, client, connection, &calling_body).await {
        eprintln!("[teams-realtime] ringable calling registration warning: {err}");
    }

    connection.registered_at = Some(Instant::now());
    Ok(())
}

pub fn build_cdl_registration_body(endpoint_id: &str, surl: &str) -> Value {
    json!({
        "clientDescription": {
            "appId": "TeamsCDLWebWorker",
            "aesKey": "",
            "languageId": "en-US",
            "platform": "chrome",
            "templateKey": "TeamsCDLWebWorker_2.6",
            "platformUIVersion": UI_VERSION
        },
        "registrationId": endpoint_id,
        "nodeId": "",
        "transports": {
            "TROUTER": [{ "context": "", "path": surl, "ttl": 3600 }]
        }
    })
}

pub fn build_calling_registration_body(registration_id: &str, surl: &str) -> Value {
    json!({
        "clientDescription": {
            "appId": "SkypeSpacesWeb",
            "aesKey": "",
            "languageId": "en-US",
            "platform": "chrome",
            "templateKey": "SkypeSpacesWeb_2.6",
            "productContext": "",
            "platformUIVersion": UI_VERSION
        },
        "registrationId": registration_id,
        "nodeId": "",
        "transports": {
            "TROUTER": [{ "context": "", "path": surl, "ttl": 3600 }]
        }
    })
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn post_registration(
    auth: &AuthService,
    client: &reqwest::Client,
    connection: &mut Connection,
    body: &Value,
) -> Result<(), String> {
    let mut response = registration_request(
        client,
        &connection.registrar_url,
        &connection.credential,
        connection.account_kind,
        body,
    )
    .await?;
    if connection.account_kind == crate::domain::account::AccountKind::WorkOrSchool {
        if let Some(refreshed) = auth
            .retry_token_for_http_challenge(
                response.status(),
                response.headers(),
                IC3_RESOURCE,
                IC3_SCOPE,
            )
            .await
            .map_err(|error| error.message)?
        {
            connection.credential = TeamsTransportCredential::CommercialBearer(refreshed);
            response = registration_request(
                client,
                &connection.registrar_url,
                &connection.credential,
                connection.account_kind,
                body,
            )
            .await?;
        } else if response.status().as_u16() == 403 {
            let refreshed = auth
                .refresh_access_token(IC3_RESOURCE, IC3_SCOPE)
                .await
                .map_err(|error| error.message)?;
            connection.credential = TeamsTransportCredential::CommercialBearer(refreshed);
            response = registration_request(
                client,
                &connection.registrar_url,
                &connection.credential,
                connection.account_kind,
                body,
            )
            .await?;
        }
    }
    if !response.status().is_success() {
        note_realtime_auth_rejection(auth, response.status().as_u16(), "registrar");
        return Err(format!("registrar_http_{}", response.status().as_u16()));
    }
    Ok(())
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn registration_request(
    client: &reqwest::Client,
    registrar_url: &str,
    credential: &TeamsTransportCredential,
    account_kind: crate::domain::account::AccountKind,
    body: &Value,
) -> Result<reqwest::Response, String> {
    let mut request = credential
        .apply_to_registrar_request(client.post(registrar_url))
        .header("Origin", transport_origin(account_kind))
        .header("Accept", "application/json, text/javascript")
        .json(body);
    if account_kind == crate::domain::account::AccountKind::WorkOrSchool {
        request = request.header("X-MS-Migration", "True");
    }
    request
        .send_traced()
        .await
        .map_err(|error| format!("registrar_network: {}", short(&error.to_string())))
}

async fn unregister(client: &reqwest::Client, connection: &Connection) {
    let base = connection.registrar_url.trim_end_matches('/');
    for reg_id in [&connection.endpoint_id, &connection.calling_registration_id] {
        let url = format!("{base}/{reg_id}");
        let mut request = connection
            .credential
            .apply_to_registrar_request(client.delete(url))
            .header("Origin", transport_origin(connection.account_kind));
        if connection.account_kind == crate::domain::account::AccountKind::WorkOrSchool {
            request = request.header("X-MS-Migration", "True");
        }
        let _ = timeout(Duration::from_secs(5), request.send_traced()).await;
    }
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn open_socket(host: &str, url: &str) -> Result<Socket, Box<dyn std::error::Error>> {
    #[cfg(feature = "dev-profiling")]
    let dns_started = Instant::now();
    let lookup = tokio::net::lookup_host((host, 443)).await;
    let mut addresses = match lookup {
        Ok(addresses) => addresses.collect::<Vec<_>>(),
        Err(error) => {
            realtime_profile!(
                warn,
                stage = "dns_lookup_finished",
                outcome = "error",
                elapsed_us = dns_started.elapsed().as_micros() as u64,
                "realtime DNS lookup failed"
            );
            return Err(Box::new(error));
        }
    };
    addresses.sort_by_key(|address| !address.is_ipv4());
    realtime_profile!(
        debug,
        stage = "dns_lookup_finished",
        outcome = "ok",
        addresses = addresses.len(),
        elapsed_us = dns_started.elapsed().as_micros() as u64,
        "realtime DNS lookup finished"
    );
    let mut last_error: Option<std::io::Error> = None;
    for address in addresses {
        #[cfg(feature = "dev-profiling")]
        let dial_started = Instant::now();
        match timeout(ADDRESS_TIMEOUT, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                realtime_profile!(
                    debug,
                    stage = "tcp_connect_finished",
                    outcome = "ok",
                    elapsed_us = dial_started.elapsed().as_micros() as u64,
                    "realtime TCP connection established"
                );
                #[cfg(feature = "dev-profiling")]
                let handshake_started = Instant::now();
                match client_async_tls_with_config(url, stream, None, None).await {
                    Ok((socket, _)) => {
                        realtime_profile!(
                            debug,
                            stage = "websocket_tls_handshake_finished",
                            outcome = "ok",
                            elapsed_us = handshake_started.elapsed().as_micros() as u64,
                            "realtime websocket TLS handshake finished"
                        );
                        return Ok(socket);
                    }
                    Err(error) => {
                        realtime_profile!(
                            warn,
                            stage = "websocket_tls_handshake_finished",
                            outcome = "error",
                            elapsed_us = handshake_started.elapsed().as_micros() as u64,
                            "realtime websocket TLS handshake failed"
                        );
                        return Err(Box::new(error));
                    }
                }
            }
            Ok(Err(error)) => {
                realtime_profile!(
                    debug,
                    stage = "tcp_connect_finished",
                    outcome = "error",
                    elapsed_us = dial_started.elapsed().as_micros() as u64,
                    "realtime TCP connection failed"
                );
                last_error = Some(error);
            }
            Err(_) => {
                realtime_profile!(
                    warn,
                    stage = "tcp_connect_finished",
                    outcome = "timeout",
                    elapsed_us = dial_started.elapsed().as_micros() as u64,
                    "realtime TCP connection timed out"
                );
                last_error = Some(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "address timed out",
                ))
            }
        }
    }
    Err(last_error
        .unwrap_or_else(|| std::io::Error::other("no addresses"))
        .into())
}

async fn send(connection: &mut Connection, frame: String) {
    #[cfg(feature = "dev-profiling")]
    let started = Instant::now();
    #[cfg(feature = "dev-profiling")]
    let frame_bytes = frame.len();
    #[cfg(feature = "dev-profiling")]
    let frame_class = match frame.as_bytes().first() {
        Some(b'2') => "socket_ping",
        Some(b'3') => "socket_pong",
        Some(b'5') => "socket_event",
        _ => "protocol_control",
    };
    #[cfg(feature = "dev-profiling")]
    let outcome = connection.socket.send(Message::Text(frame.into())).await;
    #[cfg(not(feature = "dev-profiling"))]
    let _ = connection.socket.send(Message::Text(frame.into())).await;
    realtime_profile!(
        debug,
        stage = "websocket_send_finished",
        frame_class,
        frame_bytes,
        outcome = if outcome.is_ok() { "ok" } else { "error" },
        elapsed_us = started.elapsed().as_micros() as u64,
        "realtime websocket send completed"
    );
}

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
async fn send_event(connection: &mut Connection, name: &str, args: Value) -> u64 {
    #[cfg(feature = "dev-profiling")]
    let event_name = match name {
        "ping" => "ping",
        "user.activity" => "user_activity",
        "trouter.processed_message_loss" => "processed_message_loss",
        "callAcceptanceAcknowledgement" => "call_acknowledgement",
        _ => "other",
    };
    connection.ack_id = connection.ack_id.saturating_add(1);
    let ack = connection.ack_id;
    let body = json!({"name": name, "args": args});
    #[cfg(feature = "dev-profiling")]
    let started = Instant::now();
    send(connection, format!("5:{ack}+::{body}")).await;
    realtime_profile!(
        debug,
        stage = "websocket_event_sent",
        event_name,
        elapsed_us = started.elapsed().as_micros() as u64,
        "realtime protocol event sent"
    );
    ack
}

async fn transmit_activity(connection: &mut Connection, active: bool, is_retry: bool) {
    #[cfg(feature = "dev-profiling")]
    let started = Instant::now();
    let correlation = uuid::Uuid::new_v4().to_string();
    connection.activity_ack_id = send_event(
        connection,
        "user.activity",
        activity_payload(active, &correlation),
    )
    .await;
    connection.activity_resend_due = if is_retry {
        None
    } else {
        Some(tokio::time::Instant::now() + ACTIVITY_ACK_TIMEOUT)
    };
    realtime_profile!(
        info,
        stage = "user_activity_transmitted",
        active,
        retry = is_retry,
        acknowledgement_id = connection.activity_ack_id,
        resend_scheduled = connection.activity_resend_due.is_some(),
        elapsed_us = started.elapsed().as_micros() as u64,
        "realtime user activity update transmitted"
    );
}

fn activity_payload(active: bool, correlation: &str) -> Value {
    json!([{
        "state": if active { "active" } else { "inactive" },
        "cv": correlation,
    }])
}

fn parse_frame(text: &str) -> Option<(char, &str)> {
    let mut parts = text.splitn(4, ':');
    let kind = parts.next()?.chars().next()?;
    if !matches!(kind, '0'..='8') {
        return None;
    }
    let _ = (parts.next()?, parts.next()?);
    Some((kind, parts.next().unwrap_or("")))
}

fn socket_url(host: &str, endpoint_id: &str, correlation_id: &str, now_ms: u128) -> String {
    let tc = encode_component(
        &json!({"cv":CLIENT_VERSION,"ua":"TeamsCDL","hr":"","v":UI_VERSION}).to_string(),
    );
    format!(
        "wss://{host}/v4/c?tc={tc}&timeout=40&epid={}&ccid=&cor_id={}&con_num={now_ms}_0",
        encode_component(endpoint_id),
        encode_component(correlation_id),
    )
}

const URI_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

fn encode_component(text: &str) -> String {
    utf8_percent_encode(text, URI_COMPONENT).to_string()
}

fn trouter_subpath(surl: &str, suffix: &str) -> String {
    format!(
        "{}/{}",
        surl.trim_end_matches('/'),
        suffix.trim_start_matches('/')
    )
}

pub(super) fn request_path(url: &str) -> String {
    let without_query = url.split('?').next().unwrap_or(url);
    let Some(rest) = without_query.strip_prefix("/v4/f/") else {
        return without_query.to_owned();
    };
    let path = rest.split_once('/').map_or(without_query, |(_, path)| path);
    if path.starts_with("callAgent/") {
        path.to_owned()
    } else {
        path.trim_matches('/').to_owned()
    }
}

fn conversation_id(resource: &Value) -> Option<String> {
    let value = ["conversationLink", "to", "id"]
        .iter()
        .find_map(|key| resource.get(key).and_then(Value::as_str))?;
    let id = if let Some((_, tail)) = value.split_once("conversations/") {
        tail.split([';', '/', '?']).next()?
    } else {
        value.split(';').next()?
    };
    let decoded = percent_decode_str(id).decode_utf8().ok()?.into_owned();
    if decoded.is_empty() {
        return None;
    }
    if decoded.starts_with(NOTES_STREAM_PREFIX) {
        Some(NOTES_CONVERSATION_ID.to_owned())
    } else {
        Some(decoded)
    }
}

fn notification_events(path: &str, body: Option<&Value>, received_at: i64) -> Vec<RealtimeEvent> {
    if path.eq_ignore_ascii_case("unifiedPresenceService") {
        return body
            .and_then(|value| value.get("presence"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_PRESENCE_ENTRIES)
            .filter_map(|entry| {
                let raw_user_id = entry.pointer("/mri").and_then(Value::as_str)?;
                if raw_user_id.len() > MAX_FIELD {
                    return None;
                }
                let user_id =
                    crate::infrastructure::remote::teams_presence::normalize_id(raw_user_id);
                if uuid::Uuid::parse_str(&user_id).is_err() {
                    return None;
                }
                let availability = entry
                    .pointer("/presence/availability")
                    .and_then(Value::as_str)?;
                let activity = entry
                    .pointer("/presence/activity")
                    .and_then(Value::as_str)
                    .map(bounded);
                let out_of_office = entry
                    .pointer("/presence/calendarData/isOutOfOffice")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Some(RealtimeEvent::Presence {
                    user_id,
                    availability: bounded(availability),
                    activity,
                    out_of_office,
                })
            })
            .collect();
    }

    // Calendar-specific Trouter paths (if Microsoft routes calendar push events
    // onto Trouter under a calendar path).
    if path.to_ascii_lowercase().contains("calendar") {
        return vec![RealtimeEvent::CalendarInvalidated {
            source: format!("trouter:{path}"),
            thread_id: None,
        }];
    }

    let Some(resource) = body
        .and_then(|value| value.get("resource"))
        .filter(|value| !value.is_null())
    else {
        return Vec::new();
    };
    let resource_type = body
        .and_then(|value| value.get("resourceType"))
        .and_then(Value::as_str)
        .unwrap_or(path);
    let message_type = resource
        .get("messagetype")
        .or_else(|| resource.get("messageType"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let kind = if path != "messaging" {
        "other"
    } else {
        classify(resource_type, message_type)
    };
    if kind == "typing" {
        let Some(conversation_id) = conversation_id(resource) else {
            if trouter_trace_enabled() {
                eprintln!(
                    "[teams-realtime][trace] typing_dropped reason=missing_conversation_id message_type={message_type}"
                );
            }
            return Vec::new();
        };
        let raw_from = resource
            .get("from")
            .or_else(|| resource.get("fromUserId"))
            .and_then(Value::as_str);
        let Some(user_id) = raw_from.and_then(typing_sender) else {
            if trouter_trace_enabled() {
                eprintln!(
                    "[teams-realtime][trace] typing_dropped reason=unparseable_sender chat={conversation_id} from={:?}",
                    raw_from
                );
            }
            return Vec::new();
        };
        let active = !message_type
            .to_ascii_lowercase()
            .starts_with("control/cleartyping");
        let display_name = bounded(
            resource
                .get("imdisplayname")
                .or_else(|| resource.get("imDisplayName"))
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        let event_timestamp_ms = resource_event_timestamp_ms(resource);
        if trouter_trace_enabled() {
            eprintln!(
                "[teams-realtime][trace] typing chat={conversation_id} user={user_id} active={active} has_name={} ts={:?}",
                !display_name.trim().is_empty(),
                event_timestamp_ms,
            );
        }
        return vec![RealtimeEvent::Typing {
            conversation_id,
            user_id,
            display_name,
            active,
            event_timestamp_ms,
        }];
    }
    if !matches!(
        kind,
        "new_message"
            | "message_update"
            | "thread_update"
            | "pins_changed"
            | "thread_activity"
            | "read_receipt"
            | "call_event"
    ) {
        return Vec::new();
    }
    let Some(conversation_id) = conversation_id(resource) else {
        return Vec::new();
    };
    let effective_kind = if kind == "thread_activity"
        && crate::domain::message::is_meeting_join_activity(message_type)
        && crate::domain::message::is_meeting_chat_id(&conversation_id)
    {
        "meeting_member_joined"
    } else {
        kind
    };
    let message_id = resource.get("id").map(|value| {
        value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string())
    });

    let mut out = Vec::with_capacity(2);
    // Calendar invalidation trigger: activity feed (`48:notifications`) or
    // meeting thread lifecycle/invite/call messages trigger an immediate
    // Graph delta sync with ZERO polling.
    let triggers_calendar_delta = conversation_id == ACTIVITY_FEED_CONVERSATION
        || message_type == "Meeting"
        || message_type == "RichText/ScheduledCallInvite"
        || (crate::domain::message::is_meeting_chat_id(&conversation_id)
            && matches!(
                effective_kind,
                "thread_update" | "call_event" | "meeting_member_joined"
            ));
    if triggers_calendar_delta {
        out.push(RealtimeEvent::CalendarInvalidated {
            source: format!("{effective_kind}:{message_type}"),
            thread_id: Some(conversation_id.clone()),
        });
    }

    out.push(RealtimeEvent::Message {
        conversation_id,
        message_id,
        kind: effective_kind.into(),
        received_at: received_at.max(0) as u64,
        resource_type: resource_type.to_owned(),
        message_type: message_type.to_owned(),
        inline_resource: Some(resource.clone()),
    });
    out
}

fn classify(resource_type: &str, message_type: &str) -> &'static str {
    let lower_message_type = message_type.to_ascii_lowercase();
    match resource_type {
        "NewMessage"
            if lower_message_type.starts_with("control/typing")
                || lower_message_type.starts_with("control/cleartyping") =>
        {
            "typing"
        }
        "NewMessage" if message_type == "Event/Call" || message_type == "Signal/Flamingo" => {
            "call_event"
        }
        "NewMessage" if message_type == "ThreadActivity/PinnedItemsUpdate" => "pins_changed",
        // Peer read receipt ("Seen by <other participant>") must NEVER mark the
        // current user's own conversation as read!
        "NewMessage" if message_type == "ThreadActivity/MemberConsumptionHorizonUpdate" => {
            "member_read_receipt"
        }
        "NewMessage" if message_type.starts_with("ThreadActivity/") => "thread_activity",
        "NewMessage" if message_type.starts_with("Control/") => "other",
        "NewMessage" => "new_message",
        "MessageUpdate" => "message_update",
        "ThreadUpdate" => "thread_update",
        "ConversationUpdate" => "read_receipt",
        _ => "other",
    }
}

/// Extracts and normalizes a participant identifier from a Teams `from` URI or MRI.
///
/// Supports:
/// - Full contact URLs (`.../contacts/8:orgid:<uuid>`)
/// - Percent-encoded contact URLs (`.../contacts/8%3Aorgid%3A<uuid>`)
/// - Raw MRIs (`8:orgid:<uuid>`, `8:teamsvisitor:<id>`, `8:live:<id>`, `8:acs:<id>`, `28:<id>`)
/// - Trailing slashes, query strings (`?...`), and matrix parameters (`;...`)
pub(crate) fn typing_sender(from: &str) -> Option<String> {
    let decoded = percent_decode_str(from).decode_utf8_lossy();
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_params = trimmed
        .split(['?', ';'])
        .next()
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    let lower = without_params.to_ascii_lowercase();
    let raw_id = if let Some(index) = lower.rfind("/contacts/") {
        &without_params[index + "/contacts/".len()..]
    } else if lower.starts_with("8:")
        || lower.starts_with("28:")
        || lower.starts_with("4:")
        || (without_params.len() <= 64
            && without_params
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == '-'))
    {
        without_params
    } else {
        return None;
    };
    let candidate = raw_id
        .split(['/', '?', ';'])
        .next()
        .unwrap_or(raw_id)
        .trim();
    let normalized = crate::application::typing_manager::normalize_participant_id(candidate);
    (!normalized.is_empty()
        && normalized.len() <= 128
        && normalized
            .chars()
            .all(|c| !c.is_control() && !c.is_whitespace()))
    .then_some(normalized)
}

/// Extracts an optional event timestamp in milliseconds from an inline Teams
/// message/typing resource (`composetime` / `originalarrivaltime`).
pub(crate) fn resource_event_timestamp_ms(resource: &Value) -> Option<i64> {
    for key in [
        "composetime",
        "composeTime",
        "originalarrivaltime",
        "originalArrivalTime",
    ] {
        let Some(value) = resource.get(key) else {
            continue;
        };
        if let Some(ms) = value.as_i64() {
            return Some(ms);
        }
        if let Some(text) = value.as_str()
            && let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(text.trim())
        {
            return Some(parsed.timestamp_millis());
        }
    }
    None
}

#[cfg(test)]
fn is_trouter_host(host: &str) -> bool {
    host.len() > TROUTER_DOMAIN.len()
        && host.ends_with(TROUTER_DOMAIN)
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        && !host.starts_with('.')
        && !host.contains("..")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}
fn bounded(value: &str) -> String {
    value.chars().take(MAX_FIELD).collect()
}
fn short(value: &str) -> String {
    value.chars().take(120).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::{
        application::{
            message_engine::MessageEngine,
            message_remote::{MessageRemote, RemoteFuture, RemoteMessagePage},
            realtime_chat_sync::sync_realtime_chat,
        },
        domain::{
            message::{Conversation, Message},
            message_content::MessageContent,
        },
        errors::AppError,
        infrastructure::local::database::Database,
    };
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    use tokio::net::TcpListener;
    use tokio_tungstenite::{accept_async, tungstenite::Message as WsMessage};

    #[test]
    fn manual_reconnect_is_enqueued_for_the_live_hub() {
        let (hub, mut commands) = command_channel();

        assert!(hub.reconnect_now());
        assert!(matches!(
            commands.try_recv(),
            Ok(RealtimeCommand::ReconnectNow)
        ));
    }

    #[derive(Clone)]
    struct RealtimeFixtureRemote {
        latest: Arc<Mutex<Option<RemoteMessagePage>>>,
    }

    impl MessageRemote for RealtimeFixtureRemote {
        fn latest_messages(
            &self,
            _chat_id: String,
            _current_user_id: String,
        ) -> RemoteFuture<'_, RemoteMessagePage> {
            let latest = self.latest.clone();
            Box::pin(async move {
                latest
                    .lock()
                    .unwrap()
                    .take()
                    .ok_or_else(|| AppError::new("fixture_empty", "No realtime page remains."))
            })
        }
    }

    #[test]
    fn parses_trouter_frames_and_rejects_malformed_types() {
        assert_eq!(
            parse_frame("5:12:endpoint:{\"name\":\"trouter.connected\"}"),
            Some(('5', "{\"name\":\"trouter.connected\"}"))
        );
        assert_eq!(parse_frame("x:12:endpoint:data"), None);
        assert_eq!(parse_frame("5:12"), None);
    }

    #[test]
    fn maps_incoming_message_typing_call_events_and_calendar_triggers() {
        let message = json!({
            "resourceType": "NewMessage",
            "resource": {
                "id": "m1",
                "conversationLink": "https://x/v4/conversations/19:abc;message",
                "messagetype": "RichText/Html",
                "content": "Olá!"
            }
        });
        let events = notification_events("messaging", Some(&message), 1234);
        assert!(matches!(
            &events[0],
            RealtimeEvent::Message {
                conversation_id,
                message_id: Some(id),
                kind,
                received_at: 1234,
                inline_resource: Some(_),
                ..
            } if conversation_id == "19:abc" && id == "m1" && kind == "new_message"
        ));

        let typing = json!({
            "resourceType": "NewMessage",
            "resource": {
                "conversationLink": "https://x/conversations/19:abc;foo",
                "messagetype": "Control/Typing",
                "from": "8:orgid:00000000-0000-0000-0000-000000000001/contacts/8:orgid:11111111-1111-4111-8111-111111111111",
                "imdisplayname": "Alex"
            }
        });
        assert!(matches!(
            &notification_events("messaging", Some(&typing), 1)[0],
            RealtimeEvent::Typing {
                active: true,
                display_name,
                ..
            } if display_name == "Alex"
        ));

        // Event/Call on a meeting chat emits BOTH CalendarInvalidated AND call_event Message.
        let meeting_call = json!({
            "resourceType": "NewMessage",
            "resource": {
                "id": "call-evt-1",
                "conversationLink": "https://x/conversations/19:meeting_xyz@thread.v2;call",
                "messagetype": "Event/Call"
            }
        });
        let meeting_events = notification_events("messaging", Some(&meeting_call), 99);
        assert!(meeting_events.iter().any(|e| matches!(
            e,
            RealtimeEvent::CalendarInvalidated {
                thread_id: Some(t),
                ..
            } if t == "19:meeting_xyz@thread.v2"
        )));
        assert!(meeting_events.iter().any(|e| matches!(
            e,
            RealtimeEvent::Message { kind, .. } if kind == "call_event"
        )));
    }

    #[test]
    fn maps_chat_message_update_thread_activity_and_receipt_events() {
        let cases = [
            ("MessageUpdate", "RichText/Html", "message_update"),
            ("ThreadUpdate", "ThreadUpdate", "thread_update"),
            (
                "NewMessage",
                "ThreadActivity/PinnedItemsUpdate",
                "pins_changed",
            ),
            (
                "NewMessage",
                "ThreadActivity/MemberConsumptionHorizonUpdate",
                "member_read_receipt",
            ),
            ("ConversationUpdate", "", "read_receipt"),
            (
                "NewMessage",
                "ThreadActivity/MemberJoined",
                "thread_activity",
            ),
        ];
        for (resource_type, message_type, expected_kind) in cases {
            let payload = json!({
                "resourceType": resource_type,
                "resource": {
                    "id": "event-message-id",
                    "conversationLink": "https://teams.example/v4/conversations/19:chat-id;message-id",
                    "messagetype": message_type
                }
            });
            let events = notification_events("messaging", Some(&payload), 42);
            if expected_kind == "member_read_receipt" {
                assert!(
                    events.is_empty(),
                    "peer MemberConsumptionHorizonUpdate must not emit a self read_receipt"
                );
                continue;
            }
            assert!(matches!(
                events.as_slice(),
                [RealtimeEvent::Message {
                    conversation_id,
                    message_id: Some(message_id),
                    kind,
                    received_at: 42,
                    ..
                }] if conversation_id == "19:chat-id" && message_id == "event-message-id" && kind == expected_kind
            ));
        }
    }

    #[test]
    fn decodes_compressed_call_acceptance_with_either_encoding_header() {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        let body = json!({"callAcceptance": {"mediaContent": {"blob": "answer-sdp"}}});
        serde_json::to_writer(&mut encoder, &body).unwrap();
        let base64 = BASE64.encode(encoder.finish().unwrap());

        for header in ["X-Microsoft-Skype-Content-Encoding", "Content-Encoding"] {
            assert_eq!(
                decode_trouter_body(&base64, &json!({(header): "gzip"})),
                Some(body.clone())
            );
        }
    }

    #[test]
    fn decodes_gzip_trouter_body_and_builds_dual_registrations() {
        let raw = r#"{"resourceType":"NewMessage","resource":{"id":"gz1"}}"#;
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(raw.as_bytes()).unwrap();
        let b64 = BASE64.encode(enc.finish().unwrap());
        let headers = json!({"X-Microsoft-Skype-Content-Encoding": "gzip"});
        let decoded = decode_trouter_body(&b64, &headers).expect("gzip decoded");
        assert_eq!(decoded["resource"]["id"], "gz1");

        let cdl = build_cdl_registration_body("ep-1", "https://t/v4/f/s");
        assert_eq!(
            cdl["clientDescription"]["templateKey"],
            "TeamsCDLWebWorker_2.6"
        );
        let calling = build_calling_registration_body("ep-2", "https://t/v4/f/s");
        assert_eq!(calling["clientDescription"]["appId"], "SkypeSpacesWeb");
        assert_eq!(
            calling["clientDescription"]["templateKey"],
            "SkypeSpacesWeb_2.6"
        );
    }

    #[test]
    fn ignores_control_messages_and_malformed_or_non_chat_notifications() {
        let control = json!({
            "resourceType": "NewMessage",
            "resource": {
                "conversationLink": "https://teams.example/conversations/19:chat-id;message-id",
                "messagetype": "Control/SomeControl"
            }
        });
        let unrelated = json!({
            "resourceType": "NewMessage",
            "resource": {
                "id": "id",
                "conversationLink": "https://teams.example/conversations/19:chat-id;message-id",
                "messagetype": "RichText/Html"
            }
        });
        assert!(notification_events("messaging", Some(&control), 1).is_empty());
        assert!(notification_events("presence", Some(&unrelated), 1).is_empty());
        assert!(notification_events("messaging", None, 1).is_empty());
    }

    #[test]
    fn extracts_notification_routes_only_from_the_trouter_forwarding_path() {
        assert_eq!(request_path("/v4/f/endpoint-1/messaging"), "messaging");
        assert_eq!(
            request_path("/v4/f/endpoint-1/unifiedPresenceService"),
            "unifiedPresenceService"
        );
        assert_eq!(
            request_path("/v4/f/endpoint-1/callAgent/c1/tag/call/acceptance/"),
            "callAgent/c1/tag/call/acceptance/"
        );
        assert_eq!(request_path("messaging"), "messaging");
    }

    #[test]
    fn activity_payload_encodes_active_and_inactive_states() {
        let inactive = activity_payload(false, "correlation");
        assert_eq!(inactive[0]["state"], "inactive");
        assert_eq!(inactive[0]["cv"], "correlation");
        assert_eq!(activity_payload(true, "correlation")[0]["state"], "active");
    }

    #[test]
    fn accepts_only_microsoft_trouter_domains() {
        assert!(is_trouter_host("go-eu.trouter.teams.microsoft.com"));
        assert!(!is_trouter_host(
            "go-eu.trouter.teams.microsoft.com.evil.test"
        ));
        assert!(!is_trouter_host("trouter.teams.microsoft.com"));
    }

    #[tokio::test]
    async fn websocket_routes_messaging_incoming_call_evt_and_call_agent_ack_headers() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local websocket listener");
        let address = listener.local_addr().expect("local listener address");
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept local client");
            let mut socket = accept_async(stream).await.expect("websocket handshake");
            let mut acks = Vec::new();
            for _ in 0..3 {
                match timeout(Duration::from_secs(2), socket.next())
                    .await
                    .expect("ACK frame deadline")
                    .expect("ACK frame received")
                    .expect("valid ACK frame")
                {
                    WsMessage::Text(text) => acks.push(text.to_string()),
                    frame => panic!("expected ACK text frame, received {frame:?}"),
                }
            }
            acks
        });
        let stream = TcpStream::connect(address)
            .await
            .expect("connect local websocket client");
        let (socket, _) =
            client_async_tls_with_config(format!("ws://{address}/v4/c"), stream, None, None)
                .await
                .expect("local websocket client handshake");
        let (call_tx, mut call_rx) = mpsc::channel(4);
        let mut call_routes = HashMap::new();
        call_routes.insert("callAgent/call-99/".to_owned(), call_tx);
        let mut connection = Connection {
            socket,
            credential: TeamsTransportCredential::CommercialBearer("test-token".into()),
            account_kind: crate::domain::account::AccountKind::WorkOrSchool,
            endpoint_id: "test-endpoint".into(),
            calling_registration_id: "test-calling-reg".into(),
            registrar_url: REGISTRAR.to_owned(),
            surl: "https://trouter.example/v4/f/s1".into(),
            ready: true,
            last_frame: Instant::now(),
            registered_at: None,
            presence_lease_renewed_at: None,
            pending_presence_add: Vec::new(),
            pending_presence_remove: Vec::new(),
            presence_delta_debounce_due: None,
            ack_id: 0,
            activity_ack_id: 0,
            activity_resend_due: None,
            user_active: true,
            activity_debounce_due: None,
            call_routes,
            reconnect_requested: false,
            proof_due: None,
        };
        let auth = AuthService::new();
        let client = reqwest::Client::new();
        let (events_tx, mut events_rx, _, _) = RealtimeEventPublisher::channel();
        let database_path = std::env::temp_dir().join(format!(
            "superior-realtime-sync-{}.db",
            uuid::Uuid::new_v4()
        ));
        let database = Database::open(&database_path)
            .await
            .expect("open realtime RocksDB fixture");
        database
            .save_current_user_id("account-fixture".into())
            .await
            .expect("save account identity");
        database
            .save_conversations(vec![Conversation {
                id: "19:chat-1".into(),
                title: "Realtime fixture chat".into(),
                preview: String::new(),
                last_message_at: None,
                last_read_at: None,
                effective_activity_at: None,
                catalog_order: Some(0),
                is_active_meeting: None,
                chat_type: "oneOnOne".into(),
                is_unread: Some(false),
                is_mentioned: false,
                muted: false,
                muted_known: false,
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_metadata_known: false,
                avatar_photo_ref: None,
                provider_hidden: None,
                activity_moves_chat: None,
                suppress_latest_activity_preview: false,
            }])
            .await
            .expect("save realtime fixture conversation");
        let remote = RealtimeFixtureRemote {
            latest: Arc::new(Mutex::new(Some(RemoteMessagePage {
                messages: vec![Message {
                    id: "message-1".into(),
                    chat_id: "19:chat-1".into(),
                    sender_id: Some("peer".into()),
                    sender_name: "Pessoa".into(),
                    body: "mensagem realtime fixture".into(),
                    created_at: "2026-12-08T12:00:00Z".into(),
                    is_mine: false,
                    delivery_state: "sent".into(),
                    read_receipt_state: None,
                    is_important: false,
                    is_urgent: false,
                    reactions: vec![],
                    content: MessageContent::default(),
                    modified_at: None,
                }],
                next_link: None,
            }))),
        };
        let engine = MessageEngine::new(database.clone(), remote);

        // 1) Chat messaging frame
        let body = json!({
            "resourceType": "NewMessage",
            "resource": {
                "id": "message-1",
                "conversationLink": "https://teams.example/v4/conversations/19:chat-1;message-1",
                "messagetype": "RichText/Html"
            }
        });
        let request = json!({
            "id": 7,
            "url": "/v4/f/test-endpoint/messaging",
            "body": body.to_string()
        });
        assert!(
            on_frame(
                &auth,
                &client,
                &events_tx,
                &mut connection,
                &format!("3:7:test-endpoint:{request}"),
                &[],
                false,
                0,
            )
            .await
        );
        let delivered = timeout(Duration::from_secs(2), events_rx.recv())
            .await
            .expect("consumer event deadline")
            .expect("message event received");
        let RealtimeEvent::Message {
            conversation_id,
            kind,
            ..
        } = delivered
        else {
            panic!("expected message invalidation event");
        };
        let update = sync_realtime_chat(&engine, conversation_id, &kind)
            .await
            .expect("reconcile Trouter message event");
        assert_eq!(update.messages.as_ref().unwrap().items[0].id, "message-1");

        // 2) Incoming call push (`evt: 107`)
        let call_push = json!({
            "id": 8,
            "url": "/v4/f/test-endpoint/",
            "body": json!({"evt": 107, "gp": "e30="}).to_string()
        });
        assert!(
            on_frame(
                &auth,
                &client,
                &events_tx,
                &mut connection,
                &format!("3:8:test-endpoint:{call_push}"),
                &[],
                false,
                0,
            )
            .await
        );
        let call_event = timeout(Duration::from_secs(2), events_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            call_event,
            RealtimeEvent::IncomingCallPush { evt: 107, .. }
        ));

        // 3) Multiplexed `callAgent/*` callback with custom acceptance reply & echoed MS-CV
        let responder = tokio::spawn(async move {
            let mut cb = call_rx.recv().await.expect("callAgent callback received");
            assert_eq!(cb.path, "callAgent/call-99/t1/call/acceptance/");
            if let Some(tx) = cb.reply.take() {
                let _ = tx.send(TrouterCallbackReply {
                    status: 200,
                    body: r#"{"ok":true}"#.into(),
                    extra_headers: HashMap::new(),
                });
            }
        });
        let ca_req = json!({
            "id": 9,
            "url": "/v4/f/test-endpoint/callAgent/call-99/t1/call/acceptance/",
            "headers": {
                "MS-CV": "abc123",
                "X-Microsoft-Skype-Chain-ID": "chain-1"
            },
            "body": "{}"
        });
        assert!(
            on_frame(
                &auth,
                &client,
                &events_tx,
                &mut connection,
                &format!("3:9:test-endpoint:{ca_req}"),
                &[],
                false,
                0,
            )
            .await
        );
        responder.await.unwrap();

        let acks = server.await.expect("local websocket server task");
        let ack0: Value = serde_json::from_str(acks[0].strip_prefix("3:::").unwrap()).unwrap();
        assert_eq!(ack0["id"], 7);
        assert_eq!(ack0["status"], 200);
        let ack2: Value = serde_json::from_str(acks[2].strip_prefix("3:::").unwrap()).unwrap();
        assert_eq!(ack2["id"], 9);
        assert_eq!(ack2["headers"]["MS-CV"], "abc123.0");
        assert_eq!(ack2["headers"]["X-Microsoft-Skype-Chain-ID"], "chain-1");
        assert_eq!(ack2["body"], r#"{"ok":true}"#);

        drop(engine);
        drop(database);
        let _ = std::fs::remove_file(&database_path);
        let _ = std::fs::remove_file(database_path.with_extension("db-wal"));
        let _ = std::fs::remove_file(database_path.with_extension("db-shm"));
    }

    #[tokio::test]
    async fn full_event_queue_wakes_notify_without_polling() {
        let (sender, mut receiver) = mpsc::channel(1);
        let overflowed = Arc::new(AtomicBool::new(false));
        let overflow_notify = Arc::new(Notify::new());
        let publisher = RealtimeEventPublisher {
            sender,
            inbox_writer: None,
            overflowed: overflowed.clone(),
            overflow_notify: overflow_notify.clone(),
        };
        publisher.send(RealtimeEvent::Typing {
            conversation_id: "chat".into(),
            user_id: "user".into(),
            display_name: "User".into(),
            active: true,
            event_timestamp_ms: None,
        });
        for index in 0..100 {
            publisher.send(RealtimeEvent::Message {
                conversation_id: "chat".into(),
                message_id: Some(format!("message-{index}")),
                kind: "new_message".into(),
                received_at: index,
                resource_type: "NewMessage".into(),
                message_type: "Text".into(),
                inline_resource: None,
            });
        }

        assert_eq!(receiver.len(), 1);
        assert!(overflowed.load(Ordering::Acquire));
        // Notify fires immediately (zero 250ms polling wait!).
        timeout(Duration::from_millis(50), overflow_notify.notified())
            .await
            .expect("overflow notify woke immediately");
        assert!(matches!(
            receiver.recv().await,
            Some(RealtimeEvent::Typing { .. })
        ));
    }

    #[test]
    fn direct_activity_fallback_activates_only_after_120s_offline() {
        assert!(!should_activate_direct_activity_fallback(None, false));
        assert!(!should_activate_direct_activity_fallback(
            Some(Instant::now()),
            false
        ));
        let long_offline = Instant::now() - Duration::from_secs(125);
        assert!(should_activate_direct_activity_fallback(
            Some(long_offline),
            false
        ));
        assert!(!should_activate_direct_activity_fallback(
            Some(long_offline),
            true
        ));
    }

    #[test]
    fn typing_sender_handles_plain_encoded_raw_mri_and_external_guests() {
        assert_eq!(
            typing_sender(
                "https://amer.ng.msg.teams.microsoft.com/v1/users/ME/contacts/8:orgid:ABCDEF12-3456-7890-ABCD-EF1234567890"
            ),
            Some("abcdef12-3456-7890-abcd-ef1234567890".into())
        );
        assert_eq!(
            typing_sender(
                "https://amer.ng.msg.teams.microsoft.com/v1/users/ME/contacts/8%3Aorgid%3AABCDEF12-3456-7890-ABCD-EF1234567890?view=msnp24"
            ),
            Some("abcdef12-3456-7890-abcd-ef1234567890".into())
        );
        assert_eq!(
            typing_sender("8:orgid:11111111-2222-3333-4444-555555555555"),
            Some("11111111-2222-3333-4444-555555555555".into())
        );
        assert_eq!(
            typing_sender(
                "https://amer.ng.msg.teams.microsoft.com/v1/users/ME/contacts/8:teamsvisitor:Guest-42/"
            ),
            Some("8:teamsvisitor:guest-42".into())
        );
        assert_eq!(
            typing_sender(
                "https://amer.ng.msg.teams.microsoft.com/v1/users/ME/contacts/8:live:cid.abc"
            ),
            Some("8:live:cid.abc".into())
        );
        assert_eq!(typing_sender(""), None);
    }

    #[test]
    fn trouter_typing_multi_conversation_and_clear_and_no_calling_duplication() {
        let typing_a = json!({
            "resourceType": "NewMessage",
            "resource": {
                "messagetype": "Control/Typing",
                "conversationLink": "https://amer.ng.msg.teams.microsoft.com/v1/users/ME/conversations/19%3Achat-a%40unq.gbl.spaces",
                "from": "https://amer.ng.msg.teams.microsoft.com/v1/users/ME/contacts/8%3Aorgid%3AAAA-111",
                "imdisplayname": "Ana Silva",
                "composetime": "2026-12-11T19:00:00.500Z"
            }
        });
        let typing_b = json!({
            "resourceType": "NewMessage",
            "resource": {
                "messagetype": "Control/Typing",
                "to": "19:chat-b@thread.v2",
                "from": "8:orgid:BBB-222",
                "imDisplayName": "Bruno Costa",
                "originalarrivaltime": "2026-12-11T19:00:01.000Z"
            }
        });
        let clear_a = json!({
            "resourceType": "NewMessage",
            "resource": {
                "messagetype": "Control/ClearTyping",
                "to": "19:chat-a@unq.gbl.spaces",
                "from": "https://amer.ng.msg.teams.microsoft.com/v1/users/ME/contacts/8:orgid:aaa-111",
                "composetime": "2026-12-11T19:00:02.000Z"
            }
        });

        let ev_a = notification_events("messaging", Some(&typing_a), 1);
        assert_eq!(ev_a.len(), 1);
        assert!(matches!(
            &ev_a[0],
            RealtimeEvent::Typing {
                conversation_id,
                user_id,
                display_name,
                active: true,
                event_timestamp_ms: Some(_),
            } if conversation_id == "19:chat-a@unq.gbl.spaces"
                && user_id == "aaa-111"
                && display_name == "Ana Silva"
        ));

        let ev_b = notification_events("messaging", Some(&typing_b), 2);
        assert_eq!(ev_b.len(), 1);
        assert!(matches!(
            &ev_b[0],
            RealtimeEvent::Typing {
                conversation_id,
                user_id,
                display_name,
                active: true,
                event_timestamp_ms: Some(_),
            } if conversation_id == "19:chat-b@thread.v2"
                && user_id == "bbb-222"
                && display_name == "Bruno Costa"
        ));

        let ev_clear = notification_events("messaging", Some(&clear_a), 3);
        assert_eq!(ev_clear.len(), 1);
        assert!(matches!(
            &ev_clear[0],
            RealtimeEvent::Typing {
                conversation_id,
                user_id,
                active: false,
                ..
            } if conversation_id == "19:chat-a@unq.gbl.spaces" && user_id == "aaa-111"
        ));

        // Secondary calling subpath must NEVER produce duplicate messaging/typing events.
        let dup_calling = notification_events("calling/messaging", Some(&typing_a), 4);
        assert!(dup_calling.is_empty());
    }

    #[test]
    fn decode_other_device_call_payload_supports_direct_and_wrapped_envelopes() {
        let direct = json!({
            "correlationId": "corr-115",
            "conversationId": "conv-1",
            "groupContext": { "threadId": "19:meeting_abc@thread.v2" }
        });
        assert_eq!(
            decode_other_device_call_payload(&direct).as_ref(),
            Some(&direct)
        );

        let wrapped = json!({
            "gp": serde_json::to_string(&json!({
                "correlationId": "corr-116",
                "conversationController": "https://cc.skype.com/cc/1"
            })).unwrap()
        });
        let decoded = decode_other_device_call_payload(&wrapped).expect("wrapped decoded");
        assert_eq!(decoded["correlationId"], "corr-116");
        assert_eq!(
            decoded["conversationController"],
            "https://cc.skype.com/cc/1"
        );
    }
}
