//! Bounded, allocation-free callback timing for native macOS media paths.

use std::sync::atomic::{AtomicU64, Ordering};

use objc2_core_audio::{AudioConvertHostTimeToNanos, AudioGetCurrentHostTime};

const BUCKET_WIDTH_NS: u64 = 1_000;
const PRECISE_BUCKET_COUNT: usize = 64;
const BUCKET_COUNT: usize = PRECISE_BUCKET_COUNT + 1;

pub(super) struct CallbackDurationHistogram {
    buckets: [AtomicU64; BUCKET_COUNT],
    samples: AtomicU64,
    maximum_ns: AtomicU64,
}

impl Default for CallbackDurationHistogram {
    fn default() -> Self {
        Self {
            buckets: std::array::from_fn(|_| AtomicU64::new(0)),
            samples: AtomicU64::new(0),
            maximum_ns: AtomicU64::new(0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CallbackDurationSnapshot {
    pub samples: u64,
    pub p50_ns: u64,
    pub p95_ns: u64,
    pub p99_ns: u64,
    pub maximum_ns: u64,
}

pub(super) struct CallbackDurationGuard<'a> {
    histogram: &'a CallbackDurationHistogram,
    started_ns: u64,
}

impl CallbackDurationHistogram {
    pub(super) fn measure(&self) -> CallbackDurationGuard<'_> {
        // SAFETY: CoreAudio's host clock has no pointer or ownership preconditions.
        let started_ns = unsafe { AudioConvertHostTimeToNanos(AudioGetCurrentHostTime()) };
        CallbackDurationGuard {
            histogram: self,
            started_ns,
        }
    }

    pub(super) fn snapshot(&self) -> CallbackDurationSnapshot {
        let samples = self.samples.load(Ordering::Relaxed);
        CallbackDurationSnapshot {
            samples,
            p50_ns: self.percentile_ns(samples, 50),
            p95_ns: self.percentile_ns(samples, 95),
            p99_ns: self.percentile_ns(samples, 99),
            maximum_ns: self.maximum_ns.load(Ordering::Relaxed),
        }
    }

    fn percentile_ns(&self, samples: u64, percentile: u64) -> u64 {
        if samples == 0 {
            return 0;
        }
        let maximum_ns = self.maximum_ns.load(Ordering::Relaxed);
        let rank = samples.saturating_mul(percentile).div_ceil(100);
        let mut cumulative = 0_u64;
        for (index, bucket) in self.buckets.iter().enumerate() {
            cumulative = cumulative.saturating_add(bucket.load(Ordering::Relaxed));
            if cumulative >= rank {
                if index + 1 == BUCKET_COUNT {
                    return maximum_ns;
                }
                return ((index as u64 + 1) * BUCKET_WIDTH_NS).min(maximum_ns);
            }
        }
        maximum_ns
    }

    fn record(&self, duration_ns: u64) {
        let duration_bucket = duration_ns / BUCKET_WIDTH_NS;
        let index = if duration_bucket >= PRECISE_BUCKET_COUNT as u64 {
            BUCKET_COUNT - 1
        } else {
            usize::try_from(duration_bucket).unwrap_or_default()
        };
        self.buckets[index].fetch_add(1, Ordering::Relaxed);
        self.samples.fetch_add(1, Ordering::Relaxed);
        self.maximum_ns.fetch_max(duration_ns, Ordering::Relaxed);
    }
}

impl Drop for CallbackDurationGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: CoreAudio's host clock has no pointer or ownership preconditions.
        let finished_ns = unsafe { AudioConvertHostTimeToNanos(AudioGetCurrentHostTime()) };
        self.histogram
            .record(finished_ns.saturating_sub(self.started_ns));
    }
}

#[cfg(test)]
mod tests {
    use super::CallbackDurationHistogram;

    #[test]
    fn empty_histogram_has_zero_samples_and_percentiles() {
        let histogram = CallbackDurationHistogram::default();

        let snapshot = histogram.snapshot();
        assert_eq!(snapshot.samples, 0);
        assert_eq!(snapshot.p50_ns, 0);
        assert_eq!(snapshot.p95_ns, 0);
        assert_eq!(snapshot.p99_ns, 0);
        assert_eq!(snapshot.maximum_ns, 0);
    }

    #[test]
    fn snapshot_reports_bounded_bucket_percentiles_and_exact_maximum() {
        let histogram = CallbackDurationHistogram::default();
        for duration_ns in [1_200, 10_200, 30_900] {
            histogram.record(duration_ns);
        }

        let snapshot = histogram.snapshot();
        assert_eq!(snapshot.samples, 3);
        assert_eq!(snapshot.p50_ns, 11_000);
        assert_eq!(snapshot.p95_ns, 30_900);
        assert_eq!(snapshot.p99_ns, 30_900);
        assert_eq!(snapshot.maximum_ns, 30_900);
    }

    #[test]
    fn overflow_bucket_uses_exact_maximum_as_a_conservative_percentile() {
        let histogram = CallbackDurationHistogram::default();
        histogram.record(1_000);
        histogram.record(80_000);

        let snapshot = histogram.snapshot();
        assert_eq!(snapshot.samples, 2);
        assert_eq!(snapshot.p95_ns, 80_000);
        assert_eq!(snapshot.p99_ns, 80_000);
        assert_eq!(snapshot.maximum_ns, 80_000);
    }
}
