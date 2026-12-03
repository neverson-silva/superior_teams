//! Conversion from native media-source clocks into the macOS host clock.
//!
//! AVFoundation and ScreenCaptureKit provide timestamps in their own
//! synchronization-clock timebases. CoreAudio timestamps are already
//! converted from host ticks to nanoseconds. Normalize captured video to the
//! same host clock before exposing frame timestamps to the common engine.

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2_core_media::{CMClock, CMClockOrTimebase, CMSyncConvertTime, CMTime, CMTimeFlags};

const NANOSECONDS_TIMESCALE: i32 = 1_000_000_000;

/// Timebase used by captured Mac media metadata after native clock
/// normalization. ScreenCaptureKit timestamps are converted into this
/// Core Media host clock; CoreAudio host ticks are converted to the same
/// nanosecond domain.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacTimestampClockDomain {
    HostClockNanoseconds,
}

fn host_clock() -> &'static CMClock {
    static HOST_CLOCK: OnceLock<Retained<CMClock>> = OnceLock::new();
    HOST_CLOCK.get_or_init(|| {
        // SAFETY: Core Media returns its process-wide host clock singleton.
        unsafe { CMClock::host_time_clock().into() }
    })
}

/// Convert a timestamp from an AVFoundation or ScreenCaptureKit clock into
/// the macOS host-clock timebase. `None` means the source timestamp is not a
/// finite, non-negative CMTime or Core Media could not produce a usable value.
pub(super) fn to_host_clock_time(timestamp: CMTime, source_clock: &CMClock) -> Option<CMTime> {
    if !is_finite_nonnegative(timestamp) {
        return None;
    }

    let source: &CMClockOrTimebase = source_clock;
    let destination: &CMClockOrTimebase = host_clock();
    // SAFETY: Both values are retained Core Media clocks and the sample time
    // is expressed in `source_clock`, as required by CMSyncConvertTime.
    let converted = unsafe { CMSyncConvertTime(timestamp, source, destination) };
    is_finite_nonnegative(converted).then_some(converted)
}

/// Read the host clock as nanoseconds for the explicit arrival-time fallback.
pub(super) fn host_clock_now_ns() -> Option<u64> {
    // SAFETY: The process-wide host clock is a valid Core Media clock.
    let time = unsafe { host_clock().time() };
    time_to_ns(time)
}

fn time_to_ns(time: CMTime) -> Option<u64> {
    if !is_finite_nonnegative(time) {
        return None;
    }
    // SAFETY: The destination timescale is positive and Core Media handles
    // overflow/non-numeric values in the returned CMTime.
    let nanoseconds = unsafe {
        time.convert_scale(
            NANOSECONDS_TIMESCALE,
            objc2_core_media::CMTimeRoundingMethod::Default,
        )
    };
    if !is_finite_nonnegative(nanoseconds) {
        return None;
    }
    u64::try_from(nanoseconds.value).ok()
}

fn is_finite_nonnegative(time: CMTime) -> bool {
    time.flags.contains(CMTimeFlags::Valid)
        && !time.flags.intersects(CMTimeFlags::ImpliedValueFlagsMask)
        && time.timescale > 0
        && time.value >= 0
}
