#![cfg(target_os = "linux")]

use std::sync::Arc;

use superiorteams_media_engine::{
    LinuxVulkanVideoProcessRequest, MediaEngine,
    core::frame::{
        ColorPrimaries, ColorRange, Colorimetry, MatrixCoefficients, PixelFormat, TransferFunction,
        VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
    },
};

const WIDTH: u32 = 8;
const HEIGHT: u32 = 2;
const PADDING: usize = 8;

fn hdr_colorimetry(
    primaries: ColorPrimaries,
    transfer: TransferFunction,
    full_range: bool,
) -> Colorimetry {
    Colorimetry {
        primaries,
        transfer,
        matrix: match primaries {
            ColorPrimaries::Bt2020 => MatrixCoefficients::Bt2020,
            ColorPrimaries::DisplayP3 => MatrixCoefficients::Bt709,
            _ => unreachable!("these tests only construct supported HDR primaries"),
        },
        range: if full_range {
            ColorRange::Full
        } else {
            ColorRange::Limited
        },
    }
}

fn p010_frame_with_samples(
    colorimetry: Colorimetry,
    codes: [u16; 4],
    chroma_codes: [u16; 2],
) -> VideoFrame {
    let visible_row_bytes = WIDTH as usize * 2;
    let row_stride = visible_row_bytes + PADDING;
    let luma_len = row_stride * HEIGHT as usize;
    let chroma_len = row_stride * (HEIGHT as usize / 2);
    let mut bytes = vec![0xee; luma_len + chroma_len];
    for row in 0..HEIGHT as usize {
        for column in 0..WIDTH as usize {
            let code = codes[column / 2] << 6;
            let offset = row * row_stride + column * 2;
            bytes[offset..offset + 2].copy_from_slice(&code.to_le_bytes());
        }
    }
    for column in 0..WIDTH as usize / 2 {
        let offset = luma_len + column * 4;
        bytes[offset..offset + 2].copy_from_slice(&(chroma_codes[0] << 6).to_le_bytes());
        bytes[offset + 2..offset + 4].copy_from_slice(&(chroma_codes[1] << 6).to_le_bytes());
    }

    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: 7,
            timestamp_ns: 700_000_000,
            clock_domain:
                superiorteams_media_engine::core::clock::TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::P010,
                width: WIDTH,
                height: HEIGHT,
                planes: vec![
                    VideoPlaneLayout {
                        offset: Some(0),
                        row_stride,
                        rows: HEIGHT as usize,
                    },
                    VideoPlaneLayout {
                        offset: Some(luma_len),
                        row_stride,
                        rows: HEIGHT as usize / 2,
                    },
                ],
                colorimetry,
                bit_depth: 10,
            },
        },
        Arc::<[u8]>::from(bytes),
    )
    .expect("synthetic padded P010 frame should satisfy the frame contract")
}

fn p010_ramp_frame(colorimetry: Colorimetry) -> VideoFrame {
    let codes = if colorimetry.range == ColorRange::Full {
        [0_u16, 512, 700, 1023]
    } else {
        [64_u16, 509, 700, 940]
    };
    p010_frame_with_samples(colorimetry, codes, [512, 512])
}

fn p010_chromatic_frame(colorimetry: Colorimetry) -> VideoFrame {
    let luma = if colorimetry.range == ColorRange::Full {
        620
    } else {
        600
    };
    p010_frame_with_samples(colorimetry, [luma; 4], [350, 800])
}

fn bgra_pixel(bytes: &[u8], x: usize) -> [u8; 4] {
    let offset = x * 4;
    bytes[offset..offset + 4]
        .try_into()
        .expect("pixel has four BGRA bytes")
}

#[test]
#[ignore = "requires a hardware Vulkan adapter; processes synthetic P010 frames only"]
fn p010_pq_hlg_bt2020_and_p3_tone_map_to_srgb_bgra_with_padded_strides() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan processor should initialize");
    eprintln!(
        "P010 HDR preview test on Vulkan adapter {} ({})",
        processor.adapter_name(),
        processor.adapter_driver()
    );

    for primaries in [ColorPrimaries::Bt2020, ColorPrimaries::DisplayP3] {
        for transfer in [TransferFunction::Pq, TransferFunction::Hlg] {
            for full_range in [false, true] {
                let frame = p010_ramp_frame(hdr_colorimetry(primaries, transfer, full_range));
                let submission = engine
                    .video()
                    .submit_processing(&processor, LinuxVulkanVideoProcessRequest { frame })
                    .expect("production Vulkan processing should tone-map P010 HDR");
                let format = &submission.frame.metadata().format;
                assert_eq!(format.pixel_format, PixelFormat::Bgra8);
                assert_eq!((format.width, format.height), (WIDTH, HEIGHT));
                assert_eq!(format.planes.len(), 1);
                assert_eq!(format.planes[0].row_stride, WIDTH as usize * 4);
                assert_eq!(format.colorimetry.primaries, ColorPrimaries::Bt709);
                assert_eq!(format.colorimetry.transfer, TransferFunction::Srgb);
                assert_eq!(format.colorimetry.matrix, MatrixCoefficients::Identity);
                assert_eq!(format.colorimetry.range, ColorRange::Full);
                assert_eq!(format.bit_depth, 8);
                assert_eq!(submission.metrics.frames_processed, 1);
                assert_eq!(
                    submission.metrics.source_bytes_read,
                    (WIDTH * HEIGHT * 3) as u64
                );
                assert_eq!(
                    submission.metrics.row_pack_bytes_copied,
                    (WIDTH * HEIGHT * 3) as u64
                );
                assert_eq!(submission.metrics.upload_bytes, (WIDTH * HEIGHT * 3) as u64);
                assert_eq!(
                    submission.metrics.readback_bytes,
                    (WIDTH * HEIGHT * 4) as u64
                );
                assert_eq!(submission.metrics.compute_dispatches, 1);

                let output = submission
                    .frame
                    .cpu_bytes()
                    .expect("diagnostic processing returns read-back BGRA pixels");
                let black = bgra_pixel(output, 0);
                let reference = bgra_pixel(output, 2);
                let highlight = bgra_pixel(output, 4);
                let peak = bgra_pixel(output, 6);
                for [blue, green, red, alpha] in [black, reference, highlight, peak] {
                    assert_eq!(alpha, 255);
                    assert!(
                        blue.abs_diff(green) <= 3 && green.abs_diff(red) <= 3,
                        "neutral HDR samples should remain neutral"
                    );
                }
                let [black_b, black_g, black_r, _] = black;
                let [_, _, reference_r, _] = reference;
                let [_, _, highlight_r, _] = highlight;
                let [_, _, peak_r, _] = peak;
                assert!(
                    black_b.max(black_g).max(black_r) <= 3,
                    "HDR black should remain black"
                );
                assert!(
                    highlight_r > reference_r && peak_r > highlight_r,
                    "tone mapping must preserve highlight order: {reference_r}, {highlight_r}, {peak_r}"
                );
                assert!(
                    peak_r >= 245,
                    "HDR peak should approach SDR white, got {peak_r}"
                );

                let chromatic = engine
                    .video()
                    .submit_processing(
                        &processor,
                        LinuxVulkanVideoProcessRequest {
                            frame: p010_chromatic_frame(hdr_colorimetry(
                                primaries, transfer, full_range,
                            )),
                        },
                    )
                    .expect("Vulkan should convert colored P010 HDR samples");
                let colored_output = chromatic
                    .frame
                    .cpu_bytes()
                    .expect("colored test frame should be read back for pixel checks");
                let [blue, green, red, alpha] = bgra_pixel(colored_output, 0);
                assert_eq!(alpha, 255);
                assert!(
                    red.max(green).max(blue) - red.min(green).min(blue) >= 20,
                    "chromatic P010 should remain visibly chromatic after HDR tone mapping: {blue}/{green}/{red}"
                );
            }
        }
    }
}

#[test]
#[ignore = "requires a hardware Vulkan adapter; rejects unsupported synthetic color metadata"]
fn p010_hdr_processing_rejects_missing_transfer_range_and_inconsistent_primaries() {
    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan processor should initialize");

    let mut colorimetry = hdr_colorimetry(ColorPrimaries::Bt2020, TransferFunction::Pq, false);
    colorimetry.transfer = TransferFunction::Unknown;
    let missing_transfer = p010_ramp_frame(colorimetry);
    let result = engine.video().submit_processing(
        &processor,
        LinuxVulkanVideoProcessRequest {
            frame: missing_transfer,
        },
    );
    let Err(error) = result else {
        panic!("HDR processing must not infer a missing transfer function");
    };
    assert!(
        error.contains("explicit PQ or HLG"),
        "unexpected error: {error}"
    );

    let mut colorimetry = hdr_colorimetry(ColorPrimaries::DisplayP3, TransferFunction::Hlg, false);
    colorimetry.range = ColorRange::Unknown;
    let missing_range = p010_ramp_frame(colorimetry);
    let result = engine.video().submit_processing(
        &processor,
        LinuxVulkanVideoProcessRequest {
            frame: missing_range,
        },
    );
    let Err(error) = result else {
        panic!("HDR processing must not infer an unknown signal range");
    };
    assert!(
        error.contains("explicit full or limited range"),
        "unexpected error: {error}"
    );

    let colorimetry = Colorimetry {
        primaries: ColorPrimaries::Bt2020,
        transfer: TransferFunction::Pq,
        matrix: MatrixCoefficients::Bt709,
        range: ColorRange::Limited,
    };
    let inconsistent = p010_ramp_frame(colorimetry);
    let result = engine.video().submit_processing(
        &processor,
        LinuxVulkanVideoProcessRequest {
            frame: inconsistent,
        },
    );
    let Err(error) = result else {
        panic!("HDR processing must reject a primaries/matrix mismatch");
    };
    assert!(
        error.contains("requires explicit BT.2020"),
        "unexpected error: {error}"
    );
}
