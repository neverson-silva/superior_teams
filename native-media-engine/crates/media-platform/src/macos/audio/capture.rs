//! CoreAudio microphone capture using the HAL Output Audio Unit.
//!
//! All sample storage is allocated before the Audio Unit starts. The callback
//! only renders into a pooled buffer and attempts bounded queue operations; it
//! never logs, allocates, blocks on a mutex, or asks macOS for permission.

use std::{
    ffi::c_void,
    fmt, mem,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicI32, AtomicU64, Ordering},
    },
};

use coreaudio::audio_unit::{
    AudioUnit, Element, Scope, StreamFormat,
    audio_format::LinearPcmFlags,
    macos_helpers::{audio_unit_from_device_id_uninitialized, get_default_device_id},
    sample_format::SampleFormat,
};
use crossbeam_queue::ArrayQueue;
use objc2_audio_toolbox::{
    AURenderCallbackStruct, AudioUnitRender, AudioUnitRenderActionFlags,
    kAudioOutputUnitProperty_SetInputCallback, kAudioUnitErr_TooManyFramesToProcess,
    kAudioUnitProperty_MaximumFramesPerSlice,
};
use objc2_core_audio::{
    AudioConvertHostTimeToNanos, AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID,
    AudioDeviceIOProcID, AudioDeviceStart, AudioDeviceStop, AudioGetCurrentHostTime,
    AudioHardwareIOProcStreamUsage, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, AudioObjectSetPropertyData, kAudioDevicePropertyIOProcStreamUsage,
    kAudioDevicePropertyStreams, kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeOutput,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp, AudioTimeStampFlags,
    kAudioFormatFlagIsBigEndian, kAudioFormatFlagIsFloat, kAudioFormatFlagIsNonInterleaved,
    kAudioFormatLinearPCM,
};
use superiorteams_media_core::audio::{AudioBlockMetadata, AudioFormat};

const DEFAULT_QUEUE_CAPACITY: usize = 8;
const DEFAULT_MAX_FRAMES_PER_CALLBACK: usize = 4096;
const MAX_QUEUE_CAPACITY: usize = 64;
const MAX_FRAMES_PER_CALLBACK: usize = 32_768;
const MAX_AUDIO_CHANNELS: u32 = 8;
const NO_ERROR: i32 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacAudioCaptureConfig {
    queue_capacity: usize,
    maximum_frames_per_callback: usize,
}

impl MacAudioCaptureConfig {
    pub fn new(
        queue_capacity: usize,
        maximum_frames_per_callback: usize,
    ) -> Result<Self, MacAudioCaptureConfigError> {
        if queue_capacity == 0 {
            return Err(MacAudioCaptureConfigError::ZeroQueueCapacity);
        }
        if queue_capacity > MAX_QUEUE_CAPACITY {
            return Err(MacAudioCaptureConfigError::QueueCapacityTooLarge {
                requested: queue_capacity,
                maximum: MAX_QUEUE_CAPACITY,
            });
        }
        if maximum_frames_per_callback == 0 {
            return Err(MacAudioCaptureConfigError::ZeroFrameLimit);
        }
        if maximum_frames_per_callback > MAX_FRAMES_PER_CALLBACK {
            return Err(MacAudioCaptureConfigError::FrameLimitTooLarge {
                requested: maximum_frames_per_callback,
                maximum: MAX_FRAMES_PER_CALLBACK,
            });
        }
        Ok(Self {
            queue_capacity,
            maximum_frames_per_callback,
        })
    }

    pub fn queue_capacity(self) -> usize {
        self.queue_capacity
    }

    pub fn maximum_frames_per_callback(self) -> usize {
        self.maximum_frames_per_callback
    }
}

impl Default for MacAudioCaptureConfig {
    fn default() -> Self {
        Self {
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            maximum_frames_per_callback: DEFAULT_MAX_FRAMES_PER_CALLBACK,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacAudioCaptureConfigError {
    ZeroQueueCapacity,
    QueueCapacityTooLarge { requested: usize, maximum: usize },
    ZeroFrameLimit,
    FrameLimitTooLarge { requested: usize, maximum: usize },
}

impl fmt::Display for MacAudioCaptureConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroQueueCapacity => formatter.write_str("audio queue capacity must be non-zero"),
            Self::QueueCapacityTooLarge { requested, maximum } => write!(
                formatter,
                "audio queue capacity {requested} exceeds the maximum of {maximum} buffers"
            ),
            Self::ZeroFrameLimit => {
                formatter.write_str("maximum frames per audio callback must be non-zero")
            }
            Self::FrameLimitTooLarge { requested, maximum } => write!(
                formatter,
                "audio callback frame limit {requested} exceeds the maximum of {maximum}"
            ),
        }
    }
}

impl std::error::Error for MacAudioCaptureConfigError {}

/// A captured CoreAudio block whose sample allocation returns to the bounded
/// pool when the consumer drops it.
pub struct MacAudioBlock {
    metadata: AudioBlockMetadata,
    samples: Option<Vec<f32>>,
    valid_sample_count: usize,
    pool: Arc<AudioBufferPool>,
}

impl MacAudioBlock {
    pub fn metadata(&self) -> AudioBlockMetadata {
        self.metadata
    }

    pub fn samples(&self) -> &[f32] {
        &self
            .samples
            .as_deref()
            .expect("audio block owns its sample buffer")[..self.valid_sample_count]
    }
}

impl fmt::Debug for MacAudioBlock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MacAudioBlock")
            .field("metadata", &self.metadata)
            .field("valid_sample_count", &self.valid_sample_count)
            .finish_non_exhaustive()
    }
}

impl Drop for MacAudioBlock {
    fn drop(&mut self) {
        if let Some(samples) = self.samples.take() {
            self.pool.recycle(samples);
        }
    }
}

struct AudioBufferPool {
    free: ArrayQueue<Vec<f32>>,
}

impl AudioBufferPool {
    fn new(buffer_count: usize, samples_per_buffer: usize) -> Result<Self, MacAudioCaptureError> {
        let free = ArrayQueue::new(buffer_count);
        for _ in 0..buffer_count {
            let mut samples = Vec::new();
            samples
                .try_reserve_exact(samples_per_buffer)
                .map_err(|error| MacAudioCaptureError::BufferAllocation(error.to_string()))?;
            samples.resize(samples_per_buffer, 0.0);
            if let Err(samples) = free.push(samples) {
                drop(samples);
                return Err(MacAudioCaptureError::BufferPoolInvariant);
            }
        }
        Ok(Self { free })
    }

    fn recycle(&self, samples: Vec<f32>) {
        // Each allocation has exactly one owner, so the queue has at least one
        // vacant slot whenever a block is returned.
        if let Err(samples) = self.free.push(samples) {
            // Avoid freeing an audio allocation on the realtime callback if an
            // internal ownership invariant is ever violated.
            mem::forget(samples);
        }
    }
}

#[derive(Default)]
struct CaptureCounters {
    callbacks: AtomicU64,
    frames_rendered: AtomicU64,
    blocks_queued: AtomicU64,
    buffer_starvations: AtomicU64,
    queue_overflows: AtomicU64,
    render_failures: AtomicU64,
    oversized_callbacks: AtomicU64,
    timestamp_fallbacks: AtomicU64,
    last_render_status: AtomicI32,
    last_render_bus_number: AtomicU64,
    last_render_frame_count: AtomicU64,
    sequence: AtomicU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacAudioCaptureMetrics {
    pub callbacks: u64,
    pub frames_rendered: u64,
    pub blocks_queued: u64,
    pub buffer_starvations: u64,
    pub queue_overflows: u64,
    pub render_failures: u64,
    pub oversized_callbacks: u64,
    pub timestamp_fallbacks: u64,
    pub last_render_status: i32,
    pub last_render_bus_number: u32,
    pub last_render_frame_count: u32,
    pub queued_blocks: usize,
    pub available_buffers: usize,
    pub buffer_capacity: usize,
}

struct CallbackContext {
    audio_unit: objc2_audio_toolbox::AudioUnit,
    audio_format: AudioFormat,
    channels: u32,
    maximum_frames: u32,
    pool: Arc<AudioBufferPool>,
    ready: Arc<ArrayQueue<MacAudioBlock>>,
    counters: Arc<CaptureCounters>,
}

struct AudioUnitSession {
    unit: Option<AudioUnit>,
    callback_context: Option<Box<CallbackContext>>,
    started: bool,
}

#[derive(Clone, Copy)]
struct SystemAudioInputFormat {
    channels: u32,
    sample_rate_hz: f64,
    bytes_per_frame: usize,
    non_interleaved: bool,
    big_endian: bool,
}

impl SystemAudioInputFormat {
    fn from_asbd(description: AudioStreamBasicDescription) -> Result<Self, MacAudioCaptureError> {
        let non_interleaved = description.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0;
        let big_endian = description.mFormatFlags & kAudioFormatFlagIsBigEndian != 0;
        let expected_bytes_per_frame = if non_interleaved {
            std::mem::size_of::<f32>()
        } else {
            description
                .mChannelsPerFrame
                .checked_mul(std::mem::size_of::<f32>() as u32)
                .unwrap_or(0) as usize
        };
        if description.mFormatID != kAudioFormatLinearPCM
            || description.mFormatFlags & kAudioFormatFlagIsFloat == 0
            || description.mBitsPerChannel != 32
            || description.mFramesPerPacket != 1
            || description.mBytesPerFrame as usize != expected_bytes_per_frame
            || description.mChannelsPerFrame == 0
            || description.mChannelsPerFrame > MAX_AUDIO_CHANNELS
            || !description.mSampleRate.is_finite()
            || !(8_000.0..=384_000.0).contains(&description.mSampleRate)
        {
            return Err(MacAudioCaptureError::UnsupportedSystemAudioFormat {
                format_id: description.mFormatID,
                flags: description.mFormatFlags,
                channels: description.mChannelsPerFrame,
                bits_per_channel: description.mBitsPerChannel,
                bytes_per_frame: description.mBytesPerFrame,
            });
        }
        Ok(Self {
            channels: description.mChannelsPerFrame,
            sample_rate_hz: description.mSampleRate,
            bytes_per_frame: expected_bytes_per_frame,
            non_interleaved,
            big_endian,
        })
    }
}

struct DeviceIoProcContext {
    input_format: SystemAudioInputFormat,
    audio_format: AudioFormat,
    maximum_frames: u32,
    pool: Arc<AudioBufferPool>,
    ready: Arc<ArrayQueue<MacAudioBlock>>,
    counters: Arc<CaptureCounters>,
}

struct CaptureQueues<'a> {
    pool: &'a Arc<AudioBufferPool>,
    ready: &'a Arc<ArrayQueue<MacAudioBlock>>,
    counters: &'a Arc<CaptureCounters>,
    audio_format: AudioFormat,
}

impl CaptureQueues<'_> {
    fn enqueue(&self, samples: Vec<f32>, sample_count: usize, frame_count: u32, timestamp_ns: u64) {
        let counters = self.counters;
        let block = MacAudioBlock {
            metadata: AudioBlockMetadata {
                sequence: counters.sequence.fetch_add(1, Ordering::Relaxed) + 1,
                timestamp_ns,
                format: self.audio_format,
                frames_per_channel: frame_count as usize,
            },
            samples: Some(samples),
            valid_sample_count: sample_count,
            pool: Arc::clone(self.pool),
        };
        counters
            .frames_rendered
            .fetch_add(u64::from(frame_count), Ordering::Relaxed);
        match self.ready.push(block) {
            Ok(()) => {
                counters.blocks_queued.fetch_add(1, Ordering::Relaxed);
            }
            Err(block) => {
                counters.queue_overflows.fetch_add(1, Ordering::Relaxed);
                // Recycle directly so the realtime callback cannot free the Vec.
                let mut block = block;
                if let Some(samples) = block.samples.take() {
                    block.pool.recycle(samples);
                }
            }
        }
    }
}

struct DeviceIoProcSession {
    device_id: AudioObjectID,
    io_proc_id: AudioDeviceIOProcID,
    context: Option<Box<DeviceIoProcContext>>,
    started: bool,
}

impl DeviceIoProcSession {
    fn start(
        device_id: AudioObjectID,
        context: Box<DeviceIoProcContext>,
    ) -> Result<Self, MacAudioCaptureError> {
        let mut session = Self {
            device_id,
            io_proc_id: None,
            context: Some(context),
            started: false,
        };
        let refcon = (&**session
            .context
            .as_ref()
            .expect("IOProc session owns its callback context")
            as *const DeviceIoProcContext)
            .cast_mut()
            .cast::<c_void>();
        let mut io_proc_id = None;
        // SAFETY: The callback context remains boxed until the IOProc is
        // stopped and destroyed. CoreAudio stores only this stable refcon.
        let status = unsafe {
            AudioDeviceCreateIOProcID(
                device_id,
                Some(system_audio_input_callback),
                refcon,
                NonNull::from(&mut io_proc_id),
            )
        };
        if status != NO_ERROR {
            return Err(MacAudioCaptureError::CoreAudio {
                operation: "create system-audio IOProc",
                status,
            });
        }
        let Some(created_io_proc_id) = io_proc_id else {
            return Err(MacAudioCaptureError::CoreAudio {
                operation: "create system-audio IOProc returned an invalid ID",
                status: -1,
            });
        };
        session.io_proc_id = Some(created_io_proc_id);
        disable_io_proc_output_streams(device_id, created_io_proc_id)?;
        // SAFETY: The IOProc was registered for this device and remains alive
        // with its stable callback context for the complete running interval.
        let status = unsafe { AudioDeviceStart(device_id, Some(created_io_proc_id)) };
        if status != NO_ERROR {
            return Err(MacAudioCaptureError::CoreAudio {
                operation: "start system-audio IOProc",
                status,
            });
        }
        session.started = true;
        Ok(session)
    }

    fn stop(&mut self) -> Result<(), MacAudioCaptureError> {
        let mut first_error = None;
        if self.started {
            if let Some(io_proc_id) = self.io_proc_id {
                // SAFETY: This IOProc was created for `device_id`; its context
                // remains boxed until CoreAudio confirms it was destroyed.
                let status = unsafe { AudioDeviceStop(self.device_id, Some(io_proc_id)) };
                if status == NO_ERROR {
                    self.started = false;
                } else {
                    first_error = Some(MacAudioCaptureError::CoreAudio {
                        operation: "stop system-audio IOProc",
                        status,
                    });
                }
            } else {
                self.started = false;
            }
        }

        if let Some(io_proc_id) = self.io_proc_id {
            // SAFETY: This IOProc was created by this session. The callback
            // context is retained unless CoreAudio confirms destruction.
            let status = unsafe { AudioDeviceDestroyIOProcID(self.device_id, Some(io_proc_id)) };
            if status == NO_ERROR {
                self.io_proc_id = None;
                self.started = false;
            } else if first_error.is_none() {
                first_error = Some(MacAudioCaptureError::CoreAudio {
                    operation: "destroy system-audio IOProc",
                    status,
                });
            }
        }

        if self.io_proc_id.is_none() {
            self.context.take();
        }
        first_error.map_or(Ok(()), Err)
    }
}

impl Drop for DeviceIoProcSession {
    fn drop(&mut self) {
        let _ = self.stop();
        if self.io_proc_id.is_some()
            && let Some(context) = self.context.take()
        {
            // CoreAudio did not confirm IOProc destruction. Keep its callback
            // refcon alive rather than risk a use-after-free from a late HAL
            // callback. This exceptional path intentionally leaks the context.
            let _ = Box::leak(context);
        }
    }
}

fn disable_io_proc_output_streams(
    device_id: AudioObjectID,
    io_proc_id: unsafe extern "C-unwind" fn(
        AudioObjectID,
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
        *mut c_void,
    ) -> i32,
) -> Result<(), MacAudioCaptureError> {
    let mut stream_address = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyStreams,
        mScope: kAudioObjectPropertyScopeOutput,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut stream_data_size = 0_u32;
    // SAFETY: The property address is a valid output-stream query and the
    // output size storage is writable.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            device_id,
            NonNull::from(&mut stream_address),
            0,
            std::ptr::null(),
            NonNull::from(&mut stream_data_size),
        )
    };
    if status != NO_ERROR {
        return Err(MacAudioCaptureError::CoreAudio {
            operation: "query system-audio aggregate output streams",
            status,
        });
    }
    if !(stream_data_size as usize).is_multiple_of(std::mem::size_of::<u32>()) {
        return Err(MacAudioCaptureError::CoreAudio {
            operation: "query system-audio aggregate output streams returned an invalid size",
            status: -1,
        });
    }
    let stream_count = stream_data_size as usize / std::mem::size_of::<u32>();
    if stream_count == 0 {
        return Ok(());
    }
    let stream_count_u32 =
        u32::try_from(stream_count).map_err(|_| MacAudioCaptureError::CoreAudio {
            operation: "system-audio aggregate has too many output streams",
            status: -1,
        })?;
    let usage_data_size = std::mem::offset_of!(AudioHardwareIOProcStreamUsage, mStreamIsOn)
        .checked_add(
            stream_count
                .checked_mul(std::mem::size_of::<u32>())
                .ok_or(MacAudioCaptureError::BufferSizeOverflow)?,
        )
        .ok_or(MacAudioCaptureError::BufferSizeOverflow)?;
    let usage_data_size_u32 =
        u32::try_from(usage_data_size).map_err(|_| MacAudioCaptureError::BufferSizeOverflow)?;
    let mut usage_storage = vec![0_u64; usage_data_size.div_ceil(std::mem::size_of::<u64>())];
    let proc_pointer = io_proc_id as *const () as *mut c_void;
    let proc_pointer = NonNull::new(proc_pointer).ok_or(MacAudioCaptureError::CoreAudio {
        operation: "system-audio IOProc returned an invalid function address",
        status: -1,
    })?;
    // SAFETY: The allocated byte storage is correctly sized for the fixed
    // header and trailing UInt32 stream flags; zero flags disable each output.
    unsafe {
        std::ptr::write(
            usage_storage
                .as_mut_ptr()
                .cast::<AudioHardwareIOProcStreamUsage>(),
            AudioHardwareIOProcStreamUsage {
                mIOProc: proc_pointer,
                mNumberStreams: stream_count_u32,
                mStreamIsOn: [0],
            },
        );
    }
    let mut usage_address = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyIOProcStreamUsage,
        mScope: kAudioObjectPropertyScopeOutput,
        mElement: kAudioObjectPropertyElementMain,
    };
    // SAFETY: The CoreAudio stream-usage property accepts a header followed by
    // one UInt32 flag per output stream. All pointers remain live for the call.
    let status = unsafe {
        AudioObjectSetPropertyData(
            device_id,
            NonNull::from(&mut usage_address),
            0,
            std::ptr::null(),
            usage_data_size_u32,
            NonNull::new(usage_storage.as_mut_ptr().cast::<c_void>())
                .expect("allocated stream usage storage is non-null"),
        )
    };
    if status == NO_ERROR {
        Ok(())
    } else {
        Err(MacAudioCaptureError::CoreAudio {
            operation: "disable system-audio IOProc output streams",
            status,
        })
    }
}

impl AudioUnitSession {
    fn new(unit: AudioUnit) -> Self {
        Self {
            unit: Some(unit),
            callback_context: None,
            started: false,
        }
    }

    fn unit(&mut self) -> &mut AudioUnit {
        self.unit
            .as_mut()
            .expect("Audio Unit session owns its unit")
    }

    fn install_callback(
        &mut self,
        context: Box<CallbackContext>,
    ) -> Result<(), MacAudioCaptureError> {
        let refcon = (&*context as *const CallbackContext)
            .cast_mut()
            .cast::<c_void>();
        let callback = AURenderCallbackStruct {
            inputProc: Some(audio_input_callback),
            inputProcRefCon: refcon,
        };
        self.unit()
            .set_property(
                kAudioOutputUnitProperty_SetInputCallback,
                Scope::Global,
                Element::Output,
                Some(&callback),
            )
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        self.callback_context = Some(context);
        Ok(())
    }

    fn into_parts(mut self) -> (AudioUnit, Box<CallbackContext>) {
        self.started = false;
        (
            self.unit.take().expect("Audio Unit session owns its unit"),
            self.callback_context
                .take()
                .expect("started session owns its callback"),
        )
    }
}

impl Drop for AudioUnitSession {
    fn drop(&mut self) {
        if let Some(mut unit) = self.unit.take() {
            if self.started {
                let _ = unit.stop();
            }
            // AudioUnit disposal removes its callback before its refcon is
            // released below.
            drop(unit);
        }
        self.callback_context.take();
    }
}

/// CoreAudio microphone input using the selected HAL device and a native
/// Audio Unit. Use `request_microphone_access` before startup if TCC is undecided.
pub struct MacAudioCapture {
    unit: Option<AudioUnit>,
    callback_context: Option<Box<CallbackContext>>,
    io_proc_session: Option<DeviceIoProcSession>,
    pool: Arc<AudioBufferPool>,
    ready: Arc<ArrayQueue<MacAudioBlock>>,
    counters: Arc<CaptureCounters>,
    config: MacAudioCaptureConfig,
    format: AudioFormat,
}

impl MacAudioCapture {
    pub fn start_default(config: MacAudioCaptureConfig) -> Result<Self, MacAudioCaptureError> {
        let device_id =
            get_default_device_id(true).ok_or(MacAudioCaptureError::NoDefaultInputDevice)?;
        Self::start_with_device_id(device_id, config)
    }

    pub fn start_with_device_id(
        device_id: u32,
        config: MacAudioCaptureConfig,
    ) -> Result<Self, MacAudioCaptureError> {
        let authorization = super::microphone_authorization_label();
        if authorization != "authorized" {
            return Err(MacAudioCaptureError::MicrophonePermission(authorization));
        }
        Self::start_device(device_id, config)
    }

    /// Start capture from an already-authorized native audio endpoint.
    ///
    /// This is only used by the system-audio adapter after CoreAudio has
    /// created a process tap and its private aggregate input device. It must
    /// not be used for physical microphone devices because it bypasses the
    /// AVFoundation microphone authorization check.
    pub(super) fn start_system_audio_device(
        device_id: u32,
        asbd: AudioStreamBasicDescription,
        config: MacAudioCaptureConfig,
    ) -> Result<Self, MacAudioCaptureError> {
        let input_format = SystemAudioInputFormat::from_asbd(asbd)?;
        let sample_rate = input_format.sample_rate_hz.round() as u32;
        let channel_count = u16::try_from(input_format.channels)
            .map_err(|_| MacAudioCaptureError::UnsupportedChannelCount(input_format.channels))?;
        let audio_format = AudioFormat::new(sample_rate, channel_count)
            .map_err(|error| MacAudioCaptureError::AudioContract(error.to_string()))?;
        let maximum_frames = u32::try_from(config.maximum_frames_per_callback)
            .expect("validated callback frame count fits u32");
        let maximum_samples = config
            .maximum_frames_per_callback
            .checked_mul(input_format.channels as usize)
            .ok_or(MacAudioCaptureError::BufferSizeOverflow)?;
        let pool = Arc::new(AudioBufferPool::new(
            config.queue_capacity,
            maximum_samples,
        )?);
        let ready = Arc::new(ArrayQueue::new(config.queue_capacity));
        let counters = Arc::new(CaptureCounters::default());
        let context = Box::new(DeviceIoProcContext {
            input_format,
            audio_format,
            maximum_frames,
            pool: Arc::clone(&pool),
            ready: Arc::clone(&ready),
            counters: Arc::clone(&counters),
        });
        let io_proc_session = DeviceIoProcSession::start(device_id, context)?;
        Ok(Self {
            unit: None,
            callback_context: None,
            io_proc_session: Some(io_proc_session),
            pool,
            ready,
            counters,
            config,
            format: audio_format,
        })
    }

    fn start_device(
        device_id: u32,
        config: MacAudioCaptureConfig,
    ) -> Result<Self, MacAudioCaptureError> {
        let mut session = AudioUnitSession::new(
            audio_unit_from_device_id_uninitialized(device_id, true)
                .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?,
        );
        // AUHAL bus 1 exposes the physical device format on input scope.
        // `input_stream_format()` reads the client-facing output scope and can
        // still contain the unit's default format before we configure it.
        let device_format = session
            .unit()
            .stream_format(Scope::Input, Element::Input)
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        if device_format.channels == 0 || device_format.channels > MAX_AUDIO_CHANNELS {
            return Err(MacAudioCaptureError::UnsupportedChannelCount(
                device_format.channels,
            ));
        }
        if !device_format.sample_rate.is_finite()
            || device_format.sample_rate < 8_000.0
            || device_format.sample_rate > 384_000.0
        {
            return Err(MacAudioCaptureError::UnsupportedSampleRate(
                device_format.sample_rate,
            ));
        }

        // Keep the hardware rate and channel count, while asking the HAL unit
        // for packed interleaved float32 at its client boundary.
        let requested_format = StreamFormat {
            sample_rate: device_format.sample_rate,
            sample_format: SampleFormat::F32,
            flags: LinearPcmFlags::IS_FLOAT | LinearPcmFlags::IS_PACKED,
            channels: device_format.channels,
        };
        session
            .unit()
            .set_stream_format(requested_format, Scope::Output, Element::Input)
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        let active_format = session
            .unit()
            .input_stream_format()
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        if active_format.sample_format != SampleFormat::F32
            || !active_format.flags.contains(LinearPcmFlags::IS_FLOAT)
            || active_format
                .flags
                .contains(LinearPcmFlags::IS_NON_INTERLEAVED)
            || active_format.channels != device_format.channels
        {
            return Err(MacAudioCaptureError::UnsupportedStreamFormat {
                sample_format: active_format.sample_format,
                channels: active_format.channels,
                non_interleaved: active_format
                    .flags
                    .contains(LinearPcmFlags::IS_NON_INTERLEAVED),
            });
        }
        if !active_format.sample_rate.is_finite()
            || active_format.sample_rate < 8_000.0
            || active_format.sample_rate > 384_000.0
        {
            return Err(MacAudioCaptureError::UnsupportedSampleRate(
                active_format.sample_rate,
            ));
        }

        let sample_rate = active_format.sample_rate.round() as u32;
        let channel_count = u16::try_from(active_format.channels)
            .map_err(|_| MacAudioCaptureError::UnsupportedChannelCount(active_format.channels))?;
        let audio_format = AudioFormat::new(sample_rate, channel_count)
            .map_err(|error| MacAudioCaptureError::AudioContract(error.to_string()))?;
        let maximum_frames = u32::try_from(config.maximum_frames_per_callback)
            .expect("validated callback frame count fits u32");
        let maximum_samples = config
            .maximum_frames_per_callback
            .checked_mul(active_format.channels as usize)
            .ok_or(MacAudioCaptureError::BufferSizeOverflow)?;
        let pool = Arc::new(AudioBufferPool::new(
            config.queue_capacity,
            maximum_samples,
        )?);
        let ready = Arc::new(ArrayQueue::new(config.queue_capacity));
        let counters = Arc::new(CaptureCounters::default());

        session
            .unit()
            .set_property(
                kAudioUnitProperty_MaximumFramesPerSlice,
                Scope::Global,
                Element::Output,
                Some(&maximum_frames),
            )
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;

        let context = Box::new(CallbackContext {
            audio_unit: *session.unit().as_ref(),
            audio_format,
            channels: active_format.channels,
            maximum_frames,
            pool: Arc::clone(&pool),
            ready: Arc::clone(&ready),
            counters: Arc::clone(&counters),
        });
        session.install_callback(context)?;
        session
            .unit()
            .initialize()
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        session
            .unit()
            .start()
            .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()))?;
        session.started = true;
        let (unit, callback_context) = session.into_parts();

        Ok(Self {
            unit: Some(unit),
            callback_context: Some(callback_context),
            io_proc_session: None,
            pool,
            ready,
            counters,
            config,
            format: audio_format,
        })
    }

    pub fn format(&self) -> AudioFormat {
        self.format
    }

    pub fn try_next_block(&self) -> Option<MacAudioBlock> {
        self.ready.pop()
    }

    pub fn metrics(&self) -> MacAudioCaptureMetrics {
        MacAudioCaptureMetrics {
            callbacks: self.counters.callbacks.load(Ordering::Relaxed),
            frames_rendered: self.counters.frames_rendered.load(Ordering::Relaxed),
            blocks_queued: self.counters.blocks_queued.load(Ordering::Relaxed),
            buffer_starvations: self.counters.buffer_starvations.load(Ordering::Relaxed),
            queue_overflows: self.counters.queue_overflows.load(Ordering::Relaxed),
            render_failures: self.counters.render_failures.load(Ordering::Relaxed),
            oversized_callbacks: self.counters.oversized_callbacks.load(Ordering::Relaxed),
            timestamp_fallbacks: self.counters.timestamp_fallbacks.load(Ordering::Relaxed),
            last_render_status: self.counters.last_render_status.load(Ordering::Relaxed),
            last_render_bus_number: self.counters.last_render_bus_number.load(Ordering::Relaxed)
                as u32,
            last_render_frame_count: self
                .counters
                .last_render_frame_count
                .load(Ordering::Relaxed) as u32,
            queued_blocks: self.ready.len(),
            available_buffers: self.pool.free.len(),
            buffer_capacity: self.config.queue_capacity,
        }
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.unit.is_none()
            && self
                .io_proc_session
                .as_ref()
                .is_none_or(|session| session.io_proc_id.is_none())
    }

    pub fn stop(&mut self) -> Result<(), MacAudioCaptureError> {
        let stop_result = if let Some(mut unit) = self.unit.take() {
            let result = unit
                .stop()
                .map_err(|error| MacAudioCaptureError::AudioUnit(error.to_string()));
            // Dispose the Audio Unit while its callback refcon is still alive.
            drop(unit);
            result
        } else {
            Ok(())
        };
        self.callback_context.take();
        let io_proc_result = self
            .io_proc_session
            .as_mut()
            .map_or(Ok(()), DeviceIoProcSession::stop);
        stop_result.and(io_proc_result)
    }
}

impl Drop for MacAudioCapture {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MacAudioCaptureError {
    MicrophonePermission(&'static str),
    MicrophonePermissionRequest(&'static str),
    NoDefaultInputDevice,
    AudioUnit(String),
    CoreAudio {
        operation: &'static str,
        status: i32,
    },
    UnsupportedSystemAudioFormat {
        format_id: u32,
        flags: u32,
        channels: u32,
        bits_per_channel: u32,
        bytes_per_frame: u32,
    },
    UnsupportedChannelCount(u32),
    UnsupportedSampleRate(f64),
    UnsupportedStreamFormat {
        sample_format: SampleFormat,
        channels: u32,
        non_interleaved: bool,
    },
    AudioContract(String),
    BufferAllocation(String),
    BufferSizeOverflow,
    BufferPoolInvariant,
}

impl fmt::Display for MacAudioCaptureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MicrophonePermission(status) => write!(
                formatter,
                "microphone access is {status}; grant access to the standalone lab in macOS Privacy & Security, then retry"
            ),
            Self::MicrophonePermissionRequest(reason) => {
                write!(
                    formatter,
                    "could not request macOS microphone access: {reason}"
                )
            }
            Self::NoDefaultInputDevice => {
                formatter.write_str("CoreAudio has no default input device")
            }
            Self::AudioUnit(error) => write!(formatter, "CoreAudio Audio Unit failed: {error}"),
            Self::CoreAudio { operation, status } => {
                write!(
                    formatter,
                    "CoreAudio failed to {operation} (OSStatus {status})"
                )
            }
            Self::UnsupportedSystemAudioFormat {
                format_id,
                flags,
                channels,
                bits_per_channel,
                bytes_per_frame,
            } => write!(
                formatter,
                "system-audio tap format is unsupported (format ID {format_id:#x}, flags {flags:#x}, {channels} channels, {bits_per_channel} bits, {bytes_per_frame} bytes per frame)"
            ),
            Self::UnsupportedChannelCount(channels) => {
                write!(
                    formatter,
                    "CoreAudio input channel count {channels} is unsupported"
                )
            }
            Self::UnsupportedSampleRate(rate) => {
                write!(
                    formatter,
                    "CoreAudio input sample rate {rate} Hz is unsupported"
                )
            }
            Self::UnsupportedStreamFormat {
                sample_format,
                channels,
                non_interleaved,
            } => write!(
                formatter,
                "CoreAudio did not accept packed interleaved float32 input (format {sample_format:?}, channels {channels}, non-interleaved {non_interleaved})"
            ),
            Self::AudioContract(error) => write!(formatter, "invalid common audio format: {error}"),
            Self::BufferAllocation(error) => {
                write!(formatter, "could not allocate audio buffers: {error}")
            }
            Self::BufferSizeOverflow => formatter.write_str("audio buffer sample count overflowed"),
            Self::BufferPoolInvariant => {
                formatter.write_str("CoreAudio buffer pool initialization failed")
            }
        }
    }
}

impl std::error::Error for MacAudioCaptureError {}

unsafe extern "C-unwind" fn audio_input_callback(
    refcon: NonNull<c_void>,
    action_flags: NonNull<AudioUnitRenderActionFlags>,
    timestamp: NonNull<AudioTimeStamp>,
    bus_number: u32,
    frame_count: u32,
    _io_data: *mut AudioBufferList,
) -> i32 {
    // SAFETY: AudioUnitSession owns this boxed context from callback
    // registration through Audio Unit disposal, and CoreAudio passes back the
    // same refcon for this callback.
    let context = unsafe { &*(refcon.as_ptr().cast::<CallbackContext>()) };
    context.counters.callbacks.fetch_add(1, Ordering::Relaxed);
    context
        .counters
        .last_render_bus_number
        .store(u64::from(bus_number), Ordering::Relaxed);
    context
        .counters
        .last_render_frame_count
        .store(u64::from(frame_count), Ordering::Relaxed);

    if frame_count > context.maximum_frames {
        context
            .counters
            .oversized_callbacks
            .fetch_add(1, Ordering::Relaxed);
        context
            .counters
            .last_render_status
            .store(kAudioUnitErr_TooManyFramesToProcess, Ordering::Relaxed);
        return kAudioUnitErr_TooManyFramesToProcess;
    }
    let Some(mut samples) = context.pool.free.pop() else {
        // Bounded backpressure: skip this realtime quantum and expose the loss
        // as a metric instead of blocking or allocating a replacement buffer.
        context
            .counters
            .buffer_starvations
            .fetch_add(1, Ordering::Relaxed);
        return NO_ERROR;
    };

    let Some(sample_count) = (frame_count as usize).checked_mul(context.channels as usize) else {
        context.pool.recycle(samples);
        context
            .counters
            .oversized_callbacks
            .fetch_add(1, Ordering::Relaxed);
        return kAudioUnitErr_TooManyFramesToProcess;
    };
    if sample_count > samples.len() {
        context.pool.recycle(samples);
        context
            .counters
            .oversized_callbacks
            .fetch_add(1, Ordering::Relaxed);
        return kAudioUnitErr_TooManyFramesToProcess;
    }
    let Some(buffer_bytes) = sample_count
        .checked_mul(mem::size_of::<f32>())
        .and_then(|bytes| u32::try_from(bytes).ok())
    else {
        context.pool.recycle(samples);
        context
            .counters
            .oversized_callbacks
            .fetch_add(1, Ordering::Relaxed);
        return kAudioUnitErr_TooManyFramesToProcess;
    };
    let buffer = AudioBuffer {
        mNumberChannels: context.channels,
        mDataByteSize: buffer_bytes,
        mData: samples.as_mut_ptr().cast::<c_void>(),
    };
    let mut buffer_list = AudioBufferList {
        mNumberBuffers: 1,
        mBuffers: [buffer],
    };
    // SAFETY: The HAL Output Audio Unit is initialized, its callback context
    // remains alive, and the preallocated interleaved float buffer covers the
    // requested frame count and channel count.
    let status = unsafe {
        AudioUnitRender(
            context.audio_unit,
            action_flags.as_ptr(),
            timestamp,
            bus_number,
            frame_count,
            NonNull::from(&mut buffer_list),
        )
    };
    if status != NO_ERROR {
        context
            .counters
            .render_failures
            .fetch_add(1, Ordering::Relaxed);
        context
            .counters
            .last_render_status
            .store(status, Ordering::Relaxed);
        context.pool.recycle(samples);
        return status;
    }
    context
        .counters
        .last_render_status
        .store(NO_ERROR, Ordering::Relaxed);

    // SAFETY: CoreAudio supplied a valid timestamp pointer for this callback.
    let timestamp = unsafe { timestamp.as_ref() };
    let host_time = if timestamp
        .mFlags
        .contains(AudioTimeStampFlags::HostTimeValid)
        && timestamp.mHostTime != 0
    {
        timestamp.mHostTime
    } else {
        context
            .counters
            .timestamp_fallbacks
            .fetch_add(1, Ordering::Relaxed);
        // SAFETY: This CoreAudio function reads the current host clock and has
        // no pointer or ownership preconditions.
        unsafe { AudioGetCurrentHostTime() }
    };
    // SAFETY: The host-time value came from CoreAudio's timestamp or host clock.
    let timestamp_ns = unsafe { AudioConvertHostTimeToNanos(host_time) };
    CaptureQueues {
        pool: &context.pool,
        ready: &context.ready,
        counters: &context.counters,
        audio_format: context.audio_format,
    }
    .enqueue(samples, sample_count, frame_count, timestamp_ns);
    NO_ERROR
}

unsafe extern "C-unwind" fn system_audio_input_callback(
    _device_id: AudioObjectID,
    _now: NonNull<AudioTimeStamp>,
    input_data: NonNull<AudioBufferList>,
    input_time: NonNull<AudioTimeStamp>,
    _output_data: NonNull<AudioBufferList>,
    _output_time: NonNull<AudioTimeStamp>,
    client_data: *mut c_void,
) -> i32 {
    // SAFETY: DeviceIoProcSession keeps this stable Box alive until the IOProc
    // has stopped and been destroyed.
    let context = unsafe { &*(client_data.cast::<DeviceIoProcContext>()) };
    context.counters.callbacks.fetch_add(1, Ordering::Relaxed);

    // SAFETY: CoreAudio supplies a valid AudioBufferList for the callback.
    let list = unsafe { input_data.as_ref() };
    let buffers = unsafe {
        std::slice::from_raw_parts(
            std::ptr::addr_of!(list.mBuffers).cast::<AudioBuffer>(),
            list.mNumberBuffers as usize,
        )
    };
    let frames = match input_frame_count(buffers, context.input_format) {
        Some(frames) if frames > 0 => frames,
        _ => return NO_ERROR,
    };
    context
        .counters
        .last_render_frame_count
        .store(frames as u64, Ordering::Relaxed);
    if frames > context.maximum_frames as usize {
        context
            .counters
            .oversized_callbacks
            .fetch_add(1, Ordering::Relaxed);
        context
            .counters
            .last_render_status
            .store(-1, Ordering::Relaxed);
        return NO_ERROR;
    }
    let Some(mut samples) = context.pool.free.pop() else {
        context
            .counters
            .buffer_starvations
            .fetch_add(1, Ordering::Relaxed);
        return NO_ERROR;
    };
    let channels = context.input_format.channels as usize;
    let sample_count = match frames.checked_mul(channels) {
        Some(sample_count) if sample_count <= samples.len() => sample_count,
        _ => {
            context.pool.recycle(samples);
            context
                .counters
                .oversized_callbacks
                .fetch_add(1, Ordering::Relaxed);
            return NO_ERROR;
        }
    };
    samples[..sample_count].fill(0.0);
    if !copy_system_audio_samples(
        buffers,
        frames,
        context.input_format,
        &mut samples[..sample_count],
    ) {
        context.pool.recycle(samples);
        context
            .counters
            .render_failures
            .fetch_add(1, Ordering::Relaxed);
        context
            .counters
            .last_render_status
            .store(-1, Ordering::Relaxed);
        return NO_ERROR;
    }
    context
        .counters
        .last_render_status
        .store(NO_ERROR, Ordering::Relaxed);
    // SAFETY: CoreAudio supplies a valid input timestamp for this IO cycle.
    let timestamp = unsafe { input_time.as_ref() };
    let host_time = if timestamp
        .mFlags
        .contains(AudioTimeStampFlags::HostTimeValid)
        && timestamp.mHostTime != 0
    {
        timestamp.mHostTime
    } else {
        context
            .counters
            .timestamp_fallbacks
            .fetch_add(1, Ordering::Relaxed);
        // SAFETY: This reads CoreAudio's host clock and does not block.
        unsafe { AudioGetCurrentHostTime() }
    };
    // SAFETY: Host time came from CoreAudio's callback timestamp or host clock.
    let timestamp_ns = unsafe { AudioConvertHostTimeToNanos(host_time) };
    CaptureQueues {
        pool: &context.pool,
        ready: &context.ready,
        counters: &context.counters,
        audio_format: context.audio_format,
    }
    .enqueue(samples, sample_count, frames as u32, timestamp_ns);
    NO_ERROR
}

fn input_frame_count(
    buffers: &[AudioBuffer],
    input_format: SystemAudioInputFormat,
) -> Option<usize> {
    if buffers.is_empty() {
        return None;
    }
    if input_format.non_interleaved {
        let channels = input_format.channels as usize;
        if buffers.len() < channels
            || buffers[..channels]
                .iter()
                .any(|buffer| buffer.mNumberChannels != 1)
        {
            return None;
        }
        buffers[..channels]
            .iter()
            .map(|buffer| buffer.mDataByteSize as usize / input_format.bytes_per_frame)
            .min()
    } else {
        let buffer = buffers.first()?;
        if buffer.mNumberChannels != input_format.channels {
            return None;
        }
        Some(buffer.mDataByteSize as usize / input_format.bytes_per_frame)
    }
}

fn copy_system_audio_samples(
    buffers: &[AudioBuffer],
    frames: usize,
    input_format: SystemAudioInputFormat,
    destination: &mut [f32],
) -> bool {
    let channels = input_format.channels as usize;
    let Some(expected_samples) = frames.checked_mul(channels) else {
        return false;
    };
    if destination.len() != expected_samples {
        return false;
    }
    if input_format.non_interleaved {
        if buffers.len() < channels {
            return false;
        }
        for channel in 0..channels {
            let buffer = &buffers[channel];
            if buffer.mNumberChannels != 1 {
                return false;
            }
            let required_bytes = frames.saturating_mul(input_format.bytes_per_frame);
            if (buffer.mDataByteSize as usize) < required_bytes {
                return false;
            }
            if buffer.mData.is_null() {
                continue;
            }
            for frame in 0..frames {
                // SAFETY: Buffer size and format were validated, and callback
                // data remains valid for this synchronous copy.
                destination[frame * channels + channel] = unsafe {
                    read_system_audio_sample(buffer.mData.cast::<u8>(), frame, input_format)
                };
            }
        }
    } else {
        let Some(buffer) = buffers.first() else {
            return false;
        };
        if buffer.mNumberChannels != input_format.channels {
            return false;
        }
        let required_bytes = frames.saturating_mul(input_format.bytes_per_frame);
        if (buffer.mDataByteSize as usize) < required_bytes {
            return false;
        }
        if buffer.mData.is_null() {
            return true;
        }
        for (sample_index, destination_sample) in
            destination.iter_mut().take(expected_samples).enumerate()
        {
            // SAFETY: Buffer size and format were validated, and callback
            // data remains valid for this synchronous copy.
            *destination_sample = unsafe {
                read_system_audio_sample(buffer.mData.cast::<u8>(), sample_index, input_format)
            };
        }
    }
    true
}

unsafe fn read_system_audio_sample(
    data: *const u8,
    sample_index: usize,
    input_format: SystemAudioInputFormat,
) -> f32 {
    let offset = sample_index * std::mem::size_of::<f32>();
    // SAFETY: The caller verified the frame count and buffer byte length.
    let bytes = unsafe { std::ptr::read_unaligned(data.add(offset).cast::<[u8; 4]>()) };
    let bits = if input_format.big_endian {
        u32::from_be_bytes(bytes)
    } else {
        u32::from_le_bytes(bytes)
    };
    f32::from_bits(bits)
}
