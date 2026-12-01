//! Platform-neutral, bounded handoff for realtime audio blocks.

use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_queue::ArrayQueue;

/// Canonical audio sample description used at the core boundary.
///
/// Samples in [`AudioBlock`] are interleaved `f32`; platform adapters convert
/// native sample formats before handing blocks to the common processing path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioFormat {
    sample_rate_hz: u32,
    channels: u16,
}

impl AudioFormat {
    pub fn new(sample_rate_hz: u32, channels: u16) -> Result<Self, AudioBlockError> {
        if sample_rate_hz == 0 {
            return Err(AudioBlockError::ZeroSampleRate);
        }
        if channels == 0 {
            return Err(AudioBlockError::ZeroChannels);
        }
        Ok(Self {
            sample_rate_hz,
            channels,
        })
    }

    pub fn sample_rate_hz(self) -> u32 {
        self.sample_rate_hz
    }

    pub fn channels(self) -> u16 {
        self.channels
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioBlockMetadata {
    pub sequence: u64,
    /// Monotonic capture/playout timestamp in nanoseconds.
    pub timestamp_ns: u64,
    pub format: AudioFormat,
    pub frames_per_channel: usize,
}

/// Owned canonical audio block. The sample vector can be recycled by the
/// adapter after processing via [`AudioBlock::into_samples`].
#[derive(Debug, PartialEq)]
pub struct AudioBlock {
    metadata: AudioBlockMetadata,
    samples: Vec<f32>,
}

impl AudioBlock {
    pub fn new(
        sequence: u64,
        timestamp_ns: u64,
        format: AudioFormat,
        samples: Vec<f32>,
    ) -> Result<Self, AudioBlockError> {
        if samples.is_empty() {
            return Err(AudioBlockError::EmptySamples);
        }
        let channels = usize::from(format.channels);
        if !samples.len().is_multiple_of(channels) {
            return Err(AudioBlockError::IncompleteInterleavedFrame {
                sample_count: samples.len(),
                channels: format.channels,
            });
        }
        Ok(Self {
            metadata: AudioBlockMetadata {
                sequence,
                timestamp_ns,
                format,
                frames_per_channel: samples.len() / channels,
            },
            samples,
        })
    }

    pub fn metadata(&self) -> AudioBlockMetadata {
        self.metadata
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    pub fn into_samples(self) -> Vec<f32> {
        self.samples
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioBlockError {
    ZeroSampleRate,
    ZeroChannels,
    EmptySamples,
    IncompleteInterleavedFrame { sample_count: usize, channels: u16 },
}

impl std::fmt::Display for AudioBlockError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroSampleRate => formatter.write_str("audio sample rate must be non-zero"),
            Self::ZeroChannels => formatter.write_str("audio channel count must be non-zero"),
            Self::EmptySamples => formatter.write_str("audio block must contain samples"),
            Self::IncompleteInterleavedFrame {
                sample_count,
                channels,
            } => write!(
                formatter,
                "interleaved audio sample count {sample_count} is not divisible by channel count {channels}"
            ),
        }
    }
}

impl std::error::Error for AudioBlockError {}

/// Fixed-capacity, non-blocking queue for canonical audio blocks.
///
/// Queue admission is limited by both block count and samples per block. A
/// failed push returns ownership of the block so the real-time adapter can
/// recycle its sample allocation without freeing it on the callback thread.
pub struct AudioBlockQueue {
    blocks: ArrayQueue<AudioBlock>,
    max_samples_per_block: usize,
    accepted: AtomicU64,
    overflow: AtomicU64,
    oversized_rejected: AtomicU64,
}

impl AudioBlockQueue {
    pub fn new(
        capacity: usize,
        max_samples_per_block: usize,
    ) -> Result<Self, AudioBlockQueueError> {
        if capacity == 0 {
            return Err(AudioBlockQueueError::ZeroCapacity);
        }
        if max_samples_per_block == 0 {
            return Err(AudioBlockQueueError::ZeroMaximumSamplesPerBlock);
        }
        Ok(Self {
            blocks: ArrayQueue::new(capacity),
            max_samples_per_block,
            accepted: AtomicU64::new(0),
            overflow: AtomicU64::new(0),
            oversized_rejected: AtomicU64::new(0),
        })
    }

    /// Enqueue one block without waiting for a consumer or growing storage.
    ///
    /// When full, the queue preserves already queued audio and returns the new
    /// block to the caller. Oversized blocks are returned in the same way.
    pub fn try_push(&self, block: AudioBlock) -> Result<(), AudioBlockQueuePushError> {
        if block.samples.len() > self.max_samples_per_block {
            self.oversized_rejected.fetch_add(1, Ordering::Relaxed);
            return Err(AudioBlockQueuePushError {
                kind: AudioBlockQueuePushErrorKind::BlockTooLarge {
                    sample_count: block.samples.len(),
                    maximum: self.max_samples_per_block,
                },
                block,
            });
        }
        match self.blocks.push(block) {
            Ok(()) => {
                self.accepted.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
            Err(block) => {
                self.overflow.fetch_add(1, Ordering::Relaxed);
                Err(AudioBlockQueuePushError {
                    kind: AudioBlockQueuePushErrorKind::Full,
                    block,
                })
            }
        }
    }

    pub fn try_pop(&self) -> Option<AudioBlock> {
        self.blocks.pop()
    }

    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn capacity(&self) -> usize {
        self.blocks.capacity()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn max_samples_per_block(&self) -> usize {
        self.max_samples_per_block
    }

    pub fn metrics(&self) -> AudioBlockQueueMetrics {
        AudioBlockQueueMetrics {
            accepted: self.accepted.load(Ordering::Relaxed),
            overflow: self.overflow.load(Ordering::Relaxed),
            oversized_rejected: self.oversized_rejected.load(Ordering::Relaxed),
            queued: self.blocks.len(),
            capacity: self.blocks.capacity(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioBlockQueueMetrics {
    pub accepted: u64,
    /// Incoming blocks rejected because the queue was full.
    pub overflow: u64,
    pub oversized_rejected: u64,
    pub queued: usize,
    pub capacity: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioBlockQueueError {
    ZeroCapacity,
    ZeroMaximumSamplesPerBlock,
}

impl std::fmt::Display for AudioBlockQueueError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroCapacity => {
                formatter.write_str("audio block queue capacity must be non-zero")
            }
            Self::ZeroMaximumSamplesPerBlock => {
                formatter.write_str("audio block sample limit must be non-zero")
            }
        }
    }
}

impl std::error::Error for AudioBlockQueueError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioBlockQueuePushErrorKind {
    Full,
    BlockTooLarge { sample_count: usize, maximum: usize },
}

#[derive(Debug, PartialEq)]
pub struct AudioBlockQueuePushError {
    pub kind: AudioBlockQueuePushErrorKind,
    pub block: AudioBlock,
}
