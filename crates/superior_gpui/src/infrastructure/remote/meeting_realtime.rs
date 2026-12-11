//! Dedicated Teams Trouter endpoint for live-call signaling callbacks.
//!
//! Chat/presence Trouter traffic is owned by `teams_realtime`. A call needs a
//! separate endpoint whose `callAgent/...` callbacks are delivered to the
//! meeting controller instead of being acknowledged and discarded.

use std::{
    io::Read,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use flate2::read::GzDecoder;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
    time::{MissedTickBehavior, interval, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls_with_config, tungstenite::Message,
};

use crate::{
    auth::AuthService,
    errors::AppError,
    infrastructure::remote::{
        teams::{AuthzRegionCache, incoming_call::build_acceptance_acknowledgement},
        teams_realtime::{RealtimeHubHandle, TrouterCallbackReply},
    },
};

const REGISTRAR: &str = "https://teams.cloud.microsoft/registrar/prod/V2/registrations";
const TEAMS_ORIGIN: &str = "https://teams.cloud.microsoft";
const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";
const DEFAULT_HOST: &str = "go-eu.trouter.teams.microsoft.com";
const UI_VERSION: &str = "1415/26091712213";
const CLIENT_VERSION: &str = "2026.36.01.1";
const TROUTER_DOMAIN: &str = ".trouter.teams.microsoft.com";
const CALLBACK_ROOT: &str = "callAgent/";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const ADDRESS_TIMEOUT: Duration = Duration::from_secs(5);
const SIGNALING_TIMEOUT: Duration = Duration::from_secs(30);
const PING_EVERY: Duration = Duration::from_secs(30);
const SILENCE_LIMIT: Duration = Duration::from_secs(100);
const REREGISTER_AFTER: Duration = Duration::from_secs(40 * 60);
const MAX_INFLATED_BYTES: u64 = 8 * 1024 * 1024;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Clone, Debug)]
pub struct MeetingCallback {
    pub path: String,
    pub body: Value,
}

/// One authenticated Teams endpoint that routes callback requests to the call.
///
/// Prefers multiplexing `callAgent/{call_id}/` callbacks over the persistent
/// [`RealtimeHubHandle`] (zero extra WebSocket) and falls back cleanly to a
/// dedicated Trouter socket only when the hub is not connected.
pub struct MeetingRealtime {
    pub endpoint_id: String,
    pub surl: String,
    pub callbacks: mpsc::Receiver<MeetingCallback>,
    stop: Option<oneshot::Sender<()>>,
    driver: Option<tokio::task::JoinHandle<()>>,
    multiplexed_cleanup: Option<(RealtimeHubHandle, String)>,
}

struct Connection {
    socket: Socket,
    token: String,
    endpoint_id: String,
    surl: String,
    ready: bool,
    registered_at: Option<Instant>,
    last_frame: Instant,
    ack_id: u64,
}

impl MeetingRealtime {
    /// Multiplexes `route_prefix` (`callAgent/{call_id}/`) on the persistent
    /// `TeamsRealtimeHub` whenever connected; falls back to a dedicated socket
    /// only if the hub is offline.
    pub async fn open_multiplexed_or_dedicated(
        auth: AuthService,
        authz_cache: AuthzRegionCache,
        hub: Option<RealtimeHubHandle>,
        route_prefix: String,
    ) -> Result<Self, AppError> {
        if let Some(hub) = hub
            && let Some((endpoint_id, surl)) = hub.active_endpoint().await
            && !endpoint_id.is_empty()
            && !surl.is_empty()
        {
            return Ok(Self::from_multiplexed_hub(
                hub,
                endpoint_id,
                surl,
                route_prefix,
            ));
        }
        Self::open_dedicated(auth, authz_cache).await
    }

    pub fn from_multiplexed_hub(
        hub: RealtimeHubHandle,
        endpoint_id: String,
        surl: String,
        route_prefix: String,
    ) -> Self {
        let (hub_tx, mut hub_rx) = mpsc::channel(64);
        let (callback_tx, callbacks) = mpsc::channel(64);
        let (stop_tx, mut stop_rx) = oneshot::channel();
        hub.register_call_route(route_prefix.clone(), hub_tx);
        let driver = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    maybe_cb = hub_rx.recv() => {
                        let Some(cb) = maybe_cb else { break };
                        if let Some(reply_tx) = cb.reply {
                            let reply = if cb.path.ends_with("/call/acceptance/")
                                || cb.path.ends_with("/call/acceptance")
                            {
                                TrouterCallbackReply {
                                    status: 200,
                                    body: build_acceptance_acknowledgement(&cb.path, &cb.surl)
                                        .to_string(),
                                    extra_headers: std::collections::HashMap::new(),
                                }
                            } else {
                                TrouterCallbackReply::default()
                            };
                            let _ = reply_tx.send(reply);
                        }
                        if callback_tx
                            .send(MeetingCallback {
                                path: cb.path,
                                body: cb.body,
                            })
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
        });
        Self {
            endpoint_id,
            surl,
            callbacks,
            stop: Some(stop_tx),
            driver: Some(driver),
            multiplexed_cleanup: Some((hub, route_prefix)),
        }
    }

    pub async fn open(auth: AuthService) -> Result<Self, AppError> {
        Self::open_dedicated(auth, AuthzRegionCache::new()).await
    }

    async fn open_dedicated(
        auth: AuthService,
        authz_cache: AuthzRegionCache,
    ) -> Result<Self, AppError> {
        let (callback_tx, callbacks) = mpsc::channel(64);
        let (endpoint_tx, endpoint_rx) = oneshot::channel();
        let (stop_tx, stop_rx) = oneshot::channel();
        let driver = tokio::spawn(run(auth, authz_cache, callback_tx, endpoint_tx, stop_rx));
        let (endpoint_id, surl) = timeout(SIGNALING_TIMEOUT, endpoint_rx)
            .await
            .map_err(|_| {
                AppError::new(
                    "meeting_trouter_timeout",
                    "Teams não anunciou o endpoint de chamada no prazo esperado.",
                )
            })?
            .map_err(|_| {
                AppError::new(
                    "meeting_trouter_closed",
                    "A conexão de sinalização Teams foi encerrada antes de abrir a chamada.",
                )
            })?
            .map_err(|message| AppError::new("meeting_trouter", message))?;
        Ok(Self {
            endpoint_id,
            surl,
            callbacks,
            stop: Some(stop_tx),
            driver: Some(driver),
            multiplexed_cleanup: None,
        })
    }

    pub async fn close(mut self) {
        if let Some((hub, prefix)) = self.multiplexed_cleanup.take() {
            hub.unregister_call_route(prefix);
        }
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(driver) = self.driver.take() {
            let _ = timeout(Duration::from_secs(5), driver).await;
        }
    }
}

impl Drop for MeetingRealtime {
    fn drop(&mut self) {
        if let Some((hub, prefix)) = self.multiplexed_cleanup.take() {
            hub.unregister_call_route(prefix);
        }
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

async fn run(
    auth: AuthService,
    authz_cache: AuthzRegionCache,
    callbacks: mpsc::Sender<MeetingCallback>,
    endpoint: oneshot::Sender<Result<(String, String), String>>,
    mut stop: oneshot::Receiver<()>,
) {
    let client = crate::infrastructure::remote::shared_http_client();
    let mut endpoint = Some(endpoint);
    let connection = connect(&auth, &authz_cache).await;
    let mut connection = match connection {
        Ok(connection) => connection,
        Err(error) => {
            if let Some(endpoint) = endpoint.take() {
                let _ = endpoint.send(Err(error));
            }
            return;
        }
    };

    let mut ping = interval(PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping.tick().await;
    loop {
        tokio::select! {
            incoming = connection.socket.next() => {
                let Some(Ok(message)) = incoming else { break };
                let text = match message {
                    Message::Text(text) => text.to_string(),
                    Message::Close(_) => break,
                    _ => continue,
                };
                connection.last_frame = Instant::now();
                if !on_frame(&auth, &client, &callbacks, &mut connection, &text, &mut endpoint).await {
                    break;
                }
            }
            _ = ping.tick() => {
                if connection.last_frame.elapsed() > SILENCE_LIMIT { break; }
                send_event(&mut connection, "ping", json!([])).await;
                if connection.ready && connection.registered_at.is_some_and(|at| at.elapsed() > REREGISTER_AFTER)
                    && register(&auth, &client, &mut connection).await.is_err()
                {
                    break;
                }
            }
            _ = &mut stop => {
                let _ = connection.socket.close(None).await;
                break;
            }
            _ = callbacks.closed() => {
                let _ = connection.socket.close(None).await;
                break;
            }
        }
    }
    if connection.registered_at.is_some() {
        unregister(&client, &connection).await;
    }
    if let Some(endpoint) = endpoint.take() {
        let _ = endpoint.send(Err("Trouter encerrou a conexão de sinalização.".into()));
    }
}

async fn connect(
    auth: &AuthService,
    authz_cache: &AuthzRegionCache,
) -> Result<Connection, String> {
    let token = auth
        .access_token(IC3_RESOURCE, IC3_SCOPE)
        .await
        .map_err(|error| format!("token IC3: {}", short(&error.message)))?;
    let host = authz_cache
        .get(auth)
        .await
        .ok()
        .and_then(|snap| snap.calling_trouter_host)
        .filter(|h| is_trouter_host(h))
        .unwrap_or_else(|| DEFAULT_HOST.to_owned());
    let endpoint_id = uuid::Uuid::new_v4().to_string();
    let url = socket_url(&host, &endpoint_id);
    let socket = timeout(CONNECT_TIMEOUT, open_socket(&host, &url))
        .await
        .map_err(|_| "conexão Trouter excedeu 20 segundos".to_owned())?
        .map_err(|error| format!("conexão Trouter: {}", short(&error.to_string())))?;
    Ok(Connection {
        socket,
        token,
        endpoint_id,
        surl: String::new(),
        ready: false,
        registered_at: None,
        last_frame: Instant::now(),
        ack_id: 0,
    })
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

async fn on_frame(
    auth: &AuthService,
    client: &reqwest::Client,
    callbacks: &mpsc::Sender<MeetingCallback>,
    connection: &mut Connection,
    text: &str,
    endpoint: &mut Option<oneshot::Sender<Result<(String, String), String>>>,
) -> bool {
    let Some((kind, data)) = parse_frame(text) else {
        return true;
    };
    match kind {
        '1' => {
            let authenticate = json!({"name":"user.authenticate","args":[{"headers":{
                "X-Ms-Test-User":"False",
                "Authorization":format!("Bearer {}", connection.token),
                "X-MS-Migration":"True"
            }}]});
            send(connection, &format!("5:::{authenticate}")).await;
        }
        '2' => send(connection, "2::").await,
        '5' => {
            let Ok(event) = serde_json::from_str::<Value>(data) else {
                return true;
            };
            if event.get("name").and_then(Value::as_str) == Some("trouter.connected") {
                connection.surl = event
                    .pointer("/args/0/surl")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim_end_matches('/')
                    .to_owned();
                if connection.surl.is_empty() || register(auth, client, connection).await.is_err() {
                    return false;
                }
                connection.ready = true;
                if let Some(endpoint) = endpoint.take() {
                    let _ = endpoint.send(Ok((
                        connection.endpoint_id.clone(),
                        connection.surl.clone(),
                    )));
                }
            }
        }
        '3' => {
            let Ok(request) = serde_json::from_str::<Value>(data) else {
                return true;
            };
            let Some(id) = request.get("id").and_then(Value::as_i64) else {
                return true;
            };
            let raw_url = request
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let path = request_path(raw_url);
            if !path.starts_with(CALLBACK_ROOT) {
                reply(connection, id, "").await;
                return true;
            }
            let body_text = match request.get("body") {
                Some(Value::String(value)) => value.clone(),
                Some(Value::Null) | None => String::new(),
                Some(value) => value.to_string(),
            };
            let headers = request.get("headers").cloned().unwrap_or(Value::Null);
            let body = decode_callback_body(&body_text, &headers).unwrap_or(Value::Null);
            let response = if is_acceptance(&path) {
                acceptance_acknowledgement(&path, &connection.surl).to_string()
            } else {
                String::new()
            };
            reply(connection, id, &response).await;
            let _ = callbacks.send(MeetingCallback { path, body }).await;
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
            "platform":"chrome", "templateKey":"TeamsCDLWebWorker_2.6", "platformUIVersion":UI_VERSION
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
        return Err(format!("registrar HTTP {}", response.status().as_u16()));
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
        .map_err(|_| "registro Trouter falhou".to_owned())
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

async fn send(connection: &mut Connection, frame: &str) {
    let _ = connection.socket.send(Message::Text(frame.into())).await;
}

async fn send_event(connection: &mut Connection, name: &str, args: Value) {
    connection.ack_id = connection.ack_id.saturating_add(1);
    let frame = format!(
        "5:{}+::{}",
        connection.ack_id,
        json!({"name":name,"args":args})
    );
    send(connection, &frame).await;
}

async fn reply(connection: &mut Connection, id: i64, body: &str) {
    let frame = json!({"id":id,"status":200,"headers":{},"body":body});
    send(connection, &format!("3:::{frame}")).await;
}

fn parse_frame(text: &str) -> Option<(char, &str)> {
    let mut parts = text.splitn(4, ':');
    let kind_text = parts.next()?;
    let _id = parts.next()?;
    let _endpoint = parts.next()?;
    let mut chars = kind_text.chars();
    let kind = chars
        .next()
        .filter(|value| value.is_ascii_digit() && chars.next().is_none())?;
    Some((kind, parts.next().unwrap_or("")))
}

fn request_path(url: &str) -> String {
    let Some(rest) = url.strip_prefix("/v4/f/") else {
        return url.to_owned();
    };
    rest.split_once('/')
        .map_or_else(|| url.to_owned(), |(_, path)| path.to_owned())
}

fn path_segments(path: &str) -> Option<Vec<&str>> {
    let rest = path.strip_prefix(CALLBACK_ROOT)?;
    let parts = rest.trim_end_matches('/').split('/').collect::<Vec<_>>();
    (parts.len() == 4).then_some(parts)
}

fn is_acceptance(path: &str) -> bool {
    path_segments(path).is_some_and(|parts| parts[2] == "call" && parts[3] == "acceptance")
}

fn acceptance_acknowledgement(path: &str, surl: &str) -> Value {
    let call_id = path_segments(path)
        .and_then(|parts| parts.first().copied())
        .unwrap_or_default();
    let callbacks = [
        "mediaRenegotiation",
        "transfer",
        "replacement",
        "balanceUpdate",
        "retargetCompletion",
        "controlVideoStreaming",
        "updateMediaDescriptions",
    ];
    let links = callbacks
        .into_iter()
        .map(|name| {
            let tag = &uuid::Uuid::new_v4().simple().to_string()[..8];
            (
                name.to_owned(),
                Value::String(format!(
                    "{}/{CALLBACK_ROOT}{call_id}/{tag}/call/{name}/",
                    surl.trim_end_matches('/')
                )),
            )
        })
        .collect::<serde_json::Map<String, Value>>();
    json!({"callAcceptanceAcknowledgement":{"links":links}})
}

fn decode_callback_body(text: &str, headers: &Value) -> Result<Value, String> {
    let encoding = headers
        .as_object()
        .and_then(|headers| {
            headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("content-encoding"))
                .and_then(|(_, value)| value.as_str())
        })
        .unwrap_or_default();
    if encoding.eq_ignore_ascii_case("gzip") {
        let compressed = STANDARD
            .decode(text.trim())
            .map_err(|error| format!("callback base64: {error}"))?;
        let mut decoded = String::new();
        GzDecoder::new(compressed.as_slice())
            .take(MAX_INFLATED_BYTES)
            .read_to_string(&mut decoded)
            .map_err(|error| format!("callback gzip: {error}"))?;
        return serde_json::from_str(&decoded).map_err(|error| format!("callback JSON: {error}"));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(text).map_err(|error| format!("callback JSON: {error}"))
}

fn socket_url(host: &str, endpoint: &str) -> String {
    let client_info =
        json!({"cv":CLIENT_VERSION,"ua":"TeamsCDL","hr":"","v":UI_VERSION}).to_string();
    let correlation = uuid::Uuid::new_v4().to_string();
    format!(
        "wss://{host}/v4/c?tc={}&timeout=40&epid={endpoint}&ccid=&cor_id={correlation}&con_num={}_0",
        encode_component(&client_info),
        now_ms()
    )
}

const URI_COMPONENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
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
    percent_encoding::utf8_percent_encode(text, URI_COMPONENT).to_string()
}

fn is_trouter_host(host: &str) -> bool {
    host.len() > TROUTER_DOMAIN.len()
        && host.ends_with(TROUTER_DOMAIN)
        && host.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-'
        })
        && !host.starts_with('.')
        && !host.contains("..")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

fn short(value: &str) -> String {
    value.chars().take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::remote::teams_realtime::{
        RealtimeCommand, TrouterCallCallback, command_channel,
    };

    #[tokio::test]
    async fn multiplexed_meeting_realtime_routes_callbacks_acknowledges_acceptance_and_unregisters() {
        let (hub, mut cmd_rx) = command_channel();
        let mut realtime = MeetingRealtime::from_multiplexed_hub(
            hub,
            "ep-shared".into(),
            "https://trouter.example/v4/f/surl".into(),
            "callAgent/call-42/".into(),
        );

        let sender = match cmd_rx.recv().await {
            Some(RealtimeCommand::RegisterCallRoute { prefix, sender }) => {
                assert_eq!(prefix, "callAgent/call-42/");
                sender
            }
            other => panic!("expected RegisterCallRoute, got {other:?}"),
        };

        let (reply_tx, reply_rx) = oneshot::channel();
        sender
            .send(TrouterCallCallback {
                id: 77,
                path: "callAgent/call-42/t1/call/acceptance/".into(),
                surl: "https://trouter.example/v4/f/surl".into(),
                headers: json!({}),
                body: json!({"callAcceptance": {"ok": true}}),
                reply: Some(reply_tx),
            })
            .await
            .unwrap();

        let reply = reply_rx.await.unwrap();
        assert_eq!(reply.status, 200);
        assert!(reply.body.contains("callAcceptanceAcknowledgement"));

        let delivered = realtime.callbacks.recv().await.expect("delivered callback");
        assert_eq!(delivered.path, "callAgent/call-42/t1/call/acceptance/");
        assert_eq!(delivered.body["callAcceptance"]["ok"], Value::Bool(true));

        realtime.close().await;
        match cmd_rx.recv().await {
            Some(RealtimeCommand::UnregisterCallRoute { prefix }) => {
                assert_eq!(prefix, "callAgent/call-42/");
            }
            other => panic!("expected UnregisterCallRoute on close, got {other:?}"),
        }
    }
}
