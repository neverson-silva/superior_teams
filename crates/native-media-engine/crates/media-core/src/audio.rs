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

use crate::clock::TimestampClockDomain;

/// A current endpoint identifier issued by the host adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioEndpoint {
    pub id: String,
    pub name: String,
    pub direction: AudioDirection,
    pub is_default: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioDirection {
    Input,
    Output,
}

/// Metadata discovered when opening a progressive audio decoder stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioStreamInfo {
    pub format: AudioFormat,
    pub duration_ms: u64,
}

/// AAC-LC configuration extracted by a container demuxer before handing
/// encoded samples to the media engine for progressive decoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AacAudioDecoderConfig {
    pub audio_object_type: u8,
    pub sampling_frequency_index: u8,
    pub channel_configuration: u8,
    pub sample_rate_hz: u32,
}

/// Maximum channel count accepted at the core audio boundary (covers mono,
/// stereo, 5.1, 7.1, and multichannel Teams layouts without unbounded staging).
pub const MAX_AUDIO_CHANNELS: u16 = 32;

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
        if channels > MAX_AUDIO_CHANNELS {
            return Err(AudioBlockError::TooManyChannels {
                channels,
                maximum: MAX_AUDIO_CHANNELS,
            });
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

/// Allocation-free converter for a format boundary chosen by the caller.
/// Native buffers should stay untouched when `source_format() == target_format()`;
/// this helper is for the cases where a downstream mixer or codec requires a
/// different sample rate or channel layout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioFormatConverter {
    source: AudioFormat,
    target: AudioFormat,
}

impl AudioFormatConverter {
    pub const fn new(source: AudioFormat, target: AudioFormat) -> Self {
        Self { source, target }
    }

    pub const fn source_format(self) -> AudioFormat {
        self.source
    }

    pub const fn target_format(self) -> AudioFormat {
        self.target
    }

    /// Calculate the bounded output frame count without allocating storage.
    pub fn output_frames(&self, input_frames: usize) -> Result<usize, AudioFormatConversionError> {
        let numerator = (input_frames as u128)
            .checked_mul(u128::from(self.target.sample_rate_hz))
            .ok_or(AudioFormatConversionError::SizeOverflow)?;
        let source_rate = u128::from(self.source.sample_rate_hz);
        let frames = numerator
            .checked_add(source_rate - 1)
            .ok_or(AudioFormatConversionError::SizeOverflow)?
            / source_rate;
        usize::try_from(frames).map_err(|_| AudioFormatConversionError::SizeOverflow)
    }

    /// Convert interleaved f32 samples into caller-owned bounded storage.
    /// Linear interpolation handles sample-rate changes; channel conversion
    /// averages channels when downmixing to mono and duplicates mono when
    /// upmixing. No heap allocation occurs inside this method.
    pub fn convert_interleaved(
        &self,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<usize, AudioFormatConversionError> {
        let source_channels = usize::from(self.source.channels);
        if !input.len().is_multiple_of(source_channels) {
            return Err(AudioFormatConversionError::IncompleteInterleavedFrame {
                sample_count: input.len(),
                channels: self.source.channels,
            });
        }
        let input_frames = input.len() / source_channels;
        if input_frames == 0 {
            return Ok(0);
        }

        let target_channels = usize::from(self.target.channels);
        let output_frames = self.output_frames(input_frames)?;
        let required_samples = output_frames
            .checked_mul(target_channels)
            .ok_or(AudioFormatConversionError::SizeOverflow)?;
        if output.len() < required_samples {
            return Err(AudioFormatConversionError::OutputTooSmall {
                required_samples,
                available_samples: output.len(),
            });
        }

        if self.source == self.target {
            output[..required_samples].copy_from_slice(&input[..required_samples]);
            return Ok(output_frames);
        }

        let sample_step =
            f64::from(self.source.sample_rate_hz) / f64::from(self.target.sample_rate_hz);
        for output_frame in 0..output_frames {
            let source_position =
                (output_frame as f64 * sample_step).min((input_frames - 1) as f64);
            let first_frame = source_position.floor() as usize;
            let second_frame = (first_frame + 1).min(input_frames - 1);
            let fraction = (source_position - first_frame as f64) as f32;
            let output_start = output_frame * target_channels;

            if target_channels == 1 && source_channels > 1 {
                let first = average_interpolated_frame(
                    input,
                    source_channels,
                    first_frame,
                    second_frame,
                    fraction,
                );
                output[output_start] = first;
                continue;
            }

            for channel in 0..target_channels {
                let source_channel = channel.min(source_channels - 1);
                let first = input[first_frame * source_channels + source_channel];
                let second = input[second_frame * source_channels + source_channel];
                output[output_start + channel] = first + (second - first) * fraction;
            }
        }

        Ok(output_frames)
    }
}

fn average_interpolated_frame(
    input: &[f32],
    channels: usize,
    first_frame: usize,
    second_frame: usize,
    fraction: f32,
) -> f32 {
    let first_start = first_frame * channels;
    let second_start = second_frame * channels;
    let mut sum = 0.0_f32;
    for channel in 0..channels {
        let first = input[first_start + channel];
        let second = input[second_start + channel];
        sum += first + (second - first) * fraction;
    }
    sum / channels as f32
}

/// Bounded-memory streaming resampler and channel converter for progressive
/// audio playback. Keeps one fixed-capacity input staging slice and maintains
/// continuous fractional interpolation across chunk boundaries.
#[derive(Clone, Debug)]
pub struct StreamingAudioConverter {
    source: AudioFormat,
    target: AudioFormat,
    max_input_frames: usize,
    input: Vec<f32>,
    input_frames: usize,
    source_position: f64,
    eof: bool,
}

impl StreamingAudioConverter {
    pub fn try_new(
        source: AudioFormat,
        target: AudioFormat,
        max_input_frames: usize,
    ) -> Result<Self, AudioBlockError> {
        if source.channels() > MAX_AUDIO_CHANNELS {
            return Err(AudioBlockError::TooManyChannels {
                channels: source.channels(),
                maximum: MAX_AUDIO_CHANNELS,
            });
        }
        if target.channels() > MAX_AUDIO_CHANNELS {
            return Err(AudioBlockError::TooManyChannels {
                channels: target.channels(),
                maximum: MAX_AUDIO_CHANNELS,
            });
        }
        let max_input_frames = max_input_frames.max(2);
        let input_samples = max_input_frames
            .checked_mul(usize::from(source.channels()))
            .ok_or(AudioBlockError::TooManyChannels {
                channels: source.channels(),
                maximum: MAX_AUDIO_CHANNELS,
            })?;
        Ok(Self {
            source,
            target,
            max_input_frames,
            input: vec![0.0; input_samples],
            input_frames: 0,
            source_position: 0.0,
            eof: false,
        })
    }

    pub fn new(source: AudioFormat, target: AudioFormat, max_input_frames: usize) -> Self {
        Self::try_new(source, target, max_input_frames)
            .expect("AudioFormat enforces valid bounded channel counts")
    }

    pub fn source_format(&self) -> AudioFormat {
        self.source
    }

    pub fn target_format(&self) -> AudioFormat {
        self.target
    }

    pub fn is_eof(&self) -> bool {
        self.eof
    }

    pub fn is_drained(&self) -> bool {
        self.eof && self.input_frames == 0
    }

    pub fn reset(&mut self) {
        self.input_frames = 0;
        self.source_position = 0.0;
        self.eof = false;
    }

    /// Fill available space in the fixed input staging buffer without growing.
    /// Returns `Ok(true)` if new frames were read, `Ok(false)` if the buffer is
    /// already full or the source reached EOF.
    pub fn fill_from<E>(
        &mut self,
        mut read_samples: impl FnMut(&mut [f32]) -> Result<usize, E>,
    ) -> Result<bool, E> {
        if self.eof {
            return Ok(false);
        }
        let source_channels = usize::from(self.source.channels());
        let free_frames = self.max_input_frames.saturating_sub(self.input_frames);
        if free_frames == 0 {
            return Ok(false);
        }
        let start = self.input_frames * source_channels;
        let end = start + free_frames * source_channels;
        let samples_read = read_samples(&mut self.input[start..end])?;
        if samples_read == 0 {
            self.eof = true;
            return Ok(false);
        }
        let frames_read = samples_read / source_channels;
        self.input_frames += frames_read;
        Ok(frames_read > 0)
    }

    /// Convert available staged input frames into `output`, returning the number
    /// of interleaved `f32` samples written.
    pub fn convert_into(&mut self, output: &mut [f32]) -> usize {
        let source_channels = usize::from(self.source.channels());
        let target_channels = usize::from(self.target.channels());
        let max_output_frames = output.len() / target_channels;
        if max_output_frames == 0 || self.input_frames == 0 {
            return 0;
        }

        if self.source == self.target {
            let start_frame = (self.source_position.floor() as usize).min(self.input_frames);
            let available_frames = self.input_frames.saturating_sub(start_frame);
            let copy_frames = available_frames.min(max_output_frames);
            let copy_samples = copy_frames * target_channels;
            let src_start = start_frame * source_channels;
            output[..copy_samples]
                .copy_from_slice(&self.input[src_start..src_start + copy_samples]);
            self.discard_frames(start_frame + copy_frames, source_channels);
            self.source_position = 0.0;
            return copy_samples;
        }

        let sample_step =
            f64::from(self.source.sample_rate_hz()) / f64::from(self.target.sample_rate_hz());
        let last_valid_frame = self.input_frames - 1;
        let mut written_frames = 0;

        while written_frames < max_output_frames {
            let within_chunk = if self.eof {
                self.source_position <= last_valid_frame as f64
            } else {
                self.source_position < last_valid_frame as f64
            };
            if !within_chunk {
                break;
            }
            let first_frame = (self.source_position.floor() as usize).min(last_valid_frame);
            let second_frame = (first_frame + 1).min(last_valid_frame);
            let fraction = (self.source_position - first_frame as f64) as f32;
            let output_start = written_frames * target_channels;

            if target_channels == 1 && source_channels > 1 {
                output[output_start] = average_interpolated_frame(
                    &self.input[..self.input_frames * source_channels],
                    source_channels,
                    first_frame,
                    second_frame,
                    fraction,
                );
            } else {
                for channel in 0..target_channels {
                    let source_channel = channel.min(source_channels - 1);
                    let first = self.input[first_frame * source_channels + source_channel];
                    let second = self.input[second_frame * source_channels + source_channel];
                    output[output_start + channel] = first + (second - first) * fraction;
                }
            }

            written_frames += 1;
            self.source_position += sample_step;
        }

        let discard = if self.eof && self.source_position > last_valid_frame as f64 {
            self.input_frames
        } else {
            (self.source_position.floor() as usize).min(self.input_frames)
        };
        if discard > 0 {
            self.discard_frames(discard, source_channels);
            self.source_position = if self.eof && self.input_frames == 0 {
                0.0
            } else {
                (self.source_position - discard as f64).max(0.0)
            };
        }

        written_frames * target_channels
    }

    fn discard_frames(&mut self, count: usize, source_channels: usize) {
        let count = count.min(self.input_frames);
        if count == 0 {
            return;
        }
        let remaining = self.input_frames - count;
        if remaining > 0 {
            self.input.copy_within(
                count * source_channels..self.input_frames * source_channels,
                0,
            );
        }
        self.input_frames = remaining;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioFormatConversionError {
    IncompleteInterleavedFrame {
        sample_count: usize,
        channels: u16,
    },
    OutputTooSmall {
        required_samples: usize,
        available_samples: usize,
    },
    SizeOverflow,
}

impl std::fmt::Display for AudioFormatConversionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::IncompleteInterleavedFrame {
                sample_count,
                channels,
            } => write!(
                formatter,
                "interleaved sample count {sample_count} is not divisible by channel count {channels}"
            ),
            Self::OutputTooSmall {
                required_samples,
                available_samples,
            } => write!(
                formatter,
                "audio conversion needs {required_samples} output samples, buffer has {available_samples}"
            ),
            Self::SizeOverflow => formatter.write_str("audio conversion size overflow"),
        }
    }
}

impl std::error::Error for AudioFormatConversionError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioBlockMetadata {
    pub sequence: u64,
    /// Monotonic capture/playout timestamp in nanoseconds.
    pub timestamp_ns: u64,
    /// Clock origin for `timestamp_ns`; unknown timestamps must not be paired
    /// with another stream for synchronization.
    pub clock_domain: TimestampClockDomain,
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
        Self::new_with_clock_domain(
            sequence,
            timestamp_ns,
            TimestampClockDomain::Unknown,
            format,
            samples,
        )
    }

    pub fn new_with_clock_domain(
        sequence: u64,
        timestamp_ns: u64,
        clock_domain: TimestampClockDomain,
        format: AudioFormat,
        samples: Vec<f32>,
    ) -> Result<Self, AudioBlockError> {
        validate_samples(&samples, format)?;
        let channels = usize::from(format.channels);
        Ok(Self {
            metadata: AudioBlockMetadata {
                sequence,
                timestamp_ns,
                clock_domain,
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
        Self::from_native_with_clock_domain(
            sequence,
            timestamp_ns,
            TimestampClockDomain::Unknown,
            format,
            samples,
        )
    }

    pub fn from_native_with_clock_domain(
        sequence: u64,
        timestamp_ns: u64,
        clock_domain: TimestampClockDomain,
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
                clock_domain,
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

    pub fn samples_mut(&mut self) -> Option<&mut [f32]> {
        match &mut self.storage {
            AudioBlockStorage::Owned(samples) => Some(samples.as_mut_slice()),
            AudioBlockStorage::Native(_) => None,
        }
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
    TooManyChannels { channels: u16, maximum: u16 },
    EmptySamples,
    IncompleteInterleavedFrame { sample_count: usize, channels: u16 },
}

impl std::fmt::Display for AudioBlockError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroSampleRate => formatter.write_str("audio sample rate must be non-zero"),
            Self::ZeroChannels => formatter.write_str("audio channel count must be non-zero"),
            Self::TooManyChannels { channels, maximum } => write!(
                formatter,
                "audio channel count {channels} exceeds maximum of {maximum}"
            ),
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
