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
    sync::Arc,
    time::{Duration, Instant},
};

use bytes::{Bytes, BytesMut};
use rtc::{
    media_stream::MediaStreamTrack,
    media::Sample,
    peer_connection::{
        configuration::{
            interceptor_registry::register_default_interceptors,
            media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine},
        },
        sdp::RTCSessionDescription,
        state::{RTCIceGatheringState, RTCPeerConnectionState},
    },
    rtp_transceiver::{
        RTCRtpTransceiverDirection, RTCRtpTransceiverInit,
        rtp_sender::{
            RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters,
            RTCRtpEncodingParameters, RtpCodecKind,
        },
    },
};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;
use webrtc::{
    data_channel::{DataChannel, DataChannelEvent},
    media_stream::{track_local::{TrackLocal, static_sample::TrackLocalStaticSample}, track_remote::{TrackRemote, TrackRemoteEvent}},
    peer_connection::{
        PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler,
        RTCConfigurationBuilder, RTCIceServer, RTCIceTransportPolicy,
        RTCPeerConnectionIceEvent,
    },
};

const GATHERING_TIMEOUT: Duration = Duration::from_secs(20);
const OPUS_PAYLOAD_TYPE: u8 = 111;
const H264_PAYLOAD_TYPE: u8 = 102;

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
    payload_type: u8,
}

impl OutboundTrack {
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
            .write_sample(self.ssrc, self.payload_type, &sample, &[])
            .await
            .map_err(io::Error::other)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct MediaPacket {
    pub sequence: u16,
    pub timestamp: u32,
    pub marker: bool,
    pub payload: Bytes,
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
    },
    TrackClosed(String),
    Media {
        track_id: String,
        packet: MediaPacket,
    },
    VideoAccessUnit {
        track_id: String,
        source_id: u32,
        timestamp: u32,
        annex_b: Bytes,
    },
    ScreenShareAccessUnit {
        track_id: String,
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
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for MeetingPeerHandler {
    async fn on_ice_candidate(&self, _event: RTCPeerConnectionIceEvent) {}

    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            self.gathering_complete.send_replace(true);
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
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
    events: mpsc::Sender<PeerEvent>,
    event_receiver: mpsc::Receiver<PeerEvent>,
    gathering_complete: watch::Receiver<bool>,
    channels: HashMap<usize, Arc<dyn DataChannel>>,
    next_channel_id: usize,
}

impl RtcPeer {
    /// Build a relay-only peer for the Teams TURN grant and the chosen local
    /// interface. ICE gathering is driven by the `webrtc` background driver.
    pub async fn bind_relay(local: SocketAddr, grant: TurnGrant) -> io::Result<Self> {
        let mut media = MediaEngine::default();
        for codec in [Codec::Opus, Codec::H264] {
            let (kind, parameters) = codec.parameters();
            media
                .register_codec(parameters, kind)
                .map_err(io::Error::other)?;
        }
        let registry = register_default_interceptors(webrtc::peer_connection::Registry::new(), &mut media)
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

        Ok(Self {
            peer: Arc::new(peer),
            events,
            event_receiver,
            gathering_complete,
            channels: HashMap::new(),
            next_channel_id: 0,
        })
    }

    pub async fn add_track(
        &self,
        stream_id: &str,
        track_id: &str,
        codec: Codec,
    ) -> io::Result<OutboundTrack> {
        let (kind, parameters) = codec.parameters();
        let ssrc = (Uuid::new_v4().as_u128() >> 96) as u32;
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
        let track = Arc::new(
            TrackLocalStaticSample::new(Instant::now(), track).map_err(io::Error::other)?,
        );
        let local_track: Arc<dyn TrackLocal> = track.clone();
        self.peer
            .add_track(local_track)
            .await
            .map_err(io::Error::other)?;
        Ok(OutboundTrack {
            track,
            ssrc,
            payload_type: parameters.payload_type,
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
        let offer = self.peer.create_offer(None).await.map_err(io::Error::other)?;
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
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Teams TURN candidate gathering timed out"))??;
        self.peer
            .local_description()
            .await
            .map(|description| description.sdp)
            .ok_or_else(|| io::Error::other("WebRTC local description is missing after ICE gathering"))
    }

    pub async fn set_remote_answer(&self, sdp: String) -> io::Result<()> {
        let answer = RTCSessionDescription::answer(sdp).map_err(io::Error::other)?;
        self.peer
            .set_remote_description(answer)
            .await
            .map_err(io::Error::other)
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
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "WebRTC data channel is absent"))?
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
                    let track_id = track.track_id().await.to_string();
                    let stream_id = track.stream_id().await.to_string();
                    let codec = match track.kind().await {
                        RtpCodecKind::Audio => Codec::Opus,
                        RtpCodecKind::Video => Codec::H264,
                        _ => continue,
                    };
                    let screen_share = is_screen_share_track(&stream_id, &track_id);
                    spawn_remote_track(
                        track,
                        track_id.clone(),
                        codec,
                        screen_share,
                        self.events.clone(),
                    );
                    return Ok(Event::TrackOpened {
                        track_id,
                        codec,
                        screen_share,
                    });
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

fn spawn_data_channel(
    id: usize,
    channel: Arc<dyn DataChannel>,
    events: mpsc::Sender<PeerEvent>,
) {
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
    events: mpsc::Sender<PeerEvent>,
) {
    tokio::spawn(async move {
        let mut depacketizer = H264Depacketizer::default();
        while let Some(event) = track.poll().await {
            match event {
                TrackRemoteEvent::OnRtpPacket(packet) if codec == Codec::H264 => {
                    let sequence = packet.header.sequence_number;
                    let timestamp = packet.header.timestamp;
                    let marker = packet.header.marker;
                    let source_id = packet.header.ssrc;
                    let Some(annex_b) = depacketizer.push(
                        sequence,
                        timestamp,
                        marker,
                        &packet.payload,
                    ) else {
                        continue;
                    };
                    let event = if screen_share {
                        Event::ScreenShareAccessUnit {
                            track_id: track_id.clone(),
                            source_id,
                            timestamp,
                            annex_b,
                        }
                    } else {
                        Event::VideoAccessUnit {
                            track_id: track_id.clone(),
                            source_id,
                            timestamp,
                            annex_b,
                        }
                    };
                    if events.send(PeerEvent::Application(event)).await.is_err() {
                        break;
                    }
                }
                TrackRemoteEvent::OnRtpPacket(packet) if codec == Codec::Opus => {
                    let event = Event::Media {
                        track_id: track_id.clone(),
                        packet: MediaPacket {
                            sequence: packet.header.sequence_number,
                            timestamp: packet.header.timestamp,
                            marker: packet.header.marker,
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
