use std::time::{Duration, Instant};

/// Maps local frame observations to RTP ticks; fractional ticks are retained
/// by computing from the epoch rather than rounding each frame interval.
#[derive(Default)]
pub struct VideoSendClock {
    epoch: Option<Instant>,
    ticks: u128,
}

impl VideoSendClock {
    pub fn advance(&mut self, timestamp: Instant) -> Duration {
        let epoch = *self.epoch.get_or_insert(timestamp);
        let ticks = timestamp.saturating_duration_since(epoch).as_nanos() * 90_000 / 1_000_000_000;
        let delta = ticks.saturating_sub(self.ticks) as u32;
        self.ticks = self.ticks.max(ticks);
        // StaticSample converts duration to ticks with truncation. Round up
        // here so conversion yields precisely delta (error is below one ns).
        Duration::from_nanos((u64::from(delta) * 1_000_000_000).div_ceil(90_000))
    }
}
