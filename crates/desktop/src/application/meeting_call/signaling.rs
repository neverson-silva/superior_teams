//! Teams signaling, identity, relay grants, and RTC peer setup.
use super::*;

pub(super) fn resolve_target(
    meeting_data: Option<&Value>,
    join_url: &str,
) -> Result<MeetingTarget, AppError> {
    let mut target = if let Some(parsed) = meeting_protocol::target_from_join_url(join_url) {
        parsed
    } else if let Some(data) = meeting_data
        && data
            .get("_conversationController")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    {
        let thread_id = data
            .get("_threadId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let message_id = data
            .get("_messageId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| thread_id.as_ref().map(|_| "0".to_owned()));
        let tenant_id = data
            .get("_tenantId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let organizer_id = data
            .get("_organizerId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        MeetingTarget {
            thread_id,
            message_id,
            tenant_id,
            organizer_id,
            reply_chain_message_id: None,
            meeting_data: None,
            direct_callee: None,
        }
    } else {
        return Err(AppError::new(
            "meeting_target",
            "O link não identifica um convite de reunião Teams válido.",
        ));
    };
    if let Some(data) = meeting_data
        && let Some(callee) = data.get("_directCallee").and_then(Value::as_str)
    {
        if callee != meeting_protocol::ECHO_TEST_BOT_MRI || target.thread_id.is_none() {
            return Err(AppError::new(
                "meeting_target",
                "O destino de chamada direta não é permitido.",
            ));
        }
        target.direct_callee = Some(callee.to_owned());
    }
    if let Some(data) = meeting_data
        && let Some(invitation) = target.meeting_data.as_mut()
    {
        for key in ["meetingCode", "passcode"] {
            if let Some(value) = data.get(key).filter(|value| !value.is_null()) {
                let text = value
                    .as_str()
                    .filter(|text| text.len() <= 128 && !text.chars().any(char::is_control))
                    .ok_or_else(|| {
                        AppError::new(
                            "meeting_target",
                            "Os dados de ingresso da reunião são inválidos.",
                        )
                    })?;
                invitation[key] = json!(text);
            }
        }
    }
    Ok(target)
}

pub(crate) async fn load_identity(
    auth: &AuthService,
    client: &reqwest::Client,
) -> Result<GraphIdentity, AppError> {
    let token = auth
        .access_token(GRAPH_RESOURCE, GRAPH_SCOPE)
        .await
        .map_err(|error| AppError::new("meeting_identity", error.message))?;
    let response = client
        .get(GRAPH_PROFILE)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|error| AppError::new("meeting_identity", format!("Microsoft Graph: {error}")))?;
    if !response.status().is_success() {
        return Err(AppError::new(
            "meeting_identity",
            format!(
                "Microsoft Graph respondeu HTTP {} ao buscar a identidade da chamada.",
                response.status().as_u16()
            ),
        ));
    }
    let identity: GraphIdentity = response.json().await.map_err(|error| {
        AppError::new(
            "meeting_identity",
            format!("Resposta de identidade inválida: {error}"),
        )
    })?;
    if identity.id.trim().is_empty() || identity.display_name.trim().is_empty() {
        return Err(AppError::new(
            "meeting_identity",
            "O perfil Microsoft não retornou o identificador e o nome necessários à chamada.",
        ));
    }
    Ok(identity)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GraphIdentity {
    pub(crate) id: String,
    pub(crate) display_name: String,
}

/// Extracts the current user's calling identity from the in-memory profile
/// store (`AppBackend::profile_json`) so meeting join/prejoin/incoming calls
/// avoid redundant Microsoft Graph `/me` requests.
pub(crate) fn identity_from_profile_json(profile_json: &str) -> Option<GraphIdentity> {
    let value: serde_json::Value = serde_json::from_str(profile_json).ok()?;
    let id = value
        .get("id")
        .or_else(|| value.get("userId"))
        .and_then(serde_json::Value::as_str)?
        .trim();
    let display_name = value
        .get("displayName")
        .or_else(|| value.get("display_name"))
        .and_then(serde_json::Value::as_str)?
        .trim();
    if id.is_empty() || display_name.is_empty() {
        return None;
    }
    Some(GraphIdentity {
        id: id.to_owned(),
        display_name: display_name.to_owned(),
    })
}

pub(super) async fn open_rtc_peer(
    auth: &AuthService,
    generation: u64,
    operation: &str,
) -> Result<RtcPeer, AppError> {
    let mut relay = trace_meeting_phase(
        generation,
        operation,
        "turn_credentials",
        fetch_relay_grant(auth),
    )
    .await?;
    relay.server = trace_meeting_phase(generation, operation, "turn_discovery", async {
        timeout(
            Duration::from_secs(8),
            crate::infrastructure::remote::meeting_rtc::resolve_relay_server(
                relay.server,
                generation,
                operation,
            ),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_relay_timeout",
                "A descoberta do relay Teams excedeu 8 segundos.",
            )
        })?
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))
    })
    .await?;
    trace_meeting_phase(generation, operation, "rtc_peer_setup", async {
        let route = UdpSocket::bind("0.0.0.0:0")
            .await
            .map_err(|error| AppError::new("meeting_relay", error.to_string()))?;
        route
            .connect(relay.server)
            .await
            .map_err(|error| AppError::new("meeting_relay", error.to_string()))?;
        let mut local = route
            .local_addr()
            .map_err(|error| AppError::new("meeting_relay", error.to_string()))?;
        local.set_port(0);
        drop(route);
        timeout(
            Duration::from_secs(15),
            RtcPeer::bind_relay(local, relay, generation, operation),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_relay_timeout",
                "A alocação TURN do Teams excedeu 15 segundos.",
            )
        })?
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))
    })
    .await
}

#[derive(Deserialize)]
struct RelayGrantResponse {
    tokens: Vec<RelayCredential>,
}

#[derive(Deserialize)]
struct RelayCredential {
    realm: String,
    username: String,
    password: String,
}

pub(super) async fn fetch_relay_grant(auth: &AuthService) -> Result<TurnGrant, AppError> {
    let token = auth
        .access_token(IC3_RESOURCE, IC3_SCOPE)
        .await
        .map_err(|error| AppError::new("meeting_relay_auth", error.message))?;
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))?
        .get("https://teams.microsoft.com/trap/tokens")
        .bearer_auth(token)
        .header("api-version", "2")
        .header("X-MS-Migration", "True")
        .header("Accept", "application/json, text/javascript")
        .send()
        .await
        .map_err(|error| AppError::new("meeting_relay", format!("Teams TURN: {error}")))?;
    if !response.status().is_success() {
        return Err(AppError::new(
            "meeting_relay",
            format!("Teams TURN respondeu HTTP {}.", response.status().as_u16()),
        ));
    }
    let response: RelayGrantResponse = response.json().await.map_err(|error| {
        AppError::new("meeting_relay", format!("Resposta TURN inválida: {error}"))
    })?;
    let mut media_tokens = response
        .tokens
        .into_iter()
        .filter(|token| token.realm.trim_matches('"') == "rtcmedia");
    let credentials = media_tokens.next().ok_or_else(|| {
        AppError::new(
            "meeting_relay",
            "Teams TURN não retornou credenciais de mídia.",
        )
    })?;
    if media_tokens.next().is_some()
        || [&credentials.username, &credentials.password]
            .iter()
            .any(|text| {
                text.is_empty()
                    || text.len() > 2048
                    || !text.bytes().all(|byte| byte.is_ascii_graphic())
            })
    {
        return Err(AppError::new(
            "meeting_relay",
            "Teams TURN retornou credenciais de mídia inválidas.",
        ));
    }
    let server = lookup_host((DEFAULT_RELAY_HOST, 3478))
        .await
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| AppError::new("meeting_relay", "O relay Teams não tem endereço IPv4."))?;
    Ok(TurnGrant {
        server,
        username: credentials.username,
        password: credentials.password,
    })
}

pub(super) fn protocol_error(error: meeting_protocol::MeetingProtocolError) -> AppError {
    AppError::new("meeting_protocol", error.to_string())
}

pub(super) async fn trace_meeting_phase<T, F>(
    generation: u64,
    operation: &str,
    phase: &str,
    future: F,
) -> Result<T, AppError>
where
    F: Future<Output = Result<T, AppError>>,
{
    let started = StdInstant::now();
    let result = future.await;
    let elapsed_us = started.elapsed().as_micros();
    match &result {
        Ok(_) => crate::startup_trace::meeting_event(
            "meeting_phase",
            generation,
            operation,
            &format!("phase={phase} elapsed_us={elapsed_us} outcome=ok"),
        ),
        Err(error) => crate::startup_trace::meeting_event(
            "meeting_phase",
            generation,
            operation,
            &format!(
                "phase={phase} elapsed_us={elapsed_us} outcome=error error_code={}",
                error.code
            ),
        ),
    }
    result
}

pub(super) fn callback_kind(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("callAgent/")?;
    let parts = rest.trim_end_matches('/').split('/').collect::<Vec<_>>();
    (parts.len() == 4).then(|| (parts[2], parts[3]))
}

pub(super) struct TeamsSignalingClient {
    auth: AuthService,
    http: reqwest::Client,
    recorder_http: reqwest::Client,
    chain_id: String,
    trace: Option<(u64, String)>,
    request_sequence: AtomicU64,
}

impl TeamsSignalingClient {
    pub(super) fn new(auth: AuthService) -> Self {
        let recorder_http = reqwest::Client::builder()
            .timeout(Duration::from_secs(25))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            auth,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(25))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            recorder_http,
            chain_id: uuid::Uuid::new_v4().to_string(),
            trace: None,
            request_sequence: AtomicU64::new(1),
        }
    }

    pub(super) fn with_trace(auth: AuthService, generation: u64, operation: String) -> Self {
        let mut client = Self::new(auth);
        client.trace = Some((generation, operation));
        client
    }

    pub(super) fn trace_phase(
        &self,
        phase: &str,
        started: StdInstant,
        outcome: &str,
        error_code: &str,
    ) {
        if let Some((generation, operation)) = &self.trace {
            crate::startup_trace::meeting_event(
                "meeting_phase",
                *generation,
                operation,
                &format!(
                    "phase={phase} elapsed_us={} outcome={outcome} error_code={error_code}",
                    started.elapsed().as_micros()
                ),
            );
        }
    }

    pub(super) fn trace_http_request(
        &self,
        request: u64,
        endpoint: &str,
        attempt: u8,
        status: Option<u16>,
        started: StdInstant,
        outcome: &str,
    ) {
        if let Some((generation, operation)) = &self.trace {
            crate::startup_trace::meeting_event(
                "meeting_signaling_http",
                *generation,
                operation,
                &format!(
                    "request={request} endpoint={endpoint} attempt={attempt} status={} elapsed_us={} outcome={outcome}",
                    status.map_or_else(|| "none".to_owned(), |status| status.to_string()),
                    started.elapsed().as_micros()
                ),
            );
        }
    }

    pub(super) fn trace_call_leg_delete_failure(
        &self,
        attempt: u8,
        status: Option<u16>,
        started: StdInstant,
        outcome: &str,
    ) {
        let generation = self
            .trace
            .as_ref()
            .map_or_else(crate::startup_trace::generation, |(generation, _)| {
                *generation
            });
        crate::startup_trace::meeting_event(
            "meeting_signaling_http",
            generation,
            "meeting-call",
            &format!(
                "endpoint=meeting_call_leg attempt={attempt} status={} elapsed_us={} outcome={outcome}",
                status.map_or_else(|| "none".to_owned(), |status| status.to_string()),
                started.elapsed().as_micros()
            ),
        );
    }

    pub(super) async fn post_json(&self, url: &str, body: Value) -> Result<Value, AppError> {
        self.send_json(reqwest::Method::POST, url, body).await
    }

    pub(super) async fn put_json(&self, url: &str, body: Value) -> Result<Value, AppError> {
        self.send_json(reqwest::Method::PUT, url, body).await
    }

    pub(super) async fn post_recorder_json(
        &self,
        url: &str,
        mut body: Value,
        authz_cache: &crate::infrastructure::remote::teams::AuthzRegionCache,
    ) -> Result<u16, AppError> {
        let routed = routed_url(url)?;
        let authz = authz_cache
            .get(&self.auth)
            .await
            .map_err(|error| AppError::new("meeting_recorder_authz", error))?;
        let mut token = self
            .auth
            .access_token(
                crate::infrastructure::remote::teams::recorder_resource(),
                crate::infrastructure::remote::teams::recorder_scope(),
            )
            .await
            .map_err(|error| AppError::new("meeting_recorder_auth", error.message))?;
        if body
            .pointer("/participantInvitationData/botData/initiatorUserToken")
            .and_then(Value::as_str)
            == Some("@@recorder-token@@")
        {
            body["participantInvitationData"]["botData"]["initiatorUserToken"] = json!(token);
        }
        if body.get("action").is_some() {
            body["participantSkypeToken"] = json!(authz.skype_token);
        }
        for attempt in 0..2 {
            let response = self
                .recorder_http
                .post(&routed)
                .bearer_auth(&token)
                .header("X-Skypetoken", &authz.skype_token)
                .header("requestid", uuid::Uuid::new_v4().to_string())
                .header("x-microsoft-skype-chain-id", &self.chain_id)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .json(&body)
                .send()
                .await
                .map_err(|error| AppError::new("meeting_recorder_network", error.to_string()))?;
            let status = response.status();
            if status.as_u16() == 401 && attempt == 0 {
                token = self
                    .auth
                    .refresh_access_token(
                        crate::infrastructure::remote::teams::recorder_resource(),
                        crate::infrastructure::remote::teams::recorder_scope(),
                    )
                    .await
                    .map_err(|error| AppError::new("meeting_recorder_auth", error.message))?;
                if body
                    .pointer("/participantInvitationData/botData/initiatorUserToken")
                    .is_some()
                {
                    body["participantInvitationData"]["botData"]["initiatorUserToken"] =
                        json!(token);
                }
                continue;
            }
            if !status.is_success() {
                return Err(AppError::new(
                    "meeting_recorder_request",
                    format!("O serviço de gravação respondeu HTTP {}.", status.as_u16()),
                ));
            }
            return Ok(status.as_u16());
        }
        Err(AppError::new(
            "meeting_recorder_auth",
            "O serviço de gravação recusou a autenticação.",
        ))
    }

    pub(super) async fn send_json(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Value,
    ) -> Result<Value, AppError> {
        let routed = routed_url(url)?;
        let request = self.request_sequence.fetch_add(1, Ordering::Relaxed);
        let endpoint = if url == EP_CONV {
            "epconv"
        } else {
            "meeting_controller"
        };
        let token_started = StdInstant::now();
        let mut token = match self.auth.access_token(IC3_RESOURCE, IC3_SCOPE).await {
            Ok(token) => {
                self.trace_phase("signaling_access_token", token_started, "ok", "none");
                token
            }
            Err(error) => {
                self.trace_phase(
                    "signaling_access_token",
                    token_started,
                    "error",
                    "meeting_signaling_auth",
                );
                return Err(AppError::new("meeting_signaling_auth", error.message));
            }
        };
        for attempt in 0..2 {
            let started = StdInstant::now();
            let response = match self
                .http
                .request(method.clone(), &routed)
                .bearer_auth(&token)
                .header("X-Microsoft-Skype-Chain-ID", &self.chain_id)
                .header("X-Microsoft-Skype-Message-ID", uuid::Uuid::new_v4().to_string())
                .header("X-Microsoft-Skype-Client", "SkypeSpaces/1415/26091712213/os=windows; osVer=NT 10.0; deviceType=computer; browser=chrome; browserVer=155.0.0.0/TsCallingVersion=2026.36.01.5/Ovb=97a9cc3f0dd74681da27f28dfcebcf05da30ef6e")
                .header("MS-Teams-Region", "de")
                .header("MS-Teams-Partition", "de01")
                .header("MS-Teams-Ring", "general")
                .header("X-MS-Migration", "True")
                .header("content-type", "application/json")
                .json(&body)
                .send()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    self.trace_http_request(
                        request,
                        endpoint,
                        attempt as u8,
                        None,
                        started,
                        "transport_error",
                    );
                    return Err(AppError::new("meeting_signaling", error.to_string()));
                }
            };
            let status = response.status();
            if status.as_u16() == 401 && attempt == 0 {
                self.trace_http_request(
                    request,
                    endpoint,
                    attempt as u8,
                    Some(status.as_u16()),
                    started,
                    "refresh_token",
                );
                let refresh_started = StdInstant::now();
                token = match self
                    .auth
                    .refresh_access_token(IC3_RESOURCE, IC3_SCOPE)
                    .await
                {
                    Ok(token) => {
                        self.trace_phase("signaling_refresh_token", refresh_started, "ok", "none");
                        token
                    }
                    Err(error) => {
                        self.trace_phase(
                            "signaling_refresh_token",
                            refresh_started,
                            "error",
                            "meeting_signaling_auth",
                        );
                        return Err(AppError::new("meeting_signaling_auth", error.message));
                    }
                };
                continue;
            }
            let text = match response.text().await {
                Ok(text) => text,
                Err(error) => {
                    self.trace_http_request(
                        request,
                        endpoint,
                        attempt as u8,
                        Some(status.as_u16()),
                        started,
                        "body_error",
                    );
                    return Err(AppError::new("meeting_signaling", error.to_string()));
                }
            };
            if !status.is_success() {
                self.trace_http_request(
                    request,
                    endpoint,
                    attempt as u8,
                    Some(status.as_u16()),
                    started,
                    "http_error",
                );
                let excerpt = text.chars().take(240).collect::<String>();
                return Err(AppError::new(
                    "meeting_signaling",
                    format!("Teams respondeu HTTP {}: {}", status.as_u16(), excerpt),
                ));
            }
            if text.trim().is_empty() {
                self.trace_http_request(
                    request,
                    endpoint,
                    attempt as u8,
                    Some(status.as_u16()),
                    started,
                    "ok_empty_body",
                );
                return Ok(Value::Null);
            }
            return match serde_json::from_str(&text) {
                Ok(value) => {
                    self.trace_http_request(
                        request,
                        endpoint,
                        attempt as u8,
                        Some(status.as_u16()),
                        started,
                        "ok",
                    );
                    Ok(value)
                }
                Err(error) => {
                    self.trace_http_request(
                        request,
                        endpoint,
                        attempt as u8,
                        Some(status.as_u16()),
                        started,
                        "invalid_json",
                    );
                    Err(AppError::new(
                        "meeting_signaling_response",
                        format!("Resposta Teams inválida: {error}"),
                    ))
                }
            };
        }
        Err(AppError::new(
            "meeting_signaling_auth",
            "Teams recusou a autorização da sinalização.",
        ))
    }

    pub(super) async fn delete_json(&self, url: &str, body: Value) -> Result<Value, AppError> {
        let routed = routed_url(url)?;
        let request = self.request_sequence.fetch_add(1, Ordering::Relaxed);
        let mut token = self
            .auth
            .access_token(IC3_RESOURCE, IC3_SCOPE)
            .await
            .map_err(|error| AppError::new("meeting_signaling_auth", error.message))?;
        let mut auth_retry_used = false;
        let mut transient_retry_used = false;
        let mut attempt = 0_u8;
        loop {
            let started = StdInstant::now();
            let response = self
                .http
                .delete(&routed)
                .bearer_auth(&token)
                .header("X-Microsoft-Skype-Chain-ID", &self.chain_id)
                .header("X-Microsoft-Skype-Message-ID", uuid::Uuid::new_v4().to_string())
                .header("X-Microsoft-Skype-Client", "SkypeSpaces/1415/26091712213/os=windows; osVer=NT 10.0; deviceType=computer; browser=chrome; browserVer=155.0.0.0/TsCallingVersion=2026.36.01.5/Ovb=97a9cc3f0dd74681da27f28dfcebcf05da30ef6e")
                .header("MS-Teams-Region", "de")
                .header("MS-Teams-Partition", "de01")
                .header("MS-Teams-Ring", "general")
                .header("X-MS-Migration", "True")
                .header("content-type", "application/json")
                .json(&body)
                .send()
                .await;
            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    let error_class = if error.is_timeout() {
                        "transport_timeout"
                    } else if error.is_connect() {
                        "transport_connect"
                    } else {
                        "transport_error"
                    };
                    self.trace_call_leg_delete_failure(
                        attempt,
                        None,
                        started,
                        if transient_retry_used {
                            error_class
                        } else {
                            match error_class {
                                "transport_timeout" => "transport_timeout_retry",
                                "transport_connect" => "transport_connect_retry",
                                _ => "transport_retry",
                            }
                        },
                    );
                    if !transient_retry_used {
                        transient_retry_used = true;
                        attempt = attempt.saturating_add(1);
                        continue;
                    }
                    return Err(AppError::new("meeting_signaling", error.to_string()));
                }
            };
            let status = response.status();
            if status.as_u16() == 401 && !auth_retry_used {
                self.trace_http_request(
                    request,
                    "meeting_call_leg",
                    attempt,
                    Some(status.as_u16()),
                    started,
                    "refresh_token",
                );
                token = self
                    .auth
                    .refresh_access_token(IC3_RESOURCE, IC3_SCOPE)
                    .await
                    .map_err(|error| AppError::new("meeting_signaling_auth", error.message))?;
                auth_retry_used = true;
                attempt = attempt.saturating_add(1);
                continue;
            }
            if status.is_server_error() && !transient_retry_used {
                self.trace_call_leg_delete_failure(
                    attempt,
                    Some(status.as_u16()),
                    started,
                    "server_error_retry",
                );
                transient_retry_used = true;
                attempt = attempt.saturating_add(1);
                continue;
            }
            let text = match response.text().await {
                Ok(text) => text,
                Err(error) => {
                    self.trace_call_leg_delete_failure(
                        attempt,
                        Some(status.as_u16()),
                        started,
                        "response_body_error",
                    );
                    return Err(AppError::new("meeting_signaling", error.to_string()));
                }
            };
            if !status.is_success() {
                self.trace_call_leg_delete_failure(
                    attempt,
                    Some(status.as_u16()),
                    started,
                    if status.is_server_error() {
                        "server_error"
                    } else {
                        "http_error"
                    },
                );
                let excerpt = text.chars().take(240).collect::<String>();
                return Err(AppError::new(
                    "meeting_signaling",
                    format!("Teams respondeu HTTP {}: {}", status.as_u16(), excerpt),
                ));
            }
            if text.trim().is_empty() {
                self.trace_http_request(
                    request,
                    "meeting_call_leg",
                    attempt,
                    Some(status.as_u16()),
                    started,
                    "ok_empty_body",
                );
                return Ok(Value::Null);
            }
            return serde_json::from_str(&text).map_err(|error| {
                self.trace_call_leg_delete_failure(
                    attempt,
                    Some(status.as_u16()),
                    started,
                    "invalid_json",
                );
                AppError::new(
                    "meeting_signaling_response",
                    format!("Resposta Teams inválida: {error}"),
                )
            });
        }
    }
}

pub(super) fn routed_url(url: &str) -> Result<String, AppError> {
    let parsed = url::Url::parse(url).map_err(|_| {
        AppError::new(
            "meeting_signaling_url",
            "O endpoint de sinalização Teams é inválido.",
        )
    })?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::new(
            "meeting_signaling_url",
            "O endpoint de sinalização Teams não é HTTPS válido.",
        ));
    }
    let host = parsed.host_str().ok_or_else(|| {
        AppError::new(
            "meeting_signaling_url",
            "O endpoint de sinalização não tem host.",
        )
    })?;
    if host == "teams.microsoft.com" || host.ends_with(".teams.microsoft.com") {
        return Ok(parsed.to_string());
    }
    if host.len() > ".skype.com".len()
        && host.ends_with(".skype.com")
        && host.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-'
        })
        && !host.contains("..")
    {
        let query = parsed
            .query()
            .map_or_else(String::new, |query| format!("?{query}"));
        return Ok(format!("{FLIGHTPROXY_EP}/{host}{}{query}", parsed.path()));
    }
    Err(AppError::new(
        "meeting_signaling_url",
        format!("Endpoint Teams recusado por segurança: {host}"),
    ))
}
