// Copyright (c) 2026 Daniel Däschle
// SPDX-License-Identifier: MIT
// Adapted from the meeting transport in Superior Teams. See
// crates/app-desktop/src-tauri/teams-signaling/LICENSE for the MIT terms.

use bytes::Bytes;

const MAX_ACCESS_UNIT: usize = 8 * 1024 * 1024;
const START_CODE: [u8; 4] = [0, 0, 0, 1];

#[cfg(feature = "dev-profiling")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct H264Discontinuity {
    pub(crate) reason: &'static str,
    pub(crate) expected_sequence: Option<u16>,
    pub(crate) received_sequence: u16,
    pub(crate) missing_packets: u16,
    pub(crate) timestamp: u32,
    pub(crate) marker: bool,
}

/// Reassembles RFC 6184 single NAL, STAP-A and FU-A packets into an Annex-B
/// access unit. A sequence gap or malformed fragment discards the partial
/// frame. The byte limit bounds memory use for malformed or hostile streams.
#[derive(Default)]
pub struct H264Depacketizer {
    timestamp: Option<u32>,
    next_sequence: Option<u16>,
    access_unit: Vec<u8>,
    fragmented_nal: bool,
    fragment_header: u8,
    rejected_timestamp: Option<u32>,
    pub discontinuities: u64,
    #[cfg(feature = "dev-profiling")]
    last_discontinuity: Option<H264Discontinuity>,
}

impl H264Depacketizer {
    pub fn push(
        &mut self,
        sequence: u16,
        timestamp: u32,
        marker: bool,
        payload: &[u8],
    ) -> Option<Bytes> {
        if let Some(expected) = self.next_sequence {
            let delta = sequence.wrapping_sub(expected);
            if delta >= 0x8000 {
                return None;
            } // duplicate or too late; no state mutation
            if delta != 0 {
                self.record_discontinuity(
                    "sequence_gap",
                    Some(expected),
                    sequence,
                    delta,
                    timestamp,
                    marker,
                );
                self.reset();
                self.rejected_timestamp = Some(timestamp);
            }
        }
        self.next_sequence = Some(sequence.wrapping_add(1));
        if self.rejected_timestamp == Some(timestamp) {
            return None;
        }
        self.rejected_timestamp = None;
        if self.timestamp.is_some_and(|current| current != timestamp) {
            self.record_discontinuity(
                "timestamp_changed_before_marker",
                None,
                sequence,
                0,
                self.timestamp.unwrap_or(timestamp),
                marker,
            );
            self.reset();
        }
        self.timestamp = Some(timestamp);
        if payload.is_empty() {
            return None;
        } // RTP padding still consumes a sequence number
        if payload[0] & 0x80 != 0 {
            self.reject(sequence, timestamp, marker, "forbidden_zero_bit");
            return None;
        }
        let valid = match payload[0] & 0x1f {
            1..=23 if !self.fragmented_nal => self.append_nal(payload),
            24 if !self.fragmented_nal => self.append_stap_a(&payload[1..]),
            28 => self.append_fu_a(payload),
            _ => false,
        };
        if !valid {
            self.reject(sequence, timestamp, marker, "malformed_or_oversized_nal");
            return None;
        }

        if marker {
            if self.fragmented_nal || self.access_unit.is_empty() {
                self.reject(
                    sequence,
                    timestamp,
                    marker,
                    "marker_with_incomplete_access_unit",
                );
                return None;
            }
            let completed = Bytes::from(std::mem::take(&mut self.access_unit));
            self.timestamp = None;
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
            if length == 0
                || length > payload.len()
                || payload[0] & 0x80 != 0
                || !(1..=23).contains(&(payload[0] & 0x1f))
            {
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
        if payload.len() < 2 {
            return false;
        }
        let indicator = payload[0];
        let header = payload[1];
        let start = header & 0x80 != 0;
        let end = header & 0x40 != 0;
        if (start && end) || header & 0x20 != 0 || !(1..=23).contains(&(header & 0x1f)) {
            return false;
        }
        let extra = payload.len() - 2 + if start { START_CODE.len() + 1 } else { 0 };
        if !self.can_append(extra) {
            return false;
        }
        if start {
            if self.fragmented_nal {
                return false;
            }
            self.access_unit.extend_from_slice(&START_CODE);
            self.fragment_header = (indicator & 0xe0) | (header & 0x1f);
            self.access_unit.push(self.fragment_header);
        } else if !self.fragmented_nal
            || self.fragment_header != ((indicator & 0xe0) | (header & 0x1f))
        {
            return false;
        }
        self.access_unit.extend_from_slice(&payload[2..]);
        self.fragmented_nal = !end;
        true
    }

    fn can_append(&self, additional: usize) -> bool {
        additional <= MAX_ACCESS_UNIT.saturating_sub(self.access_unit.len())
    }

    fn reject(&mut self, sequence: u16, timestamp: u32, marker: bool, reason: &'static str) {
        self.record_discontinuity(reason, None, sequence, 0, timestamp, marker);
        self.reset();
        self.rejected_timestamp = Some(timestamp);
    }

    fn record_discontinuity(
        &mut self,
        reason: &'static str,
        expected_sequence: Option<u16>,
        received_sequence: u16,
        missing_packets: u16,
        timestamp: u32,
        marker: bool,
    ) {
        self.discontinuities = self.discontinuities.saturating_add(1);
        #[cfg(feature = "dev-profiling")]
        {
            self.last_discontinuity = Some(H264Discontinuity {
                reason,
                expected_sequence,
                received_sequence,
                missing_packets,
                timestamp,
                marker,
            });
        }
        #[cfg(not(feature = "dev-profiling"))]
        let _ = (
            reason,
            expected_sequence,
            received_sequence,
            missing_packets,
            timestamp,
            marker,
        );
    }

    #[cfg(feature = "dev-profiling")]
    pub(crate) fn take_discontinuity(&mut self) -> Option<H264Discontinuity> {
        self.last_discontinuity.take()
    }

    fn reset(&mut self) {
        self.timestamp = None;
        self.access_unit.clear();
        self.fragmented_nal = false;
    }
}
