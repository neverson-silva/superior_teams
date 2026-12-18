#![cfg(target_os = "macos")]

use std::ptr::{self, NonNull};

use objc2_core_foundation::{
    CFDictionary, CFMutableDictionary, CFRetained, CFString, CFType, kCFBooleanTrue,
};
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddressOfPlane,
    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVImageBufferColorPrimaries_ITU_R_2020,
    kCVImageBufferColorPrimaries_P3_D65, kCVImageBufferColorPrimariesKey,
    kCVImageBufferTransferFunction_ITU_R_2100_HLG, kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
    kCVImageBufferTransferFunctionKey, kCVImageBufferYCbCrMatrix_ITU_R_709_2,
    kCVImageBufferYCbCrMatrix_ITU_R_2020, kCVImageBufferYCbCrMatrixKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVReturnSuccess,
};
use superiorteams_media_core::frame::{
    ColorPrimaries, ColorRange, MatrixCoefficients, PixelFormat, TransferFunction,
};
use superiorteams_media_platform::{
    MacMetalFrameImporter, MacMetalOutputStorage, MacMetalVideoProcessor,
    wrap_core_video_pixel_buffer,
};

#[test]
fn core_video_preserves_bt2020_pq_and_hlg_attachments_on_p010_frames() {
    // SAFETY: Both extern statics are immutable Core Video process-lifetime
    // constants documented as CFString transfer-function tags.
    let transfers = unsafe {
        [
            (
                kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
                TransferFunction::Pq,
            ),
            (
                kCVImageBufferTransferFunction_ITU_R_2100_HLG,
                TransferFunction::Hlg,
            ),
        ]
    };
    for (transfer_attachment, expected_transfer) in transfers {
        let pixel_buffer = synthetic_p010_pixel_buffer(None);
        // SAFETY: These are Core Video's documented CFString keys and values;
        // the static values match the required string attachment type.
        unsafe {
            pixel_buffer.set_attachment(
                kCVImageBufferColorPrimariesKey,
                kCVImageBufferColorPrimaries_ITU_R_2020,
                CVAttachmentMode::ShouldPropagate,
            );
            pixel_buffer.set_attachment(
                kCVImageBufferTransferFunctionKey,
                transfer_attachment,
                CVAttachmentMode::ShouldPropagate,
            );
            pixel_buffer.set_attachment(
                kCVImageBufferYCbCrMatrixKey,
                kCVImageBufferYCbCrMatrix_ITU_R_2020,
                CVAttachmentMode::ShouldPropagate,
            );
        }

        let frame = wrap_core_video_pixel_buffer(pixel_buffer, "synthetic-hdr", "test", 1, 1)
            .expect("Core Video should wrap synthetic P010");
        let metadata = &frame.metadata().format;
        assert_eq!(metadata.pixel_format, PixelFormat::P010);
        assert_eq!(metadata.bit_depth, 10);
        assert_eq!(metadata.colorimetry.primaries, ColorPrimaries::Bt2020);
        assert_eq!(metadata.colorimetry.transfer, expected_transfer);
        assert_eq!(metadata.colorimetry.matrix, MatrixCoefficients::Bt2020);
        assert_eq!(metadata.colorimetry.range, ColorRange::Limited);
    }
}

#[test]
fn p010_bt2020_pq_and_hlg_metadata_drive_metal_hdr_to_sdr_tone_mapping() {
    let importer = MacMetalFrameImporter::new().expect("a Metal device should be available");
    let processor = MacMetalVideoProcessor::new().expect("a Metal device should be available");
    // SAFETY: These are documented Core Video transfer-function constants.
    let transfers = unsafe {
        [
            (
                kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
                TransferFunction::Pq,
            ),
            (
                kCVImageBufferTransferFunction_ITU_R_2100_HLG,
                TransferFunction::Hlg,
            ),
        ]
    };

    for (transfer_attachment, expected_transfer) in transfers {
        let pixel_buffer = synthetic_p010_pixel_buffer(Some([64, 509, 700, 940]));
        // SAFETY: The static Core Video CFStrings are documented metadata
        // values and match the string type expected by these attachment keys.
        unsafe {
            pixel_buffer.set_attachment(
                kCVImageBufferColorPrimariesKey,
                kCVImageBufferColorPrimaries_ITU_R_2020,
                CVAttachmentMode::ShouldPropagate,
            );
            pixel_buffer.set_attachment(
                kCVImageBufferTransferFunctionKey,
                transfer_attachment,
                CVAttachmentMode::ShouldPropagate,
            );
            pixel_buffer.set_attachment(
                kCVImageBufferYCbCrMatrixKey,
                kCVImageBufferYCbCrMatrix_ITU_R_2020,
                CVAttachmentMode::ShouldPropagate,
            );
        }
        let frame = wrap_core_video_pixel_buffer(pixel_buffer, "synthetic-hdr", "test", 1, 1)
            .expect("Core Video should wrap synthetic P010");
        let colorimetry = frame.metadata().format.colorimetry;
        assert_eq!(colorimetry.transfer, expected_transfer);
        let imported = importer
            .import_frame(&frame)
            .expect("Core Video P010 planes should import into Metal");
        let output = processor
            .submit_imported_p010_to_sdr_bgra_with_colorimetry(
                imported,
                colorimetry,
                MacMetalOutputStorage::SharedForDiagnostics,
            )
            .expect("explicit BT.2020 PQ/HLG metadata should select the HDR path")
            .wait()
            .expect("Metal should complete HDR conversion and tone mapping");

        let gray_at = |x: usize| {
            let pixel = *output
                .diagnostic_bgra_pixel(x as u32, 0)
                .expect("shared diagnostic output exposes its backing pixel");
            let [blue, green, red, alpha] = pixel;
            assert!(
                blue.abs_diff(green) <= 2 && green.abs_diff(red) <= 2,
                "neutral HDR input should remain neutral after BT.2020 to BT.709 conversion: {blue}/{green}/{red}"
            );
            assert_eq!(alpha, 255, "BGRA output alpha is opaque");
            red
        };
        let black = gray_at(0);
        let reference = gray_at(1);
        let highlight = gray_at(2);
        let peak = gray_at(3);
        eprintln!(
            "{expected_transfer:?} BT.2020 P010 → sRGB BGRA8 samples: black={black}, reference={reference}, highlight={highlight}, peak={peak}"
        );
        assert!(black <= 4, "HDR black should remain black, got {black}");
        assert!(reference > black, "reference white must rise above black");
        assert!(
            highlight > reference,
            "HDR shoulder must preserve highlight order"
        );
        assert!(
            peak > highlight,
            "peak HDR input must remain the brightest sample"
        );
        assert!(
            peak >= 245,
            "peak HDR white should approach SDR output white, got {peak}"
        );
        assert!(
            reference < peak,
            "tone mapping must retain highlight headroom"
        );
    }

    assert_eq!(processor.metrics().compute_dispatches_encoded, 2);
}

#[test]
fn p010_display_p3_pq_and_hlg_metadata_drive_metal_hdr_to_sdr_tone_mapping() {
    let importer = MacMetalFrameImporter::new().expect("a Metal device should be available");
    let processor = MacMetalVideoProcessor::new().expect("a Metal device should be available");
    // SAFETY: These are documented Core Video attachment values for P3-D65,
    // the HDR transfer functions, and the BT.709 YCbCr matrix used by the
    // ScreenCaptureKit canonical-HDR preset on this Mac.
    let transfers = unsafe {
        [
            (
                kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
                TransferFunction::Pq,
            ),
            (
                kCVImageBufferTransferFunction_ITU_R_2100_HLG,
                TransferFunction::Hlg,
            ),
        ]
    };

    for (transfer_attachment, expected_transfer) in transfers {
        let pixel_buffer = synthetic_p010_pixel_buffer(Some([64, 509, 700, 940]));
        // SAFETY: The Core Video constants are immutable process-lifetime
        // strings and the pixel buffer is retained for each attachment call.
        unsafe {
            pixel_buffer.set_attachment(
                kCVImageBufferColorPrimariesKey,
                kCVImageBufferColorPrimaries_P3_D65,
                CVAttachmentMode::ShouldPropagate,
            );
            pixel_buffer.set_attachment(
                kCVImageBufferTransferFunctionKey,
                transfer_attachment,
                CVAttachmentMode::ShouldPropagate,
            );
            pixel_buffer.set_attachment(
                kCVImageBufferYCbCrMatrixKey,
                kCVImageBufferYCbCrMatrix_ITU_R_709_2,
                CVAttachmentMode::ShouldPropagate,
            );
        }
        let frame = wrap_core_video_pixel_buffer(pixel_buffer, "synthetic-p3-hdr", "test", 1, 1)
            .expect("Core Video should wrap synthetic P3 P010");
        let colorimetry = frame.metadata().format.colorimetry;
        assert_eq!(colorimetry.primaries, ColorPrimaries::DisplayP3);
        assert_eq!(colorimetry.matrix, MatrixCoefficients::Bt709);
        assert_eq!(colorimetry.transfer, expected_transfer);

        let imported = importer
            .import_frame(&frame)
            .expect("Core Video P010 planes should import into Metal");
        let output = processor
            .submit_imported_p010_to_sdr_bgra_with_colorimetry(
                imported,
                colorimetry,
                MacMetalOutputStorage::SharedForDiagnostics,
            )
            .expect("explicit Display P3 PQ/HLG metadata should select HDR tone mapping")
            .wait()
            .expect("Metal should convert Display P3 HDR into SDR");
        let samples: Vec<u8> = (0..4)
            .map(|x| {
                let [blue, green, red, alpha] = *output
                    .diagnostic_bgra_pixel(x, 0)
                    .expect("shared diagnostic output exposes its backing pixel");
                assert!(
                    blue.abs_diff(green) <= 2 && green.abs_diff(red) <= 2,
                    "neutral P3 HDR input should remain neutral: {blue}/{green}/{red}"
                );
                assert_eq!(alpha, 255);
                red
            })
            .collect();
        assert!(
            samples[0] <= 4,
            "HDR black should remain black: {samples:?}"
        );
        assert!(
            samples.windows(2).all(|pair| pair[0] < pair[1]),
            "P3 HDR tone mapping should preserve luminance order: {samples:?}"
        );
        assert!(
            samples[3] >= 245,
            "HDR peak should approach white: {samples:?}"
        );
        eprintln!("{expected_transfer:?} Display P3 P010 → sRGB samples: {samples:?}");
    }
    assert_eq!(processor.metrics().compute_dispatches_encoded, 2);
}

fn synthetic_p010_pixel_buffer(luma_codes: Option<[u16; 4]>) -> CFRetained<CVPixelBuffer> {
    let iosurface_properties = CFDictionary::<CFString, CFType>::empty();
    let attributes = CFMutableDictionary::<CFString, CFType>::empty();
    // SAFETY: Core Video's IOSurface key and Boolean singleton are immutable
    // process-lifetime constants of the documented CF types.
    unsafe {
        attributes.set(kCVPixelBufferIOSurfacePropertiesKey, &*iosurface_properties);
        attributes.set(
            kCVPixelBufferMetalCompatibilityKey,
            kCFBooleanTrue.expect("Core Foundation should expose its true singleton"),
        );
    }
    let mut pixel_buffer_ptr = ptr::null_mut();
    // SAFETY: The empty attributes stay alive through the call and the out
    // pointer is a valid writable slot for Core Video's retained result.
    let status = unsafe {
        CVPixelBufferCreate(
            None,
            4,
            4,
            kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
            Some(attributes.as_opaque()),
            NonNull::from(&mut pixel_buffer_ptr),
        )
    };
    assert_eq!(status, kCVReturnSuccess, "Core Video should allocate P010");
    // SAFETY: Core Video returned one retained CVPixelBuffer reference.
    let pixel_buffer = unsafe {
        CFRetained::from_raw(
            NonNull::new(pixel_buffer_ptr).expect("Core Video returned a pixel buffer"),
        )
    };

    if let Some(luma_codes) = luma_codes {
        // SAFETY: The retained pixel buffer is writable during its explicit
        // lock. P010 samples are ten-bit values stored in the high bits.
        let status =
            unsafe { CVPixelBufferLockBaseAddress(&pixel_buffer, CVPixelBufferLockFlags(0)) };
        assert_eq!(status, kCVReturnSuccess, "lock synthetic P010 planes");
        let locked = LockedPixelBuffer(&pixel_buffer);
        let luma = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 0).cast::<u16>();
        let chroma = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 1).cast::<u16>();
        assert!(!luma.is_null(), "P010 luma plane has a base address");
        assert!(!chroma.is_null(), "P010 chroma plane has a base address");
        let luma_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 0) / 2;
        let chroma_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 1) / 2;
        for row in 0..4 {
            for (column, code) in luma_codes.iter().enumerate() {
                let sample = unsafe { luma.add(row * luma_stride + column) };
                unsafe { sample.write_unaligned(*code << 6) };
            }
        }
        for row in 0..2 {
            for column in 0..2 {
                let sample = unsafe { chroma.add(row * chroma_stride + column * 2) };
                unsafe {
                    sample.write_unaligned(512 << 6);
                    sample.add(1).write_unaligned(512 << 6);
                }
            }
        }
        drop(locked);
    }
    pixel_buffer
}

struct LockedPixelBuffer<'a>(&'a CVPixelBuffer);

impl Drop for LockedPixelBuffer<'_> {
    fn drop(&mut self) {
        // SAFETY: This guard exists only after a successful lock and runs once.
        let status = unsafe { CVPixelBufferUnlockBaseAddress(self.0, CVPixelBufferLockFlags(0)) };
        assert_eq!(status, kCVReturnSuccess, "unlock synthetic P010 planes");
    }
}
