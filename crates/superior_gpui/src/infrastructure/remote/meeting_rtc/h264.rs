// Copyright (c) 2026 Daniel Däschle
// SPDX-License-Identifier: MIT
// Adapted from the meeting transport in Superior Teams. See
// crates/app-desktop/src-tauri/teams-signaling/LICENSE for the MIT terms.

use bytes::Bytes;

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
            self.access_unit
                .push((indicator & 0xe0) | (header & 0x1f));
        } else if !self.fragmented_nal {
            return false;
        }
        self.access_unit.extend_from_slice(&payload[2..]);
        self.fragmented_nal = !end;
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
