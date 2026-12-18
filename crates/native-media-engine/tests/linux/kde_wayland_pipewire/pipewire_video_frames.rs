#![cfg(target_os = "linux")]

use pipewire::spa::param::video::VideoFormat as SpaVideoFormat;
use superiorteams_media_core::{frame::PixelFormat, frame::VideoFrameError};
use superiorteams_media_platform::{
    PipeWireVideoFrameError, copy_pipewire_packed_video_frame, copy_pipewire_video_frame,
};

#[test]
fn copies_a_mapped_packed_frame_with_offset_and_row_padding() {
    let source: Vec<u8> = (0..40).collect();
    let frame =
        copy_pipewire_packed_video_frame(9, 1234, SpaVideoFormat::BGRA, 2, 2, &source, 4, 24, 12)
            .unwrap();

    assert_eq!(frame.metadata().sequence, 9);
    assert_eq!(frame.metadata().timestamp_ns, 1234);
    assert_eq!(frame.metadata().format.pixel_format, PixelFormat::Bgra8);
    assert_eq!(frame.metadata().format.planes[0].row_stride, 12);
    assert_eq!(frame.cpu_bytes(), Some(&source[4..28]));
}

#[test]
fn rejects_packed_formats_with_an_undefined_alpha_padding_channel() {
    assert!(matches!(
        copy_pipewire_packed_video_frame(0, 0, SpaVideoFormat::BGRx, 2, 2, &[0; 16], 0, 16, 8),
        Err(PipeWireVideoFrameError::UnsupportedFormat(_))
    ));
}

#[test]
fn rejects_data_outside_the_pipewire_buffer() {
    assert_eq!(
        copy_pipewire_packed_video_frame(0, 0, SpaVideoFormat::BGRA, 2, 2, &[0; 20], 4, 24, 8,)
            .unwrap_err(),
        PipeWireVideoFrameError::ChunkOutOfBounds
    );
}

#[test]
fn rejects_a_stride_smaller_than_the_packed_row() {
    assert!(matches!(
        copy_pipewire_packed_video_frame(0, 0, SpaVideoFormat::BGRA, 2, 2, &[0; 16], 0, 16, 4,),
        Err(PipeWireVideoFrameError::InvalidFrame(
            VideoFrameError::RowStrideTooSmall { .. }
        ))
    ));
}

#[test]
fn copies_contiguous_nv12_planes_with_odd_height_and_chunk_offset() {
    let source: Vec<u8> = (0..25).collect();
    let frame = copy_pipewire_video_frame(
        12,
        345,
        SpaVideoFormat::NV12,
        4,
        3,
        &[(source.as_slice(), 3, 20, 4)],
    )
    .unwrap();

    assert_eq!(frame.metadata().format.pixel_format, PixelFormat::Nv12);
    assert_eq!(frame.metadata().format.planes[0].offset, Some(0));
    assert_eq!(frame.metadata().format.planes[0].rows, 3);
    assert_eq!(frame.metadata().format.planes[1].offset, Some(12));
    assert_eq!(frame.metadata().format.planes[1].rows, 2);
    assert_eq!(frame.cpu_bytes(), Some(&source[3..23]));
}

#[test]
fn copies_separately_addressed_nv12_planes_with_independent_strides() {
    let luma: Vec<u8> = (0..22).collect();
    let chroma: Vec<u8> = (50..61).collect();
    let frame = copy_pipewire_video_frame(
        7,
        8,
        SpaVideoFormat::NV12,
        4,
        2,
        &[(luma.as_slice(), 2, 16, 8), (chroma.as_slice(), 1, 8, 8)],
    )
    .unwrap();

    assert_eq!(frame.metadata().format.planes[0].row_stride, 8);
    assert_eq!(frame.metadata().format.planes[1].row_stride, 8);
    assert_eq!(frame.metadata().format.planes[1].offset, Some(16));
    assert_eq!(
        frame.cpu_bytes(),
        Some([&luma[2..18], &chroma[1..9]].concat().as_slice())
    );
}

#[test]
fn copies_p010_as_ten_bit_two_plane_storage() {
    let source = vec![0x2a; 24];
    let frame = copy_pipewire_video_frame(
        4,
        5,
        SpaVideoFormat::P010_10LE,
        4,
        2,
        &[(source.as_slice(), 0, 24, 8)],
    )
    .unwrap();

    assert_eq!(frame.metadata().format.pixel_format, PixelFormat::P010);
    assert_eq!(frame.metadata().format.bit_depth, 10);
    assert_eq!(frame.metadata().format.planes[1].offset, Some(16));
    assert_eq!(frame.cpu_bytes(), Some(source.as_slice()));
}

#[test]
fn rejects_truncated_planar_payload_and_unsupported_planar_formats() {
    assert!(matches!(
        copy_pipewire_video_frame(0, 0, SpaVideoFormat::NV12, 4, 2, &[(&[0; 11], 0, 11, 4)],),
        Err(PipeWireVideoFrameError::InvalidFrame(
            VideoFrameError::CpuStorageTooSmall {
                required: 12,
                actual: 11
            }
        ))
    ));
    assert!(matches!(
        copy_pipewire_video_frame(0, 0, SpaVideoFormat::I420, 4, 2, &[]),
        Err(PipeWireVideoFrameError::UnsupportedFormat(_))
    ));
}
