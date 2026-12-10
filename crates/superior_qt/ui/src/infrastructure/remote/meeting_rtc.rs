// Copyright (c) 2026 Daniel Däschle
// SPDX-License-Identifier: MIT
// Adapted from the meeting transport in Superior Teams. See
// crates/app-desktop/src-tauri/teams-signaling/LICENSE for the MIT terms.
//
//! Sans-I/O RTC transport backed by the Rust `rtc` crate and a host UDP socket.

mod h264;
mod turn;
pub use h264::{H264Depacketizer, H264Track};
use std::{
    collections::{HashMap, HashSet},
    io,
    net::SocketAddr,
    time::Instant,
};
pub use turn::TurnGrant;
use turn::TurnRelay;

use bytes::{Bytes, BytesMut};
use rtc::{
    interceptor::Registry,
    media_stream::MediaStreamTrack,
    peer_connection::{
        RTCPeerConnection, RTCPeerConnectionBuilder,
        configuration::{
            interceptor_registry::register_default_interceptors,
            media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine},
            setting_engine::SettingEngineBuilder,
        },
        event::{RTCDataChannelEvent, RTCPeerConnectionEvent, RTCTrackEvent},
        message::RTCMessage,
        sdp::RTCSessionDescription,
        state::RTCPeerConnectionState,
        transport::{CandidateConfig, CandidateHostConfig, RTCIceCandidate, RTCIceCandidateInit},
    },
    rtp::{header::Header, packet::Packet},
    rtp_transceiver::{
        RTCRtpSenderId, RTCRtpTransceiverDirection, RTCRtpTransceiverInit,
        rtp_sender::{
            RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters,
            RtpCodecKind,
        },
    },
    sansio::Protocol,
    shared::{TaggedBytesMut, TransportContext, TransportProtocol},
};
use tokio::net::UdpSocket;
use uuid::Uuid;

pub const MAX_RTP_PAYLOAD: usize = 1200;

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
                111,
                MIME_TYPE_OPUS,
                48_000,
                2,
                "minptime=10",
            ),
            Self::H264 => (
                RtpCodecKind::Video,
                102,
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

#[derive(Clone, Copy)]
pub struct OutboundTrack {
    sender: RTCRtpSenderId,
    codec: Codec,
    ssrc: u32,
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

pub struct RtcPeer {
    peer: RTCPeerConnection,
    socket: UdpSocket,
    local: SocketAddr,
    receive_buffer: Vec<u8>,
    pending_write: Option<TaggedBytesMut>,
    relay: Option<TurnRelay>,
    receive_codecs: HashMap<String, Codec>,
    screen_share_tracks: HashSet<String>,
    video_depacketizers: HashMap<String, H264Depacketizer>,
}

impl RtcPeer {
    /// Bind to a specific interface address. The initial candidate describes
    /// this socket, so callers supply the IP that peers can use to reach it.
    pub async fn bind(local: SocketAddr) -> io::Result<Self> {
        let socket = bind_socket(local).await?;
        Self::open(socket, None)
    }

    /// Open a relay-only peer. Complete the relay allocation before creating SDP
    /// so a non-trickle signaling exchange includes the relay candidate.
    pub async fn bind_relay(local: SocketAddr, grant: TurnGrant) -> io::Result<Self> {
        let socket = bind_socket(local).await?;
        let relay = TurnRelay::allocate(&socket, grant).await?;
        Self::open(socket, Some(relay))
    }

    fn open(socket: UdpSocket, relay: Option<TurnRelay>) -> io::Result<Self> {
        let local = socket.local_addr()?;
        let mut media = MediaEngine::default();
        for codec in [Codec::Opus, Codec::H264] {
            let (kind, params) = codec.parameters();
            media
                .register_codec(params, kind)
                .map_err(io::Error::other)?;
        }
        let registry =
            register_default_interceptors(Registry::new(), &mut media).map_err(io::Error::other)?;
        let mut peer = RTCPeerConnectionBuilder::new()
            .with_media_engine(media)
            .with_interceptor_registry(registry)
            .with_setting_engine(
                SettingEngineBuilder::new()
                    .with_include_loopback_candidate(local.ip().is_loopback())
                    .build(),
            )
            .build(Instant::now())
            .map_err(io::Error::other)?;

        let candidate = if let Some(relay) = relay.as_ref() {
            relay.candidate(local)?
        } else {
            let candidate = CandidateHostConfig {
                base_config: CandidateConfig {
                    network: "udp".into(),
                    address: local.ip().to_string(),
                    port: local.port(),
                    component: 1,
                    ..Default::default()
                },
                ..Default::default()
            }
            .new_candidate_host()
            .map_err(io::Error::other)?;
            RTCIceCandidate::from(&candidate)
                .to_json()
                .map_err(io::Error::other)?
        };
        peer.add_local_candidate(candidate)
            .map_err(io::Error::other)?;
        peer.add_local_candidate(RTCIceCandidateInit::default())
            .map_err(io::Error::other)?;

        Ok(Self {
            peer,
            socket,
            local,
            receive_buffer: vec![0; u16::MAX as usize],
            pending_write: None,
            relay,
            receive_codecs: HashMap::new(),
            screen_share_tracks: HashSet::new(),
            video_depacketizers: HashMap::new(),
        })
    }

    pub fn add_track(
        &mut self,
        stream_id: &str,
        track_id: &str,
        codec: Codec,
    ) -> io::Result<OutboundTrack> {
        let (kind, params) = codec.parameters();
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
                codec: params.rtp_codec,
                ..Default::default()
            }],
        );
        Ok(OutboundTrack {
            sender: self.peer.add_track(track).map_err(io::Error::other)?,
            codec,
            ssrc,
        })
    }

    /// Reserve one receive-only video media line before offer creation.
    pub fn add_video_receiver(&mut self) -> io::Result<()> {
        self.peer
            .add_transceiver_from_kind(
                RtpCodecKind::Video,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    ..Default::default()
                }),
            )
            .map(|_| ())
            .map_err(io::Error::other)
    }

    pub fn create_offer(&mut self) -> io::Result<String> {
        let offer = self.peer.create_offer(None).map_err(io::Error::other)?;
        self.peer
            .set_local_description(Instant::now(), offer.clone())
            .map_err(io::Error::other)?;
        Ok(offer.sdp)
    }

    pub fn set_remote_offer(&mut self, sdp: String) -> io::Result<()> {
        let offer = RTCSessionDescription::offer(sdp).map_err(io::Error::other)?;
        self.peer
            .set_remote_description(Instant::now(), offer)
            .map_err(io::Error::other)
    }

    pub fn create_answer(&mut self) -> io::Result<String> {
        let answer = self.peer.create_answer(None).map_err(io::Error::other)?;
        self.peer
            .set_local_description(Instant::now(), answer.clone())
            .map_err(io::Error::other)?;
        Ok(answer.sdp)
    }

    pub fn set_remote_answer(&mut self, sdp: String) -> io::Result<()> {
        let answer = RTCSessionDescription::answer(sdp).map_err(io::Error::other)?;
        self.peer
            .set_remote_description(Instant::now(), answer)
            .map_err(io::Error::other)
    }

    pub fn add_remote_candidate(
        &mut self,
        candidate: String,
        mid: Option<String>,
        line: Option<u16>,
    ) -> io::Result<()> {
        self.peer
            .add_remote_candidate(RTCIceCandidateInit {
                candidate,
                sdp_mid: mid,
                sdp_mline_index: line,
                ..Default::default()
            })
            .map_err(io::Error::other)
    }

    pub fn create_channel(&mut self, label: &str) -> io::Result<usize> {
        self.peer
            .create_data_channel(label, None)
            .map(|channel| channel.id())
            .map_err(io::Error::other)
    }

    pub async fn send_channel_data(&mut self, id: usize, payload: BytesMut) -> io::Result<()> {
        self.peer
            .data_channel(id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "RTC data channel is absent"))?
            .send(Instant::now(), payload)
            .map_err(io::Error::other)?;
        self.flush().await
    }

    pub async fn send_media(
        &mut self,
        track: OutboundTrack,
        packet: MediaPacket,
    ) -> io::Result<()> {
        if packet.payload.len() > MAX_RTP_PAYLOAD || packet.payload.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid RTP payload length",
            ));
        }

        let mut sender = self
            .peer
            .rtp_sender(track.sender)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "RTC sender is absent"))?;
        if !sender.track().ssrcs().any(|ssrc| ssrc == track.ssrc) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "RTP track belongs to a different peer",
            ));
        }
        let (_, format) = track.codec.parameters();
        let payload_type = sender
            .get_parameters()
            .rtp_parameters
            .codecs
            .iter()
            .find(|codec| {
                codec
                    .rtp_codec
                    .mime_type
                    .eq_ignore_ascii_case(&format.rtp_codec.mime_type)
            })
            .map(|codec| codec.payload_type)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "RTC codec was not negotiated")
            })?;
        sender
            .write_rtp(
                Instant::now(),
                Packet {
                    header: Header {
                        version: 2,
                        marker: packet.marker,
                        payload_type,
                        sequence_number: packet.sequence,
                        timestamp: packet.timestamp,
                        ssrc: track.ssrc,
                        ..Default::default()
                    },
                    payload: packet.payload,
                },
            )
            .map_err(io::Error::other)?;
        self.flush().await
    }

    /// Pump the socket and protocol timer until an application event is ready.
    /// This can be cancelled by a select on call control without losing output.
    pub async fn next_event(&mut self) -> io::Result<Event> {
        loop {
            if let Some(relay) = &mut self.relay {
                while let Some(packet) = relay.poll_read()? {
                    let _ = self.peer.handle_read(packet);
                }
            }
            self.flush().await?;
            if let Some(event) = self.peer.poll_event() {
                match event {
                    RTCPeerConnectionEvent::OnConnectionStateChangeEvent(state) => {
                        let state = match state {
                            RTCPeerConnectionState::Connecting => ConnectionState::Connecting,
                            RTCPeerConnectionState::Connected => ConnectionState::Connected,
                            RTCPeerConnectionState::Disconnected => ConnectionState::Disconnected,
                            RTCPeerConnectionState::Failed => ConnectionState::Failed,
                            RTCPeerConnectionState::Closed => ConnectionState::Closed,
                            _ => continue,
                        };
                        return Ok(Event::Connection(state));
                    }
                    RTCPeerConnectionEvent::OnTrack(RTCTrackEvent::OnOpen(track)) => {
                        // Teams' SDP adapter rewrites the screen-share m-line label
                        // to the `applicationsharingVideo-*` msid prefix. Use the
                        // signaled stream identity, not display name or arrival order,
                        // to distinguish it from participant camera tracks.
                        let screen_share =
                            track.stream_ids.iter().any(|stream_id| {
                                stream_id.starts_with("applicationsharingVideo-")
                                    || stream_id.eq_ignore_ascii_case("applicationsharing-video")
                            }) || track.track_id.starts_with("applicationsharingVideo-")
                                || track
                                    .track_id
                                    .eq_ignore_ascii_case("applicationsharing-video");
                        let codec =
                            self.peer
                                .rtp_receiver(track.receiver_id)
                                .and_then(|receiver| match receiver.track().kind() {
                                    RtpCodecKind::Audio => Some(Codec::Opus),
                                    RtpCodecKind::Video => Some(Codec::H264),
                                    _ => None,
                                });
                        if let Some(codec) = codec {
                            self.receive_codecs.insert(track.track_id.clone(), codec);
                            if screen_share {
                                self.screen_share_tracks.insert(track.track_id.clone());
                            }
                            return Ok(Event::TrackOpened {
                                track_id: track.track_id,
                                codec,
                                screen_share,
                            });
                        }
                        continue;
                    }
                    RTCPeerConnectionEvent::OnTrack(RTCTrackEvent::OnClose(track)) => {
                        self.receive_codecs.remove(&track);
                        self.screen_share_tracks.remove(&track);
                        self.video_depacketizers.remove(&track);
                        return Ok(Event::TrackClosed(track));
                    }
                    RTCPeerConnectionEvent::OnDataChannel(RTCDataChannelEvent::OnOpen(id)) => {
                        return Ok(Event::ChannelOpen(id));
                    }
                    RTCPeerConnectionEvent::OnDataChannel(RTCDataChannelEvent::OnClose(id)) => {
                        return Ok(Event::ChannelClosed(id));
                    }
                    _ => continue,
                }
            }
            if let Some(incoming) = self.peer.poll_read() {
                match incoming.message {
                    RTCMessage::RtpPacket(track_id, packet) => {
                        let sequence = packet.header.sequence_number;
                        let timestamp = packet.header.timestamp;
                        let marker = packet.header.marker;
                        let source_id = packet.header.ssrc;
                        if self.receive_codecs.get(&track_id) == Some(&Codec::H264) {
                            let Some(annex_b) = self
                                .video_depacketizers
                                .entry(track_id.clone())
                                .or_default()
                                .push(sequence, timestamp, marker, &packet.payload)
                            else {
                                continue;
                            };
                            let event = if self.screen_share_tracks.contains(&track_id) {
                                Event::ScreenShareAccessUnit {
                                    track_id,
                                    source_id,
                                    timestamp,
                                    annex_b,
                                }
                            } else {
                                Event::VideoAccessUnit {
                                    track_id,
                                    source_id,
                                    timestamp,
                                    annex_b,
                                }
                            };
                            return Ok(event);
                        }
                        return Ok(Event::Media {
                            track_id,
                            packet: MediaPacket {
                                sequence,
                                timestamp,
                                marker,
                                payload: packet.payload,
                            },
                        });
                    }
                    RTCMessage::DataChannelMessage(id, message) => {
                        return Ok(Event::ChannelData {
                            id,
                            payload: message.data.freeze(),
                        });
                    }
                    _ => continue,
                }
            }

            let peer_timeout = self.peer.poll_timeout();
            let relay_timeout = self.relay.as_mut().and_then(TurnRelay::poll_timeout);
            let timeout = peer_timeout.into_iter().chain(relay_timeout).min();
            tokio::select! {
                result = self.socket.recv_from(&mut self.receive_buffer) => {
                    let (len, from) = result?;
                    let packet = datagram(self.local, from, &self.receive_buffer[..len]);
                    if let Some(relay) = &mut self.relay {
                        relay.receive(packet);
                    } else {
                        let _ = self.peer.handle_read(packet);
                    }
                }
                _ = protocol_timeout(timeout) => {
                    let now = Instant::now();
                    if peer_timeout.is_some_and(|deadline| deadline <= now) {
                        self.peer.handle_timeout(now).map_err(io::Error::other)?;
                    }
                    if relay_timeout.is_some_and(|deadline| deadline <= now)
                        && let Some(relay) = &mut self.relay
                    {
                        relay.handle_timeout(now)?;
                    }
                }
            }
        }
    }

    /// Consume the peer and release the socket after flushing protocol output.
    pub async fn close(mut self) -> io::Result<()> {
        self.peer.close().map_err(io::Error::other)?;
        let peer_stop = self.flush().await;
        if let Some(relay) = &mut self.relay {
            relay.close()?;
            self.flush().await?;
        }
        peer_stop
    }

    async fn flush(&mut self) -> io::Result<()> {
        loop {
            if self.pending_write.is_none() {
                self.pending_write = self.relay.as_mut().and_then(TurnRelay::poll_write);
                if self.pending_write.is_none()
                    && let Some(packet) = self.peer.poll_write()
                {
                    if let Some(relay) = &mut self.relay {
                        relay.enqueue(packet)?;
                        continue;
                    }
                    self.pending_write = Some(packet);
                }
            }
            let Some(packet) = self.pending_write.as_ref() else {
                return Ok(());
            };
            self.socket
                .send_to(&packet.message, packet.transport.peer_addr)
                .await?;
            self.pending_write = None;
        }
    }
}

async fn bind_socket(local: SocketAddr) -> io::Result<UdpSocket> {
    if local.ip().is_unspecified() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "RTC bind requires an interface address",
        ));
    }
    UdpSocket::bind(local).await
}

fn datagram(local_addr: SocketAddr, peer_addr: SocketAddr, bytes: &[u8]) -> TaggedBytesMut {
    TaggedBytesMut {
        now: Instant::now(),
        transport: TransportContext {
            local_addr,
            peer_addr,
            ecn: None,
            transport_protocol: TransportProtocol::UDP,
        },
        message: BytesMut::from(bytes),
    }
}

async fn protocol_timeout(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
        None => std::future::pending().await,
    }
}
