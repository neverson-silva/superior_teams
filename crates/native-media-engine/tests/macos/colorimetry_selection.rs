#![cfg(target_os = "macos")]

use superiorteams_media_core::frame::{ColorRange, Colorimetry, MatrixCoefficients};
use superiorteams_media_platform::{MacMetalYuvConversion, MacMetalYuvMatrix, MacMetalYuvRange};

#[test]
fn metal_conversion_uses_each_supported_core_video_matrix_and_range() {
    for (metadata_matrix, expected_matrix) in [
        (MatrixCoefficients::Bt601, MacMetalYuvMatrix::Bt601),
        (MatrixCoefficients::Bt709, MacMetalYuvMatrix::Bt709),
        (MatrixCoefficients::Bt2020, MacMetalYuvMatrix::Bt2020),
    ] {
        for (metadata_range, expected_range) in [
            (ColorRange::Full, MacMetalYuvRange::Full),
            (ColorRange::Limited, MacMetalYuvRange::Limited),
        ] {
            let resolution = MacMetalYuvConversion::resolve_colorimetry(Colorimetry {
                matrix: metadata_matrix,
                range: metadata_range,
                ..Colorimetry::default()
            });

            assert_eq!(resolution.conversion.matrix, expected_matrix);
            assert_eq!(resolution.conversion.range, expected_range);
            assert!(!resolution.used_matrix_fallback);
            assert!(!resolution.used_range_fallback);
        }
    }
}

#[test]
fn metal_conversion_reports_bt709_limited_fallback_for_missing_metadata() {
    let resolution = MacMetalYuvConversion::resolve_colorimetry(Colorimetry::default());

    assert_eq!(resolution.conversion.matrix, MacMetalYuvMatrix::Bt709);
    assert_eq!(resolution.conversion.range, MacMetalYuvRange::Limited);
    assert!(resolution.used_matrix_fallback);
    assert!(resolution.used_range_fallback);
}

#[test]
fn rgb_identity_matrix_does_not_masquerade_as_a_yuv_matrix() {
    let resolution = MacMetalYuvConversion::resolve_colorimetry(Colorimetry {
        matrix: MatrixCoefficients::Identity,
        range: ColorRange::Full,
        ..Colorimetry::default()
    });

    assert_eq!(resolution.conversion.matrix, MacMetalYuvMatrix::Bt709);
    assert_eq!(resolution.conversion.range, MacMetalYuvRange::Full);
    assert!(resolution.used_matrix_fallback);
    assert!(!resolution.used_range_fallback);
}
