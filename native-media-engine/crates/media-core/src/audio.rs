//! Platform-neutral, bounded handoff for realtime audio blocks.

use std::{
    any::Any,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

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

/// Adapter-owned sample storage that remains valid while an [`AudioBlock`]
/// retains its native buffer. Implementations must keep the backing allocation
/// immutable and alive for the full lifetime of every returned sample slice.
/// `release_lease` is called once when the owning block is dropped; any
/// thread-affine buffer return must be marshalled by the adapter.
pub trait NativeAudioSamples: Any + Send + Sync {
    fn samples(&self) -> &[f32];
    fn as_any(&self) -> &dyn Any;

    fn release_lease(&self) {}
}

enum AudioBlockStorage {
    Owned(Vec<f32>),
    Native(Arc<dyn NativeAudioSamples>),
}

impl AudioBlockStorage {
    fn samples(&self) -> &[f32] {
        match self {
            Self::Owned(samples) => samples,
            Self::Native(samples) => samples.samples(),
        }
    }
}

impl fmt::Debug for AudioBlockStorage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Owned(samples) => formatter
                .debug_struct("Owned")
                .field("sample_count", &samples.len())
                .finish(),
            Self::Native(samples) => formatter
                .debug_struct("Native")
                .field("sample_count", &samples.samples().len())
                .finish(),
        }
    }
}

/// Audio block backed by owned canonical samples or a retained native buffer.
/// `into_samples` explicitly materializes native storage when necessary;
/// adapters should use `try_into_owned_samples` when they only recycle owned
/// allocations.
pub struct AudioBlock {
    metadata: AudioBlockMetadata,
    storage: AudioBlockStorage,
}

impl fmt::Debug for AudioBlock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AudioBlock")
            .field("metadata", &self.metadata)
            .field("storage", &self.storage)
            .finish()
    }
}

impl PartialEq for AudioBlock {
    fn eq(&self, other: &Self) -> bool {
        self.metadata == other.metadata && self.samples() == other.samples()
    }
}

impl Drop for AudioBlock {
    fn drop(&mut self) {
        if let AudioBlockStorage::Native(samples) = &self.storage {
            samples.release_lease();
        }
    }
}

impl AudioBlock {
    pub fn new(
        sequence: u64,
        timestamp_ns: u64,
        format: AudioFormat,
        samples: Vec<f32>,
    ) -> Result<Self, AudioBlockError> {
        validate_samples(&samples, format)?;
        let channels = usize::from(format.channels);
        Ok(Self {
            metadata: AudioBlockMetadata {
                sequence,
                timestamp_ns,
                format,
                frames_per_channel: samples.len() / channels,
            },
            storage: AudioBlockStorage::Owned(samples),
        })
    }

    pub fn from_native(
        sequence: u64,
        timestamp_ns: u64,
        format: AudioFormat,
        samples: Arc<dyn NativeAudioSamples>,
    ) -> Result<Self, AudioBlockError> {
        if let Err(error) = validate_samples(samples.samples(), format) {
            samples.release_lease();
            return Err(error);
        }
        let channels = usize::from(format.channels);
        Ok(Self {
            metadata: AudioBlockMetadata {
                sequence,
                timestamp_ns,
                format,
                frames_per_channel: samples.samples().len() / channels,
            },
            storage: AudioBlockStorage::Native(samples),
        })
    }

    pub fn metadata(&self) -> AudioBlockMetadata {
        self.metadata
    }

    pub fn samples(&self) -> &[f32] {
        self.storage.samples()
    }

    pub fn into_samples(self) -> Vec<f32> {
        match self.try_into_owned_samples() {
            Ok(samples) => samples,
            Err(block) => {
                let samples = block.samples().to_vec();
                drop(block);
                samples
            }
        }
    }

    pub fn try_into_owned_samples(self) -> Result<Vec<f32>, Self> {
        let this = std::mem::ManuallyDrop::new(self);
        // SAFETY: `this` will not run `AudioBlock::drop`; the storage is moved
        // exactly once, and in the native case is placed in the returned block.
        match unsafe { std::ptr::read(&this.storage) } {
            AudioBlockStorage::Owned(samples) => Ok(samples),
            storage @ AudioBlockStorage::Native(_) => Err(Self {
                metadata: this.metadata,
                storage,
            }),
        }
    }

    pub fn native_samples(&self) -> Option<&dyn NativeAudioSamples> {
        match &self.storage {
            AudioBlockStorage::Owned(_) => None,
            AudioBlockStorage::Native(samples) => Some(samples.as_ref()),
        }
    }
}

fn validate_samples(samples: &[f32], format: AudioFormat) -> Result<(), AudioBlockError> {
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
    Ok(())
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
        if block.samples().len() > self.max_samples_per_block {
            self.oversized_rejected.fetch_add(1, Ordering::Relaxed);
            return Err(AudioBlockQueuePushError {
                kind: AudioBlockQueuePushErrorKind::BlockTooLarge {
                    sample_count: block.samples().len(),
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
