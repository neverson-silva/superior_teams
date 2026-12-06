use superiorteams_media_core::{
    audio::{AudioBlockMetadata, AudioFormat},
    clock::{AvSyncError, AvSyncMonitor, TimestampClockDomain},
    frame::{PixelFormat, VideoFormat, VideoFrameMetadata, VideoPlaneLayout},
};

fn audio(timestamp_ns: u64, domain: TimestampClockDomain) -> AudioBlockMetadata {
    AudioBlockMetadata {
        sequence: timestamp_ns,
        timestamp_ns,
        clock_domain: domain,
        format: AudioFormat::new(48_000, 2).unwrap(),
        frames_per_channel: 480,
    }
}

fn video(timestamp_ns: u64, domain: TimestampClockDomain) -> VideoFrameMetadata {
    VideoFrameMetadata {
        sequence: timestamp_ns,
        timestamp_ns,
        clock_domain: domain,
        format: VideoFormat {
            pixel_format: PixelFormat::Gray8,
            width: 2,
            height: 2,
            planes: vec![VideoPlaneLayout {
                offset: Some(0),
                row_stride: 2,
                rows: 2,
            }],
            colorimetry: Default::default(),
            bit_depth: 8,
        },
    }
}

#[test]
fn computes_signed_skew_jitter_and_bounded_aggregate_metrics() {
    let mut monitor = AvSyncMonitor::default();
    let domain = TimestampClockDomain::SystemMonotonic;

    let first = monitor
        .observe_pair(audio(103_000_000, domain), &video(100_000_000, domain))
        .unwrap();
    assert_eq!(first.signed_skew_ns, 3_000_000);
    assert_eq!(first.absolute_skew_ns, 3_000_000);
    assert_eq!(first.jitter_ns, None);

    let second = monitor
        .observe_pair(audio(210_000_000, domain), &video(209_000_000, domain))
        .unwrap();
    assert_eq!(second.signed_skew_ns, 1_000_000);
    assert_eq!(second.jitter_ns, Some(2_000_000));

    let metrics = monitor.metrics();
    assert_eq!(metrics.samples, 2);
    assert_eq!(metrics.last_signed_skew_ns, Some(1_000_000));
    assert_eq!(metrics.max_absolute_skew_ns, 3_000_000);
    assert_eq!(metrics.max_jitter_ns, 2_000_000);
    assert_eq!(metrics.mean_absolute_skew_ns, Some(2_000_000));
}

#[test]
fn refuses_unknown_or_mismatched_clock_domains() {
    let mut monitor = AvSyncMonitor::default();
    let unknown = TimestampClockDomain::Unknown;
    let monotonic = TimestampClockDomain::SystemMonotonic;

    assert_eq!(
        monitor.observe_pair(audio(1, unknown), &video(1, unknown)),
        Err(AvSyncError::UnknownClockDomain)
    );
    assert_eq!(
        monitor.observe_pair(audio(2, monotonic), &video(2, unknown)),
        Err(AvSyncError::UnknownClockDomain)
    );
    let metrics = monitor.metrics();
    assert_eq!(metrics.samples, 0);
    assert_eq!(metrics.unknown_clock_samples, 2);

    assert_eq!(
        monitor.observe_pair(
            audio(3, monotonic),
            &video(3, TimestampClockDomain::StreamPresentation(57))
        ),
        Err(AvSyncError::ClockDomainMismatch {
            audio: monotonic,
            video: TimestampClockDomain::StreamPresentation(57),
        })
    );
    assert_eq!(monitor.metrics().clock_domain_mismatches, 1);
}

#[test]
fn detects_regression_and_reset_starts_a_fresh_session() {
    let mut monitor = AvSyncMonitor::default();
    let domain = TimestampClockDomain::SystemMonotonic;
    monitor
        .observe_pair(audio(20, domain), &video(19, domain))
        .unwrap();
    assert_eq!(
        monitor.observe_pair(audio(19, domain), &video(21, domain)),
        Err(AvSyncError::TimestampRegression)
    );
    assert_eq!(monitor.metrics().timestamp_regressions, 1);

    monitor.reset();
    assert_eq!(monitor.metrics().samples, 0);
    assert!(
        monitor
            .observe_pair(audio(1, domain), &video(2, domain))
            .is_ok()
    );
}
