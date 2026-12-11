# nokhwa-bindings-macos (local patch)

Vendored from `nokhwa-bindings-macos` 0.2.4 (the version resolved by nokhwa 0.10.11).
Upstream: https://github.com/l1npengtul/nokhwa — Apache-2.0.

## Changes

1. `AVCaptureDeviceFormat::try_from` rejected any camera format whose media
   subtype was not in `raw_fcc_to_frameformat`. Some cameras advertise 32-bit
   BGRA (`FourCharCode 1111970369`), so one unknown format made the whole
   capture session fail with:

   > Could not generate required structure FourCharCode: Unknown FourCharCode 1111970369

   `supported_formats_raw()` and `set_all()` now skip formats that cannot be
   represented instead of failing enumeration.

2. `kCVPixelFormatType_32BGRA` maps to `FrameFormat::RAWBGR`, and
   `AVCaptureVideoDataOutput::set_frame_format(RAWBGR)` requests
   `kCVPixelFormatType_32BGRA` instead of rejecting it. Cameras that only
   advertise BGRA (Iriun, several USB/virtual cameras) can now be opened.
   The application converts the 4-byte BGRA layout to RGBA in its preview
   adapter because nokhwa's `RAWBGR` decoder assumes 24-bit BGR.

Formats nokhwa already handled (NV12/YUYV, MJPEG, GRAY, 24RGB) are unaffected.

The patch is applied through `[patch.crates-io]` in `../../Cargo.toml`.
