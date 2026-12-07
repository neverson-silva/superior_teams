use std::sync::Arc;

use superiorteams_media_core::{
    frame::{
        Colorimetry, NativeFrameResource, NativeResourceKind, PixelFormat, VideoFormat, VideoFrame,
        VideoFrameMetadata, VideoPlaneLayout,
    },
    video_queue::{VideoFrameQueue, VideoFrameQueueError},
};

struct NativeFrame {
    sequence: u64,
}

impl NativeFrameResource for NativeFrame {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::Opaque
    }

    fn device_identity(&self) -> Option<&str> {
        Some("test-device")
    }

    fn debug_label(&self) -> &str {
        "queue-test-frame"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn frame(sequence: u64) -> VideoFrame {
    let format = VideoFormat {
        pixel_format: PixelFormat::Bgra8,
        width: 2,
        height: 2,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: 8,
            rows: 2,
        }],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    VideoFrame::from_native(
        VideoFrameMetadata {
            sequence,
            timestamp_ns: sequence * 33_333_333,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format,
        },
        Arc::new(NativeFrame { sequence }),
    )
    .unwrap()
}

#[test]
fn queue_rejects_zero_capacity() {
    assert_eq!(
        VideoFrameQueue::new(0).err(),
        Some(VideoFrameQueueError::ZeroCapacity)
    );
}

#[test]
fn queue_is_fixed_capacity_and_preserves_fifo_until_full() {
    let queue = VideoFrameQueue::new(2).unwrap();

    assert_eq!(queue.capacity(), 2);
    assert!(queue.push_latest(frame(1)).is_none());
    assert!(queue.push_latest(frame(2)).is_none());
    assert_eq!(queue.len(), 2);
    assert_eq!(queue.try_pop().unwrap().metadata().sequence, 1);
    assert_eq!(queue.try_pop().unwrap().metadata().sequence, 2);
    assert!(queue.try_pop().is_none());
}

#[test]
fn full_queue_replaces_oldest_frame_and_returns_it_to_caller() {
    let queue = VideoFrameQueue::new(2).unwrap();

    queue.push_latest(frame(1));
    queue.push_latest(frame(2));
    let replaced = queue.push_latest(frame(3)).unwrap();

    assert_eq!(replaced.metadata().sequence, 1);
    assert_eq!(queue.try_pop().unwrap().metadata().sequence, 2);
    assert_eq!(queue.try_pop().unwrap().metadata().sequence, 3);
    assert_eq!(
        queue.metrics(),
        superiorteams_media_core::video_queue::VideoFrameQueueMetrics {
            accepted: 3,
            dropped_oldest: 1,
            queued: 0,
            capacity: 2,
        }
    );
}

#[test]
fn queue_is_send_sync_for_capture_and_processing_workers() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<VideoFrameQueue>();
}

#[test]
fn frame_resource_sequence_survives_queue_handoff() {
    let queue = VideoFrameQueue::new(1).unwrap();
    queue.push_latest(frame(99));
    let received = queue.try_pop().unwrap();

    let resource = received.native_resource().unwrap();
    let typed = resource
        .as_any()
        .downcast_ref::<NativeFrame>()
        .expect("native frame wrapper should survive handoff");
    assert_eq!(typed.sequence, 99);
}
