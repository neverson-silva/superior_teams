#![cfg(target_os = "macos")]

use superiorteams_media_platform::MacMetalVideoProcessor;

#[test]
fn metal_compute_pipeline_converts_synthetic_nv12_to_bgra_on_the_gpu() {
    let processor =
        MacMetalVideoProcessor::new().expect("the Mac test host must expose a system Metal device");
    let report = processor
        .synthetic_nv12_diagnostic()
        .expect("Metal should convert limited-range black and white NV12 pixels");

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
    assert_eq!(processor.metrics().compute_dispatches_encoded, 1);
}

#[test]
fn metal_compute_resizes_nv12_with_aspect_preserving_black_bars() {
    let processor =
        MacMetalVideoProcessor::new().expect("the Mac test host must expose a system Metal device");
    let report = processor
        .synthetic_nv12_resize_diagnostic()
        .expect("Metal should fit the 2x1 image into a 4x4 output with letterboxing");

    assert_eq!((report.input_width, report.input_height), (2, 1));
    assert_eq!((report.output_width, report.output_height), (4, 4));
    assert_eq!(report.adapter_cpu_copy_bytes, 0);
    assert_eq!(report.top_bar, [0, 0, 0, 255]);
    assert_eq!(report.bottom_bar, [0, 0, 0, 255]);
    assert!(report.fitted_black[..3].iter().all(|channel| *channel <= 1));
    assert!(
        report.fitted_white[..3]
            .iter()
            .all(|channel| *channel >= 254)
    );
}
