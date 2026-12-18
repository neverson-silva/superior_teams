//! Event-driven prediction for the bounded, virtualized message window.
use std::time::Instant;

pub(super) struct HistoryPrefetch {
    chat_id: String,
    sample: Option<(Instant, f32)>,
    velocity: f32,
    latency: f32,
    started: Option<Instant>,
}

impl Default for HistoryPrefetch {
    fn default() -> Self {
        Self {
            chat_id: String::new(),
            sample: None,
            velocity: 0.,
            latency: 0.25,
            started: None,
        }
    }
}

impl HistoryPrefetch {
    pub(super) fn observe(
        &mut self,
        chat_id: &str,
        distance: f32,
        viewport: f32,
        from_scroll: bool,
    ) -> bool {
        if self.chat_id != chat_id {
            *self = Self {
                chat_id: chat_id.to_owned(),
                ..Self::default()
            };
        }
        if viewport <= 0. {
            return false;
        }
        let now = Instant::now();
        if from_scroll {
            if let Some((previous, position)) = self.sample {
                let elapsed = now.duration_since(previous).as_secs_f32();
                if elapsed > 0. && elapsed < 0.5 {
                    let velocity = (position - distance) / elapsed;
                    self.velocity = if velocity > 0. {
                        self.velocity * 0.5 + velocity * 0.5
                    } else {
                        0.
                    };
                    if distance > position + 1. {
                        self.sample = Some((now, distance));
                        return false;
                    }
                } else {
                    self.velocity = 0.;
                }
            }
            self.sample = Some((now, distance));
        }
        let threshold = self.distance(viewport);
        if crate::dev_profiling::profiling_requested() && distance <= threshold {
            crate::dev_profiling::event_with_details(
                "history.prefetch.proximity",
                0,
                "message-timeline",
                &format!(
                    "distance_px={distance:.1} viewport_px={viewport:.1} threshold_px={threshold:.1} velocity_px_s={:.1} latency_ms={:.1} from_scroll={from_scroll} boundary_hit={}",
                    self.velocity,
                    self.latency * 1000.,
                    distance < 1.,
                ),
            );
        }
        distance <= threshold
    }

    fn distance(&self, viewport: f32) -> f32 {
        (2. * viewport + self.velocity * self.latency).clamp(2. * viewport, 4. * viewport)
    }

    pub(super) fn begin(&mut self) {
        self.started = Some(Instant::now());
    }

    pub(super) fn complete(&mut self) {
        if let Some(started) = self.started.take() {
            if crate::dev_profiling::profiling_requested() {
                crate::dev_profiling::event_with_details(
                    "history.prefetch.complete",
                    0,
                    "message-timeline",
                    &format!("elapsed_us={}", started.elapsed().as_micros()),
                );
            }
            self.latency =
                (self.latency * 0.7 + started.elapsed().as_secs_f32() * 0.3).clamp(0.01, 3.);
        }
        // Prepend changes the coordinate origin; never interpret it as velocity.
        self.sample = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn predicts_before_boundary_and_bounds_fast_scroll() {
        let mut p = HistoryPrefetch::default();
        assert!(p.observe("chat", 1500., 800., true));
        assert!(!p.observe("chat", 4000., 800., true));
        p.velocity = 100_000.;
        assert_eq!(p.distance(800.), 3200.);
        assert!(!p.observe("other", 2000., 800., true));
        assert_eq!(p.velocity, 0.);
    }
    #[test]
    fn completion_discards_coordinate_sample_and_learns_latency() {
        let mut p = HistoryPrefetch::default();
        p.observe("chat", 10., 800., true);
        p.begin();
        p.complete();
        assert!(p.sample.is_none());
        assert!(p.started.is_none());
        assert!(p.latency >= 0.01 && p.latency <= 3.);
    }
}
