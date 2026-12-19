use std::sync::Arc;

use superiorteams_media_core::{
    clock::TimestampClockDomain,
    frame::{PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout},
    video_queue::VideoFrameQueue,
};

fn frame(sequence: u64) -> VideoFrame {
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence,
            timestamp_ns: sequence,
            clock_domain: TimestampClockDomain::Unknown,
            format: VideoFormat {
                pixel_format: PixelFormat::Gray8,
                width: 1,
                height: 1,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: 1,
                    rows: 1,
                }],
                colorimetry: Default::default(),
                bit_depth: 8,
            },
        },
        Arc::from(vec![sequence as u8]),
    )
    .expect("valid synthetic frame")
}

#[test]
fn full_queue_replaces_oldest_frame_and_keeps_latest_order() {
    let queue = VideoFrameQueue::new(2).expect("non-zero capacity");
    queue.push_latest(frame(1));
    queue.push_latest(frame(2));

    let replaced = queue.push_latest(frame(3)).expect("oldest frame replaced");

    assert_eq!(replaced.metadata().sequence, 1);
    assert_eq!(
        queue.try_pop().map(|frame| frame.metadata().sequence),
        Some(2)
    );
    assert_eq!(
        queue.try_pop().map(|frame| frame.metadata().sequence),
        Some(3)
    );
    assert!(queue.try_pop().is_none());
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
