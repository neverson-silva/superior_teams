use std::{
    any::Any,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use superiorteams_media_core::frame::{
    ColorPrimaries, ColorRange, Colorimetry, FrameRotation, FrameTransform, MatrixCoefficients,
    NativeFrameResource, NativeResourceKind, PixelFormat, TransferFunction, VideoFormat,
    VideoFrame, VideoFrameError, VideoFrameMetadata, VideoPlaneLayout,
};

fn plane(offset: usize, row_stride: usize, rows: usize) -> VideoPlaneLayout {
    VideoPlaneLayout {
        offset: Some(offset),
        row_stride,
        rows,
    }
}

fn separately_addressed_plane(row_stride: usize, rows: usize) -> VideoPlaneLayout {
    VideoPlaneLayout {
        offset: None,
        row_stride,
        rows,
    }
}

fn bgra_format(width: u32, height: u32) -> VideoFormat {
    VideoFormat {
        pixel_format: PixelFormat::Bgra8,
        width,
        height,
        planes: vec![plane(0, width as usize * 4, height as usize)],
        colorimetry: Colorimetry {
            primaries: ColorPrimaries::Bt709,
            transfer: TransferFunction::Srgb,
            matrix: MatrixCoefficients::Identity,
            range: ColorRange::Full,
        },
        bit_depth: 8,
    }
}

fn metadata(format: VideoFormat) -> VideoFrameMetadata {
    VideoFrameMetadata {
        sequence: 42,
        timestamp_ns: 123_456_789,
        clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
        format,
    }
}

struct LeaseFrame {
    retained: Arc<AtomicUsize>,
    released: Arc<AtomicUsize>,
}

impl NativeFrameResource for LeaseFrame {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::Opaque
    }

    fn device_identity(&self) -> Option<&str> {
        None
    }

    fn debug_label(&self) -> &str {
        "test frame lease"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn retain_lease(&self) {
        self.retained.fetch_add(1, Ordering::Relaxed);
    }

    fn release_lease(&self) {
        self.released.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn accepts_bgra_cpu_frame_with_explicit_stride_and_colorimetry() {
    let bytes: Arc<[u8]> = vec![0; 4 * 3 * 2].into();
    let frame = VideoFrame::from_cpu(metadata(bgra_format(3, 2)), bytes.clone()).unwrap();

    assert_eq!(frame.metadata().sequence, 42);
    assert_eq!(frame.metadata().timestamp_ns, 123_456_789);
    assert_eq!(frame.metadata().format.colorimetry.range, ColorRange::Full);
    assert_eq!(frame.cpu_bytes(), Some(bytes.as_ref()));
    assert_eq!(frame.native_resource_kind(), None);
    assert_eq!(frame.frame_transform(), None);
}

#[test]
fn converted_cpu_frame_preserves_capture_transform_across_clones() {
    let transform = FrameTransform {
        rotation: FrameRotation::Degrees90,
        mirrored: true,
    };
    let frame = VideoFrame::from_cpu_with_transform(
        metadata(bgra_format(2, 2)),
        Arc::from([0_u8; 16]),
        Some(transform),
    )
    .unwrap();
    let clone = frame.clone();
    drop(frame);
    assert_eq!(clone.frame_transform(), Some(transform));
    assert_eq!(clone.cpu_bytes().unwrap().len(), 16);
}

#[test]
fn native_frame_clones_retain_and_release_individual_leases() {
    let retained = Arc::new(AtomicUsize::new(0));
    let released = Arc::new(AtomicUsize::new(0));
    let frame = VideoFrame::from_native(
        metadata(bgra_format(2, 2)),
        Arc::new(LeaseFrame {
            retained: Arc::clone(&retained),
            released: Arc::clone(&released),
        }),
    )
    .unwrap();
    assert_eq!(retained.load(Ordering::Relaxed), 1);
    let clone = frame.clone();
    assert_eq!(retained.load(Ordering::Relaxed), 2);
    drop(frame);
    assert_eq!(released.load(Ordering::Relaxed), 1);
    drop(clone);
    assert_eq!(released.load(Ordering::Relaxed), 2);
}

#[test]
fn accepts_padded_nv12_planes_with_odd_height() {
    let format = VideoFormat {
        pixel_format: PixelFormat::Nv12,
        width: 4,
        height: 3,
        planes: vec![plane(0, 8, 3), plane(24, 8, 2)],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    assert!(format.validate(Some(40)).is_ok());
}

#[test]
fn native_planar_storage_can_describe_independently_addressed_planes() {
    let format = VideoFormat {
        pixel_format: PixelFormat::Nv12,
        width: 4,
        height: 4,
        planes: vec![
            separately_addressed_plane(8, 4),
            separately_addressed_plane(8, 2),
        ],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };

    assert!(format.validate(None).is_ok());
    assert!(matches!(
        VideoFrame::from_cpu(metadata(format), Arc::from(vec![0; 48])),
        Err(VideoFrameError::CpuPlaneOffsetUnavailable { index: 0 })
    ));
}

#[test]
fn rejects_empty_dimensions_and_odd_subsampled_widths() {
    let mut format = bgra_format(0, 2);
    assert_eq!(format.validate(None), Err(VideoFrameError::EmptyDimensions));

    format = VideoFormat {
        pixel_format: PixelFormat::Nv12,
        width: 3,
        height: 2,
        planes: vec![plane(0, 3, 2), plane(6, 3, 1)],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    assert_eq!(
        format.validate(None),
        Err(VideoFrameError::OddWidthForFormat {
            format: PixelFormat::Nv12,
            width: 3,
        })
    );
}

#[test]
fn rejects_zero_height_and_accepts_non_overlapping_planes_in_reverse_address_order() {
    let mut format = bgra_format(2, 2);
    format.height = 0;
    format.planes[0].rows = 0;
    assert_eq!(format.validate(None), Err(VideoFrameError::EmptyDimensions));

    let reverse_addressed_nv12 = VideoFormat {
        pixel_format: PixelFormat::Nv12,
        width: 4,
        height: 4,
        planes: vec![plane(16, 4, 4), plane(0, 4, 2)],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    assert!(reverse_addressed_nv12.validate(None).is_ok());
}

#[test]
fn accepts_each_declared_pixel_format_with_its_expected_plane_geometry() {
    for (pixel_format, bit_depth, planes) in [
        (PixelFormat::Bgra8, 8, vec![plane(0, 16, 2)]),
        (PixelFormat::Rgba8, 8, vec![plane(0, 16, 2)]),
        (PixelFormat::Rgba16Float, 16, vec![plane(0, 32, 2)]),
        (PixelFormat::Nv12, 8, vec![plane(0, 4, 2), plane(8, 4, 1)]),
        (PixelFormat::P010, 10, vec![plane(0, 8, 2), plane(16, 8, 1)]),
        (PixelFormat::Yuyv, 8, vec![plane(0, 8, 2)]),
        (PixelFormat::Gray8, 8, vec![plane(0, 4, 2)]),
    ] {
        let format = VideoFormat {
            pixel_format,
            width: 4,
            height: 2,
            planes,
            colorimetry: Colorimetry::default(),
            bit_depth,
        };
        assert!(format.validate(None).is_ok(), "invalid {pixel_format:?}");
    }
}

#[test]
fn rejects_pixel_format_and_bit_depth_mismatch() {
    let mut format = bgra_format(2, 2);
    format.bit_depth = 10;
    assert_eq!(
        format.validate(None),
        Err(VideoFrameError::BitDepthMismatch {
            format: PixelFormat::Bgra8,
            expected: 8,
            actual: 10,
        })
    );
}

#[test]
fn rejects_wrong_plane_count_stride_and_row_count() {
    let mut format = VideoFormat {
        pixel_format: PixelFormat::Nv12,
        width: 4,
        height: 4,
        planes: vec![plane(0, 4, 4)],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    assert!(matches!(
        format.validate(None),
        Err(VideoFrameError::WrongPlaneCount { expected: 2, .. })
    ));

    format.planes = vec![plane(0, 3, 4), plane(12, 4, 2)];
    assert_eq!(
        format.validate(None),
        Err(VideoFrameError::RowStrideTooSmall {
            index: 0,
            minimum: 4,
            actual: 3,
        })
    );

    format.planes = vec![plane(0, 4, 4), plane(16, 4, 1)];
    assert_eq!(
        format.validate(None),
        Err(VideoFrameError::PlaneTooShort {
            index: 1,
            minimum: 2,
            actual: 1,
        })
    );
}

#[test]
fn rejects_overlapping_plane_ranges_and_checked_arithmetic_overflow() {
    let mut format = VideoFormat {
        pixel_format: PixelFormat::Nv12,
        width: 4,
        height: 4,
        planes: vec![plane(0, 4, 4), plane(8, 4, 2)],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    assert_eq!(
        format.validate(None),
        Err(VideoFrameError::OverlappingPlanes {
            first: 0,
            second: 1,
        })
    );

    format.planes = vec![plane(usize::MAX - 8, 4, 4), plane(usize::MAX - 1, 4, 2)];
    assert_eq!(
        format.validate(None),
        Err(VideoFrameError::PlaneRangeOverflow { index: 0 })
    );
}

#[test]
fn rejects_cpu_allocations_that_do_not_cover_every_plane() {
    let format = VideoFormat {
        pixel_format: PixelFormat::Nv12,
        width: 4,
        height: 4,
        planes: vec![plane(0, 4, 4), plane(16, 4, 2)],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    assert!(matches!(
        VideoFrame::from_cpu(metadata(format), Arc::from(vec![0; 23])),
        Err(VideoFrameError::CpuStorageTooSmall {
            required: 24,
            actual: 23,
        })
    ));
}

struct FakeNativeResource {
    releases: Arc<AtomicUsize>,
    label: &'static str,
    frame_transform: Option<FrameTransform>,
}

impl Drop for FakeNativeResource {
    fn drop(&mut self) {
        self.releases.fetch_add(1, Ordering::Relaxed);
    }
}

impl NativeFrameResource for FakeNativeResource {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::GpuSurface
    }

    fn device_identity(&self) -> Option<&str> {
        Some("pci:0000:03:00.0")
    }

    fn debug_label(&self) -> &str {
        self.label
    }

    fn frame_transform(&self) -> Option<FrameTransform> {
        self.frame_transform
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn native_surface_is_retained_by_frame_clones_without_cpu_readback() {
    let releases = Arc::new(AtomicUsize::new(0));
    let resource = Arc::new(FakeNativeResource {
        releases: Arc::clone(&releases),
        label: "camera-frame",
        frame_transform: Some(FrameTransform {
            rotation: FrameRotation::Degrees90,
            mirrored: true,
        }),
    });
    let frame = VideoFrame::from_native(
        metadata(bgra_format(2, 2)),
        resource as Arc<dyn NativeFrameResource>,
    )
    .unwrap();
    let retained = frame.clone();

    assert_eq!(
        frame.native_resource_kind(),
        Some(NativeResourceKind::GpuSurface)
    );
    assert_eq!(
        frame.native_resource().unwrap().device_identity(),
        Some("pci:0000:03:00.0")
    );
    assert_eq!(
        frame.frame_transform(),
        Some(FrameTransform {
            rotation: FrameRotation::Degrees90,
            mirrored: true,
        })
    );
    assert!(frame.cpu_bytes().is_none());

    drop(frame);
    assert_eq!(releases.load(Ordering::Relaxed), 0);
    drop(retained);
    assert_eq!(releases.load(Ordering::Relaxed), 1);
}

#[test]
fn frames_can_be_shared_across_worker_threads() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<VideoFrame>();
}
