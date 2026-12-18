#![cfg(target_os = "linux")]

use superiorteams_media_core::codec::HardwareAccelerationPolicy;
use superiorteams_media_platform::ffmpeg_h264_test_support as h264_test;
use superiorteams_media_platform::linux_model::should_fallback_h264_before_output;

#[test]
fn prefer_hardware_falls_back_only_before_h264_output_is_visible() {
    assert!(should_fallback_h264_before_output(
        HardwareAccelerationPolicy::PreferHardware,
        0,
        0,
        false,
    ));

    assert!(!should_fallback_h264_before_output(
        HardwareAccelerationPolicy::RequireHardware,
        0,
        0,
        false,
    ));
    assert!(!should_fallback_h264_before_output(
        HardwareAccelerationPolicy::SoftwareOnly,
        0,
        0,
        false,
    ));
    assert!(!should_fallback_h264_before_output(
        HardwareAccelerationPolicy::PreferHardware,
        1,
        0,
        false,
    ));
    assert!(!should_fallback_h264_before_output(
        HardwareAccelerationPolicy::PreferHardware,
        0,
        1,
        false,
    ));
    assert!(!should_fallback_h264_before_output(
        HardwareAccelerationPolicy::PreferHardware,
        0,
        0,
        true,
    ));
}

#[test]
fn detects_ffmpeg_vulkan_h264_encoder_and_decoder_acceleration() {
    assert_eq!(
        h264_test::h264_hardware_names_from_listing(
            " V....D h264_vulkan H.264/AVC (Vulkan) encoder\n V..... h264_qsv H.264 (Intel Quick Sync) encoder\n V..... h264 H.264 decoder"
        ),
        ["h264_vulkan", "h264_qsv", "h264"]
    );
    assert_eq!(
        h264_test::hardware_acceleration_names_from_listing(
            "Hardware acceleration methods:\nvaapi\nvulkan\ncuda\n"
        ),
        ["vaapi", "vulkan", "cuda"]
    );
}

#[test]
fn keeps_hardware_fallback_diagnostics_short_and_actionable() {
    assert_eq!(
        h264_test::short_hardware_diagnostic(
            "\n[h264_vulkan] Device lacks VK_KHR_video_encode_queue\nsecond line"
        ),
        "[h264_vulkan] Device lacks VK_KHR_video_encode_queue"
    );
    assert_eq!(
        h264_test::short_hardware_diagnostic("\n"),
        "FFmpeg did not open a hardware H.264 decode session"
    );
    assert_eq!(
        h264_test::short_hardware_diagnostic(
            "libva info: VA-API version 1.24.0\n[AVHWFramesContext] Error opening the internal VPP session"
        ),
        "[AVHWFramesContext] Error opening the internal VPP session"
    );
}

#[test]
fn vulkan_video_hardware_arguments_keep_the_upload_and_readback_explicit() {
    let (encoder, decoder) = h264_test::vulkan_video_arguments();
    assert!(encoder.windows(2).any(|pair| {
        pair[0] == "-init_hw_device" && pair[1] == "vulkan=superiorteams_vulkan:2"
    }));
    assert!(
        encoder
            .windows(2)
            .any(|pair| pair[0] == "-c:v" && pair[1] == "h264_vulkan")
    );
    assert!(
        encoder
            .windows(2)
            .any(|pair| pair[0] == "-vf" && pair[1] == "hwupload")
    );
    assert!(
        decoder
            .windows(2)
            .any(|pair| pair[0] == "-hwaccel_output_format" && pair[1] == "vulkan")
    );
    assert!(
        decoder
            .windows(2)
            .any(|pair| pair[0] == "-vf" && pair[1] == "hwdownload,format=nv12")
    );
}

#[test]
fn qsv_encoder_and_decoder_bind_to_the_selected_render_node() {
    let (encoder, decoder) = h264_test::qsv_arguments();
    assert!(
        encoder.iter().any(|argument| {
            argument == "qsv=superiorteams_qsv,child_device=/dev/dri/renderD128"
        })
    );
    assert!(
        encoder
            .windows(2)
            .any(|pair| { pair[0] == "-c:v" && pair[1] == "h264_qsv" })
    );
    assert!(
        encoder
            .windows(2)
            .any(|pair| { pair[0] == "-vf" && pair[1] == "hwupload=extra_hw_frames=64" })
    );
    assert!(
        decoder.iter().any(|argument| {
            argument == "qsv=superiorteams_qsv,child_device=/dev/dri/renderD128"
        })
    );
    assert!(
        decoder
            .windows(2)
            .any(|pair| { pair[0] == "-hwaccel_output_format" && pair[1] == "qsv" })
    );
    assert!(
        decoder
            .windows(2)
            .any(|pair| { pair[0] == "-vf" && pair[1] == "hwdownload,format=nv12" })
    );
}

#[test]
fn parses_first_macroblock_exp_golomb_values() {
    assert_eq!(h264_test::first_macroblock_in_slice(&[0x65, 0x80]), Some(0));
    assert_eq!(h264_test::first_macroblock_in_slice(&[0x41, 0x40]), Some(1));
    assert_eq!(h264_test::first_macroblock_in_slice(&[0x41, 0x60]), Some(2));
}

#[test]
fn distinguishes_native_and_external_h264_decoders_in_ffmpeg_listing() {
    assert_eq!(
        h264_test::h264_decoder_names_from_listing(
            " V..... h264 H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10\n\
              V..... h264_cuvid Nvidia CUVID H.264 decoder\n\
              V....D libopenh264 OpenH264 H.264 decoder\n\
              A..... aac AAC audio decoder\n",
        ),
        ["h264", "h264_cuvid", "libopenh264"]
    );
}

#[test]
fn groups_annex_b_units_across_split_start_codes() {
    let chunks: [&[u8]; 5] = [
        &[0x00, 0x00],
        &[0x01, 0x09, 0xf0, 0x00, 0x00],
        &[0x01, 0x67, 0x42, 0x00, 0x1e, 0x00, 0x00, 0x01],
        &[0x68, 0xce, 0x06, 0xe2, 0x00, 0x00, 0x00, 0x01, 0x65, 0x80],
        &[0x00, 0x00, 0x01, 0x09, 0xf0, 0x00, 0x00, 0x01, 0x41, 0x80],
    ];
    let access_units = h264_test::annex_b_access_unit_nals(&chunks)
        .expect("split Annex-B chunks should be parsed into access units");

    assert_eq!(access_units.len(), 2);
    assert_eq!(
        access_units[0]
            .iter()
            .map(|nal| nal[0] & 0x1f)
            .collect::<Vec<_>>(),
        [9, 7, 8, 5]
    );
    assert_eq!(
        access_units[1]
            .iter()
            .map(|nal| nal[0] & 0x1f)
            .collect::<Vec<_>>(),
        [9, 1]
    );
}
