#![cfg(target_os = "macos")]

use superiorteams_media_platform::{
    MacMetalVideoProcessor, MacMetalYuvConversion, MacMetalYuvMatrix, MacMetalYuvRange,
};

#[test]
fn metal_compute_converts_synthetic_p010_full_and_limited_range_to_bgra8() {
    let processor =
        MacMetalVideoProcessor::new().expect("the Mac test host must expose a system Metal device");

    for range in [MacMetalYuvRange::Limited, MacMetalYuvRange::Full] {
        let conversion = MacMetalYuvConversion {
            matrix: MacMetalYuvMatrix::Bt709,
            range,
        };
        let report = processor
            .synthetic_p010_diagnostic(conversion)
            .expect("Metal should normalize 10-bit P010 black and white into BGRA8");

        assert_eq!((report.width, report.height), (2, 1));
        assert_eq!(report.compute_dispatches, 1);
        assert_eq!(report.adapter_cpu_copy_bytes, 0);
        assert!(
            report.black_pixel_bgra[..3]
                .iter()
                .all(|channel| *channel <= 1)
        );
        assert!(report.black_pixel_bgra[3] >= 254);
        assert!(
            report.white_pixel_bgra[..3]
                .iter()
                .all(|channel| *channel >= 254)
        );
        assert!(report.white_pixel_bgra[3] >= 254);
    }

    assert_eq!(processor.metrics().compute_dispatches_encoded, 2);
}
