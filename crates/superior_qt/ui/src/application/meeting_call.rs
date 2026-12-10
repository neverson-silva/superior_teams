//! Teams call-session orchestration for the native Qt application.
//!
//! This module owns live-call signaling and the `rtc` transport. Device
//! capture, encoding and playback are separate ports and are attached to this
//! session through the media track boundary.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::SocketAddr,
    sync::{Arc, Mutex, mpsc::{SyncSender, TrySendError, sync_channel}},
    thread,
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    net::{UdpSocket, lookup_host},
    sync::{mpsc, Notify},
    time::{Instant, sleep_until, timeout},
};

use crate::{
    auth::AuthService,
    errors::AppError,
    infrastructure::remote::{
        h264_decoder::H264Decoder,
        meeting_protocol::{self, CallbackLinks, Conversation, MeetingParticipant, MeetingTarget},
        meeting_realtime::{MeetingCallback, MeetingRealtime},
        meeting_rtc::{Codec, ConnectionState, H264Track, RtcPeer, TurnGrant},
        meeting_sdp::{OfferPlan, SignaledOffer, to_browser_answer, to_teams_offer},
        native_screen_decoder::{NativeScreenDecoder, parameter_sets_from_annex_b},
    },
};

const GRAPH_PROFILE: &str = "https://graph.microsoft.com/v1.0/me?$select=id,displayName";
const GRAPH_RESOURCE: &str = "https://graph.microsoft.com";
const GRAPH_SCOPE: &str = "User.Read";
const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";
const EP_CONV: &str = "https://api-emea.flightproxy.teams.microsoft.com/api/v2/epconv";
const FLIGHTPROXY_EP: &str = "https://api.flightproxy.teams.microsoft.com/api/v2/ep";
const DEFAULT_RELAY_HOST: &str = "gateway-eu.az.relay.teams.cloud.microsoft";
const JOIN_TIMEOUT: Duration = Duration::from_secs(60);
const KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(8);
const END_CALL_TIMEOUT: Duration = Duration::from_secs(5);
const SCREEN_DECODER_QUEUE_DEPTH: usize = 1;
const MAX_SCREEN_DECODERS: usize = 4;

struct ScreenDecoderWorker {
    sender: SyncSender<ScreenAccessUnit>,
    thread: thread::JoinHandle<()>,
}

struct ScreenAccessUnit {
    annex_b: Bytes,
    rtp_timestamp: u32,
}

unsafe extern "C" {
    fn superior_teams_submit_screen_i420(
        pixels: *mut u8,
        length: usize,
        width: i32,
        height: i32,
        release: extern "C" fn(*mut u8, usize),
    );
}

extern "C" fn superior_teams_release_screen_buffer(pixels: *mut u8, length: usize) {
    if !pixels.is_null() {
        let buffer = std::ptr::slice_from_raw_parts_mut(pixels, length);
        // SAFETY: the bridge only calls this once for the boxed slice whose
        // ownership was transferred by screen_decoder_worker.
        unsafe { drop(Box::from_raw(buffer)) };
    }
}

#[derive(Debug)]
pub enum MeetingCallCommand {
    Leave,
    SetMicrophone(bool),
}

#[derive(Debug, Clone)]
pub struct MeetingCallUpdate {
    pub kind: String,
    pub data: Value,
}

/// Bounded live update transport. Once the queue fills, only the newest
/// snapshot for each update kind is retained, which is correct for state,
/// roster, network, and media snapshots and places a hard bound on bursts.
#[derive(Clone)]
pub struct MeetingCallUpdateSender {
    sender: mpsc::Sender<MeetingCallUpdate>,
    overflow: Arc<Mutex<HashMap<String, MeetingCallUpdate>>>,
    overflow_ready: Arc<Notify>,
}

pub struct MeetingCallUpdateReceiver {
    receiver: mpsc::Receiver<MeetingCallUpdate>,
    overflow: Arc<Mutex<HashMap<String, MeetingCallUpdate>>>,
    overflow_ready: Arc<Notify>,
    ready: VecDeque<MeetingCallUpdate>,
}

pub fn meeting_call_update_channel(
    capacity: usize,
) -> (MeetingCallUpdateSender, MeetingCallUpdateReceiver) {
    let (sender, receiver) = mpsc::channel(capacity.max(1));
    let overflow = Arc::new(Mutex::new(HashMap::new()));
    let overflow_ready = Arc::new(Notify::new());
    (
        MeetingCallUpdateSender { sender, overflow: overflow.clone(), overflow_ready: overflow_ready.clone() },
        MeetingCallUpdateReceiver { receiver, overflow, overflow_ready, ready: VecDeque::new() },
    )
}

impl MeetingCallUpdateSender {
    pub fn send(&self, update: MeetingCallUpdate) -> Result<(), MeetingCallUpdate> {
        match self.sender.try_send(update) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(update)) => {
                if let Ok(mut overflow) = self.overflow.lock() {
                    overflow.insert(update.kind.clone(), update);
                    self.overflow_ready.notify_one();
                    Ok(())
                } else {
                    Err(update)
                }
            }
            Err(mpsc::error::TrySendError::Closed(update)) => Err(update),
        }
    }
}

impl MeetingCallUpdateReceiver {
    pub async fn recv(&mut self) -> Option<MeetingCallUpdate> {
        loop {
            if let Some(update) = self.ready.pop_front() {
                return Some(update);
            }

            let mut latest_by_kind = HashMap::new();
            while let Ok(update) = self.receiver.try_recv() {
                latest_by_kind.insert(update.kind.clone(), update);
            }
            if let Ok(mut overflow) = self.overflow.lock() {
                for (kind, update) in overflow.drain() {
                    latest_by_kind.insert(kind, update);
                }
            }
            self.ready.extend(latest_by_kind.into_values());
            if let Some(update) = self.ready.pop_front() {
                return Some(update);
            }

            tokio::select! {
                update = self.receiver.recv() => match update {
                    Some(update) => self.ready.push_back(update),
                    None => return None,
                },
                _ = self.overflow_ready.notified() => {}
            }
        }
    }
}

pub struct MeetingCall {
    auth: AuthService,
    realtime: MeetingRealtime,
    participant: MeetingParticipant,
    callbacks: CallbackLinks,
    conversation: Conversation,
    roster: Value,
    peer: Option<RtcPeer>,
    offer: Option<SignaledOffer>,
    browser_offer: String,
    remote_h264_parameter_sets: Vec<u8>,
    call_leg: Option<String>,
    keep_alive_deadline: Option<Instant>,
    keep_alive_period: Duration,
    join_deadline: Option<Instant>,
    microphone_enabled: bool,
    endpoint_state_sequence: u32,
    ended: bool,
}

impl MeetingCall {
    pub async fn join(
        auth: AuthService,
        join_url: &str,
        meeting_data: Option<Value>,
        audio_mode: &str,
        camera_enabled: bool,
        microphone_enabled: bool,
    ) -> Result<Self, AppError> {
        if audio_mode != "computer" && audio_mode != "none" {
            return Err(AppError::new(
                "meeting_audio_mode_unavailable",
                "O modo de áudio selecionado não está disponível.",
            ));
        }
        if join_url.trim().is_empty() {
            return Err(AppError::new(
                "meeting_url",
                "O link da reunião não está disponível.",
            ));
        }

        let mut realtime = MeetingRealtime::open(auth.clone()).await?;
        let graph_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(25))
            .build()
            .map_err(|error| AppError::new("meeting_http", error.to_string()))?;
        let identity = load_identity(&auth, &graph_client).await?;
        let participant = MeetingParticipant {
            mri: format!("8:orgid:{}", identity.id),
            display_name: identity.display_name,
            endpoint_id: realtime.endpoint_id.clone(),
            participant_id: uuid::Uuid::new_v4().to_string(),
            language_id: "en-gb".into(),
        };
        let call_id = uuid::Uuid::new_v4().to_string();
        let callbacks = CallbackLinks::new(&realtime.surl, &call_id);
        let client = TeamsSignalingClient::new(auth.clone());

        let mut target = resolve_target(
            &client,
            &participant,
            &callbacks,
            meeting_data.as_ref(),
            join_url,
        )
        .await?;
        if target.meeting_data.is_none() {
            target.meeting_data = meeting_data.clone();
        }

        let mut conversation = client
            .post_json(
                EP_CONV,
                meeting_protocol::subscribe_body(&participant, &callbacks, &target),
            )
            .await
            .and_then(|body| meeting_protocol::conversation_from(&body).map_err(protocol_error))?;

        let mut peer = open_rtc_peer(&auth).await?;
        let _audio_track = peer
            .add_track("main-audio", "audio", Codec::Opus)
            .map_err(|error| AppError::new("meeting_audio_track", error.to_string()))?;
        let _camera_track = H264Track::attach(&mut peer, "main-video", "camera")
            .map_err(|error| AppError::new("meeting_camera_track", error.to_string()))?;
        for _ in 2..=10 {
            peer.add_video_receiver()
                .map_err(|error| AppError::new("meeting_video_receiver", error.to_string()))?;
        }
        let _screen_track = H264Track::attach(&mut peer, "applicationsharing-video", "screen")
            .map_err(|error| AppError::new("meeting_share_track", error.to_string()))?;
        let _channel = peer
            .create_channel("main-channel")
            .map_err(|error| AppError::new("meeting_data_channel", error.to_string()))?;

        let browser_offer = peer
            .create_offer()
            .map_err(|error| AppError::new("meeting_offer", error.to_string()))?;
        let plan = OfferPlan {
            screen_share_mids: vec!["11".into()],
            gallery_mids: (2..=10).map(|mid| mid.to_string()).collect(),
            fold_groups: vec![(2..=10).map(|mid| mid.to_string()).collect()],
        };
        let offer = to_teams_offer(&browser_offer, &plan, &mut || {
            (uuid::Uuid::new_v4().as_u128() >> 96) as u32
        })
        .map_err(|error| AppError::new("meeting_offer", error.to_string()))?;
        let media_leg = uuid::Uuid::new_v4().to_string();
        let modalities = if camera_enabled {
            vec!["Audio".to_owned(), "Video".to_owned()]
        } else {
            // Keep the negotiated video lines available for incoming gallery
            // streams even with the local camera disabled.
            vec!["Audio".to_owned(), "Video".to_owned()]
        };
        let join_response = client
            .post_json(
                &conversation.controller,
                meeting_protocol::join_body(
                    &participant,
                    &callbacks,
                    &target,
                    &offer.sdp,
                    &media_leg,
                    &modalities,
                ),
            )
            .await?;
        if let Ok(joined) = meeting_protocol::conversation_from(&join_response) {
            let mut links = conversation.links.clone();
            links.extend(joined.links);
            conversation = Conversation {
                controller: joined.controller,
                links,
                chat_thread: joined.chat_thread.or(conversation.chat_thread),
                roster: joined.roster.or(conversation.roster),
            };
        }

        // These controls are reflected in the negotiated tracks. The Qt
        // capture/codec workers attach to the same tracks in the media adapter.
        let microphone_enabled = microphone_enabled && audio_mode == "computer";
        let _initial_camera_enabled = camera_enabled;
        let roster = conversation
            .roster
            .clone()
            .unwrap_or_else(|| json!({"participants": {}}));

        Ok(Self {
            auth,
            realtime,
            participant,
            callbacks,
            conversation,
            roster,
            peer: Some(peer),
            offer: Some(offer),
            browser_offer,
            remote_h264_parameter_sets: Vec::new(),
            call_leg: None,
            keep_alive_deadline: None,
            keep_alive_period: Duration::from_secs(2700),
            join_deadline: Some(Instant::now() + JOIN_TIMEOUT),
            microphone_enabled,
            endpoint_state_sequence: 0,
            ended: false,
        })
    }

    pub fn initial_roster(&self) -> Option<Value> {
        Some(self.roster.clone())
    }

    /// Owns the live event pump until Teams ends the call or the user leaves.
    pub async fn run(
        mut self,
        mut commands: mpsc::UnboundedReceiver<MeetingCallCommand>,
        updates: MeetingCallUpdateSender,
    ) -> Result<(), AppError> {
        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":"connecting"}),
        });
        if let Some(roster) = self.initial_roster() {
            let _ = updates.send(MeetingCallUpdate {
                kind: "roster".into(),
                data: roster,
            });
        }
        let mut screen_decoders: HashMap<u32, ScreenDecoderWorker> = HashMap::new();
        let mut screen_track_sources: HashMap<String, u32> = HashMap::new();
        let mut screen_tracks: HashSet<String> = HashSet::new();
        let loop_result = async {
            let mut screen_source_ids = screen_sources_from_roster(&self.roster);
            loop {
            let call_leg_due = self.keep_alive_deadline.unwrap_or_else(Instant::now);
            let join_due = self.join_deadline.unwrap_or_else(Instant::now);
            tokio::select! {
                command = commands.recv() => match command {
                    Some(MeetingCallCommand::Leave) | None => break,
                    Some(MeetingCallCommand::SetMicrophone(enabled)) => {
                        if let Err(error) = self.set_microphone(enabled).await {
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":error.code}),
                            });
                        } else {
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "mediaState".into(),
                                data: json!({"microphoneEnabled":self.microphone_enabled}),
                            });
                        }
                    }
                },
                transport = async { self.peer.as_mut().expect("live RTC peer").next_event().await } => {
                    let transport = transport.map_err(|error| AppError::new("meeting_transport", error.to_string()))?;
                    match transport {
                        crate::infrastructure::remote::meeting_rtc::Event::Connection(state) => {
                            let (value, terminal) = match state {
                                ConnectionState::Connecting => ("connecting", false),
                                ConnectionState::Connected => ("connected", false),
                                ConnectionState::Disconnected => ("reconnecting", false),
                                ConnectionState::Failed => ("failed", true),
                                ConnectionState::Closed => ("ended", true),
                            };
                            if state == ConnectionState::Connected {
                                self.join_deadline = None;
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "state".into(),
                                data: json!({"value":value}),
                            });
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "network".into(),
                                // No quality metric is substituted: this rtc
                                // build exposes connection state, but no
                                // verified RTT/loss statistics API yet.
                                data: json!({"connectionState":value,"rttMs":null,"packetLoss":null,"bitrateKbps":null}),
                            });
                            if terminal { break; }
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::VideoAccessUnit { track_id, source_id, timestamp, annex_b }
                        | crate::infrastructure::remote::meeting_rtc::Event::ScreenShareAccessUnit { track_id, source_id, timestamp, annex_b } => {
                            // The roster's published mediaStreams sourceId is
                            // the authoritative Teams signal for screen share.
                            // The SDP track label is only a useful fallback.
                            let is_screen = screen_source_ids.contains(&source_id)
                                || screen_tracks.contains(&track_id);
                            if !is_screen {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "remoteVideoPacket".into(),
                                    data: json!({"trackId":track_id,"sourceId":source_id,"byteCount":annex_b.len()}),
                                });
                                continue;
                            }
                            screen_track_sources.insert(track_id.clone(), source_id);
                            if !screen_decoders.contains_key(&source_id)
                                && screen_decoders.len() >= MAX_SCREEN_DECODERS
                            {
                                continue;
                            }
                            let worker = match screen_decoders.entry(source_id) {
                                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                                std::collections::hash_map::Entry::Vacant(entry) => {
                                    let (sender, receiver) = sync_channel(SCREEN_DECODER_QUEUE_DEPTH);
                                    let parameter_sets = self.remote_h264_parameter_sets.clone();
                                    let worker_updates = updates.clone();
                                    let worker = match thread::Builder::new()
                                        .name(format!("teams-screen-decode-{source_id}"))
                                        .spawn(move || screen_decoder_worker(receiver, parameter_sets, worker_updates))
                                    {
                                        Ok(thread) => ScreenDecoderWorker { sender, thread },
                                        Err(_error) => {
                                            let _ = updates.send(MeetingCallUpdate { kind: "issue".into(), data: json!({"code":"meeting_request"}) });
                                            continue;
                                        }
                                    };
                                    entry.insert(worker)
                                }
                            };
                            match worker.sender.try_send(ScreenAccessUnit { annex_b, rtp_timestamp: timestamp }) {
                                Ok(()) | Err(TrySendError::Full(_)) => {}
                                Err(TrySendError::Disconnected(_)) => {
                                    screen_decoders.remove(&source_id);
                                }
                            }
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::TrackOpened { track_id, codec, screen_share } => {
                            if screen_share {
                                screen_tracks.insert(track_id.clone());
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "track".into(),
                                data: json!({"trackId":track_id,"codec":format!("{codec:?}"),"screenShareHint":screen_share}),
                            });
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::TrackClosed(track_id) => {
                            screen_tracks.remove(&track_id);
                            if let Some(source_id) = screen_track_sources.remove(&track_id) {
                                if !screen_track_sources.values().any(|active| *active == source_id) {
                                    if let Some(worker) = screen_decoders.remove(&source_id) {
                                        let ScreenDecoderWorker { sender, thread } = worker;
                                        drop(sender);
                                        let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                                    }
                                }
                                if screen_decoders.is_empty() {
                                    let _ = updates.send(MeetingCallUpdate {
                                        kind: "screenShare".into(),
                                        data: json!({"active":false}),
                                    });
                                }
                            }
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "trackClosed".into(),
                                data: json!({"trackId":track_id}),
                            });
                        }
                        crate::infrastructure::remote::meeting_rtc::Event::Media { track_id, packet } => {
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "remoteAudioPacket".into(),
                                data: json!({"trackId":track_id,"byteCount":packet.payload.len(),"timestamp":packet.timestamp}),
                            });
                        }
                        _ => {}
                    }
                },
                callback = self.realtime.callbacks.recv() => {
                    let Some(callback) = callback else {
                        return Err(AppError::new("meeting_signaling_closed", "O canal de sinalização da chamada foi encerrado."));
                    };
                    let in_lobby = callback.body.pointer("/callAcceptance/callState").and_then(Value::as_str) == Some("inLobby");
                    self.handle_callback(callback, &updates)?;
                    screen_source_ids = screen_sources_from_roster(&self.roster);
                    let stale_sources = screen_decoders
                        .keys()
                        // Teams can publish the SDP track before its roster
                        // mediaStreams entry arrives (and some roster updates
                        // omit that entry altogether). Once the SDP has
                        // identified an open applicationsharing-video track,
                        // keep its decoder alive until TrackClosed; otherwise
                        // an unrelated roster refresh tears down a valid share.
                        .filter(|source_id| {
                            !screen_source_ids.contains(source_id)
                                && !screen_track_sources
                                    .values()
                                    .any(|active_source| active_source == *source_id)
                        })
                        .copied()
                        .collect::<Vec<_>>();
                    for source_id in stale_sources {
                        if let Some(worker) = screen_decoders.remove(&source_id) {
                            let ScreenDecoderWorker { sender, thread } = worker;
                            drop(sender);
                            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
                        }
                        screen_track_sources.retain(|_, active_source| *active_source != source_id);
                    }
                    if screen_decoders.is_empty() {
                        let _ = updates.send(MeetingCallUpdate { kind: "screenShare".into(), data: json!({"active":false}) });
                    }
                    if in_lobby {
                        self.join_deadline = None;
                    }
                    if self.ended { break; }
                },
                _ = sleep_until(call_leg_due), if self.keep_alive_deadline.is_some() => {
                    if let Some(url) = self.call_leg.as_deref() {
                        let _ = timeout(KEEP_ALIVE_TIMEOUT, TeamsSignalingClient::new(self.auth.clone())
                            .post_json(url, json!({"callParticipantUpdate":{}}))).await;
                    }
                    self.keep_alive_deadline = Some(Instant::now() + self.keep_alive_period);
                },
                _ = sleep_until(join_due), if self.join_deadline.is_some() => {
                    return Err(AppError::new("meeting_join_timeout", "Teams não confirmou a conexão da chamada em 60 segundos."));
                }
            }
            }
            Ok::<(), AppError>(())
        }.await;

        // Dropping each sender lets the decoder drain its bounded queue and
        // exit; join the workers before tearing down the RTC session.
        for (_, worker) in screen_decoders.drain() {
            let ScreenDecoderWorker { sender, thread } = worker;
            drop(sender);
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }

        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":"leaving"}),
        });
        if let Err(error) = &loop_result {
            let _ = updates.send(MeetingCallUpdate {
                kind: "issue".into(),
                data: json!({"code":error.code}),
            });
        }
        self.close().await;
        let state = if loop_result.is_ok() {
            "ended"
        } else {
            "failed"
        };
        let _ = updates.send(MeetingCallUpdate {
            kind: "state".into(),
            data: json!({"value":state}),
        });
        loop_result
    }

    fn handle_callback(
        &mut self,
        callback: MeetingCallback,
        updates: &MeetingCallUpdateSender,
    ) -> Result<(), AppError> {
        let Some((scope, event)) = callback_kind(&callback.path) else {
            return Ok(());
        };
        match (scope, event) {
            ("call", "acceptance") => {
                let acceptance = &callback.body["callAcceptance"];
                let sdp = acceptance["mediaContent"]["blob"]
                    .as_str()
                    .unwrap_or_default();
                if !sdp.is_empty() {
                    self.apply_answer(sdp)?;
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "state".into(),
                        data: json!({"value":"connecting"}),
                    });
                }
                self.update_call_leg(acceptance);
                let _ = updates.send(MeetingCallUpdate {
                    kind: "acceptance".into(),
                    data: json!({"inLobby":acceptance["callState"].as_str() == Some("inLobby")}),
                });
            }
            ("call", "mediaAnswer") => {
                let answer = &callback.body["mediaAnswer"];
                let sdp = answer["mediaContent"]["blob"].as_str().unwrap_or_default();
                if !sdp.is_empty() {
                    self.apply_answer(sdp)?;
                }
                self.update_call_leg(answer);
            }
            ("call", "rejection") => {
                let code = callback
                    .body
                    .pointer("/callEnd/code")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                let phrase = callback
                    .body
                    .pointer("/callEnd/phrase")
                    .and_then(Value::as_str)
                    .unwrap_or("Teams recusou a chamada.");
                return Err(AppError::new(
                    "meeting_rejected",
                    format!("{phrase} (código {code})."),
                ));
            }
            ("call", "end") | ("conversation", "conversationEnd") => {
                self.ended = true;
                let _ = updates.send(MeetingCallUpdate {
                    kind: "state".into(),
                    data: json!({"value":"ended"}),
                });
            }
            ("conversation", "rosterUpdate") | ("conversation", "conversationUpdate") => {
                self.merge_roster(&callback.body);
                let _ = updates.send(MeetingCallUpdate {
                    kind: "roster".into(),
                    data: self.roster.clone(),
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn merge_roster(&mut self, update: &Value) {
        let Some(incoming) = update.get("participants").and_then(Value::as_object) else {
            if update.get("roster").and_then(Value::as_object).is_some() {
                self.roster = update["roster"].clone();
            }
            return;
        };
        if !self
            .roster
            .get("participants")
            .is_some_and(Value::is_object)
        {
            self.roster["participants"] = json!({});
        }
        if let Some(current) = self.roster["participants"].as_object_mut() {
            for (mri, participant) in incoming {
                let version = participant["version"].as_u64().unwrap_or_default();
                let current_version = current
                    .get(mri)
                    .and_then(|value| value["version"].as_u64())
                    .unwrap_or_default();
                if current.contains_key(mri) && version < current_version {
                    continue;
                }
                if participant["state"]
                    .as_str()
                    .is_some_and(|state| state != "active")
                {
                    current.remove(mri);
                } else {
                    current.insert(mri.clone(), participant.clone());
                }
            }
        }
        if let Some(counts) = update.get("participantCounts") {
            self.roster["participantCounts"] = counts.clone();
        }
        if let Some(sequence) = update.get("sequenceNumber") {
            self.roster["sequenceNumber"] = sequence.clone();
        }
    }

    async fn set_microphone(&mut self, enabled: bool) -> Result<(), AppError> {
        let url = self
            .conversation
            .links
            .get("updateEndpointState")
            .ok_or_else(|| {
                AppError::new(
                    "meeting_mute",
                    "Teams não forneceu o endpoint de estado do participante.",
                )
            })?
            .clone();
        self.endpoint_state_sequence = self.endpoint_state_sequence.wrapping_add(1).max(1);
        let body = json!({
            "from": self.participant.wire(),
            "endpointState": {
                "endpointStateSequenceNumber": self.endpoint_state_sequence,
                "endpointProperties": {"additionalEndpointProperties":{"infoShownInReportMode":"FullInformation"}},
                "state": {"isMuted": !enabled},
            },
        });
        TeamsSignalingClient::new(self.auth.clone())
            .post_json(&url, body)
            .await?;
        self.microphone_enabled = enabled;
        Ok(())
    }

    fn apply_answer(&mut self, sdp: &str) -> Result<(), AppError> {
        self.remote_h264_parameter_sets = h264_parameter_sets(sdp);
        let Some(offer) = self.offer.as_ref() else {
            return Ok(());
        };
        let answer = to_browser_answer(sdp, offer, &self.browser_offer)
            .map_err(|error| AppError::new("meeting_answer", error.to_string()))?;
        self.peer
            .as_mut()
            .expect("live RTC peer")
            .set_remote_answer(answer)
            .map_err(|error| AppError::new("meeting_answer", error.to_string()))?;
        self.offer = None;
        Ok(())
    }

    fn update_call_leg(&mut self, body: &Value) {
        let links = body.get("links").and_then(Value::as_object);
        let call_leg = links.and_then(|links| {
            links
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("callLeg"))
                .and_then(|(_, value)| value.as_str())
                .map(str::to_owned)
        });
        if let Some(call_leg) = call_leg {
            self.call_leg = Some(call_leg);
        }
        let seconds = body
            .get("callKeepAliveInterval")
            .and_then(Value::as_u64)
            .unwrap_or(2700)
            .clamp(60, 24 * 3600);
        self.keep_alive_period = Duration::from_secs(seconds).mul_f64(0.9);
        self.keep_alive_deadline = self
            .call_leg
            .as_ref()
            .map(|_| Instant::now() + self.keep_alive_period);
    }

    async fn close(mut self) {
        if !self.ended {
            let body = json!({
                "participants":{"from":self.participant.wire()},
                "conversationTransactionEnd":{"reason":"noError","code":0,"phrase":"ConversationEndNoModalityConnected"},
                "callTransactionEnd":{"code":0,"subCode":0,"phrase":"CallEndReasonLocalUserInitiated","resultCategories":["Success"]},
            });
            if let Ok(url) = self.conversation.link("leave") {
                let _ = timeout(
                    END_CALL_TIMEOUT,
                    TeamsSignalingClient::new(self.auth.clone()).post_json(url, body),
                )
                .await;
            }
        }
        if let Some(peer) = self.peer.take() {
            let _ = timeout(END_CALL_TIMEOUT, peer.close()).await;
        }
        self.realtime.close().await;
    }
}

fn h264_parameter_sets(sdp: &str) -> Vec<u8> {
    let Ok(description) = crate::infrastructure::remote::meeting_sdp::parse(sdp) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for media in description
        .media
        .iter()
        .filter(|media| media.kind == "video")
    {
        let Some(encoded_sets) = media.values("fmtp").find_map(|value| {
            let (_, parameters) = value.split_once(' ')?;
            parameters
                .split(';')
                .find_map(|parameter| parameter.trim().strip_prefix("sprop-parameter-sets="))
        }) else {
            continue;
        };
        for encoded in encoded_sets.split(',') {
            if let Ok(nal) = BASE64.decode(encoded.trim()) {
                if nal.first().is_some_and(|byte| matches!(byte & 0x1f, 7 | 8)) {
                    result.extend_from_slice(&[0, 0, 0, 1]);
                    result.extend_from_slice(&nal);
                }
            }
        }
        if !result.is_empty() {
            break;
        }
    }
    result
}

fn with_h264_parameter_sets(access_unit: &[u8], parameter_sets: &[u8]) -> Vec<u8> {
    let has_sps = access_unit
        .windows(5)
        .any(|nal| nal.starts_with(&[0, 0, 0, 1]) && nal[4] & 0x1f == 7)
        || access_unit
            .windows(4)
            .any(|nal| nal.starts_with(&[0, 0, 1]) && nal[3] & 0x1f == 7);
    if has_sps || parameter_sets.is_empty() {
        return access_unit.to_vec();
    }
    let mut combined = Vec::with_capacity(parameter_sets.len() + access_unit.len());
    combined.extend_from_slice(parameter_sets);
    combined.extend_from_slice(access_unit);
    combined
}

fn screen_decoder_worker(
    packets: std::sync::mpsc::Receiver<ScreenAccessUnit>,
    parameter_sets: Vec<u8>,
    updates: MeetingCallUpdateSender,
) {
    let mut software_decoder = match H264Decoder::new() {
        Ok(decoder) => Some(decoder),
        Err(error) => {
            let _ = updates.send(MeetingCallUpdate {
                kind: "issue".into(),
                data: json!({"code":"meeting_request"}),
            });
            return;
        }
    };
    let mut native_decoder: Option<NativeScreenDecoder> = None;
    let mut latest_parameter_sets = parameter_sets.clone();
    let mut native_open_attempted = false;
    let mut last_rtp_timestamp = None;
    let mut extended_rtp_timestamp = 0_u64;
    let mut announced = false;
    while let Ok(packet) = packets.recv() {
        if let Some(previous) = last_rtp_timestamp {
            let forward = packet.rtp_timestamp.wrapping_sub(previous);
            if forward < (1_u32 << 31) {
                extended_rtp_timestamp = extended_rtp_timestamp.saturating_add(u64::from(forward));
            }
        } else {
            extended_rtp_timestamp = u64::from(packet.rtp_timestamp);
        }
        last_rtp_timestamp = Some(packet.rtp_timestamp);
        let timestamp_ns = extended_rtp_timestamp.saturating_mul(1_000_000_000) / 90_000;
        let decode_input = with_h264_parameter_sets(&packet.annex_b, &parameter_sets);
        let in_band_parameter_sets = parameter_sets_from_annex_b(&decode_input);
        if !in_band_parameter_sets.is_empty() {
            let mut merged = parameter_sets_from_annex_b(&latest_parameter_sets);
            for nal in in_band_parameter_sets {
                if !merged.iter().any(|existing| existing == &nal) {
                    merged.push(nal);
                }
            }
            latest_parameter_sets = parameter_sets_as_annex_b(&merged);
        }

        if let Some(native) = native_decoder.as_mut() {
            match native.decode(&decode_input, timestamp_ns) {
                Ok(frames) => {
                    for frame in frames {
                        submit_decoded_i420_frame(frame, &updates, &mut announced);
                    }
                    continue;
                }
                Err(_error) => {
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_request"}),
                    });
                    native_decoder = None;
                    software_decoder = H264Decoder::new().ok();
                }
            }
        }

        let Some(software) = software_decoder.as_mut() else {
            break;
        };
        let mut switch_to_native = false;
        match software.decode(&decode_input) {
            Ok(Some(frame)) => {
                let first_decoded_frame = frame.clone();
                submit_i420_frame(frame, &updates, &mut announced);
                if !native_open_attempted && has_sps_and_pps(&latest_parameter_sets) {
                    native_open_attempted = true;
                    let parameter_sets = annex_b_nals_owned(&latest_parameter_sets);
                    match NativeScreenDecoder::open(
                        first_decoded_frame.width,
                        first_decoded_frame.height,
                        parameter_sets,
                    ) {
                        Ok(mut native) => match native.decode(&decode_input, timestamp_ns) {
                            Ok(frames) => {
                                for frame in frames {
                                    submit_decoded_i420_frame(frame, &updates, &mut announced);
                                }
                                native_decoder = Some(native);
                                switch_to_native = true;
                            }
                            Err(_error) => {
                                let _ = updates.send(MeetingCallUpdate {
                                    kind: "issue".into(),
                                    data: json!({"code":"meeting_request"}),
                                });
                            }
                        },
                        Err(_error) => {
                            let _ = updates.send(MeetingCallUpdate {
                                kind: "issue".into(),
                                data: json!({"code":"meeting_request"}),
                            });
                        }
                    }
                }
            }
            Ok(None) => {}
            Err(error) => {
                let _ = updates.send(MeetingCallUpdate {
                    kind: "issue".into(),
                    data: json!({"code":"meeting_request"}),
                });
                software_decoder = H264Decoder::new().ok();
            }
        }
        if switch_to_native {
            software_decoder = None;
        }
    }
}

fn submit_decoded_i420_frame(
    frame: crate::infrastructure::remote::native_screen_decoder::DecodedI420Frame,
    updates: &MeetingCallUpdateSender,
    announced: &mut bool,
) {
    submit_i420_frame(
        crate::infrastructure::remote::h264_decoder::I420Frame {
            width: frame.width,
            height: frame.height,
            planes: frame.planes,
            timestamp_ms: frame.timestamp_ms,
        },
        updates,
        announced,
    );
}

fn submit_i420_frame(
    frame: crate::infrastructure::remote::h264_decoder::I420Frame,
    updates: &MeetingCallUpdateSender,
    announced: &mut bool,
) {
    let planes = frame.planes.into_boxed_slice();
    let plane_length = planes.len();
    let plane_pointer = Box::into_raw(planes) as *mut u8;
    // SAFETY: ownership of the boxed plane allocation is transferred to the
    // Qt video buffer; its release callback returns the allocation exactly once.
    unsafe {
        superior_teams_submit_screen_i420(
            plane_pointer,
            plane_length,
            frame.width as i32,
            frame.height as i32,
            superior_teams_release_screen_buffer,
        );
    }
    if !*announced {
        *announced = true;
        let _ = updates.send(MeetingCallUpdate {
            kind: "screenShare".into(),
            data: json!({"active":true}),
        });
    }
}

fn parameter_sets_as_annex_b(parameter_sets: &[Vec<u8>]) -> Vec<u8> {
    let mut result = Vec::new();
    for nal in parameter_sets {
        result.extend_from_slice(&[0, 0, 0, 1]);
        result.extend_from_slice(nal);
    }
    result
}

fn annex_b_nals_owned(bytes: &[u8]) -> Vec<Vec<u8>> {
    parameter_sets_from_annex_b(bytes)
}

fn has_sps_and_pps(bytes: &[u8]) -> bool {
    let nals = parameter_sets_from_annex_b(bytes);
    let has_sps = nals.iter().any(|nal| nal[0] & 0x1f == 7);
    let has_pps = nals.iter().any(|nal| nal[0] & 0x1f == 8);
    has_sps && has_pps
}

/// Mirrors the Tauri roster contract: Teams publishes the SSRC under each
/// participant endpoint's call.mediaStreams with type
/// `applicationsharing-video` and a sending direction.
fn screen_sources_from_roster(roster: &Value) -> HashSet<u32> {
    let participants = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object);
    let mut sources = HashSet::new();
    let Some(participants) = participants else {
        return sources;
    };
    for participant in participants.values() {
        let Some(endpoints) = participant.get("endpoints").and_then(Value::as_object) else {
            continue;
        };
        for endpoint in endpoints.values() {
            let Some(streams) = endpoint
                .pointer("/call/mediaStreams")
                .and_then(Value::as_array)
            else {
                continue;
            };
            for stream in streams {
                if stream["type"].as_str() != Some("applicationsharing-video")
                    || !matches!(stream["direction"].as_str(), Some("sendonly" | "sendrecv"))
                {
                    continue;
                }
                if let Some(source) = stream["sourceId"]
                    .as_u64()
                    .or_else(|| stream["sourceId"].as_str()?.parse().ok())
                    .and_then(|source| u32::try_from(source).ok())
                {
                    sources.insert(source);
                }
            }
        }
    }
    sources
}

async fn resolve_target(
    client: &TeamsSignalingClient,
    participant: &MeetingParticipant,
    callbacks: &CallbackLinks,
    meeting_data: Option<&Value>,
    join_url: &str,
) -> Result<MeetingTarget, AppError> {
    if let Some(data) = meeting_data.filter(|data| data.get("meetingCode").is_some()) {
        let body = client
            .post_json(
                EP_CONV,
                meeting_protocol::resolve_body(participant, callbacks, data),
            )
            .await?;
        let target = meeting_protocol::target_from_resolve(&body, data).map_err(protocol_error)?;
        if let Ok(conversation) = meeting_protocol::conversation_from(&body) {
            let leave = json!({
                "participants":{"from":participant.wire()},
                "conversationTransactionEnd":{"reason":"noError","code":0,"phrase":"ConversationEndNoModalityConnected"},
                "callTransactionEnd":{"code":487,"subCode":0,"phrase":"CallEndReasonLocalUserInitiated"},
            });
            if let Ok(url) = conversation.link("leave") {
                let _ = client.post_json(url, leave).await;
            }
        }
        return Ok(target);
    }
    meeting_protocol::target_from_join_url(join_url).ok_or_else(|| {
        AppError::new(
            "meeting_target",
            "O link não contém as coordenadas Teams necessárias para entrar.",
        )
    })
}

async fn load_identity(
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphIdentity {
    id: String,
    display_name: String,
}

async fn open_rtc_peer(auth: &AuthService) -> Result<RtcPeer, AppError> {
    let relay = fetch_relay_grant(auth).await?;
    let server = lookup_host((DEFAULT_RELAY_HOST, 3478))
        .await
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| {
            AppError::new("meeting_relay", "Teams TURN não retornou um endereço IPv4.")
        })?;
    let route = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))?;
    route
        .connect(server)
        .await
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))?;
    let mut local = route
        .local_addr()
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))?;
    local.set_port(0);
    timeout(Duration::from_secs(15), RtcPeer::bind_relay(local, relay))
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_relay_timeout",
                "A alocação TURN do Teams excedeu 15 segundos.",
            )
        })?
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))
}

#[derive(Deserialize)]
struct RelayGrantResponse {
    tokens: Vec<RelayCredential>,
}

#[derive(Deserialize)]
struct RelayCredential {
    #[serde(default)]
    realm: String,
    username: String,
    password: String,
}

async fn fetch_relay_grant(auth: &AuthService) -> Result<TurnGrant, AppError> {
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
    let credentials =
        response.tokens.into_iter().next().ok_or_else(|| {
            AppError::new("meeting_relay", "Teams TURN não retornou credenciais.")
        })?;
    let server = lookup_host((DEFAULT_RELAY_HOST, 3478))
        .await
        .map_err(|error| AppError::new("meeting_relay", error.to_string()))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| AppError::new("meeting_relay", "O relay Teams não tem endereço IPv4."))?;
    Ok(TurnGrant {
        server,
        username: credentials.username,
        password: credentials.password,
        realm: credentials.realm,
    })
}

fn protocol_error(error: meeting_protocol::MeetingProtocolError) -> AppError {
    AppError::new("meeting_protocol", error.to_string())
}

fn callback_kind(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("callAgent/")?;
    let parts = rest.trim_end_matches('/').split('/').collect::<Vec<_>>();
    (parts.len() == 4).then(|| (parts[2], parts[3]))
}

struct TeamsSignalingClient {
    auth: AuthService,
    http: reqwest::Client,
    chain_id: String,
}

impl TeamsSignalingClient {
    fn new(auth: AuthService) -> Self {
        Self {
            auth,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(25))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            chain_id: uuid::Uuid::new_v4().to_string(),
        }
    }

    async fn post_json(&self, url: &str, body: Value) -> Result<Value, AppError> {
        let routed = routed_url(url)?;
        let mut token = self
            .auth
            .access_token(IC3_RESOURCE, IC3_SCOPE)
            .await
            .map_err(|error| AppError::new("meeting_signaling_auth", error.message))?;
        for attempt in 0..2 {
            let response = self.http.post(&routed)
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
                .send().await.map_err(|error| AppError::new("meeting_signaling", error.to_string()))?;
            if response.status().as_u16() == 401 && attempt == 0 {
                token = self
                    .auth
                    .refresh_access_token(IC3_RESOURCE, IC3_SCOPE)
                    .await
                    .map_err(|error| AppError::new("meeting_signaling_auth", error.message))?;
                continue;
            }
            let status = response.status();
            let text = response
                .text()
                .await
                .map_err(|error| AppError::new("meeting_signaling", error.to_string()))?;
            if !status.is_success() {
                let excerpt = text.chars().take(240).collect::<String>();
                return Err(AppError::new(
                    "meeting_signaling",
                    format!("Teams respondeu HTTP {}: {}", status.as_u16(), excerpt),
                ));
            }
            if text.trim().is_empty() {
                return Ok(Value::Null);
            }
            return serde_json::from_str(&text).map_err(|error| {
                AppError::new(
                    "meeting_signaling_response",
                    format!("Resposta Teams inválida: {error}"),
                )
            });
        }
        Err(AppError::new(
            "meeting_signaling_auth",
            "Teams recusou a autorização da sinalização.",
        ))
    }
}

fn routed_url(url: &str) -> Result<String, AppError> {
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
