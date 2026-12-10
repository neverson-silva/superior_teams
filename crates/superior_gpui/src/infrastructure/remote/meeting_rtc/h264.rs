// Copyright (c) 2026 Daniel Däschle
// SPDX-License-Identifier: MIT
// Adapted from the meeting transport in Superior Teams. See
// crates/app-desktop/src-tauri/teams-signaling/LICENSE for the MIT terms.

use std::io;

use bytes::Bytes;
use rtc::rtp::{codec::h264::H264Payloader, packetizer::Payloader};
use uuid::Uuid;

use super::{Codec, MAX_RTP_PAYLOAD, MediaPacket, OutboundTrack, RtcPeer};

const MAX_ACCESS_UNIT: usize = 8 * 1024 * 1024;
const START_CODE: [u8; 4] = [0, 0, 0, 1];

/// Reassembles RFC 6184 single NAL, STAP-A and FU-A packets into an Annex-B
/// access unit. A sequence gap or malformed fragment discards the partial
/// frame. The byte limit bounds memory use for malformed or hostile streams.
#[derive(Default)]
pub struct H264Depacketizer {
    timestamp: Option<u32>,
    next_sequence: Option<u16>,
    access_unit: Vec<u8>,
    fragmented_nal: bool,
}

impl H264Depacketizer {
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

        let valid = match payload[0] & 0x1f {
            1..=23 if !self.fragmented_nal => self.append_nal(payload),
            24 if !self.fragmented_nal => self.append_stap_a(&payload[1..]),
            28 => self.append_fu_a(payload),
            _ => false,
        };
        if !valid {
            self.reset();
            return None;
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

    fn append_nal(&mut self, nal: &[u8]) -> bool {
        if nal.is_empty() || !self.can_append(START_CODE.len() + nal.len()) {
            return false;
        }
        self.access_unit.extend_from_slice(&START_CODE);
        self.access_unit.extend_from_slice(nal);
        true
    }

    fn append_stap_a(&mut self, mut payload: &[u8]) -> bool {
        if payload.is_empty() {
            return false;
        }
        while !payload.is_empty() {
            if payload.len() < 2 {
                return false;
            }
            let length = usize::from(u16::from_be_bytes([payload[0], payload[1]]));
            payload = &payload[2..];
            if length == 0 || length > payload.len() || payload[0] & 0x1f == 24 {
                return false;
            }
            if !self.append_nal(&payload[..length]) {
                return false;
            }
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
        let extra = payload.len() - 2 + if start { START_CODE.len() + 1 } else { 0 };
        if !self.can_append(extra) {
            return false;
        }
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

    fn can_append(&self, additional: usize) -> bool {
        additional <= MAX_ACCESS_UNIT.saturating_sub(self.access_unit.len())
    }

    fn reset(&mut self) {
        self.timestamp = None;
        self.next_sequence = None;
        self.access_unit.clear();
        self.fragmented_nal = false;
    }
}

/// H.264 RTP sender for frames already encoded by the caller.
///
/// `send_access_unit` accepts Annex-B bytes and a monotonic nanosecond
/// timestamp. Capture and encoding stay outside this Sans-I/O transport; this
/// adapter only packetizes the compressed access unit and sends RTP.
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

    pub async fn send_access_unit(
        &mut self,
        peer: &mut RtcPeer,
        annex_b_access_unit: &[u8],
        timestamp_ns: u64,
    ) -> io::Result<()> {
        if annex_b_access_unit.is_empty() || annex_b_access_unit.len() > MAX_ACCESS_UNIT {
            return Err(invalid("H.264 access unit size is unsupported"));
        }
        if !has_annex_b_nal(annex_b_access_unit) {
            return Err(invalid("H.264 access unit must use Annex-B start codes"));
        }

        let mut payloader = H264Payloader::default();
        let payloads = payloader
            .payload(
                MAX_RTP_PAYLOAD,
                &Bytes::copy_from_slice(annex_b_access_unit),
            )
            .map_err(io::Error::other)?;
        if payloads.is_empty() {
            return Err(invalid("H.264 access unit has no media NAL units"));
        }

        let ticks = u128::from(timestamp_ns) * 90_000 / 1_000_000_000;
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

fn has_annex_b_nal(bytes: &[u8]) -> bool {
    let mut index = 0;
    while index + 3 < bytes.len() {
        let prefix = if bytes[index..].starts_with(&START_CODE) {
            Some(4)
        } else if bytes[index..].starts_with(&[0, 0, 1]) {
            Some(3)
        } else {
            None
        };
        if let Some(prefix) = prefix {
            let nal_start = index + prefix;
            if nal_start < bytes.len() && bytes[nal_start] & 0x1f != 0 {
                return true;
            }
            index = nal_start;
        } else {
            index += 1;
        }
    }
    false
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
