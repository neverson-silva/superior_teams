// Copyright (c) 2026 Daniel Däschle
// SPDX-License-Identifier: MIT
// Adapted from the meeting transport in Superior Teams. See
// crates/app-desktop/src-tauri/teams-signaling/LICENSE for the MIT terms.
//
//! Teams WebRTC adapter backed by `webrtc` and the platform media ports.

mod h264;
mod teams_turn;
mod video_jitter;
mod video_send_clock;
pub use h264::H264Depacketizer;
pub use teams_turn::resolve_relay_server;

use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{
        Arc, RwLock as StdRwLock,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use bytes::{Bytes, BytesMut};
use rtc::peer_connection::configuration::media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS};
use rtc::rtp_transceiver::rtp_sender::{
    RTCPFeedback, RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters,
    RTCRtpEncodingParameters, RTCRtpHeaderExtensionCapability, RtpCodecKind, TYPE_RTCP_FB_CCM,
    TYPE_RTCP_FB_GOOG_REMB, TYPE_RTCP_FB_NACK,
};
use rtc_interceptor::Slot;
use rtc_media::Sample;
use rtc_shared::marshal::{Marshal, MarshalSize};
use tokio::sync::{Notify, RwLock, broadcast, mpsc, watch};
use uuid::Uuid;
use webrtc::{
    data_channel::{DataChannel, DataChannelEvent},
    media_stream::{
        MediaStreamTrack,
        track_local::{TrackLocal, static_sample::TrackLocalStaticSample},
        track_remote::{TrackRemote, TrackRemoteEvent},
    },
    peer_connection::{
        MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler,
        RTCConfigurationBuilder, RTCIceCandidateInit, RTCIceConnectionState, RTCIceGatheringState,
        RTCIceServer, RTCIceTransportPolicy, RTCPeerConnectionIceErrorEvent,
        RTCPeerConnectionIceEvent, RTCPeerConnectionState, RTCSessionDescription, RTCStatsReport,
        RTCStatsReportEntry, Registry, StatsSelector, register_default_interceptors,
    },
    rtp_transceiver::{RTCRtpReceiverId, RTCRtpTransceiverDirection, RTCRtpTransceiverInit},
};

const GATHERING_TIMEOUT: Duration = Duration::from_secs(20);
const PEER_EVENT_QUEUE_CAPACITY: usize = 64;
const PEER_CONTROL_QUEUE_CAPACITY: usize = 64;
const OPUS_PAYLOAD_TYPE: u8 = 111;
// Teams answers the baseline H.264 video line with PT 107. The RTC sender
// validates packets against the local payload mapping, so offer that same PT.
const H264_PAYLOAD_TYPE: u8 = 107;
const REMOTE_VIDEO_RTP_STALL_TIMEOUT: Duration = Duration::from_millis(750);
const MAX_MS_SDP_SSRC: u32 = 4_294_967_040;

/// Teams TURN grant. The TURN client performs the standard realm challenge
/// with these short-lived credentials during ICE gathering.
pub struct TurnGrant {
    pub server: SocketAddr,
    pub username: String,
    pub password: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Codec {
    Opus,
    H264,
}

impl Codec {
    fn parameters(self) -> (RtpCodecKind, RTCRtpCodecParameters) {
        let (kind, payload_type, mime, clock_rate, channels, fmtp, rtcp_feedback) = match self {
            Self::Opus => (
                RtpCodecKind::Audio,
                OPUS_PAYLOAD_TYPE,
                MIME_TYPE_OPUS,
                48_000,
                2,
                "minptime=10",
                Vec::new(),
            ),
            Self::H264 => (
                RtpCodecKind::Video,
                H264_PAYLOAD_TYPE,
                MIME_TYPE_H264,
                90_000,
                0,
                "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e028;max-fs=8160;max-mbps=244800",
                vec![
                    RTCPFeedback {
                        typ: TYPE_RTCP_FB_NACK.to_owned(),
                        parameter: String::new(),
                    },
                    RTCPFeedback {
                        typ: TYPE_RTCP_FB_NACK.to_owned(),
                        parameter: "pli".to_owned(),
                    },
                    RTCPFeedback {
                        typ: TYPE_RTCP_FB_CCM.to_owned(),
                        parameter: "fir".to_owned(),
                    },
                    RTCPFeedback {
                        typ: TYPE_RTCP_FB_GOOG_REMB.to_owned(),
                        parameter: String::new(),
                    },
                ],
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
                    rtcp_feedback,
                },
                payload_type,
            },
        )
    }
}

/// Encoded local media track. The WebRTC library owns RTP packetization,
/// sequencing, SRTP, and transport; callers provide codec access units.
struct TextHeaderExtension(Bytes);

impl MarshalSize for TextHeaderExtension {
    fn marshal_size(&self) -> usize {
        self.0.len()
    }
}

impl Marshal for TextHeaderExtension {
    fn marshal_to(&self, buf: &mut [u8]) -> webrtc::error::Result<usize> {
        if buf.len() < self.0.len() {
            return Err(webrtc::error::Error::ErrBufferTooSmall);
        }
        buf[..self.0.len()].copy_from_slice(&self.0);
        Ok(self.0.len())
    }
}

#[derive(Clone)]
pub struct OutboundTrack {
    track: Arc<TrackLocalStaticSample>,
    ssrc: u32,
    payload_type: Arc<AtomicU8>,
    mid: Arc<StdRwLock<Option<String>>>,
    rtp_stream_id: Option<Bytes>,
    video_clock: Option<Arc<tokio::sync::Mutex<video_send_clock::VideoSendClock>>>,
}

impl OutboundTrack {
    pub fn ssrc(&self) -> u32 {
        self.ssrc
    }

    pub fn set_payload_type(&self, payload_type: u8) {
        self.payload_type.store(payload_type, Ordering::Relaxed);
    }

    pub fn set_mid(&self, mid: String) {
        if let Ok(mut slot) = self.mid.write() {
            *slot = Some(mid);
        }
    }

    pub async fn write_sample(
        &self,
        data: Bytes,
        timestamp: Instant,
        duration: Duration,
    ) -> io::Result<()> {
        // StaticSample advances RTP time from duration, not Sample.timestamp.
        // Advance the video clock with an empty sample before this picture, then
        // emit its payload with zero duration. Empty H.264 samples produce no RTP.
        // This keeps capture gaps, overload drops and camera restarts on the
        // same 90 kHz timeline without buffering a picture to learn its duration.
        let mut video_clock = match &self.video_clock {
            Some(clock) => Some(clock.lock().await),
            None => None,
        };
        if let Some(clock) = video_clock.as_mut() {
            let advance = clock.advance(timestamp);
            if !advance.is_zero() {
                let mut gap = Sample::new(timestamp);
                gap.duration = advance;
                self.track
                    .write_sample(
                        self.ssrc,
                        self.payload_type.load(Ordering::Relaxed),
                        &gap,
                        &[],
                    )
                    .await
                    .map_err(io::Error::other)?;
            }
        }
        let sample = Sample {
            data,
            timestamp,
            duration: if video_clock.is_some() {
                Duration::ZERO
            } else {
                duration
            },
            ..Sample::new(timestamp)
        };
        let mid_bytes = self.mid.read().ok().and_then(|slot| {
            slot.as_ref()
                .map(|mid| Bytes::from(mid.as_bytes().to_vec()))
        });
        let mut extensions = Vec::with_capacity(2);
        if let Some(mid_bytes) = mid_bytes {
            extensions.push(rtc_rtp::extension::HeaderExtension::Custom {
                uri: std::borrow::Cow::Borrowed("urn:ietf:params:rtp-hdrext:sdes:mid"),
                extension: Box::new(TextHeaderExtension(mid_bytes)),
            });
        }
        if let Some(rtp_stream_id) = self.rtp_stream_id.as_ref() {
            extensions.push(rtc_rtp::extension::HeaderExtension::Custom {
                uri: std::borrow::Cow::Borrowed("urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id"),
                extension: Box::new(TextHeaderExtension(rtp_stream_id.clone())),
            });
        }
        self.track
            .write_sample(
                self.ssrc,
                self.payload_type.load(Ordering::Relaxed),
                &sample,
                &extensions,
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
    pub contributing_sources: Vec<u32>,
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
    /// Worst round-trip time reported by the remote receiver for an outbound
    /// stream. Missing receiver reports remain unavailable instead of being
    /// inferred from local timestamps.
    pub round_trip_ms: Option<f32>,
    /// Cumulative RTP byte counters, used by the call owner to calculate a
    /// measured bitrate between consecutive snapshots.
    pub bytes_sent: u64,
    pub bytes_received: u64,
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
        received_at: Instant,
        #[cfg(feature = "dev-profiling")]
        peer_event_queue_depth: usize,
        frame_sequence: u64,
        damage_generation: u64,
        recovery: Arc<AtomicBool>,
        recovery_notify: Arc<Notify>,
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
    control_overflow: watch::Sender<bool>,
    gathering_complete: watch::Sender<bool>,
    generation: u64,
    operation: String,
}

impl MeetingPeerHandler {
    fn publish_control_event(&self, event: PeerEvent) {
        // WebRTC invokes these callbacks on its driver. Waiting for the call loop
        // to drain a queue could block the driver while that loop awaits WebRTC.
        if matches!(
            self.events.try_send(event),
            Err(mpsc::error::TrySendError::Full(_))
        ) {
            self.control_overflow.send_replace(true);
        }
    }
}

#[cfg(test)]
mod peer_handler_tests {
    use super::*;

    #[tokio::test]
    async fn connection_events_precede_queued_media() {
        let mut peer = RtcPeer::bind_relay(
            "127.0.0.1:0".parse().unwrap(),
            TurnGrant {
                server: "127.0.0.1:9".parse().unwrap(),
                username: "local-test".to_owned(),
                password: "local-test".to_owned(),
            },
            0,
            "control-priority-test",
        )
        .await
        .unwrap();
        // No offer or gathering: exercise the production queues with a real
        // driver, without contacting the configured relay or using devices.
        peer.events
            .try_send(PeerEvent::Application(Event::ChannelClosed(7)))
            .unwrap();
        let (control, receiver) = mpsc::channel(1);
        peer.control_receiver = receiver;
        let handler = MeetingPeerHandler {
            events: control,
            control_overflow: watch::channel(false).0,
            gathering_complete: watch::channel(false).0,
            generation: 0,
            operation: "test".to_owned(),
        };
        handler.publish_control_event(PeerEvent::Connection(ConnectionState::Failed));
        assert!(matches!(
            peer.next_event().await.unwrap(),
            Event::Connection(ConnectionState::Failed)
        ));
        assert!(matches!(
            peer.next_event().await.unwrap(),
            Event::ChannelClosed(7)
        ));
        peer.close().await.unwrap();
    }

    #[tokio::test]
    async fn reports_control_queue_overflow_without_waiting_for_a_consumer() {
        let (events, mut receiver) = mpsc::channel(1);
        let (control_overflow, overflow) = watch::channel(false);
        let (gathering_complete, _) = watch::channel(false);
        let handler = MeetingPeerHandler {
            events,
            control_overflow,
            gathering_complete,
            generation: 0,
            operation: "test".to_owned(),
        };
        handler
            .on_connection_state_change(RTCPeerConnectionState::Connecting)
            .await;
        assert!(!*overflow.borrow());
        tokio::time::timeout(
            Duration::from_secs(1),
            handler.on_connection_state_change(RTCPeerConnectionState::Connected),
        )
        .await
        .expect("the callback must return even when its queue is full");
        assert!(*overflow.borrow());
        assert!(matches!(
            receiver.try_recv(),
            Ok(PeerEvent::Connection(ConnectionState::Connecting))
        ));
        assert!(
            *overflow.borrow(),
            "draining the queue must not clear a dropped event"
        );
    }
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
        self.publish_control_event(PeerEvent::Connection(state));
    }

    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        self.publish_control_event(PeerEvent::RemoteTrack(track));
    }

    async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
        self.publish_control_event(PeerEvent::DataChannel(channel));
    }
}

pub struct RtcPeer {
    video_expiry: broadcast::Sender<video_jitter::VideoExpiry>,
    event_tasks: tokio::task::JoinSet<()>,
    peer: Arc<dyn PeerConnection>,
    runtime: tokio::runtime::Handle,
    transport_closed: bool,
    receiver_mids: Arc<RwLock<HashMap<RTCRtpReceiverId, String>>>,
    remote_video_feedback: Arc<RwLock<HashMap<String, VideoFeedbackCapabilities>>>,
    events: mpsc::Sender<PeerEvent>,
    event_receiver: mpsc::Receiver<PeerEvent>,
    control_receiver: mpsc::Receiver<PeerEvent>,
    control_overflow: watch::Receiver<bool>,
    gathering_complete: watch::Receiver<bool>,
    channels: HashMap<usize, Arc<dyn DataChannel>>,
    next_channel_id: usize,
    audio_level_extension_id: Option<u8>,
    generation: u64,
    operation: String,
    pending_remote_track: Option<Arc<dyn TrackRemote>>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct VideoFeedbackCapabilities {
    pli: bool,
    fir: bool,
}

/// Read recovery feedback from the remote SDP, scoped to each H.264 media
/// section. TrackRemote::codec() returns the registered codec parameters on
/// this backend and can omit feedback negotiated in SDP, which would disable
/// PLI/FIR recovery even when the peer explicitly offered it.
fn remote_h264_feedback_by_mid(sdp: &str) -> HashMap<String, VideoFeedbackCapabilities> {
    let Ok(description) = super::meeting_sdp::parse(sdp) else {
        return HashMap::new();
    };

    description
        .media
        .into_iter()
        .filter(|media| media.kind.eq_ignore_ascii_case("video"))
        .filter_map(|media| {
            let mid = media.mid()?.to_owned();
            let h264_payloads = media
                .values("rtpmap")
                .filter_map(|value| value.split_once(' '))
                .filter_map(|(payload, encoding)| {
                    encoding
                        .split('/')
                        .next()
                        .is_some_and(|codec| codec.eq_ignore_ascii_case("h264"))
                        .then_some(payload)
                })
                .collect::<Vec<_>>();
            if h264_payloads.is_empty() {
                return None;
            }

            let mut capabilities = VideoFeedbackCapabilities::default();
            for feedback in media.values("rtcp-fb") {
                let mut fields = feedback.split_whitespace();
                let Some(scope) = fields.next() else {
                    continue;
                };
                let applies_to_h264 = scope == "*" || h264_payloads.contains(&scope);
                if !applies_to_h264 {
                    continue;
                }
                let (Some(kind), Some(parameter)) = (fields.next(), fields.next()) else {
                    continue;
                };
                if kind.eq_ignore_ascii_case("nack") && parameter.eq_ignore_ascii_case("pli") {
                    capabilities.pli = true;
                } else if kind.eq_ignore_ascii_case("ccm") && parameter.eq_ignore_ascii_case("fir")
                {
                    capabilities.fir = true;
                }
            }
            Some((mid, capabilities))
        })
        .collect()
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
    use super::{VideoFeedbackCapabilities, remote_h264_feedback_by_mid, rtp_jitter_ms};

    #[test]
    fn converts_rtp_clock_ticks_to_milliseconds_per_codec() {
        assert_eq!(rtp_jitter_ms(960.0, "audio"), Some(20.0));
        assert_eq!(rtp_jitter_ms(1_800.0, "video"), Some(20.0));
        assert_eq!(rtp_jitter_ms(f64::NAN, "audio"), None);
        assert_eq!(rtp_jitter_ms(10.0, "data"), None);
    }

    #[test]
    fn scopes_keyframe_feedback_to_the_h264_media_section_and_payload() {
        let sdp = concat!(
            "v=0\r\n",
            "o=- 1 1 IN IP4 127.0.0.1\r\n",
            "s=-\r\n",
            "t=0 0\r\n",
            "m=audio 9 RTP/AVP 111\r\n",
            "a=mid:0\r\n",
            "a=rtcp-fb:* nack pli\r\n",
            "m=video 9 RTP/AVP 107 109\r\n",
            "a=mid:1\r\n",
            "a=rtpmap:107 H264/90000\r\n",
            "a=rtcp-fb:* nack pli\r\n",
            "a=rtcp-fb:109 ccm fir\r\n",
            "m=video 9 RTP/AVP 108\r\n",
            "a=mid:2\r\n",
            "a=rtpmap:108 H264/90000\r\n",
            "a=rtcp-fb:108 ccm fir\r\n",
        );

        let feedback = remote_h264_feedback_by_mid(sdp);

        assert_eq!(
            feedback.get("1"),
            Some(&VideoFeedbackCapabilities {
                pli: true,
                fir: false
            })
        );
        assert_eq!(
            feedback.get("2"),
            Some(&VideoFeedbackCapabilities {
                pli: false,
                fir: true
            })
        );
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
        let mut bytes_received = 0_u64;
        let inbound = report
            .inbound_rtp_streams()
            .map(|stream| {
                bytes_received = bytes_received.saturating_add(stream.bytes_received);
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
        let mut bytes_sent = 0_u64;
        let outbound = report
            .iter()
            .filter_map(|entry| {
                if let RTCStatsReportEntry::OutboundRtp(stream) = entry {
                    bytes_sent = bytes_sent.saturating_add(stream.sent_rtp_stream_stats.bytes_sent);
                    return None;
                }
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
        let round_trip_ms = report
            .iter()
            .filter_map(|entry| {
                let RTCStatsReportEntry::RemoteInboundRtp(stream) = entry else {
                    return None;
                };
                let milliseconds = stream.round_trip_time * 1000.0;
                (milliseconds.is_finite() && milliseconds >= 0.0).then_some(milliseconds as f32)
            })
            .reduce(f32::max);
        Ok(StreamQualitySnapshot {
            inbound,
            outbound,
            round_trip_ms,
            bytes_sent,
            bytes_received,
        })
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
                        "phase=pair state={:?} nominated={} current_rtt_ms={:.2} total_rtt_ms={:.2} available_in_bps={:.0} available_out_bps={:.0} requests_sent={} requests_received={} responses_sent={} responses_received={}",
                        pair.state,
                        pair.nominated,
                        pair.current_round_trip_time * 1000.0,
                        pair.total_round_trip_time * 1000.0,
                        pair.available_incoming_bitrate,
                        pair.available_outgoing_bitrate,
                        pair.requests_sent,
                        pair.requests_received,
                        pair.responses_sent,
                        pair.responses_received
                    )
                }
                RTCStatsReportEntry::Transport(transport) => format!(
                    "phase=transport ice={:?} ice_role={:?} dtls={:?} dtls_role={:?} srtp={} dtls_cipher={} packets_sent={} packets_received={} bytes_sent={} bytes_received={}",
                    transport.ice_state,
                    transport.ice_role,
                    transport.dtls_state,
                    transport.dtls_role,
                    transport.srtp_cipher,
                    transport.dtls_cipher,
                    transport.packets_sent,
                    transport.packets_received,
                    transport.bytes_sent,
                    transport.bytes_received,
                ),
                RTCStatsReportEntry::InboundRtp(stream) => {
                    inbound_streams += 1;
                    let received = &stream.received_rtp_stream_stats;
                    let jitter_ms =
                        rtp_jitter_ms(received.jitter, &received.rtp_stream_stats.kind.to_string());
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
                        "phase=outbound_rtp kind={} mid={} rid={} ssrc={} active={} packets_sent={} bytes_sent={} nack={} pli={} fir={} frames_encoded={} frames_sent={} fps={:.1} frame_width={} frame_height={} encoder={} quality_limit={:?}",
                        sent.rtp_stream_stats.kind,
                        stream.mid,
                        stream.rid,
                        sent.rtp_stream_stats.ssrc,
                        stream.active,
                        sent.packets_sent,
                        sent.bytes_sent,
                        stream.nack_count,
                        stream.pli_count,
                        stream.fir_count,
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
        for kind in [RtpCodecKind::Audio, RtpCodecKind::Video] {
            media
                .register_header_extension(
                    RTCRtpHeaderExtensionCapability {
                        uri: "urn:ietf:params:rtp-hdrext:sdes:mid".to_owned(),
                    },
                    kind,
                    Some(RTCRtpTransceiverDirection::Sendrecv),
                )
                .map_err(io::Error::other)?;
        }
        let (video_expiry, _) = broadcast::channel(32);
        let registry = register_default_interceptors(Registry::new(), &mut media)
            .map_err(io::Error::other)?
            .with(
                Slot::JitterBuffer,
                video_jitter::VideoJitter::new(video_expiry.clone()),
            );
        let configuration = RTCConfigurationBuilder::new()
            .with_ice_servers(vec![RTCIceServer {
                urls: vec![format!("turn:{}?transport=udp", grant.server)],
                username: grant.username,
                credential: grant.password,
                ..Default::default()
            }])
            .with_ice_transport_policy(RTCIceTransportPolicy::Relay)
            .build();
        let (events, event_receiver) = mpsc::channel(PEER_EVENT_QUEUE_CAPACITY);
        let (control_events, control_receiver) = mpsc::channel(PEER_CONTROL_QUEUE_CAPACITY);
        let (control_overflow_sender, control_overflow) = watch::channel(false);
        let (gathering_sender, gathering_complete) = watch::channel(false);
        let handler = MeetingPeerHandler {
            events: control_events,
            control_overflow: control_overflow_sender,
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
            video_expiry,
            event_tasks: tokio::task::JoinSet::new(),
            peer: Arc::new(peer),
            runtime: tokio::runtime::Handle::current(),
            transport_closed: false,
            receiver_mids,
            remote_video_feedback: Arc::new(RwLock::new(HashMap::new())),
            events,
            event_receiver,
            control_receiver,
            control_overflow,
            gathering_complete,
            channels: HashMap::new(),
            next_channel_id: 0,
            audio_level_extension_id: None,
            generation,
            operation: operation.to_owned(),
            pending_remote_track: None,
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
        rtp_stream_id: Option<&str>,
    ) -> io::Result<OutboundTrack> {
        let (kind, parameters) = codec.parameters();
        let ssrc = (((Uuid::new_v4().as_u128() >> 96) % u128::from(MAX_MS_SDP_SSRC - 100)) as u32)
            .saturating_add(1);
        let track = MediaStreamTrack::new(
            stream_id.into(),
            track_id.into(),
            track_id.into(),
            kind,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters {
                    rid: rtp_stream_id.unwrap_or_default().to_owned(),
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
            .add_transceiver_from_track(
                local_track,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Sendrecv,
                    ..Default::default()
                }),
            )
            .await
            .map_err(io::Error::other)?;
        Ok(OutboundTrack {
            track,
            ssrc,
            payload_type: Arc::new(AtomicU8::new(parameters.payload_type)),
            mid: Arc::new(StdRwLock::new(None)),
            rtp_stream_id: rtp_stream_id.map(|id| Bytes::copy_from_slice(id.as_bytes())),
            video_clock: (codec == Codec::H264).then(|| {
                Arc::new(tokio::sync::Mutex::new(
                    video_send_clock::VideoSendClock::default(),
                ))
            }),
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

    /// Answer an incoming Teams offer on this same peer. Track objects are
    /// reserved before applying the offer; receiving video remains available
    /// when the user explicitly chooses an audio-only answer.
    pub async fn create_incoming_answer(&self, sdp: String, camera: bool) -> io::Result<String> {
        self.trace_sdp("remote_offer", &sdp);
        let parsed_sdp = super::meeting_sdp::parse(&sdp).map_err(io::Error::other)?;
        let video_mids = parsed_sdp
            .media
            .iter()
            .filter(|line| line.kind == "video")
            .filter_map(|line| line.mid().map(str::to_owned))
            .collect::<Vec<_>>();
        *self.remote_video_feedback.write().await = remote_h264_feedback_by_mid(&sdp);
        self.peer
            .set_remote_description(RTCSessionDescription::offer(sdp).map_err(io::Error::other)?)
            .await
            .map_err(io::Error::other)?;
        let mut first_video = true;
        for transceiver in self.peer.get_transceivers().await {
            if transceiver
                .mid()
                .await
                .map_err(io::Error::other)?
                .is_some_and(|mid| video_mids.contains(&mid))
            {
                if first_video {
                    if !camera {
                        transceiver
                            .set_direction(RTCRtpTransceiverDirection::Recvonly)
                            .await
                            .map_err(io::Error::other)?;
                    }
                    first_video = false;
                }
            }
        }
        let answer = self
            .peer
            .create_answer(None)
            .await
            .map_err(io::Error::other)?;
        self.peer
            .set_local_description(answer)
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
            io::Error::new(io::ErrorKind::TimedOut, "Incoming ICE gathering timed out")
        })??;
        self.refresh_receiver_mids().await;
        self.peer
            .local_description()
            .await
            .map(|description| description.sdp)
            .ok_or_else(|| io::Error::other("Missing incoming answer"))
    }

    pub async fn track_mid(&self, track: &OutboundTrack) -> Option<String> {
        let target_ssrc = track.ssrc();
        for transceiver in self.peer.get_transceivers().await {
            let Ok(Some(mid)) = transceiver.mid().await else {
                continue;
            };
            let Ok(Some(sender)) = transceiver.sender().await else {
                continue;
            };
            let Ok(parameters) = sender.get_parameters().await else {
                continue;
            };
            if parameters
                .encodings
                .iter()
                .any(|encoding| encoding.rtp_coding_parameters.ssrc == Some(target_ssrc))
            {
                return Some(mid);
            }
        }
        None
    }

    pub async fn sender_codec_payload_type(&self, mid: &str, codec: &str) -> Option<u8> {
        for transceiver in self.peer.get_transceivers().await {
            let Ok(Some(transceiver_mid)) = transceiver.mid().await else {
                continue;
            };
            if transceiver_mid != mid {
                continue;
            }
            let Ok(Some(sender)) = transceiver.sender().await else {
                continue;
            };
            let Ok(parameters) = sender.get_parameters().await else {
                continue;
            };
            return parameters.rtp_parameters.codecs.iter().find_map(|entry| {
                let name = entry.rtp_codec.mime_type.split('/').nth(1)?;
                name.eq_ignore_ascii_case(codec)
                    .then_some(entry.payload_type)
            });
        }
        None
    }

    async fn trace_transceivers(&self) {
        if !crate::startup_trace::meeting_enabled() {
            return;
        }
        for transceiver in self.peer.get_transceivers().await {
            let mid = transceiver
                .mid()
                .await
                .ok()
                .flatten()
                .unwrap_or_else(|| "-".to_owned());
            let direction = transceiver
                .direction()
                .await
                .map_or_else(|_| "err".to_owned(), |d| format!("{d:?}"));
            let current_direction = transceiver
                .current_direction()
                .await
                .map_or_else(|_| "err".to_owned(), |d| format!("{d:?}"));
            let sender_summary = match transceiver.sender().await {
                Ok(Some(sender)) => match sender.get_parameters().await {
                    Ok(params) => {
                        let codecs = params
                            .rtp_parameters
                            .codecs
                            .iter()
                            .map(|c| format!("{}:{}", c.rtp_codec.mime_type, c.payload_type))
                            .collect::<Vec<_>>()
                            .join(",");
                        let ssrcs = params
                            .encodings
                            .iter()
                            .filter_map(|e| e.rtp_coding_parameters.ssrc)
                            .map(|s| s.to_string())
                            .collect::<Vec<_>>()
                            .join(",");
                        let exts = params
                            .rtp_parameters
                            .header_extensions
                            .iter()
                            .map(|e| format!("{}:{}", e.id, e.uri))
                            .collect::<Vec<_>>()
                            .join(",");
                        format!("codecs=[{codecs}] ssrcs=[{ssrcs}] exts=[{exts}]")
                    }
                    Err(error) => format!("params_err={error}"),
                },
                Ok(None) => "sender=none".to_owned(),
                Err(error) => format!("sender_err={error}"),
            };
            crate::startup_trace::meeting_event(
                "meeting_rtc_transceiver",
                self.generation,
                &self.operation,
                &format!(
                    "mid={mid} dir={direction} current_dir={current_direction} {sender_summary}"
                ),
            );
        }
    }

    pub async fn set_remote_answer(&self, sdp: String) -> io::Result<()> {
        self.trace_sdp("remote_answer", &sdp);
        let remote_video_feedback = remote_h264_feedback_by_mid(&sdp);
        let answer = RTCSessionDescription::answer(sdp).map_err(io::Error::other)?;
        self.peer
            .set_remote_description(answer)
            .await
            .map_err(io::Error::other)?;
        *self.remote_video_feedback.write().await = remote_video_feedback;
        self.refresh_receiver_mids().await;
        self.trace_transceivers().await;
        Ok(())
    }

    pub async fn add_remote_candidate(
        &self,
        candidate: String,
        mid: Option<String>,
        line: Option<u16>,
    ) -> io::Result<()> {
        self.peer
            .add_ice_candidate(RTCIceCandidateInit {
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
        self.event_tasks
            .spawn(read_data_channel(id, channel, self.events.clone()));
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
            if *self.control_overflow.borrow() {
                return Err(io::Error::other("WebRTC control event queue overflowed"));
            }
            let event = if let Some(track) = self.pending_remote_track.clone() {
                Some(PeerEvent::RemoteTrack(track))
            } else {
                tokio::select! {
                    // Connection failure and track lifecycle must remain responsive
                    // while the bounded media queue is continuously ready.
                    biased;
                    overflow = self.control_overflow.wait_for(|overflow| *overflow) => {
                        return match overflow {
                            Ok(_) => Err(io::Error::other("WebRTC control event queue overflowed")),
                            Err(_) => Err(io::Error::new(
                                io::ErrorKind::BrokenPipe,
                                "WebRTC control event stream closed",
                            )),
                        };
                    }
                    event = self.control_receiver.recv() => event,
                    result = self.event_tasks.join_next(), if !self.event_tasks.is_empty() => {
                        if let Some(Err(error)) = result {
                            return Err(io::Error::other(error));
                        }
                        continue;
                    }
                    event = self.event_receiver.recv() => event,
                }
            };
            match event {
                Some(PeerEvent::Connection(state)) => return Ok(Event::Connection(state)),
                Some(PeerEvent::Application(event)) => {
                    #[cfg(feature = "dev-profiling")]
                    let mut event = event;
                    #[cfg(feature = "dev-profiling")]
                    if let Event::VideoAccessUnit {
                        peer_event_queue_depth,
                        ..
                    } = &mut event
                    {
                        *peer_event_queue_depth = self.event_receiver.len();
                    }
                    return Ok(event);
                }
                Some(PeerEvent::RemoteTrack(track)) => {
                    // Keep ownership across awaits: the call loop polls this future in a
                    // select!, and cancellation must not lose an already dequeued track.
                    self.pending_remote_track = Some(track.clone());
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
                        _ => {
                            self.pending_remote_track = None;
                            continue;
                        }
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
                    self.pending_remote_track = None;
                    self.event_tasks.spawn(read_remote_track(
                        track,
                        track_id.clone(),
                        codec,
                        screen_share,
                        self.audio_level_extension_id,
                        self.receiver_mids.clone(),
                        self.remote_video_feedback.clone(),
                        self.video_expiry.subscribe(),
                        self.generation,
                        self.operation.clone(),
                        self.events.clone(),
                    ));
                }
                Some(PeerEvent::DataChannel(channel)) => {
                    let id = channel.id();
                    self.event_tasks
                        .spawn(read_data_channel(id, channel, self.events.clone()));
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
    pub async fn close(mut self) -> io::Result<()> {
        self.control_receiver.close();
        self.event_receiver.close();
        self.event_tasks.abort_all();
        let result = self.peer.close().await.map_err(io::Error::other);
        self.transport_closed = result.is_ok();
        self.event_tasks.shutdown().await;
        result
    }
}

impl Drop for RtcPeer {
    fn drop(&mut self) {
        if self.transport_closed {
            return;
        }
        self.control_receiver.close();
        self.event_receiver.close();
        self.event_tasks.abort_all();
        // When the call future is cancelled, WebRTC's default driver still
        // needs an explicit close. Dispatch cleanup on the runtime that owns it.
        let peer = self.peer.clone();
        self.runtime.spawn(async move {
            let _ = peer.close().await;
        });
    }
}

fn is_screen_share_track(stream_id: &str, track_id: &str) -> bool {
    stream_id.starts_with("applicationsharingVideo-")
        || stream_id.eq_ignore_ascii_case("applicationsharing-video")
        || track_id.starts_with("applicationsharingVideo-")
        || track_id.eq_ignore_ascii_case("applicationsharing-video")
}

async fn read_data_channel(
    id: usize,
    channel: Arc<dyn DataChannel>,
    events: mpsc::Sender<PeerEvent>,
) {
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
}

async fn read_remote_track(
    track: Arc<dyn TrackRemote>,
    track_id: String,
    codec: Codec,
    screen_share: bool,
    audio_level_extension_id: Option<u8>,
    receiver_mids: Arc<RwLock<HashMap<RTCRtpReceiverId, String>>>,
    remote_video_feedback: Arc<RwLock<HashMap<String, VideoFeedbackCapabilities>>>,
    mut video_expiry: broadcast::Receiver<video_jitter::VideoExpiry>,
    generation: u64,
    operation: String,
    events: mpsc::Sender<PeerEvent>,
) {
    let mut depacketizer = H264Depacketizer::default();
    let mut traced_first_video_access_unit = false;
    let mut mid = None;
    let recovery = Arc::new(AtomicBool::new(true));
    let recovery_notify = Arc::new(Notify::new());
    let mut frame_sequence = 0_u64;
    let mut last_source: Option<u32> = None;
    let mut pli_supported = false;
    let mut fir_supported = false;
    let mut fir_sequence_number = 0_u8;
    let mut last_recovery_request_at = None;
    let mut recovery_request_interval = Duration::from_secs(1);
    let mut last_rtp_packet_at = None;
    let mut last_access_unit_at = None;
    let mut video_stall_started_at = None;
    let mut received_rtp_packets = 0_u64;
    let mut received_access_units = 0_u64;
    let track_close_reason;
    let mut peer_queue_drops = 0_u64;
    let mut last_peer_queue_report_at = Instant::now();
    let mut feedback_task = tokio::task::JoinSet::new();
    let mut expiry_observed_at = None;
    let mut recovery_tick = tokio::time::interval(Duration::from_secs(1));
    recovery_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let (track_event_ready, event) = tokio::select! {
            event = track.poll() => (true, event),
            expiry = video_expiry.recv(), if codec == Codec::H264 => {
                match expiry {
                    Ok(expiry) if last_source == Some(expiry.ssrc) => {
                        if !recovery.swap(true, Ordering::AcqRel) {
                            recovery_request_interval = Duration::from_secs(1);
                            expiry_observed_at = None;
                        }
                        expiry_observed_at.get_or_insert(expiry.observed_at);
                        (false, None)
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        track_close_reason = "video_expiry_channel_closed";
                        break;
                    }
                    _ => continue,
                }
            }
            _ = feedback_task.join_next(), if !feedback_task.is_empty() => (false, None),
            _ = recovery_notify.notified(), if codec == Codec::H264 => (false, None),
            _ = recovery_tick.tick(), if codec == Codec::H264 => (false, None),
        };
        if !track_event_ready {
            let now = Instant::now();
            if codec == Codec::H264
                && video_stall_started_at.is_none()
                && last_rtp_packet_at.is_some_and(|last| {
                    now.saturating_duration_since(last) >= REMOTE_VIDEO_RTP_STALL_TIMEOUT
                })
            {
                let last_packet = last_rtp_packet_at.expect("checked above");
                video_stall_started_at = Some(last_packet + REMOTE_VIDEO_RTP_STALL_TIMEOUT);
                recovery.store(true, Ordering::Release);
                if crate::startup_trace::meeting_enabled() {
                    crate::startup_trace::meeting_event(
                        "meeting_remote_video_stall",
                        generation,
                        &operation,
                        &format!(
                            "mid={} track_hash={} source_hash={} silence_ms={} last_access_unit_age_ms={} packets={} access_units={} action=request_keyframe",
                            mid.as_deref().unwrap_or("unknown"),
                            crate::startup_trace::short_hash(&track_id),
                            last_source.map_or_else(
                                || "unknown".to_owned(),
                                |source| crate::startup_trace::short_hash(&source.to_string())
                            ),
                            now.saturating_duration_since(last_packet).as_millis(),
                            last_access_unit_at.map_or_else(
                                || "none".to_owned(),
                                |last| now.saturating_duration_since(last).as_millis().to_string()
                            ),
                            received_rtp_packets,
                            received_access_units,
                        ),
                    );
                }
            }
            let request_rate_limited = last_recovery_request_at.is_some_and(|last| {
                now.saturating_duration_since(last) < recovery_request_interval
            });
            if recovery.load(Ordering::Acquire)
                && (pli_supported || fir_supported)
                && !request_rate_limited
                && feedback_task.is_empty()
                && let Some(media_ssrc) = last_source
            {
                let (request_name, request): (&str, Box<dyn rtc_rtcp::Packet>) = if pli_supported {
                    (
                            "pli",
                            Box::new(
                                rtc_rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication {
                                    sender_ssrc: 0,
                                    media_ssrc,
                                },
                            ),
                        )
                } else {
                    fir_sequence_number = fir_sequence_number.wrapping_add(1);
                    (
                        "fir",
                        Box::new(
                            rtc_rtcp::payload_feedbacks::full_intra_request::FullIntraRequest {
                                sender_ssrc: 0,
                                media_ssrc,
                                fir: vec![
                                    rtc_rtcp::payload_feedbacks::full_intra_request::FirEntry {
                                        ssrc: media_ssrc,
                                        sequence_number: fir_sequence_number,
                                    },
                                ],
                            },
                        ),
                    )
                };
                last_recovery_request_at = Some(now);
                let expiry_observed_at = expiry_observed_at.take();
                let feedback_track = track.clone();
                let feedback_operation = operation.clone();
                let feedback_mid = mid.clone();
                // A pending RTCP write must not hold up this track's RTP reads.
                // The reader owns at most one feedback task and aborts it on exit.
                feedback_task.spawn(async move {
                    let request_started = Instant::now();
                    let result = tokio::time::timeout(
                        Duration::from_millis(200),
                        feedback_track.write_rtcp(vec![request]),
                    )
                    .await;
                    crate::startup_trace::meeting_event(
                        "meeting_video_recovery",
                        generation,
                        &feedback_operation,
                        &format!(
                            "mid={} source_hash={} request={request_name} outcome={} expiry_to_request_us={:?}",
                            feedback_mid.as_deref().unwrap_or("unknown"),
                            crate::startup_trace::short_hash(&media_ssrc.to_string()),
                            if matches!(result, Ok(Ok(()))) {
                                "sent"
                            } else {
                                "failed"
                            },
                            expiry_observed_at
                                .map(|expiry| now.saturating_duration_since(expiry).as_micros()),
                        ),
                    );
                });
                recovery_request_interval = recovery_request_interval
                    .saturating_mul(2)
                    .min(Duration::from_secs(4));
            }
            if !recovery.load(Ordering::Acquire) {
                recovery_request_interval = Duration::from_secs(1);
                expiry_observed_at = None;
            }
            continue;
        }
        let Some(event) = event else {
            track_close_reason = "track_poll_ended";
            break;
        };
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
                    track_close_reason = "application_event_channel_closed";
                    break;
                }
            }
            TrackRemoteEvent::OnRtpPacket(packet) if codec == Codec::H264 => {
                let packet_received_at = Instant::now();
                received_rtp_packets = received_rtp_packets.saturating_add(1);
                if let Some(last_packet) = last_rtp_packet_at
                    && packet_received_at.saturating_duration_since(last_packet)
                        >= REMOTE_VIDEO_RTP_STALL_TIMEOUT
                {
                    let silence = packet_received_at.saturating_duration_since(last_packet);
                    // Silence alone does not imply lost H.264 references.
                    // Keep ordering state: push() validates sequence gaps,
                    // incomplete pictures and malformed fragments below.
                    // SSRC changes retain their explicit reset path.
                    recovery.store(true, Ordering::Release);
                    recovery_notify.notify_one();
                    if crate::startup_trace::meeting_enabled() {
                        crate::startup_trace::meeting_event(
                            "meeting_remote_video_resumed",
                            generation,
                            &operation,
                            &format!(
                                "mid={} track_hash={} source_hash={} silence_ms={} packets={} access_units={} action=validate_rtp_continuity",
                                mid.as_deref().unwrap_or("unknown"),
                                crate::startup_trace::short_hash(&track_id),
                                last_source.map_or_else(
                                    || "unknown".to_owned(),
                                    |source| crate::startup_trace::short_hash(&source.to_string())
                                ),
                                silence.as_millis(),
                                received_rtp_packets,
                                received_access_units,
                            ),
                        );
                    }
                    video_stall_started_at = None;
                }
                last_rtp_packet_at = Some(packet_received_at);
                let sequence = packet.header.sequence_number;
                let timestamp = packet.header.timestamp;
                let marker = packet.header.marker;
                let source_id = packet.header.ssrc;
                if last_source != Some(source_id) {
                    expiry_observed_at = None;
                    let previous_generation = depacketizer.discontinuities;
                    depacketizer = H264Depacketizer::default();
                    depacketizer.discontinuities = previous_generation.saturating_add(1);
                    recovery.store(true, Ordering::Release);
                    recovery_notify.notify_one();
                    last_source = Some(source_id);
                    let sdp_feedback = {
                        let feedback_by_mid = remote_video_feedback.read().await;
                        mid.as_ref()
                            .and_then(|mid| feedback_by_mid.get(mid))
                            .copied()
                    };
                    let (feedback, feedback_source, codec_resolved) =
                        if let Some(capabilities) = sdp_feedback {
                            pli_supported = capabilities.pli;
                            fir_supported = capabilities.fir;
                            let mut feedback = Vec::new();
                            if capabilities.pli {
                                feedback.push("nack:pli".to_owned());
                            }
                            if capabilities.fir {
                                feedback.push("ccm:fir".to_owned());
                            }
                            (feedback, "remote_sdp", true)
                        } else {
                            let negotiated_codec = track.codec(source_id).await;
                            let feedback = negotiated_codec
                                .as_ref()
                                .map(|codec| {
                                    codec
                                        .rtcp_feedback
                                        .iter()
                                        .map(|feedback| {
                                            format!("{}:{}", feedback.typ, feedback.parameter)
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            pli_supported = feedback.iter().any(|feedback| feedback == "nack:pli");
                            fir_supported = feedback.iter().any(|feedback| feedback == "ccm:fir");
                            (feedback, "track_codec_fallback", negotiated_codec.is_some())
                        };
                    crate::startup_trace::meeting_event(
                        "meeting_video_feedback_capabilities",
                        generation,
                        &operation,
                        &format!(
                            "mid={} codec_resolved={} feedback_source={feedback_source} pli_supported={} fir_supported={} feedback={feedback:?}",
                            mid.as_deref().unwrap_or("unknown"),
                            codec_resolved,
                            pli_supported,
                            fir_supported,
                        ),
                    );
                }
                let previous_damage = depacketizer.discontinuities;
                let assembled = depacketizer.push(sequence, timestamp, marker, &packet.payload);
                if previous_damage != depacketizer.discontinuities {
                    recovery.store(true, Ordering::Release);
                    recovery_notify.notify_one();
                    #[cfg(feature = "dev-profiling")]
                    if let Some(discontinuity) = depacketizer.take_discontinuity() {
                        crate::startup_trace::meeting_event(
                            "meeting_h264_access_unit_discontinuity",
                            generation,
                            &operation,
                            &format!(
                                "mid={} track_hash={} source_hash={} reason={} expected_sequence={:?} received_sequence={} missing_packets={} rtp_timestamp={} marker={}",
                                mid.as_deref().unwrap_or("unknown"),
                                crate::startup_trace::short_hash(&track_id),
                                crate::startup_trace::short_hash(&source_id.to_string()),
                                discontinuity.reason,
                                discontinuity.expected_sequence,
                                discontinuity.received_sequence,
                                discontinuity.missing_packets,
                                discontinuity.timestamp,
                                discontinuity.marker,
                            ),
                        );
                    }
                }
                let Some(annex_b) = assembled else {
                    continue;
                };
                received_access_units = received_access_units.saturating_add(1);
                last_access_unit_at = Some(packet_received_at);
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
                frame_sequence = frame_sequence.saturating_add(1);
                let received_at = Instant::now();
                let event = Event::VideoAccessUnit {
                    track_id: track_id.clone(),
                    mid: mid.clone(),
                    screen_share,
                    source_id,
                    timestamp,
                    annex_b,
                    received_at,
                    #[cfg(feature = "dev-profiling")]
                    peer_event_queue_depth: 0,
                    frame_sequence,
                    damage_generation: depacketizer.discontinuities,
                    recovery: recovery.clone(),
                    recovery_notify: recovery_notify.clone(),
                };
                match events.try_send(PeerEvent::Application(event)) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        // Do not stall RTP reads behind the shared application
                        // event queue. This AU is reference-dependent; signal
                        // recovery and let the next sequence gap move the
                        // decoder to a fresh IDR.
                        recovery.store(true, Ordering::Release);
                        recovery_notify.notify_one();
                        peer_queue_drops = peer_queue_drops.saturating_add(1);
                        if last_peer_queue_report_at.elapsed() >= Duration::from_secs(5) {
                            crate::startup_trace::meeting_event(
                                "meeting_video_ingress_queue",
                                generation,
                                &operation,
                                &format!(
                                    "track_hash={} outcome=full dropped_access_units={} window_ms={}",
                                    crate::startup_trace::short_hash(&track_id),
                                    peer_queue_drops,
                                    last_peer_queue_report_at.elapsed().as_millis(),
                                ),
                            );
                            peer_queue_drops = 0;
                            last_peer_queue_report_at = Instant::now();
                        }
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        track_close_reason = "application_event_channel_closed";
                        break;
                    }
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
                        contributing_sources: packet.header.csrc.clone(),
                        audio_level,
                        payload: packet.payload,
                    },
                };
                if events.send(PeerEvent::Application(event)).await.is_err() {
                    track_close_reason = "application_event_channel_closed";
                    break;
                }
            }
            TrackRemoteEvent::OnEnded => {
                track_close_reason = "remote_track_ended";
                break;
            }
            _ => {}
        }
    }
    if codec == Codec::H264 && crate::startup_trace::meeting_enabled() {
        let now = Instant::now();
        crate::startup_trace::meeting_event(
            "meeting_remote_video_track_closed",
            generation,
            &operation,
            &format!(
                "mid={} track_hash={} source_hash={} reason={} packets={} access_units={} last_packet_age_ms={} last_access_unit_age_ms={}",
                mid.as_deref().unwrap_or("unknown"),
                crate::startup_trace::short_hash(&track_id),
                last_source.map_or_else(
                    || "unknown".to_owned(),
                    |source| crate::startup_trace::short_hash(&source.to_string())
                ),
                track_close_reason,
                received_rtp_packets,
                received_access_units,
                last_rtp_packet_at.map_or_else(
                    || "none".to_owned(),
                    |last| now.saturating_duration_since(last).as_millis().to_string()
                ),
                last_access_unit_at.map_or_else(
                    || "none".to_owned(),
                    |last| now.saturating_duration_since(last).as_millis().to_string()
                ),
            ),
        );
    }
    let _ = events
        .send(PeerEvent::Application(Event::TrackClosed(track_id)))
        .await;
}
