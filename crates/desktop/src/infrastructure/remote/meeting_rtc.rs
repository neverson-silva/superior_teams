// Copyright (c) 2026 Daniel Däschle
// SPDX-License-Identifier: MIT
// Adapted from the meeting transport in Superior Teams. See
// crates/app-desktop/src-tauri/teams-signaling/LICENSE for the MIT terms.
//
//! Teams WebRTC adapter backed by `webrtc` and the platform media ports.

mod h264;
pub use h264::H264Depacketizer;

use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use bytes::{Bytes, BytesMut};
use rtc::{
    media::Sample,
    media_stream::MediaStreamTrack,
    peer_connection::{
        configuration::{
            interceptor_registry::register_default_interceptors,
            media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine},
        },
        sdp::RTCSessionDescription,
        state::{RTCIceConnectionState, RTCIceGatheringState, RTCPeerConnectionState},
    },
    rtp_transceiver::{
        RTCRtpTransceiverDirection, RTCRtpTransceiverInit,
        rtp_sender::{
            RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters,
            RTCRtpHeaderExtensionCapability, RtpCodecKind,
        },
    },
    statistics::report::RTCStatsReport,
    stun::{
        addr::AlternateServer,
        attributes::{ATTR_ALTERNATE_SERVER, ATTR_FINGERPRINT, ATTR_NONCE, ATTR_REALM},
        error_code::ErrorCodeAttribute,
        fingerprint::FINGERPRINT,
        message::{CLASS_ERROR_RESPONSE, Getter, Message as StunMessage, TransactionId},
    },
    turn::proto::{PROTO_UDP, allocate_request, reqtrans::RequestedTransport},
};
use tokio::sync::{RwLock, mpsc, watch};
use uuid::Uuid;
use webrtc::{
    data_channel::{DataChannel, DataChannelEvent},
    media_stream::{
        track_local::{TrackLocal, static_sample::TrackLocalStaticSample},
        track_remote::{TrackRemote, TrackRemoteEvent},
    },
    peer_connection::{
        PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder,
        RTCIceServer, RTCIceTransportPolicy, RTCPeerConnectionIceErrorEvent,
        RTCPeerConnectionIceEvent, RTCStatsReportEntry, StatsSelector,
    },
    rtp_transceiver::RTCRtpReceiverId,
};

const GATHERING_TIMEOUT: Duration = Duration::from_secs(20);
const OPUS_PAYLOAD_TYPE: u8 = 111;
// Teams answers the baseline H.264 video line with PT 107. The RTC sender
// validates packets against the local payload mapping, so offer that same PT.
const H264_PAYLOAD_TYPE: u8 = 107;
const MAX_MS_SDP_SSRC: u32 = 4_294_967_040;

/// Teams TURN grant. The TURN client performs the standard realm challenge
/// with these short-lived credentials during ICE gathering.
pub struct TurnGrant {
    pub server: SocketAddr,
    pub username: String,
    pub password: String,
}

/// Resolve the commercial TURN front door's RFC 8656 `300 Try Alternate`
/// before giving the server to the webrtc-rs driver. The driver's TURN client
/// handles allocation/authentication/refresh; this probe sends no credentials.
pub async fn resolve_relay_server(
    mut server: SocketAddr,
    generation: u64,
    operation: &str,
) -> io::Result<SocketAddr> {
    let mut visited = std::collections::HashSet::new();
    for hop in 0..4 {
        if !visited.insert(server) {
            return Err(io::Error::other("Teams TURN redirect loop"));
        }
        let socket = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
        socket.connect(server).await?;
        let mut request = StunMessage::new();
        request
            .build(&[
                Box::new(TransactionId::new()),
                Box::new(allocate_request()),
                Box::new(RequestedTransport {
                    protocol: PROTO_UDP,
                }),
                Box::new(FINGERPRINT),
            ])
            .map_err(io::Error::other)?;
        let mut buffer = [0_u8; 4096];
        let mut answer = None;
        for attempt in 0..3 {
            socket.send(&request.raw).await?;
            let received = tokio::time::timeout(
                Duration::from_millis(500_u64 << attempt),
                socket.recv(&mut buffer),
            )
            .await;
            let size = match received {
                Ok(result) => result?,
                Err(_) => continue,
            };
            let mut response = StunMessage::new();
            response.raw = buffer[..size].to_vec();
            response.decode().map_err(io::Error::other)?;
            if response.transaction_id != request.transaction_id {
                continue;
            }
            if response.typ.method != request.typ.method
                || response.typ.class != CLASS_ERROR_RESPONSE
            {
                return Err(io::Error::other("Unexpected Teams TURN discovery response"));
            }
            if response.get(ATTR_FINGERPRINT).is_ok() {
                FINGERPRINT.check(&response).map_err(io::Error::other)?;
            }
            answer = Some(response);
            break;
        }
        let response = answer.ok_or_else(|| {
            io::Error::new(io::ErrorKind::TimedOut, "Teams TURN discovery timed out")
        })?;
        let mut error = ErrorCodeAttribute::default();
        error.get_from(&response).map_err(io::Error::other)?;
        crate::startup_trace::meeting_event(
            "meeting_turn_discovery",
            generation,
            operation,
            &format!("hop={hop} status={}", error.code.0),
        );
        let realm = response.get(ATTR_REALM).map_err(io::Error::other)?;
        if std::str::from_utf8(&realm)
            .ok()
            .map(|realm| realm.trim_matches('"'))
            != Some("rtcmedia")
        {
            return Err(io::Error::other("Unexpected Teams TURN realm"));
        }
        match error.code.0 {
            401 => {
                response.get(ATTR_NONCE).map_err(io::Error::other)?;
                return Ok(server);
            }
            300 => {
                let mut alternate = AlternateServer::default();
                alternate
                    .get_from_as(&response, ATTR_ALTERNATE_SERVER)
                    .map_err(io::Error::other)?;
                let std::net::IpAddr::V4(ip) = alternate.ip else {
                    return Err(io::Error::other(
                        "Teams TURN redirect has an unsupported address family",
                    ));
                };
                if alternate.port == 0
                    || ip.is_unspecified()
                    || ip.is_loopback()
                    || ip.is_private()
                    || ip.is_link_local()
                    || ip.is_multicast()
                    || ip.is_broadcast()
                {
                    return Err(io::Error::other(
                        "Teams TURN redirect has an invalid relay address",
                    ));
                }
                server = SocketAddr::new(alternate.ip, alternate.port);
            }
            _ => {
                return Err(io::Error::other(format!(
                    "Teams TURN discovery failed with code {}",
                    error.code.0
                )));
            }
        }
    }
    Err(io::Error::other("Teams TURN redirect limit exceeded"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Codec {
    Opus,
    H264,
}

impl Codec {
    fn parameters(self) -> (RtpCodecKind, RTCRtpCodecParameters) {
        let (kind, payload_type, mime, clock_rate, channels, fmtp) = match self {
            Self::Opus => (
                RtpCodecKind::Audio,
                OPUS_PAYLOAD_TYPE,
                MIME_TYPE_OPUS,
                48_000,
                2,
                "minptime=10",
            ),
            Self::H264 => (
                RtpCodecKind::Video,
                H264_PAYLOAD_TYPE,
                MIME_TYPE_H264,
                90_000,
                0,
                "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f",
            ),
        };
        (
            kind,
            RTCRtpCodecParameters {
                rtp_codec: RTCRtpCodec {
                    mime_type: mime.into(),
                    clock_rate,
                    channels,
                    sdp_fmtp_line: fmtp.into(),
                    rtcp_feedback: Vec::new(),
                },
                payload_type,
            },
        )
    }
}

/// Encoded local media track. The WebRTC library owns RTP packetization,
/// sequencing, SRTP, and transport; callers provide codec access units.
#[derive(Clone)]
pub struct OutboundTrack {
    track: Arc<TrackLocalStaticSample>,
    ssrc: u32,
    payload_type: Arc<AtomicU8>,
}

impl OutboundTrack {
    pub fn set_payload_type(&self, payload_type: u8) {
        self.payload_type.store(payload_type, Ordering::Relaxed);
    }

    pub async fn write_sample(
        &self,
        data: Bytes,
        timestamp: Instant,
        duration: Duration,
    ) -> io::Result<()> {
        let sample = Sample {
            data,
            timestamp,
            duration,
            ..Sample::new(timestamp)
        };
        self.track
            .write_sample(
                self.ssrc,
                self.payload_type.load(Ordering::Relaxed),
                &sample,
                &[],
            )
            .await
            .map_err(io::Error::other)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct MediaPacket {
    pub sequence: u16,
    pub timestamp: u32,
    pub marker: bool,
    pub source_id: u32,
    pub audio_level: Option<RemoteAudioLevel>,
    pub payload: Bytes,
}

/// Sender-side RFC 6464 audio activity, when the SDP negotiated the extension.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RemoteAudioLevel {
    pub level: u8,
    pub voice: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InboundStreamQuality {
    pub source_id: u32,
    pub kind: String,
    pub mid: String,
    pub jitter_ms: Option<f32>,
    pub packet_loss_percent: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutboundStreamQuality {
    pub jitter_ms: Option<f32>,
    pub packet_loss_percent: Option<f32>,
}

#[derive(Debug, Default)]
pub struct StreamQualitySnapshot {
    pub inbound: Vec<InboundStreamQuality>,
    /// Receiver reports describe how the meeting service receives this client.
    pub outbound: Vec<OutboundStreamQuality>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RtcStatsQueryError {
    TimedOut,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Disconnected,
    Failed,
    Closed,
}

#[derive(Debug)]
pub enum Event {
    Connection(ConnectionState),
    TrackOpened {
        track_id: String,
        codec: Codec,
        screen_share: bool,
        mid: Option<String>,
    },
    TrackClosed(String),
    Media {
        track_id: String,
        packet: MediaPacket,
    },
    VideoAccessUnit {
        track_id: String,
        mid: Option<String>,
        screen_share: bool,
        source_id: u32,
        timestamp: u32,
        annex_b: Bytes,
    },
    ChannelOpen(usize),
    ChannelClosed(usize),
    ChannelData {
        id: usize,
        payload: Bytes,
    },
}

enum PeerEvent {
    Connection(ConnectionState),
    RemoteTrack(Arc<dyn TrackRemote>),
    DataChannel(Arc<dyn DataChannel>),
    Application(Event),
}

#[derive(Clone)]
struct MeetingPeerHandler {
    events: mpsc::Sender<PeerEvent>,
    gathering_complete: watch::Sender<bool>,
    generation: u64,
    operation: String,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for MeetingPeerHandler {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        crate::startup_trace::meeting_event(
            "meeting_rtc_candidate",
            self.generation,
            &self.operation,
            &format!(
                "type={:?} protocol={:?}",
                event.candidate.typ, event.candidate.protocol
            ),
        );
    }

    async fn on_ice_candidate_error(&self, event: RTCPeerConnectionIceErrorEvent) {
        crate::startup_trace::meeting_event(
            "meeting_rtc_candidate_error",
            self.generation,
            &self.operation,
            &format!("code={}", event.error_code),
        );
    }

    async fn on_ice_connection_state_change(&self, state: RTCIceConnectionState) {
        crate::startup_trace::meeting_event(
            "meeting_rtc_ice",
            self.generation,
            &self.operation,
            &format!("state={state:?}"),
        );
    }

    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            self.gathering_complete.send_replace(true);
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        crate::startup_trace::meeting_event(
            "meeting_rtc_connection",
            self.generation,
            &self.operation,
            &format!("state={state:?}"),
        );
        let state = match state {
            RTCPeerConnectionState::Connected => ConnectionState::Connected,
            RTCPeerConnectionState::Disconnected => ConnectionState::Disconnected,
            RTCPeerConnectionState::Failed => ConnectionState::Failed,
            RTCPeerConnectionState::Closed => ConnectionState::Closed,
            RTCPeerConnectionState::Unspecified
            | RTCPeerConnectionState::New
            | RTCPeerConnectionState::Connecting => ConnectionState::Connecting,
            _ => ConnectionState::Connecting,
        };
        let _ = self.events.send(PeerEvent::Connection(state)).await;
    }

    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        let _ = self.events.send(PeerEvent::RemoteTrack(track)).await;
    }

    async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
        let _ = self.events.send(PeerEvent::DataChannel(channel)).await;
    }
}

pub struct RtcPeer {
    peer: Arc<dyn PeerConnection>,
    receiver_mids: Arc<RwLock<HashMap<RTCRtpReceiverId, String>>>,
    events: mpsc::Sender<PeerEvent>,
    event_receiver: mpsc::Receiver<PeerEvent>,
    gathering_complete: watch::Receiver<bool>,
    channels: HashMap<usize, Arc<dyn DataChannel>>,
    next_channel_id: usize,
    audio_level_extension_id: Option<u8>,
    generation: u64,
    operation: String,
}

/// Cloneable access to bounded, read-only peer statistics. The call event pump
/// can move this handle into a short-lived task without borrowing `RtcPeer`.
#[derive(Clone)]
pub struct RtcStatsHandle {
    peer: Arc<dyn PeerConnection>,
    generation: u64,
    operation: String,
}

fn rtp_jitter_ms(jitter_ticks: f64, kind: &str) -> Option<f32> {
    let clock_rate = if kind.eq_ignore_ascii_case("audio") {
        48_000.0
    } else if kind.eq_ignore_ascii_case("video") {
        90_000.0
    } else {
        return None;
    };
    (jitter_ticks.is_finite() && jitter_ticks >= 0.0)
        .then_some((jitter_ticks * 1000.0 / clock_rate) as f32)
}

#[cfg(test)]
mod quality_tests {
    use super::rtp_jitter_ms;

    #[test]
    fn converts_rtp_clock_ticks_to_milliseconds_per_codec() {
        assert_eq!(rtp_jitter_ms(960.0, "audio"), Some(20.0));
        assert_eq!(rtp_jitter_ms(1_800.0, "video"), Some(20.0));
        assert_eq!(rtp_jitter_ms(f64::NAN, "audio"), None);
        assert_eq!(rtp_jitter_ms(10.0, "data"), None);
    }
}

impl RtcStatsHandle {
    pub async fn stream_quality_snapshot(
        &self,
        trace_transport: bool,
    ) -> Result<StreamQualitySnapshot, RtcStatsQueryError> {
        let report = tokio::time::timeout(
            Duration::from_secs(2),
            self.peer.get_stats(Instant::now(), StatsSelector::None),
        )
        .await
        .map_err(|_| RtcStatsQueryError::TimedOut)?;
        if trace_transport {
            self.trace_stats_report(&report);
        }
        let inbound = report
            .inbound_rtp_streams()
            .map(|stream| {
                let received = stream.received_rtp_stream_stats.packets_received as f64;
                let lost = stream.received_rtp_stream_stats.packets_lost.max(0) as f64;
                let expected = received + lost;
                // The interceptor tracks RFC 3550 jitter in RTP clock ticks
                // (and copies that value into the stats report). Convert the
                // raw value using the negotiated codec clock before exposing
                // milliseconds; treating ticks as seconds inflated this by
                // 48,000x for Opus and 90,000x for H.264.
                let jitter_ms = rtp_jitter_ms(
                    stream.received_rtp_stream_stats.jitter,
                    &stream
                        .received_rtp_stream_stats
                        .rtp_stream_stats
                        .kind
                        .to_string(),
                );
                InboundStreamQuality {
                    source_id: stream.received_rtp_stream_stats.rtp_stream_stats.ssrc,
                    kind: stream
                        .received_rtp_stream_stats
                        .rtp_stream_stats
                        .kind
                        .to_string(),
                    mid: stream.mid.clone(),
                    jitter_ms,
                    packet_loss_percent: (expected > 0.0)
                        .then_some((lost / expected * 100.0) as f32),
                }
            })
            .collect();
        let outbound = report
            .iter()
            .filter_map(|entry| {
                let RTCStatsReportEntry::RemoteInboundRtp(stream) = entry else {
                    return None;
                };
                let stats = &stream.received_rtp_stream_stats;
                // No receiver report means we have no evidence of outbound
                // quality yet; don't render a misleading full-strength icon.
                if stats.packets_received == 0 && stats.packets_reported_as_lost == 0 {
                    return None;
                }
                let jitter_ms =
                    rtp_jitter_ms(stats.jitter, &stats.rtp_stream_stats.kind.to_string());
                let fraction_lost = stream.fraction_lost;
                Some(OutboundStreamQuality {
                    jitter_ms,
                    packet_loss_percent: (fraction_lost.is_finite() && fraction_lost >= 0.0)
                        .then_some((fraction_lost.clamp(0.0, 1.0) * 100.0) as f32),
                })
            })
            .collect();
        Ok(StreamQualitySnapshot { inbound, outbound })
    }

    /// Opt-in shape and packet counters; never log candidate addresses or ICE credentials.
    pub async fn trace_transport(&self) {
        if !crate::startup_trace::meeting_enabled() {
            return;
        }
        match tokio::time::timeout(
            Duration::from_secs(2),
            self.peer.get_stats(Instant::now(), StatsSelector::None),
        )
        .await
        {
            Ok(report) => self.trace_stats_report(&report),
            Err(_) => crate::startup_trace::meeting_event(
                "meeting_rtc_stats",
                self.generation,
                &self.operation,
                "phase=report outcome=timeout",
            ),
        }
    }

    fn trace_stats_report(&self, report: &RTCStatsReport) {
        let mut local = 0;
        let mut remote = 0;
        let mut pairs = 0;
        let mut inbound_streams = 0;
        let mut outbound_streams = 0;
        let mut remote_inbound_streams = 0;
        for entry in report.iter() {
            let fields = match entry {
                RTCStatsReportEntry::LocalCandidate(_) => {
                    local += 1;
                    continue;
                }
                RTCStatsReportEntry::RemoteCandidate(_) => {
                    remote += 1;
                    continue;
                }
                RTCStatsReportEntry::IceCandidatePair(pair) if pairs < 16 => {
                    pairs += 1;
                    format!(
                        "phase=pair state={:?} nominated={} requests_sent={} requests_received={} responses_sent={} responses_received={}",
                        pair.state,
                        pair.nominated,
                        pair.requests_sent,
                        pair.requests_received,
                        pair.responses_sent,
                        pair.responses_received
                    )
                }
                RTCStatsReportEntry::Transport(transport) => format!(
                    "phase=transport ice={:?} ice_role={:?} dtls={:?} dtls_role={:?} packets_sent={} packets_received={} bytes_sent={} bytes_received={}",
                    transport.ice_state,
                    transport.ice_role,
                    transport.dtls_state,
                    transport.dtls_role,
                    transport.packets_sent,
                    transport.packets_received,
                    transport.bytes_sent,
                    transport.bytes_received,
                ),
                RTCStatsReportEntry::InboundRtp(stream) => {
                    inbound_streams += 1;
                    let received = &stream.received_rtp_stream_stats;
                    let jitter_seconds = received.jitter;
                    let jitter_ms = (jitter_seconds.is_finite() && jitter_seconds >= 0.0)
                        .then_some(jitter_seconds * 1000.0);
                    format!(
                        "phase=inbound_rtp kind={} mid={} packets_received={} packets_lost={} bytes_received={} jitter_ms={:?} frames_received={} frames_decoded={} frames_rendered={} frames_dropped={} frame_width={} frame_height={} fps={:.1} decoder={}",
                        received.rtp_stream_stats.kind,
                        stream.mid,
                        received.packets_received,
                        received.packets_lost,
                        stream.bytes_received,
                        jitter_ms,
                        stream.frames_received,
                        stream.frames_decoded,
                        stream.frames_rendered,
                        stream.frames_dropped,
                        stream.frame_width,
                        stream.frame_height,
                        stream.frames_per_second,
                        stream.decoder_implementation,
                    )
                }
                RTCStatsReportEntry::OutboundRtp(stream) => {
                    outbound_streams += 1;
                    let sent = &stream.sent_rtp_stream_stats;
                    format!(
                        "phase=outbound_rtp kind={} mid={} active={} packets_sent={} bytes_sent={} frames_encoded={} frames_sent={} fps={:.1} frame_width={} frame_height={} encoder={} quality_limit={:?}",
                        sent.rtp_stream_stats.kind,
                        stream.mid,
                        stream.active,
                        sent.packets_sent,
                        sent.bytes_sent,
                        stream.frames_encoded,
                        stream.frames_sent,
                        stream.frames_per_second,
                        stream.frame_width,
                        stream.frame_height,
                        stream.encoder_implementation,
                        stream.quality_limitation_reason,
                    )
                }
                RTCStatsReportEntry::RemoteInboundRtp(stream) => {
                    remote_inbound_streams += 1;
                    let received = &stream.received_rtp_stream_stats;
                    format!(
                        "phase=remote_inbound_rtp kind={} packets_received={} packets_reported_lost={} fraction_lost={:.4} rtt_ms={:.1}",
                        received.rtp_stream_stats.kind,
                        received.packets_received,
                        received.packets_reported_as_lost,
                        stream.fraction_lost,
                        stream.round_trip_time * 1000.0,
                    )
                }
                _ => continue,
            };
            crate::startup_trace::meeting_event(
                "meeting_rtc_stats",
                self.generation,
                &self.operation,
                &fields,
            );
        }
        crate::startup_trace::meeting_event(
            "meeting_rtc_stats",
            self.generation,
            &self.operation,
            &format!(
                "phase=summary local_candidates={local} remote_candidates={remote} candidate_pairs={pairs} inbound_streams={inbound_streams} outbound_streams={outbound_streams} remote_inbound_streams={remote_inbound_streams} report_entries={}",
                report.len(),
            ),
        );
    }
}

impl RtcPeer {
    pub fn stats_handle(&self) -> RtcStatsHandle {
        RtcStatsHandle {
            peer: self.peer.clone(),
            generation: self.generation,
            operation: self.operation.clone(),
        }
    }

    fn trace_sdp(&self, phase: &str, sdp: &str) {
        if !crate::startup_trace::meeting_enabled() {
            return;
        }
        let candidates = sdp
            .lines()
            .filter(|line| line.starts_with("a=candidate:"))
            .count();
        let relays = sdp
            .lines()
            .filter(|line| line.starts_with("a=candidate:") && line.contains(" typ relay"))
            .count();
        let sections = sdp.lines().filter(|line| line.starts_with("m=")).count();
        let media_shape = crate::infrastructure::remote::meeting_sdp::media_shape_summary(sdp);
        crate::startup_trace::meeting_event(
            "meeting_rtc_sdp",
            self.generation,
            &self.operation,
            &format!(
                "phase={phase} media_lines={sections} candidates={candidates} relay_candidates={relays} ice_lite={} media_shape={media_shape}",
                sdp.lines().any(|line| line.trim() == "a=ice-lite"),
            ),
        );
    }

    /// Build a relay-only peer for the Teams TURN grant and the chosen local
    /// interface. ICE gathering is driven by the `webrtc` background driver.
    pub async fn bind_relay(
        local: SocketAddr,
        grant: TurnGrant,
        generation: u64,
        operation: &str,
    ) -> io::Result<Self> {
        let mut media = MediaEngine::default();
        for codec in [Codec::Opus, Codec::H264] {
            let (kind, parameters) = codec.parameters();
            media
                .register_codec(parameters, kind)
                .map_err(io::Error::other)?;
        }
        media
            .register_header_extension(
                RTCRtpHeaderExtensionCapability {
                    uri: "urn:ietf:params:rtp-hdrext:ssrc-audio-level".to_owned(),
                },
                RtpCodecKind::Audio,
                Some(RTCRtpTransceiverDirection::Sendrecv),
            )
            .map_err(io::Error::other)?;
        let registry =
            register_default_interceptors(webrtc::peer_connection::Registry::new(), &mut media)
                .map_err(io::Error::other)?;
        let configuration = RTCConfigurationBuilder::new()
            .with_ice_servers(vec![RTCIceServer {
                urls: vec![format!("turn:{}?transport=udp", grant.server)],
                username: grant.username,
                credential: grant.password,
                ..Default::default()
            }])
            .with_ice_transport_policy(RTCIceTransportPolicy::Relay)
            .build();
        let (events, event_receiver) = mpsc::channel(64);
        let (gathering_sender, gathering_complete) = watch::channel(false);
        let handler = MeetingPeerHandler {
            events: events.clone(),
            gathering_complete: gathering_sender,
            generation,
            operation: operation.to_owned(),
        };
        let peer = PeerConnectionBuilder::new()
            .with_configuration(configuration)
            .with_media_engine(media)
            .with_interceptor_registry(registry)
            .with_handler(Arc::new(handler))
            .with_udp_addrs(vec![local])
            .build()
            .await
            .map_err(io::Error::other)?;
        let receiver_mids = Arc::new(RwLock::new(HashMap::new()));

        Ok(Self {
            peer: Arc::new(peer),
            receiver_mids,
            events,
            event_receiver,
            gathering_complete,
            channels: HashMap::new(),
            next_channel_id: 0,
            audio_level_extension_id: None,
            generation,
            operation: operation.to_owned(),
        })
    }

    pub fn set_audio_level_extension_id(&mut self, extension_id: Option<u8>) {
        self.audio_level_extension_id = extension_id;
    }

    async fn refresh_receiver_mids(&self) {
        let mut receiver_mids = HashMap::new();
        for transceiver in self.peer.get_transceivers().await {
            let Ok(Some(mid)) = transceiver.mid().await else {
                continue;
            };
            let Ok(Some(receiver)) = transceiver.receiver().await else {
                continue;
            };
            receiver_mids.insert(receiver.id(), mid);
        }
        *self.receiver_mids.write().await = receiver_mids;
    }

    pub async fn stream_quality_snapshot(&self, trace_transport: bool) -> StreamQualitySnapshot {
        self.stats_handle()
            .stream_quality_snapshot(trace_transport)
            .await
            .unwrap_or_default()
    }

    /// Opt-in shape and packet counters; never log candidate addresses or ICE credentials.
    pub async fn trace_transport(&self) {
        self.stats_handle().trace_transport().await;
    }

    pub async fn add_track(
        &self,
        stream_id: &str,
        track_id: &str,
        codec: Codec,
    ) -> io::Result<OutboundTrack> {
        let (kind, parameters) = codec.parameters();
        let ssrc = (((Uuid::new_v4().as_u128() >> 96) % u128::from(MAX_MS_SDP_SSRC)) as u32)
            .saturating_add(1);
        let track = MediaStreamTrack::new(
            stream_id.into(),
            track_id.into(),
            track_id.into(),
            kind,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters {
                    ssrc: Some(ssrc),
                    ..Default::default()
                },
                codec: parameters.rtp_codec,
                ..Default::default()
            }],
        );
        let track =
            Arc::new(TrackLocalStaticSample::new(Instant::now(), track).map_err(io::Error::other)?);
        let local_track: Arc<dyn TrackLocal> = track.clone();
        self.peer
            .add_track(local_track)
            .await
            .map_err(io::Error::other)?;
        Ok(OutboundTrack {
            track,
            ssrc,
            payload_type: Arc::new(AtomicU8::new(parameters.payload_type)),
        })
    }

    /// Reserve one receive-only video media line before offer creation.
    pub async fn add_video_receiver(&self) -> io::Result<()> {
        self.peer
            .add_transceiver_from_kind(
                RtpCodecKind::Video,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    ..Default::default()
                }),
            )
            .await
            .map(|_| ())
            .map_err(io::Error::other)
    }

    /// Create a Teams offer only after ICE has collected the TURN candidate.
    pub async fn create_offer(&self) -> io::Result<String> {
        let offer = self
            .peer
            .create_offer(None)
            .await
            .map_err(io::Error::other)?;
        self.peer
            .set_local_description(offer)
            .await
            .map_err(io::Error::other)?;
        let mut complete = self.gathering_complete.clone();
        tokio::time::timeout(GATHERING_TIMEOUT, async move {
            while !*complete.borrow() {
                complete.changed().await.map_err(io::Error::other)?;
            }
            Ok::<(), io::Error>(())
        })
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "Teams TURN candidate gathering timed out",
            )
        })??;
        let sdp = self
            .peer
            .local_description()
            .await
            .map(|description| description.sdp)
            .ok_or_else(|| {
                io::Error::other("WebRTC local description is missing after ICE gathering")
            })?;
        self.trace_sdp("local_offer", &sdp);
        if !sdp
            .lines()
            .any(|line| line.starts_with("a=candidate:") && line.contains(" typ relay"))
        {
            return Err(io::Error::other(
                "Teams TURN gathering completed without a relay candidate",
            ));
        }
        self.refresh_receiver_mids().await;
        Ok(sdp)
    }

    pub async fn set_remote_answer(&self, sdp: String) -> io::Result<()> {
        self.trace_sdp("remote_answer", &sdp);
        let answer = RTCSessionDescription::answer(sdp).map_err(io::Error::other)?;
        self.peer
            .set_remote_description(answer)
            .await
            .map_err(io::Error::other)?;
        self.refresh_receiver_mids().await;
        Ok(())
    }

    pub async fn add_remote_candidate(
        &self,
        candidate: String,
        mid: Option<String>,
        line: Option<u16>,
    ) -> io::Result<()> {
        self.peer
            .add_ice_candidate(rtc::peer_connection::transport::RTCIceCandidateInit {
                candidate,
                sdp_mid: mid,
                sdp_mline_index: line,
                ..Default::default()
            })
            .await
            .map_err(io::Error::other)
    }

    pub async fn create_channel(&mut self, label: &str) -> io::Result<usize> {
        let channel = self
            .peer
            .create_data_channel(label, None)
            .await
            .map_err(io::Error::other)?;
        let id = self.next_channel_id;
        self.next_channel_id = self.next_channel_id.wrapping_add(1);
        self.channels.insert(id, channel.clone());
        spawn_data_channel(id, channel, self.events.clone());
        Ok(id)
    }

    pub async fn send_channel_data(&self, id: usize, payload: BytesMut) -> io::Result<()> {
        self.channels
            .get(&id)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "WebRTC data channel is absent")
            })?
            .send(payload)
            .await
            .map_err(io::Error::other)
    }

    /// Receive the next peer, media, or data-channel event from the background driver.
    pub async fn next_event(&mut self) -> io::Result<Event> {
        loop {
            match self.event_receiver.recv().await {
                Some(PeerEvent::Connection(state)) => return Ok(Event::Connection(state)),
                Some(PeerEvent::Application(event)) => return Ok(event),
                Some(PeerEvent::RemoteTrack(track)) => {
                    // The WebRTC driver attaches its receiver to the transceiver
                    // immediately before emitting on_track. Refresh here as the
                    // earlier SDP-time snapshot may have been taken before that
                    // receiver existed, leaving remote tracks without their MID.
                    self.refresh_receiver_mids().await;
                    let track_id = track.track_id().await.to_string();
                    let stream_id = track.stream_id().await.to_string();
                    let codec = match track.kind().await {
                        RtpCodecKind::Audio => Codec::Opus,
                        RtpCodecKind::Video => Codec::H264,
                        _ => continue,
                    };
                    let screen_share = is_screen_share_track(&stream_id, &track_id);
                    crate::startup_trace::meeting_event(
                        "meeting_remote_track_opened",
                        self.generation,
                        &self.operation,
                        &format!(
                            "codec={codec:?} screen_share={screen_share} track_hash={}",
                            crate::startup_trace::short_hash(&track_id)
                        ),
                    );
                    spawn_remote_track(
                        track,
                        track_id.clone(),
                        codec,
                        screen_share,
                        self.audio_level_extension_id,
                        self.receiver_mids.clone(),
                        self.generation,
                        self.operation.clone(),
                        self.events.clone(),
                    );
                }
                Some(PeerEvent::DataChannel(channel)) => {
                    let id = channel.id();
                    spawn_data_channel(id, channel, self.events.clone());
                }
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "WebRTC peer event stream closed",
                    ));
                }
            }
        }
    }

    /// Close the peer connection and release its ICE/TURN allocations.
    pub async fn close(self) -> io::Result<()> {
        self.peer.close().await.map_err(io::Error::other)
    }
}

fn is_screen_share_track(stream_id: &str, track_id: &str) -> bool {
    stream_id.starts_with("applicationsharingVideo-")
        || stream_id.eq_ignore_ascii_case("applicationsharing-video")
        || track_id.starts_with("applicationsharingVideo-")
        || track_id.eq_ignore_ascii_case("applicationsharing-video")
}

fn spawn_data_channel(id: usize, channel: Arc<dyn DataChannel>, events: mpsc::Sender<PeerEvent>) {
    tokio::spawn(async move {
        while let Some(event) = channel.poll().await {
            let event = match event {
                DataChannelEvent::OnOpen => Some(Event::ChannelOpen(id)),
                DataChannelEvent::OnMessage(message) => Some(Event::ChannelData {
                    id,
                    payload: message.data.freeze(),
                }),
                DataChannelEvent::OnClose => {
                    let _ = events
                        .send(PeerEvent::Application(Event::ChannelClosed(id)))
                        .await;
                    break;
                }
                _ => None,
            };
            if let Some(event) = event
                && events.send(PeerEvent::Application(event)).await.is_err()
            {
                break;
            }
        }
    });
}

fn spawn_remote_track(
    track: Arc<dyn TrackRemote>,
    track_id: String,
    codec: Codec,
    screen_share: bool,
    audio_level_extension_id: Option<u8>,
    receiver_mids: Arc<RwLock<HashMap<RTCRtpReceiverId, String>>>,
    generation: u64,
    operation: String,
    events: mpsc::Sender<PeerEvent>,
) {
    tokio::spawn(async move {
        let mut depacketizer = H264Depacketizer::default();
        let mut traced_first_video_access_unit = false;
        let mut mid = None;
        while let Some(event) = track.poll().await {
            match event {
                TrackRemoteEvent::OnOpen(info) => {
                    mid = receiver_mids.read().await.get(&info.receiver_id).cloned();
                    crate::startup_trace::meeting_event(
                        "meeting_remote_track_mid_resolution",
                        generation,
                        &operation,
                        &format!(
                            "codec={codec:?} receiver_id={:?} mid={}",
                            info.receiver_id,
                            mid.as_deref().unwrap_or("unknown")
                        ),
                    );
                    if events
                        .send(PeerEvent::Application(Event::TrackOpened {
                            track_id: track_id.clone(),
                            codec,
                            screen_share,
                            mid: mid.clone(),
                        }))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                TrackRemoteEvent::OnRtpPacket(packet) if codec == Codec::H264 => {
                    let sequence = packet.header.sequence_number;
                    let timestamp = packet.header.timestamp;
                    let marker = packet.header.marker;
                    let source_id = packet.header.ssrc;
                    let Some(annex_b) =
                        depacketizer.push(sequence, timestamp, marker, &packet.payload)
                    else {
                        continue;
                    };
                    if !traced_first_video_access_unit {
                        traced_first_video_access_unit = true;
                        crate::startup_trace::meeting_event(
                            "meeting_remote_video_access_unit",
                            generation,
                            &operation,
                            &format!(
                                "screen_share={screen_share} mid={} track_hash={} source_hash={} bytes={}",
                                mid.as_deref().unwrap_or("unknown"),
                                crate::startup_trace::short_hash(&track_id),
                                crate::startup_trace::short_hash(&source_id.to_string()),
                                annex_b.len()
                            ),
                        );
                    }
                    let event = Event::VideoAccessUnit {
                        track_id: track_id.clone(),
                        mid: mid.clone(),
                        screen_share,
                        source_id,
                        timestamp,
                        annex_b,
                    };
                    if events.send(PeerEvent::Application(event)).await.is_err() {
                        break;
                    }
                }
                TrackRemoteEvent::OnRtpPacket(packet) if codec == Codec::Opus => {
                    let source_id = packet.header.ssrc;
                    let audio_level = audio_level_extension_id
                        .and_then(|extension_id| packet.header.get_extension(extension_id))
                        .and_then(|payload| payload.first().copied())
                        .map(|value| RemoteAudioLevel {
                            level: value & 0x7f,
                            voice: value & 0x80 != 0,
                        });
                    let event = Event::Media {
                        track_id: track_id.clone(),
                        packet: MediaPacket {
                            sequence: packet.header.sequence_number,
                            timestamp: packet.header.timestamp,
                            marker: packet.header.marker,
                            source_id,
                            audio_level,
                            payload: packet.payload,
                        },
                    };
                    if events.send(PeerEvent::Application(event)).await.is_err() {
                        break;
                    }
                }
                TrackRemoteEvent::OnEnded => break,
                _ => {}
            }
        }
        let _ = events
            .send(PeerEvent::Application(Event::TrackClosed(track_id)))
            .await;
    });
}
