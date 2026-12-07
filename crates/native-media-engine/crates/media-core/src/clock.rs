//! Clock-domain and A/V skew contracts shared by capture and playout services.

use std::fmt;

use crate::{audio::AudioBlockMetadata, frame::VideoFrameMetadata};

/// Identifies whether two media timestamps can be compared directly.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TimestampClockDomain {
    /// The adapter could not establish the timestamp's clock origin.
    #[default]
    Unknown,
    /// Nanoseconds from the host monotonic clock, including PipeWire graph time.
    SystemMonotonic,
    /// A stream-relative presentation timeline, uniquely keyed by its stream.
    StreamPresentation(u64),
}

/// One observed audio/video timestamp pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AvSyncObservation {
    /// Positive means the audio timestamp is later than the video timestamp.
    pub signed_skew_ns: i64,
    pub absolute_skew_ns: u64,
    /// Absolute change in signed skew from the previous accepted pair.
    pub jitter_ns: Option<u64>,
}

/// Bounded aggregate metrics; the monitor retains no per-frame history.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AvSyncMonitorMetrics {
    pub samples: u64,
    pub unknown_clock_samples: u64,
    pub clock_domain_mismatches: u64,
    pub timestamp_regressions: u64,
    pub last_signed_skew_ns: Option<i64>,
    pub max_absolute_skew_ns: u64,
    pub max_jitter_ns: u64,
    pub mean_absolute_skew_ns: Option<u64>,
}

/// Observes explicitly paired timestamps without changing either media stream.
/// Callers choose which audio block and video frame form a presentation pair.
#[derive(Clone, Copy, Debug, Default)]
pub struct AvSyncMonitor {
    metrics: AvSyncMonitorMetrics,
    previous_audio_timestamp_ns: Option<u64>,
    previous_video_timestamp_ns: Option<u64>,
    total_absolute_skew_ns: u128,
}

impl AvSyncMonitor {
    pub fn metrics(&self) -> AvSyncMonitorMetrics {
        self.metrics
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn observe_pair(
        &mut self,
        audio: AudioBlockMetadata,
        video: &VideoFrameMetadata,
    ) -> Result<AvSyncObservation, AvSyncError> {
        if audio.clock_domain == TimestampClockDomain::Unknown
            || video.clock_domain == TimestampClockDomain::Unknown
        {
            self.metrics.unknown_clock_samples =
                self.metrics.unknown_clock_samples.saturating_add(1);
            return Err(AvSyncError::UnknownClockDomain);
        }
        if audio.clock_domain != video.clock_domain {
            self.metrics.clock_domain_mismatches =
                self.metrics.clock_domain_mismatches.saturating_add(1);
            return Err(AvSyncError::ClockDomainMismatch {
                audio: audio.clock_domain,
                video: video.clock_domain,
            });
        }
        if self
            .previous_audio_timestamp_ns
            .is_some_and(|previous| audio.timestamp_ns < previous)
            || self
                .previous_video_timestamp_ns
                .is_some_and(|previous| video.timestamp_ns < previous)
        {
            self.metrics.timestamp_regressions =
                self.metrics.timestamp_regressions.saturating_add(1);
            return Err(AvSyncError::TimestampRegression);
        }

        let signed = i128::from(audio.timestamp_ns) - i128::from(video.timestamp_ns);
        let signed_skew_ns = i64::try_from(signed).map_err(|_| AvSyncError::SkewOutOfRange)?;
        let absolute_skew_ns = signed.unsigned_abs() as u64;
        let jitter_ns = self.metrics.last_signed_skew_ns.map(|previous| {
            (i128::from(signed_skew_ns) - i128::from(previous)).unsigned_abs() as u64
        });

        self.previous_audio_timestamp_ns = Some(audio.timestamp_ns);
        self.previous_video_timestamp_ns = Some(video.timestamp_ns);
        self.metrics.samples = self.metrics.samples.saturating_add(1);
        self.metrics.last_signed_skew_ns = Some(signed_skew_ns);
        self.metrics.max_absolute_skew_ns = self.metrics.max_absolute_skew_ns.max(absolute_skew_ns);
        if let Some(jitter_ns) = jitter_ns {
            self.metrics.max_jitter_ns = self.metrics.max_jitter_ns.max(jitter_ns);
        }
        self.total_absolute_skew_ns = self
            .total_absolute_skew_ns
            .saturating_add(u128::from(absolute_skew_ns));
        self.metrics.mean_absolute_skew_ns = Some(
            (self.total_absolute_skew_ns / u128::from(self.metrics.samples))
                .min(u128::from(u64::MAX)) as u64,
        );

        Ok(AvSyncObservation {
            signed_skew_ns,
            absolute_skew_ns,
            jitter_ns,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AvSyncError {
    UnknownClockDomain,
    ClockDomainMismatch {
        audio: TimestampClockDomain,
        video: TimestampClockDomain,
    },
    TimestampRegression,
    SkewOutOfRange,
}

impl fmt::Display for AvSyncError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownClockDomain => {
                formatter.write_str("audio/video timestamps do not have a known common clock")
            }
            Self::ClockDomainMismatch { audio, video } => write!(
                formatter,
                "audio clock domain {audio:?} does not match video clock domain {video:?}"
            ),
            Self::TimestampRegression => {
                formatter.write_str("audio/video timestamp regressed within the observed session")
            }
            Self::SkewOutOfRange => formatter.write_str("audio/video skew exceeds i64 nanoseconds"),
        }
    }
}

impl std::error::Error for AvSyncError {}
