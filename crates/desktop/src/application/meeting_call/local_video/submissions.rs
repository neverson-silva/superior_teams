use std::{collections::VecDeque, time::Instant};

/// Encoder output is in decode order (the meeting encoders disable B frames).
/// Track submissions rather than capture sequence gaps: raw capture may safely
/// skip frames, whereas missing an encoded reference requires IDR recovery.
#[derive(Default)]
pub struct EncoderSubmissions {
    pending: VecDeque<(u64, Instant)>,
}

impl EncoderSubmissions {
    pub fn push(&mut self, sequence: u64, observed_at: Instant) {
        if self.pending.len() == 64 {
            self.pending.pop_front();
        }
        self.pending.push_back((sequence, observed_at));
    }

    pub fn take(&mut self, sequence: u64) -> Option<(Instant, usize)> {
        let skipped = self.pending.iter().position(|(seq, _)| *seq == sequence)?;
        self.pending.drain(..skipped);
        self.pending.pop_front().map(|(_, at)| (at, skipped))
    }
}
