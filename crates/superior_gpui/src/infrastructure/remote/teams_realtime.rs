//! Native Teams Trouter connection used for chat and presence invalidations.
//!
//! This is an in-process port of the native transport selected by the Tauri
//! app (`RealtimeConfig { native: true }`). It deliberately owns the websocket
//! and registrar requests here instead of depending on the Tauri app's local
//! `chatsvc`/`session` crates. The periodic chat sweep remains the recovery
//! path for events lost during disconnects.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures_util::{SinkExt, StreamExt};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    sync::{mpsc, watch},
    time::{MissedTickBehavior, interval, sleep, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls_with_config, tungstenite::Message,
};

use crate::auth::AuthService;

const REGISTRAR: &str = "https://teams.cloud.microsoft/registrar/prod/V2/registrations";
const AUTHZ: &str = "https://teams.cloud.microsoft/api/authsvc/v1.0/authz";
const TEAMS_ORIGIN: &str = "https://teams.cloud.microsoft";
const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";
const SPACES_RESOURCE: &str = "https://api.spaces.skype.com";
const SPACES_SCOPE: &str = "authorization.readwrite";
const DEFAULT_HOST: &str = "go-eu.trouter.teams.microsoft.com";
const UI_VERSION: &str = "1415/26091712213";
const CLIENT_VERSION: &str = "2026.36.01.1";
const PING_EVERY: Duration = Duration::from_secs(30);
const SILENCE_LIMIT: Duration = Duration::from_secs(100);
const REREGISTER_AFTER: Duration = Duration::from_secs(40 * 60);
const ACTIVITY_ACK_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const ADDRESS_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const MAX_PRESENCE_ENTRIES: usize = 1000;
const MAX_FIELD: usize = 256;
const TROUTER_DOMAIN: &str = ".trouter.teams.microsoft.com";
const EVENT_QUEUE_CAPACITY: usize = 256;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Bounded bridge from the socket reader to the application event consumer.
/// Message invalidations are recoverable through the local-cache sweep if a
/// burst fills the queue; transient typing/presence updates may be dropped.
#[derive(Clone)]
pub struct RealtimeEventPublisher {
    sender: mpsc::Sender<RealtimeEvent>,
    overflowed: Arc<AtomicBool>,
}

impl RealtimeEventPublisher {
    pub fn channel() -> (Self, mpsc::Receiver<RealtimeEvent>, Arc<AtomicBool>) {
        let (sender, receiver) = mpsc::channel(EVENT_QUEUE_CAPACITY);
        let overflowed = Arc::new(AtomicBool::new(false));
        (
            Self {
                sender,
                overflowed: overflowed.clone(),
            },
            receiver,
            overflowed,
        )
    }

    fn send(&self, event: RealtimeEvent) {
        let recoverable = matches!(
            event,
            RealtimeEvent::Message { .. } | RealtimeEvent::MessageLoss
        );
        if let Err(error) = self.sender.try_send(event)
            && recoverable
            && matches!(error, mpsc::error::TrySendError::Full(_))
            && !self.overflowed.swap(true, Ordering::AcqRel)
        {
            eprintln!("[teams-realtime] event queue full; scheduling cache reconciliation");
        }
    }

    async fn closed(&self) {
        self.sender.closed().await;
    }

    fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeEvent {
    Status {
        state: String,
        detail: String,
    },
    Message {
        conversation_id: String,
        message_id: Option<String>,
        kind: String,
        received_at: u64,
    },
    MessageLoss,
    Typing {
        conversation_id: String,
        user_id: String,
        display_name: String,
        active: bool,
    },
    Presence {
        user_id: String,
        availability: String,
        activity: Option<String>,
        out_of_office: bool,
    },
}

struct Connection {
    socket: Socket,
    token: String,
    endpoint_id: String,
    surl: String,
    ready: bool,
    last_frame: Instant,
    registered_at: Option<Instant>,
    ack_id: u64,
    activity_ack_id: u64,
    activity_resend_due: Option<tokio::time::Instant>,
}

/// Runs until the owner sends `true` or drops the stop channel. Connection
/// failures are reported and retried with bounded backoff.
pub async fn run(
    auth: AuthService,
    events: RealtimeEventPublisher,
    mut stop: watch::Receiver<bool>,
    presence_user_ids: Vec<String>,
) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let mut retry = 0u32;

    loop {
        if *stop.borrow() || events.is_closed() {
            break;
        }
        let _ = events.send(RealtimeEvent::Status {
            state: "connecting".into(),
            detail: String::new(),
        });
        let connected = connect(&auth, &client).await;
        match connected {
            Ok(mut connection) => {
                retry = 0;
                let ended = drive(
                    &auth,
                    &client,
                    &events,
                    &mut connection,
                    &mut stop,
                    &presence_user_ids,
                )
                .await;
                if connection.registered_at.is_some() {
                    unregister(&client, &connection).await;
                }
                if ended {
                    break;
                }
            }
            Err(detail) => {
                let _ = events.send(RealtimeEvent::Status {
                    state: "disconnected".into(),
                    detail,
                });
            }
        }

        retry = retry.saturating_add(1);
        let delay = Duration::from_secs(1u64 << retry.min(5)).min(MAX_BACKOFF);
        tokio::select! {
            _ = sleep(delay) => {},
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() { break; }
            }
            _ = events.closed() => break,
        }
    }
    let _ = events.send(RealtimeEvent::Status {
        state: "disconnected".into(),
        detail: "stopped".into(),
    });
}

async fn connect(auth: &AuthService, client: &reqwest::Client) -> Result<Connection, String> {
    let token = auth
        .access_token(IC3_RESOURCE, IC3_SCOPE)
        .await
        .map_err(|error| format!("token: {}", short(&error.message)))?;
    let host = resolve_host(auth, client)
        .await
        .unwrap_or_else(|| DEFAULT_HOST.into());
    let endpoint_id = uuid::Uuid::new_v4().to_string();
    let url = socket_url(
        &host,
        &endpoint_id,
        &uuid::Uuid::new_v4().to_string(),
        now_ms() as u128,
    );
    let socket = timeout(CONNECT_TIMEOUT, open_socket(&host, &url))
        .await
        .map_err(|_| "connect timed out".to_owned())?
        .map_err(|error| format!("connect: {}", short(&error.to_string())))?;
    Ok(Connection {
        socket,
        token,
        endpoint_id,
        surl: String::new(),
        ready: false,
        last_frame: Instant::now(),
        registered_at: None,
        ack_id: 0,
        activity_ack_id: 0,
        activity_resend_due: None,
    })
}

async fn resolve_host(auth: &AuthService, client: &reqwest::Client) -> Option<String> {
    let token = auth
        .access_token(SPACES_RESOURCE, SPACES_SCOPE)
        .await
        .ok()?;
    let response = client
        .post(AUTHZ)
        .bearer_auth(token)
        .header("Origin", TEAMS_ORIGIN)
        .header("X-MS-Migration", "True")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body: Value = response.json().await.ok()?;
    let url = body
        .pointer("/regionGtms/calling_trouterUrl")
        .and_then(Value::as_str)?;
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    is_trouter_host(host).then(|| host.to_owned())
}

async fn drive(
    auth: &AuthService,
    client: &reqwest::Client,
    events: &RealtimeEventPublisher,
    connection: &mut Connection,
    stop: &mut watch::Receiver<bool>,
    presence_user_ids: &[String],
) -> bool {
    let mut ping = interval(PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping.tick().await;
    let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
    let far_future = tokio::time::Instant::now() + Duration::from_secs(365 * 24 * 60 * 60);

    loop {
        tokio::select! {
            incoming = connection.socket.next() => {
                let Some(Ok(message)) = incoming else { return false; };
                let text = match message {
                    Message::Text(text) => text.to_string(),
                    Message::Close(_) => return false,
                    _ => continue,
                };
                connection.last_frame = Instant::now();
                    if !on_frame(auth, client, events, connection, &text, presence_user_ids).await { return false; }
            }
            _ = tokio::time::sleep_until(deadline), if !connection.ready => return false,
            _ = ping.tick() => {
                if connection.last_frame.elapsed() > SILENCE_LIMIT { return false; }
                send_event(connection, "ping", json!([])).await;
                if connection.ready && connection.registered_at.is_some_and(|at| at.elapsed() > REREGISTER_AFTER) {
                    if register(auth, client, connection).await.is_err() {
                        let _ = events.send(RealtimeEvent::Status { state: "degraded".into(), detail: "registrar renewal failed".into() });
                        return false;
                    }
                }
            }
            _ = tokio::time::sleep_until(connection.activity_resend_due.unwrap_or(far_future)), if connection.activity_resend_due.is_some() => {
                transmit_activity(connection, true).await;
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

async fn on_frame(
    auth: &AuthService,
    client: &reqwest::Client,
    events: &RealtimeEventPublisher,
    connection: &mut Connection,
    text: &str,
    presence_user_ids: &[String],
) -> bool {
    let Some((kind, data)) = parse_frame(text) else {
        return true;
    };
    match kind {
        '1' => {
            let authenticate = json!({"name":"user.authenticate","args":[{"headers":{
                "X-Ms-Test-User":"False",
                "Authorization":format!("Bearer {}",connection.token),
                "X-MS-Migration":"True"
            }}]});
            send(connection, format!("5:::{authenticate}")).await;
        }
        '2' => send(connection, "2::".into()).await,
        '6' => {
            if data
                .split('+')
                .next()
                .and_then(|value| value.parse::<u64>().ok())
                == Some(connection.activity_ack_id)
            {
                connection.activity_resend_due = None;
            }
        }
        '5' => {
            let Ok(event) = serde_json::from_str::<Value>(data) else {
                return true;
            };
            match event.get("name").and_then(Value::as_str) {
                Some("trouter.connected") => {
                    connection.surl = event
                        .pointer("/args/0/surl")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    if register(auth, client, connection).await.is_err() {
                        let _ = events.send(RealtimeEvent::Status {
                            state: "degraded".into(),
                            detail: "registrar request failed".into(),
                        });
                        return false;
                    }
                    connection.ready = true;
                    let endpoint = format!("{}/unifiedPresenceService", connection.surl);
                    if !presence_user_ids.is_empty() {
                        let subscription_auth = auth.clone();
                        let endpoint_id = connection.endpoint_id.clone();
                        let user_ids = presence_user_ids.to_vec();
                        let trouter_uri = endpoint.clone();
                        tokio::spawn(async move {
                            if let Err(error) =
                                crate::infrastructure::remote::teams_presence::subscribe(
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
                    let _ = events.send(RealtimeEvent::Status {
                        state: "connected".into(),
                        detail: endpoint,
                    });
                    transmit_activity(connection, false).await;
                }
                Some("trouter.message_loss") => {
                    let args = event.get("args").cloned().unwrap_or(Value::Null);
                    send_event(connection, "trouter.processed_message_loss", args).await;
                    let _ = events.send(RealtimeEvent::MessageLoss);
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
            let body_text = match request.get("body") {
                Some(Value::String(value)) => value.clone(),
                Some(Value::Null) | None => "null".into(),
                Some(value) => value.to_string(),
            };
            let frame = json!({"id":id,"status":200,"headers":{},"body":""});
            send(connection, format!("3:::{frame}")).await;
            let path = request_path(request.get("url").and_then(Value::as_str).unwrap_or(""));
            let body = serde_json::from_str::<Value>(&body_text).ok();
            for event in notification_events(&path, body.as_ref(), now_ms()) {
                let _ = events.send(event);
            }
        }
        _ => {}
    }
    true
}

async fn register(
    auth: &AuthService,
    client: &reqwest::Client,
    connection: &mut Connection,
) -> Result<(), String> {
    let client_info = json!({
        "clientDescription": {
            "appId":"TeamsCDLWebWorker", "aesKey":"", "languageId":"en-US",
            "platform":"chrome", "templateKey":"TeamsCDLWebWorker_2.6",
            "platformUIVersion":UI_VERSION
        },
        "registrationId":connection.endpoint_id,
        "nodeId":"",
        "transports":{"TROUTER":[{"context":"","path":connection.surl,"ttl":3600}]}
    });
    let mut response = registration_request(client, &connection.token, &client_info).await?;
    if matches!(response.status().as_u16(), 401 | 403) {
        connection.token = auth
            .refresh_access_token(IC3_RESOURCE, IC3_SCOPE)
            .await
            .map_err(|error| error.message)?;
        response = registration_request(client, &connection.token, &client_info).await?;
    }
    if !response.status().is_success() {
        return Err(format!("registrar_http_{}", response.status().as_u16()));
    }
    connection.registered_at = Some(Instant::now());
    Ok(())
}

async fn registration_request(
    client: &reqwest::Client,
    token: &str,
    body: &Value,
) -> Result<reqwest::Response, String> {
    client
        .post(REGISTRAR)
        .bearer_auth(token)
        .header("Origin", TEAMS_ORIGIN)
        .header("X-MS-Migration", "True")
        .header("Accept", "application/json, text/javascript")
        .json(body)
        .send()
        .await
        .map_err(|_| "registrar request failed".to_owned())
}

async fn unregister(client: &reqwest::Client, connection: &Connection) {
    let _ = timeout(
        Duration::from_secs(10),
        client
            .delete(format!("{REGISTRAR}/{}", connection.endpoint_id))
            .bearer_auth(&connection.token)
            .header("Origin", TEAMS_ORIGIN)
            .header("X-MS-Migration", "True")
            .send(),
    )
    .await;
}

async fn open_socket(
    host: &str,
    url: &str,
) -> Result<Socket, tokio_tungstenite::tungstenite::Error> {
    let mut addresses: Vec<std::net::SocketAddr> =
        tokio::net::lookup_host((host, 443)).await?.collect();
    addresses.sort_by_key(|address| address.is_ipv6());
    let mut last_error = std::io::Error::new(std::io::ErrorKind::NotFound, "no Trouter address");
    for address in addresses {
        match timeout(ADDRESS_TIMEOUT, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => {
                return client_async_tls_with_config(url, stream, None, None)
                    .await
                    .map(|(socket, _)| socket);
            }
            Ok(Err(error)) => last_error = error,
            Err(_) => {
                last_error =
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "Trouter address timed out")
            }
        }
    }
    Err(last_error.into())
}

async fn send(connection: &mut Connection, frame: String) {
    let _ = connection.socket.send(Message::Text(frame.into())).await;
}

async fn send_event(connection: &mut Connection, name: &str, args: Value) -> u64 {
    connection.ack_id += 1;
    let id = connection.ack_id;
    send(
        connection,
        format!("5:{}+::{}", id, json!({"name":name,"args":args})),
    )
    .await;
    id
}

async fn transmit_activity(connection: &mut Connection, resend: bool) {
    connection.activity_resend_due = None;
    if !connection.ready {
        return;
    }
    connection.activity_ack_id = send_event(
        connection,
        "user.activity",
        activity_payload(false, &uuid::Uuid::new_v4().to_string()),
    )
    .await;
    if !resend {
        connection.activity_resend_due = Some(tokio::time::Instant::now() + ACTIVITY_ACK_TIMEOUT);
    }
}

fn activity_payload(active: bool, correlation_id: &str) -> Value {
    let state = if active { "active" } else { "inactive" };
    json!([{"state":state,"cv":correlation_id}])
}

fn parse_frame(text: &str) -> Option<(char, &str)> {
    let mut parts = text.splitn(4, ':');
    let kind = parts.next()?;
    let (_id, _endpoint) = (parts.next()?, parts.next()?);
    let mut chars = kind.chars();
    let kind = chars
        .next()
        .filter(|value| value.is_ascii_digit() && chars.next().is_none())?;
    Some((kind, parts.next().unwrap_or("")))
}

fn socket_url(host: &str, endpoint: &str, correlation: &str, now_ms: u128) -> String {
    let client_info =
        json!({"cv":CLIENT_VERSION,"ua":"TeamsCDL","hr":"","v":UI_VERSION}).to_string();
    format!(
        "wss://{host}/v4/c?tc={}&timeout=40&epid={endpoint}&ccid=&cor_id={correlation}&con_num={now_ms}_0",
        encode_component(&client_info)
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

fn request_path(url: &str) -> String {
    let Some(rest) = url.strip_prefix("/v4/f/") else {
        return url.to_owned();
    };
    rest.split_once('/')
        .map_or_else(|| url.to_owned(), |(_, path)| path.to_owned())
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
    (!decoded.is_empty()).then_some(decoded)
}

fn notification_events(path: &str, body: Option<&Value>, received_at: i64) -> Vec<RealtimeEvent> {
    if path == "unifiedPresenceService" {
        return body
            .and_then(|value| value.get("presence"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_PRESENCE_ENTRIES)
            .filter_map(|entry| {
                let user_id = entry
                    .pointer("/mri")
                    .and_then(Value::as_str)?
                    .strip_prefix("8:orgid:")?;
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
                    user_id: bounded(user_id),
                    availability: bounded(availability),
                    activity,
                    out_of_office,
                })
            })
            .collect();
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
            return Vec::new();
        };
        let Some(user_id) = resource
            .get("from")
            .and_then(Value::as_str)
            .and_then(typing_sender)
        else {
            return Vec::new();
        };
        let active = !message_type.starts_with("Control/ClearTyping");
        return vec![RealtimeEvent::Typing {
            conversation_id,
            user_id,
            display_name: bounded(
                resource
                    .get("imdisplayname")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
            ),
            active,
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
    ) {
        return Vec::new();
    }
    let Some(conversation_id) = conversation_id(resource) else {
        return Vec::new();
    };
    let kind = if kind == "thread_activity"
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
    vec![RealtimeEvent::Message {
        conversation_id,
        message_id,
        kind: kind.into(),
        received_at: received_at.max(0) as u64,
    }]
}

fn classify(resource_type: &str, message_type: &str) -> &'static str {
    match resource_type {
        "NewMessage"
            if message_type.starts_with("Control/Typing")
                || message_type.starts_with("Control/ClearTyping") =>
        {
            "typing"
        }
        "NewMessage" if message_type == "ThreadActivity/PinnedItemsUpdate" => "pins_changed",
        "NewMessage" if message_type == "ThreadActivity/MemberConsumptionHorizonUpdate" => {
            "read_receipt"
        }
        "NewMessage" if message_type.starts_with("ThreadActivity/") => "thread_activity",
        "NewMessage" if message_type.starts_with("Control/") => "other",
        "NewMessage" => "new_message",
        "MessageUpdate" => "message_update",
        "ThreadUpdate" => "thread_update",
        _ => "other",
    }
}

fn typing_sender(from: &str) -> Option<String> {
    let lower = from.to_ascii_lowercase();
    let start = lower.rfind("/contacts/8:orgid:")? + "/contacts/8:orgid:".len();
    let value = from[start..].trim_end_matches('/');
    (!value.is_empty()
        && value.len() <= 64
        && value.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
    .then(|| value.to_owned())
}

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
    use tokio::net::TcpListener;
    use tokio_tungstenite::{accept_async, tungstenite::Message as WsMessage};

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
    fn maps_incoming_message_and_typing_notifications() {
        let message = json!({"resourceType":"NewMessage","resource":{"id":"m1","conversationLink":"https://x/v4/conversations/19:abc;message","messagetype":"RichText/Html"}});
        let events = notification_events("messaging", Some(&message), 1234);
        assert!(
            matches!(&events[0], RealtimeEvent::Message { conversation_id, message_id: Some(id), kind, received_at: 1234 } if conversation_id == "19:abc" && id == "m1" && kind == "new_message")
        );

        let typing = json!({"resourceType":"NewMessage","resource":{"conversationLink":"https://x/conversations/19:abc;foo","messagetype":"Control/Typing","from":"8:orgid:00000000-0000-0000-0000-000000000001/contacts/8:orgid:11111111-1111-4111-8111-111111111111","imdisplayname":"Alex"}});
        assert!(
            matches!(&notification_events("messaging", Some(&typing), 1)[0], RealtimeEvent::Typing { active: true, display_name, .. } if display_name == "Alex")
        );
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
                "read_receipt",
            ),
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
            assert!(matches!(
                events.as_slice(),
                [RealtimeEvent::Message {
                    conversation_id,
                    message_id: Some(message_id),
                    kind,
                    received_at: 42
                }] if conversation_id == "19:chat-id" && message_id == "event-message-id" && kind == expected_kind
            ));
        }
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
        assert_eq!(request_path("messaging"), "messaging");
    }

    #[test]
    fn background_listener_reports_inactive_by_default() {
        let activity = activity_payload(false, "correlation");
        assert_eq!(activity[0]["state"], "inactive");
        assert_eq!(activity[0]["cv"], "correlation");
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
    async fn websocket_notification_is_acked_and_forwarded_to_the_consumer() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local websocket listener");
        let address = listener.local_addr().expect("local listener address");
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept local client");
            let mut socket = accept_async(stream).await.expect("websocket handshake");
            match timeout(Duration::from_secs(2), socket.next())
                .await
                .expect("ACK frame deadline")
                .expect("ACK frame received")
                .expect("valid ACK frame")
            {
                WsMessage::Text(text) => text.to_string(),
                frame => panic!("expected ACK text frame, received {frame:?}"),
            }
        });
        let stream = TcpStream::connect(address)
            .await
            .expect("connect local websocket client");
        let (socket, _) =
            client_async_tls_with_config(format!("ws://{address}/v4/c"), stream, None, None)
                .await
                .expect("local websocket client handshake");
        let mut connection = Connection {
            socket,
            token: "test-token".into(),
            endpoint_id: "test-endpoint".into(),
            surl: String::new(),
            ready: false,
            last_frame: Instant::now(),
            registered_at: None,
            ack_id: 0,
            activity_ack_id: 0,
            activity_resend_due: None,
        };
        let auth = AuthService::new();
        let client = reqwest::Client::new();
        let (events_tx, mut events_rx, _) = RealtimeEventPublisher::channel();
        let database_path = std::env::temp_dir().join(format!(
            "superior-realtime-sync-{}.db",
            uuid::Uuid::new_v4()
        ));
        let database = Database::open(&database_path)
            .await
            .expect("open realtime Turso fixture");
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
                effective_activity_at: None,
                catalog_order: Some(0),
                is_active_meeting: None,
                chat_type: "oneOnOne".into(),
                is_unread: Some(false),
                muted: false,
                avatar_members: vec![],
                has_custom_avatar: false,
                avatar_photo_metadata_known: false,
                avatar_photo_ref: None,
                activity_moves_chat: None,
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
            )
            .await
        );
        let delivered = timeout(Duration::from_secs(2), events_rx.recv())
            .await
            .expect("consumer event deadline")
            .expect("message event received");
        assert!(matches!(
            &delivered,
            RealtimeEvent::Message {
                conversation_id,
                message_id: Some(message_id),
                kind,
                ..
            } if conversation_id == "19:chat-1" && message_id == "message-1" && kind == "new_message"
        ));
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
        assert_eq!(
            update
                .messages
                .as_ref()
                .expect("message snapshot")
                .items
                .iter()
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>(),
            ["message-1"]
        );
        let persisted = database
            .latest_messages("19:chat-1".into(), 20)
            .await
            .expect("read persisted realtime message");
        assert_eq!(persisted.items.len(), 1);
        assert_eq!(persisted.items[0].body, "mensagem realtime fixture");

        let ack = server.await.expect("local websocket server task");
        let ack: Value =
            serde_json::from_str(ack.strip_prefix("3:::").expect("Trouter ACK prefix"))
                .expect("ACK JSON");
        assert_eq!(ack["id"], 7);
        assert_eq!(ack["status"], 200);

        drop(engine);
        drop(database);
        let _ = std::fs::remove_file(&database_path);
        let _ = std::fs::remove_file(database_path.with_extension("db-wal"));
        let _ = std::fs::remove_file(database_path.with_extension("db-shm"));
    }

    #[tokio::test]
    async fn full_event_queue_is_bounded_and_marks_message_gap_for_reconciliation() {
        let (sender, mut receiver) = mpsc::channel(1);
        let overflowed = Arc::new(AtomicBool::new(false));
        let publisher = RealtimeEventPublisher {
            sender,
            overflowed: overflowed.clone(),
        };
        publisher.send(RealtimeEvent::Typing {
            conversation_id: "chat".into(),
            user_id: "user".into(),
            display_name: "User".into(),
            active: true,
        });
        for index in 0..100 {
            publisher.send(RealtimeEvent::Message {
                conversation_id: "chat".into(),
                message_id: Some(format!("message-{index}")),
                kind: "new_message".into(),
                received_at: index,
            });
        }

        assert_eq!(receiver.len(), 1);
        assert!(overflowed.load(Ordering::Acquire));
        assert!(matches!(
            receiver.recv().await,
            Some(RealtimeEvent::Typing { .. })
        ));
    }
}
