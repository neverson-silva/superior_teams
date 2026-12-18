#![cfg(target_os = "linux")]

use superiorteams_media_engine::core::clock::TimestampClockDomain;
use superiorteams_media_platform::vulkan_video_test_support;

#[test]
fn timestamp_aligned_composition_requires_known_matching_domains() {
    assert!(
        vulkan_video_test_support::validate_composition_clock_domains(&[
            TimestampClockDomain::SystemMonotonic,
            TimestampClockDomain::SystemMonotonic,
        ])
        .is_ok()
    );

    let unknown = vulkan_video_test_support::validate_composition_clock_domains(&[
        TimestampClockDomain::Unknown,
    ])
    .unwrap_err();
    assert!(unknown.contains("known common clock domain"));

    let mismatch = vulkan_video_test_support::validate_composition_clock_domains(&[
        TimestampClockDomain::SystemMonotonic,
        TimestampClockDomain::StreamPresentation(57),
    ])
    .unwrap_err();
    assert!(mismatch.contains("incompatible clock domains"));
}
