//! Bounded, non-blocking handoff for realtime video frames.

use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_queue::ArrayQueue;

use crate::frame::VideoFrame;

/// A fixed-capacity queue that keeps the newest frames when a consumer falls
/// behind. Enqueue never blocks waiting for a consumer and never grows after
/// creation; concurrent producers may retry atomic operations under contention.
pub struct VideoFrameQueue {
    frames: ArrayQueue<VideoFrame>,
    accepted: AtomicU64,
    dropped_oldest: AtomicU64,
}

impl VideoFrameQueue {
    pub fn new(capacity: usize) -> Result<Self, VideoFrameQueueError> {
        if capacity == 0 {
            return Err(VideoFrameQueueError::ZeroCapacity);
        }
        Ok(Self {
            frames: ArrayQueue::new(capacity),
            accepted: AtomicU64::new(0),
            dropped_oldest: AtomicU64::new(0),
        })
    }

    /// Enqueue a frame without blocking on a consumer. If the bounded queue is
    /// full, replace its oldest frame so downstream work stays close to live
    /// time. The caller owns the replaced frame and can defer its release.
    pub fn push_latest(&self, frame: VideoFrame) -> Option<VideoFrame> {
        self.accepted.fetch_add(1, Ordering::Relaxed);
        let replaced = self.frames.force_push(frame);
        if replaced.is_some() {
            self.dropped_oldest.fetch_add(1, Ordering::Relaxed);
        }
        replaced
    }

    pub fn try_pop(&self) -> Option<VideoFrame> {
        self.frames.pop()
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn capacity(&self) -> usize {
        self.frames.capacity()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn metrics(&self) -> VideoFrameQueueMetrics {
        VideoFrameQueueMetrics {
            accepted: self.accepted.load(Ordering::Relaxed),
            dropped_oldest: self.dropped_oldest.load(Ordering::Relaxed),
            queued: self.frames.len(),
            capacity: self.frames.capacity(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VideoFrameQueueMetrics {
    pub accepted: u64,
    pub dropped_oldest: u64,
    pub queued: usize,
    pub capacity: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoFrameQueueError {
    ZeroCapacity,
}

impl std::fmt::Display for VideoFrameQueueError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroCapacity => {
                formatter.write_str("video frame queue capacity must be non-zero")
            }
        }
    }
}

impl std::error::Error for VideoFrameQueueError {}
