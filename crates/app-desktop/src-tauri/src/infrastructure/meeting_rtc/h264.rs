use std::{borrow::Cow, io};

use bytes::{Bytes, BytesMut};
use rtc::rtp::{codec::h264::H264Payloader, packetizer::Payloader};
use superiorteams_media_engine::core::codec::{
    EncodedVideoPacket, EncodedVideoStreamConfig, VideoCodec,
};
use uuid::Uuid;

use super::{Codec, MAX_RTP_PAYLOAD, MediaPacket, OutboundTrack, RtcPeer};

// Match the video session's bounded handoff and limit RTP fanout on bad input.
const MAX_ACCESS_UNIT: usize = 8 * 1024 * 1024;
const START_CODE: [u8; 4] = [0, 0, 0, 1];

#[derive(Default)]
pub struct H264Depacketizer {
    timestamp: Option<u32>,
    next_sequence: Option<u16>,
    access_unit: Vec<u8>,
    fragmented_nal: bool,
}

impl H264Depacketizer {
    /// Reassembles RFC 6184 single NAL, STAP-A and FU-A packets into one
    /// Annex-B access unit. A gap discards the partial frame rather than
    /// handing corrupted bytes to the native decoder.
    pub fn push(
        &mut self,
        sequence: u16,
        timestamp: u32,
        marker: bool,
        payload: &[u8],
    ) -> Option<Bytes> {
        if payload.is_empty() {
            self.reset();
            return None;
        }
        if self.timestamp.is_some_and(|current| current != timestamp)
            || self
                .next_sequence
                .is_some_and(|expected| expected != sequence)
        {
            self.reset();
        }
        self.timestamp = Some(timestamp);
        self.next_sequence = Some(sequence.wrapping_add(1));

        match payload[0] & 0x1f {
            1..=23 => {
                self.append_nal(payload);
                self.fragmented_nal = false;
            }
            24 => {
                if self.fragmented_nal || !self.append_stap_a(&payload[1..]) {
                    self.reset();
                    return None;
                }
            }
            28 => {
                if !self.append_fu_a(payload) {
                    self.reset();
                    return None;
                }
            }
            _ => {
                self.reset();
                return None;
            }
        }

        if marker {
            if self.fragmented_nal || self.access_unit.is_empty() {
                self.reset();
                return None;
            }
            let completed = Bytes::from(std::mem::take(&mut self.access_unit));
            self.timestamp = None;
            self.next_sequence = None;
            Some(completed)
        } else {
            None
        }
    }

    fn append_nal(&mut self, nal: &[u8]) {
        self.access_unit.extend_from_slice(&START_CODE);
        self.access_unit.extend_from_slice(nal);
    }

    fn append_stap_a(&mut self, mut payload: &[u8]) -> bool {
        while !payload.is_empty() {
            if payload.len() < 2 {
                return false;
            }
            let length = usize::from(u16::from_be_bytes([payload[0], payload[1]]));
            payload = &payload[2..];
            if length == 0 || length > payload.len() || payload[0] & 0x1f == 24 {
                return false;
            }
            self.append_nal(&payload[..length]);
            payload = &payload[length..];
        }
        true
    }

    fn append_fu_a(&mut self, payload: &[u8]) -> bool {
        if payload.len() < 3 {
            return false;
        }
        let indicator = payload[0];
        let header = payload[1];
        let start = header & 0x80 != 0;
        let end = header & 0x40 != 0;
        if start {
            if self.fragmented_nal {
                return false;
            }
            self.access_unit.extend_from_slice(&START_CODE);
            self.access_unit.push((indicator & 0xe0) | (header & 0x1f));
            self.fragmented_nal = !end;
        } else {
            if !self.fragmented_nal {
                return false;
            }
            self.fragmented_nal = !end;
        }
        self.access_unit.extend_from_slice(&payload[2..]);
        true
    }

    fn reset(&mut self) {
        self.timestamp = None;
        self.next_sequence = None;
        self.access_unit.clear();
        self.fragmented_nal = false;
    }
}

pub struct H264Track {
    outbound: OutboundTrack,
    sequence: u16,
    timestamp_offset: u32,
}

impl H264Track {
    pub fn attach(peer: &mut RtcPeer, stream_id: &str, track_id: &str) -> io::Result<Self> {
        let seed = Uuid::new_v4().as_u128();
        Ok(Self {
            outbound: peer.add_track(stream_id, track_id, Codec::H264)?,
            sequence: (seed >> 112) as u16,
            timestamp_offset: (seed >> 80) as u32,
        })
    }

    /// Send one length-prefixed access unit from the Native Media Engine.
    /// Camera and screen tracks can use the same transport without exposing
    /// native surfaces or codec handles across the application boundary.
    pub async fn send_access_unit(
        &mut self,
        peer: &mut RtcPeer,
        config: &EncodedVideoStreamConfig,
        packet: &EncodedVideoPacket,
    ) -> io::Result<()> {
        let annex_b = annex_b_access_unit(config, packet)?;
        let mut payloader = H264Payloader::default();
        let payloads = payloader
            .payload(MAX_RTP_PAYLOAD, &annex_b)
            .map_err(io::Error::other)?;
        if payloads.is_empty() {
            return Err(invalid("H.264 access unit has no media NAL units"));
        }
        let ticks = u128::from(packet.metadata.timestamp_ns) * 90_000 / 1_000_000_000;
        let timestamp = self.timestamp_offset.wrapping_add(ticks as u32);
        let count = payloads.len();
        for (index, payload) in payloads.into_iter().enumerate() {
            let sequence = self.sequence;
            self.sequence = self.sequence.wrapping_add(1);
            peer.send_media(
                self.outbound,
                MediaPacket {
                    sequence,
                    timestamp,
                    marker: index + 1 == count,
                    payload,
                },
            )
            .await?;
        }
        Ok(())
    }
}

fn annex_b_access_unit(
    config: &EncodedVideoStreamConfig,
    packet: &EncodedVideoPacket,
) -> io::Result<Bytes> {
    if config.codec() != VideoCodec::H264 || packet.payload_len() > MAX_ACCESS_UNIT {
        return Err(invalid("H.264 access unit codec or size is unsupported"));
    }
    // Borrow contiguous samples. Multiple native blocks are copied only as
    // compressed data, with no CPU access to the original video surface.
    let data = match packet.data() {
        Some(data) => Cow::Borrowed(data),
        None => {
            let mut data = Vec::with_capacity(packet.payload_len());
            for segment in packet.segments() {
                data.extend_from_slice(segment);
            }
            Cow::Owned(data)
        }
    };
    let mut annex_b = BytesMut::with_capacity(data.len());
    if packet.metadata.keyframe != Some(false) {
        let mut header_bytes = 1;
        for set in config.parameter_sets() {
            if set.is_empty() || !matches!(set[0] & 0x1f, 7 | 8) {
                return Err(invalid("invalid H.264 parameter set"));
            }
            header_bytes += 2 + set.len();
            if header_bytes > MAX_RTP_PAYLOAD {
                return Err(invalid(
                    "H.264 parameter sets exceed the RTP payload budget",
                ));
            }
            annex_b.extend_from_slice(&START_CODE);
            annex_b.extend_from_slice(set);
        }
    }

    let mut remaining = data.as_ref();
    let prefix = usize::from(config.nal_unit_length_bytes());
    while !remaining.is_empty() {
        if remaining.len() < prefix {
            return Err(invalid("truncated H.264 NAL length"));
        }
        let mut length = [0_u8; 4];
        length[4 - prefix..].copy_from_slice(&remaining[..prefix]);
        let size = u32::from_be_bytes(length) as usize;
        remaining = &remaining[prefix..];
        if size == 0 || size > remaining.len() {
            return Err(invalid("invalid H.264 NAL unit size"));
        }
        if size + START_CODE.len() > MAX_ACCESS_UNIT - annex_b.len() {
            return Err(invalid("H.264 access unit exceeds the RTP input budget"));
        }
        annex_b.extend_from_slice(&START_CODE);
        annex_b.extend_from_slice(&remaining[..size]);
        remaining = &remaining[size..];
    }
    Ok(annex_b.freeze())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
