#![cfg(target_os = "macos")]

use superiorteams_media_platform::MacMetalVideoProcessor;

#[test]
fn metal_compositor_converts_p010_tiles_directly_into_the_final_texture() {
    let processor =
        MacMetalVideoProcessor::new().expect("the Mac test host must expose a system Metal device");
    let report = processor
        .synthetic_p010_composition_diagnostic()
        .expect("Metal should compose P010 sources directly into the final BGRA texture");

    assert_eq!((report.width, report.height, report.tiles), (6, 2, 2));
    assert_eq!(report.gpu_blits, 0);
    assert_eq!(report.adapter_cpu_copy_bytes, 0);
    assert!(
        report.left_white_bgra[..3]
            .iter()
            .all(|channel| *channel >= 254)
    );
    assert!(report.left_white_bgra[3] >= 254);
    assert!(
        report.uncovered_black_bgra[..3]
            .iter()
            .all(|channel| *channel <= 1)
    );
    assert!(report.uncovered_black_bgra[3] >= 254);
    assert!(
        report.right_gray_bgra[..3]
            .iter()
            .all(|channel| (124..=130).contains(channel))
    );
    assert!(report.right_gray_bgra[3] >= 254);
}
