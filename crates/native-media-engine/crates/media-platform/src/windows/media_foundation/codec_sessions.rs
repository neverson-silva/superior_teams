use std::any::Any;
use std::collections::VecDeque;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::camera_capture::{
    CameraRuntime, CaptureStats, MediaFoundationCameraFrame, MediaFoundationD3d11Buffer,
    MediaFoundationD3dDeviceManager, d3d11_buffers, get_interface, global_interface_table,
};
use super::{ActivationArray, ComApartment, attribute_string};
use superiorteams_media_core::frame::{
    Colorimetry, NativeFrameResource, NativeResourceKind, PixelFormat, VideoFormat, VideoFrame,
    VideoFrameMetadata, VideoPlaneLayout,
};
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform,
    METransformDrainComplete, METransformHaveOutput, METransformNeedInput, MF_E_ATTRIBUTENOTFOUND,
    MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
    MF_EVENT_FLAG_NO_WAIT, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
    MF_TRANSFORM_FLAGS_Attribute, MFCreateAlignedMemoryBuffer, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video, MFSampleExtension_CleanPoint,
    MFT_CATEGORY_VIDEO_DECODER, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT,
    MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_ENUM_FLAG_SYNCMFT, MFT_ENUM_FLAG_TRANSCODE_ONLY, MFT_MESSAGE_COMMAND_DRAIN,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_DATA_BUFFER_FORMAT_CHANGE, MFT_OUTPUT_DATA_BUFFER_INCOMPLETE,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
    MFVideoFormat_P010, MFVideoFormat_YUY2, MFVideoInterlace_Progressive,
};
use windows::core::{Error, GUID, Interface, Result};
const MAX_OUTPUTS_PER_PUMP: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaFoundationCodecType {
    H264,
    Hevc,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaFoundationCodecDirection {
    Encode,
    Decode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaFoundationCodecPolicy {
    /// Prefer a registered hardware transform. If none exists, use a software
    /// transform and expose that selection in `MediaFoundationMftSelection`.
    PreferHardware,
    /// Require a transform registered by Media Foundation as hardware-backed.
    RequireHardware,
    /// Exclude hardware transforms and explicitly use a software transform.
    SoftwareOnly,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaFoundationCodecConfig {
    pub codec: MediaFoundationCodecType,
    pub direction: MediaFoundationCodecDirection,
    pub width: u32,
    pub height: u32,
    pub raw_pixel_format: PixelFormat,
    pub frame_rate_numerator: u32,
    pub frame_rate_denominator: u32,
    pub average_bitrate: u32,
    pub output_queue_capacity: usize,
    pub policy: MediaFoundationCodecPolicy,
}

impl MediaFoundationCodecConfig {
    pub fn new(
        codec: MediaFoundationCodecType,
        direction: MediaFoundationCodecDirection,
        width: u32,
        height: u32,
    ) -> Self {
        Self {
            codec,
            direction,
            width,
            height,
            raw_pixel_format: PixelFormat::Nv12,
            frame_rate_numerator: 30,
            frame_rate_denominator: 1,
            average_bitrate: 4_000_000,
            output_queue_capacity: 4,
            policy: MediaFoundationCodecPolicy::PreferHardware,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaFoundationMftSelection {
    pub friendly_name: String,
    pub class_id: String,
    pub hardware: bool,
    pub asynchronous: bool,
    pub d3d11_aware: bool,
    pub fallback_reason: Option<String>,
    pub adapter_luid: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaFoundationEncodedPacket {
    pub data: Arc<[u8]>,
    pub timestamp_100ns: Option<i64>,
    pub duration_100ns: Option<i64>,
    pub key_frame: Option<bool>,
}

pub enum MediaFoundationCodecOutput {
    Encoded(MediaFoundationEncodedPacket),
    Decoded(VideoFrame),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaFoundationCodecMetrics {
    pub input_samples: u64,
    pub output_samples: u64,
    pub native_input_samples: u64,
    pub d3d11_input_samples: u64,
    pub cpu_input_bytes_copied: u64,
    pub encoded_output_bytes_copied: u64,
    pub decoded_cpu_output_bytes_copied: u64,
    pub d3d11_output_samples: u64,
    pub output_queue_high_water: usize,
    pub asynchronous_input_requests: u64,
    pub asynchronous_output_events: u64,
    pub output_queue_capacity: usize,
    pub draining: bool,
    pub drained: bool,
    pub stopped: bool,
    pub cleanup_failure_hresult: Option<u32>,
}

#[derive(Debug)]
pub enum MediaFoundationCodecError {
    InvalidConfiguration(&'static str),
    Native {
        stage: &'static str,
        hresult: u32,
    },
    NoMatchingTransform {
        codec: MediaFoundationCodecType,
        direction: MediaFoundationCodecDirection,
        hardware_required: bool,
    },
    HardwareTransformRequired,
    TransformFlagMismatch {
        activation: u32,
        transform_async: bool,
    },
    UnsupportedPixelFormat(PixelFormat),
    WrongDirection,
    InputFormatMismatch,
    UnsupportedNativeFrame,
    D3dManagerRequired,
    D3dAdapterMismatch {
        frame_luid: String,
        transform_luid: String,
    },
    InputNotReady,
    OutputQueueFull,
    UnexpectedMftEvent(u32),
    UnsupportedMftEventCollection(u32),
    MftOutputMissingSample,
    MftOutputStreamChanged,
    OutputPumpLimit,
    TimestampMissing,
    NegativeTimestamp(i64),
    InvalidSampleBuffer,
    InvalidFrame(String),
    Stopped,
}

impl std::fmt::Display for MediaFoundationCodecError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidConfiguration(reason) => {
                write!(
                    formatter,
                    "invalid Media Foundation codec configuration: {reason}"
                )
            }
            Self::Native { stage, hresult } => {
                write!(formatter, "{stage} failed (HRESULT 0x{hresult:08X})")
            }
            Self::NoMatchingTransform {
                codec,
                direction,
                hardware_required,
            } => write!(
                formatter,
                "no {} Media Foundation {:?} transform accepts the requested type",
                if *hardware_required { "hardware" } else { "" },
                (*codec, *direction)
            ),
            Self::HardwareTransformRequired => {
                formatter.write_str("a hardware Media Foundation transform is required")
            }
            Self::TransformFlagMismatch {
                activation,
                transform_async,
            } => write!(
                formatter,
                "MFT activation flags 0x{activation:08X} disagree with transform asynchronous={transform_async}"
            ),
            Self::UnsupportedPixelFormat(format) => {
                write!(
                    formatter,
                    "Media Foundation MFT does not support raw format {format:?}"
                )
            }
            Self::WrongDirection => {
                formatter.write_str("codec input does not match session direction")
            }
            Self::InputFormatMismatch => formatter
                .write_str("video frame format does not match the configured MFT input type"),
            Self::UnsupportedNativeFrame => formatter.write_str(
                "native frame is not a Media Foundation sample retained by this adapter",
            ),
            Self::D3dManagerRequired => formatter.write_str(
                "this D3D11 Media Foundation transform requires the source device manager",
            ),
            Self::D3dAdapterMismatch {
                frame_luid,
                transform_luid,
            } => write!(
                formatter,
                "frame adapter LUID {frame_luid} differs from MFT adapter LUID {transform_luid}"
            ),
            Self::InputNotReady => {
                formatter.write_str("asynchronous MFT has not requested an input sample")
            }
            Self::OutputQueueFull => {
                formatter.write_str("bounded Media Foundation codec output queue is full")
            }
            Self::UnexpectedMftEvent(event) => {
                write!(formatter, "unexpected asynchronous MFT event {event}")
            }
            Self::UnsupportedMftEventCollection(count) => {
                write!(formatter, "MFT returned {count} unhandled output events")
            }
            Self::MftOutputMissingSample => {
                formatter.write_str("MFT reported output without returning an IMFSample")
            }
            Self::MftOutputStreamChanged => formatter
                .write_str("MFT changed its output media type; renegotiation is not configured"),
            Self::OutputPumpLimit => {
                formatter.write_str("MFT exceeded the bounded output pump limit")
            }
            Self::TimestampMissing => {
                formatter.write_str("decoded video sample has no Media Foundation timestamp")
            }
            Self::NegativeTimestamp(value) => {
                write!(formatter, "MFT returned negative sample timestamp {value}")
            }
            Self::InvalidSampleBuffer => {
                formatter.write_str("MFT sample has an invalid or inaccessible media buffer")
            }
            Self::InvalidFrame(reason) => {
                write!(formatter, "invalid decoded video frame: {reason}")
            }
            Self::Stopped => formatter.write_str("Media Foundation codec session is stopped"),
        }
    }
}

impl std::error::Error for MediaFoundationCodecError {}

pub struct MediaFoundationCodecSession {
    transform: IMFTransform,
    async_events: Option<IMFMediaEventGenerator>,
    config: MediaFoundationCodecConfig,
    selection: MediaFoundationMftSelection,
    d3d_manager: Option<Rc<super::camera_capture::D3dDeviceManager>>,
    runtime: Arc<CameraRuntime>,
    cleanup_stats: Arc<CaptureStats>,
    _apartment: ComApartment,
    outputs: VecDeque<MediaFoundationCodecOutput>,
    input_credits: usize,
    pending_output_events: usize,
    metrics: MediaFoundationCodecMetrics,
    sequence: u64,
    draining: bool,
    drained: bool,
    stopped: bool,
    _thread_affine: PhantomData<Rc<()>>,
}

impl MediaFoundationCodecSession {
    /// Activates one exact H.264/HEVC MFT. Pass the manager from the camera
    /// capture when feeding its D3D11 samples to preserve the same device.
    pub fn start(
        config: MediaFoundationCodecConfig,
        source_d3d_manager: Option<MediaFoundationD3dDeviceManager>,
    ) -> std::result::Result<Self, MediaFoundationCodecError> {
        validate_config(&config)?;
        let apartment = ComApartment::initialize()
            .map_err(|error| native_error("COM initialization for MFT session", &error))?;
        let cleanup_stats = Arc::new(CaptureStats::default());
        let runtime = Arc::new(
            CameraRuntime::initialize(Arc::clone(&cleanup_stats)).map_err(|error| {
                MediaFoundationCodecError::Native {
                    stage: "Media Foundation runtime startup",
                    hresult: camera_error_hresult(&error),
                }
            })?,
        );
        let (activation, mut selection) = find_transform(&config)?;
        let transform: IMFTransform = unsafe {
            activation
                .ActivateObject()
                .map_err(|error| native_error("activating Media Foundation transform", &error))?
        };
        let attributes = unsafe {
            transform
                .GetAttributes()
                .map_err(|error| native_error("reading MFT attributes", &error))?
        };
        let async_value = match unsafe { attributes.GetUINT32(&MF_TRANSFORM_ASYNC) } {
            Ok(value) => value != 0,
            Err(error) if error.code() == MF_E_ATTRIBUTENOTFOUND && !selection.asynchronous => {
                false
            }
            Err(error) => return Err(native_error("reading MFT async attribute", &error)),
        };
        let activation_async = selection.asynchronous;
        if async_value != activation_async {
            return Err(MediaFoundationCodecError::TransformFlagMismatch {
                activation: activation_flags(&activation)?,
                transform_async: async_value,
            });
        }
        if async_value {
            unsafe {
                attributes
                    .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                    .map_err(|error| native_error("unlocking asynchronous MFT", &error))?;
            }
        }
        let d3d11_aware = match unsafe { attributes.GetUINT32(&MF_SA_D3D11_AWARE) } {
            Ok(value) => value != 0,
            Err(error) if error.code() == MF_E_ATTRIBUTENOTFOUND => false,
            Err(error) => return Err(native_error("reading MFT D3D11 awareness", &error)),
        };
        // SoftwareOnly is an explicit CPU path: do not attach a DXGI device
        // manager that could activate DXVA or otherwise route decoding through
        // the host GPU. Other policies preserve the MFT's advertised D3D path.
        let d3d_manager = if d3d11_aware
            && config.policy != MediaFoundationCodecPolicy::SoftwareOnly
        {
            let manager = match source_d3d_manager {
                Some(manager) => Rc::clone(&manager.inner),
                None => Rc::new(
                    super::camera_capture::create_hardware_device_manager().map_err(|error| {
                        native_error("creating MFT D3D11 device manager", &error)
                    })?,
                ),
            };
            unsafe {
                transform
                    .ProcessMessage(
                        MFT_MESSAGE_SET_D3D_MANAGER,
                        manager.manager.as_raw() as usize,
                    )
                    .map_err(|error| native_error("setting MFT D3D11 device manager", &error))?;
            }
            Some(manager)
        } else {
            None
        };
        selection.d3d11_aware = d3d11_aware;
        selection.adapter_luid = d3d_manager
            .as_ref()
            .map(|manager| manager.adapter_luid.clone());
        // A D3D-aware decoder needs the device manager while negotiating its
        // compressed input type so it can choose a matching DXVA profile and
        // output surfaces. Sending it after SetInputType can leave the MFT in
        // a CPU-only configuration and cause SET_D3D_MANAGER to fail.
        configure_transform_types(&transform, &config)?;
        unsafe {
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|error| native_error("starting MFT streaming", &error))?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|error| native_error("starting MFT input stream", &error))?;
        }
        let async_events = if async_value {
            Some(
                transform
                    .cast::<IMFMediaEventGenerator>()
                    .map_err(|error| {
                        native_error("opening asynchronous MFT event generator", &error)
                    })?,
            )
        } else {
            None
        };
        let metrics = MediaFoundationCodecMetrics {
            input_samples: 0,
            output_samples: 0,
            native_input_samples: 0,
            d3d11_input_samples: 0,
            cpu_input_bytes_copied: 0,
            encoded_output_bytes_copied: 0,
            decoded_cpu_output_bytes_copied: 0,
            d3d11_output_samples: 0,
            output_queue_high_water: 0,
            asynchronous_input_requests: 0,
            asynchronous_output_events: 0,
            output_queue_capacity: config.output_queue_capacity,
            draining: false,
            drained: false,
            stopped: false,
            cleanup_failure_hresult: None,
        };
        let mut session = Self {
            transform,
            async_events,
            config,
            selection,
            d3d_manager,
            runtime,
            cleanup_stats,
            _apartment: apartment,
            outputs: VecDeque::new(),
            input_credits: 0,
            pending_output_events: 0,
            metrics,
            sequence: 0,
            draining: false,
            drained: false,
            stopped: false,
            _thread_affine: PhantomData,
        };
        if session.async_events.is_some() {
            session.pump_async_events()?;
        }
        Ok(session)
    }

    pub fn selection(&self) -> &MediaFoundationMftSelection {
        &self.selection
    }

    pub fn metrics(&self) -> MediaFoundationCodecMetrics {
        let mut metrics = self.metrics.clone();
        metrics.output_queue_high_water = metrics.output_queue_high_water.max(self.outputs.len());
        metrics.draining = self.draining;
        metrics.drained = self.drained;
        metrics.stopped = self.stopped;
        let cleanup_hresult = self
            .cleanup_stats
            .cleanup_last_hresult
            .load(Ordering::Acquire);
        metrics.cleanup_failure_hresult = (cleanup_hresult != 0).then_some(cleanup_hresult);
        metrics
    }

    /// Submits a raw video frame to an encoder. Native Media Foundation
    /// samples are passed directly to `ProcessInput`; CPU frames are copied
    /// once into an MFT input buffer.
    pub fn submit_video_frame(
        &mut self,
        frame: &VideoFrame,
    ) -> std::result::Result<bool, MediaFoundationCodecError> {
        if self.config.direction != MediaFoundationCodecDirection::Encode {
            return Err(MediaFoundationCodecError::WrongDirection);
        }
        self.ensure_running()?;
        self.pump_before_input()?;
        if self.outputs.len() >= self.config.output_queue_capacity {
            return Err(MediaFoundationCodecError::OutputQueueFull);
        }
        let metadata = frame.metadata();
        if metadata.format.width != self.config.width
            || metadata.format.height != self.config.height
            || metadata.format.pixel_format != self.config.raw_pixel_format
        {
            return Err(MediaFoundationCodecError::InputFormatMismatch);
        }
        if let Some(resource) = frame.native_resource() {
            let camera_sample = resource
                .as_any()
                .downcast_ref::<MediaFoundationCameraFrame>();
            let codec_sample = resource
                .as_any()
                .downcast_ref::<MediaFoundationCodecFrame>();
            let Some(native_sample) = camera_sample
                .map(NativeSampleRef::Camera)
                .or_else(|| codec_sample.map(NativeSampleRef::Codec))
            else {
                return Err(MediaFoundationCodecError::UnsupportedNativeFrame);
            };
            if resource.resource_kind() == NativeResourceKind::GpuSurface {
                let frame_luid = resource.device_identity().unwrap_or_default();
                let manager_luid = self
                    .d3d_manager
                    .as_ref()
                    .map(|manager| manager.adapter_luid.as_str())
                    .ok_or(MediaFoundationCodecError::D3dManagerRequired)?;
                if !frame_luid.is_empty() && frame_luid != manager_luid {
                    return Err(MediaFoundationCodecError::D3dAdapterMismatch {
                        frame_luid: frame_luid.to_owned(),
                        transform_luid: manager_luid.to_owned(),
                    });
                }
                self.metrics.d3d11_input_samples += 1;
            }
            let result = match native_sample {
                NativeSampleRef::Camera(sample) => sample
                    .with_sample(|sample| unsafe { self.transform.ProcessInput(0, sample, 0) }),
                NativeSampleRef::Codec(sample) => sample
                    .with_sample(|sample| unsafe { self.transform.ProcessInput(0, sample, 0) }),
            }
            .map_err(|error| native_error("retrieving native encoder input sample", &error))?;
            result
                .map_err(|error| native_error("submitting native encoder input sample", &error))?;
            self.metrics.native_input_samples += 1;
        } else {
            let bytes = frame
                .cpu_bytes()
                .ok_or(MediaFoundationCodecError::UnsupportedNativeFrame)?;
            let sample = create_buffered_sample(
                bytes,
                Some(timestamp_ns_to_100ns(metadata.timestamp_ns)?),
                Some(self.frame_duration_100ns()?),
                self.raw_stride(metadata.format.planes.first().map(|plane| plane.row_stride))?,
            )?;
            unsafe {
                self.transform
                    .ProcessInput(0, &sample, 0)
                    .map_err(|error| native_error("submitting CPU encoder input sample", &error))?;
            }
            self.metrics.cpu_input_bytes_copied += bytes.len() as u64;
        }
        self.accepted_input()?;
        Ok(true)
    }

    /// Submits one compressed access unit to a decoder. The packet bytes are
    /// copied once into Media Foundation's input buffer.
    pub fn submit_encoded_packet(
        &mut self,
        packet: &MediaFoundationEncodedPacket,
    ) -> std::result::Result<bool, MediaFoundationCodecError> {
        if self.config.direction != MediaFoundationCodecDirection::Decode {
            return Err(MediaFoundationCodecError::WrongDirection);
        }
        self.ensure_running()?;
        self.pump_before_input()?;
        if self.outputs.len() >= self.config.output_queue_capacity {
            return Err(MediaFoundationCodecError::OutputQueueFull);
        }
        let sample = create_buffered_sample(
            &packet.data,
            packet.timestamp_100ns,
            packet.duration_100ns,
            0,
        )?;
        unsafe {
            self.transform
                .ProcessInput(0, &sample, 0)
                .map_err(|error| {
                    native_error("submitting compressed decoder input sample", &error)
                })?;
        }
        self.metrics.cpu_input_bytes_copied += packet.data.len() as u64;
        self.accepted_input()?;
        Ok(true)
    }

    /// Pumps pending MFT events and returns one output. The method never waits
    /// for an asynchronous hardware transform; call it from the owning media
    /// loop when the next poll is scheduled.
    pub fn try_next_output(
        &mut self,
    ) -> std::result::Result<Option<MediaFoundationCodecOutput>, MediaFoundationCodecError> {
        self.ensure_running()?;
        self.pump_outputs()?;
        let output = self.outputs.pop_front();
        if output.is_some() {
            self.pump_outputs()?;
        }
        Ok(output)
    }

    /// Requests an orderly MFT drain. Synchronous transforms are drained
    /// immediately up to the bounded output queue; asynchronous transforms
    /// complete through `METransformHaveOutput` and `METransformDrainComplete`.
    pub fn finish(&mut self) -> std::result::Result<(), MediaFoundationCodecError> {
        self.ensure_running()?;
        if !self.draining && !self.drained {
            unsafe {
                self.transform
                    .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
                    .map_err(|error| native_error("requesting MFT drain", &error))?;
            }
            self.draining = true;
        }
        self.pump_outputs()
    }

    pub fn input_ready(&mut self) -> std::result::Result<bool, MediaFoundationCodecError> {
        self.ensure_running()?;
        self.pump_async_events()?;
        Ok(self.async_events.is_none() || self.input_credits > 0)
    }

    pub fn stop(&mut self) -> std::result::Result<(), MediaFoundationCodecError> {
        if self.stopped {
            return Ok(());
        }
        let mut first_error = None;
        for (message, stage) in [
            (MFT_MESSAGE_NOTIFY_END_OF_STREAM, "ending MFT stream"),
            (MFT_MESSAGE_COMMAND_FLUSH, "flushing MFT"),
            (MFT_MESSAGE_NOTIFY_END_STREAMING, "ending MFT streaming"),
        ] {
            if let Err(error) = unsafe { self.transform.ProcessMessage(message, 0) } {
                first_error.get_or_insert_with(|| native_error(stage, &error));
            }
        }
        if self.async_events.is_some() {
            match self
                .transform
                .cast::<windows::Win32::Media::MediaFoundation::IMFShutdown>()
            {
                Ok(shutdown) => {
                    if let Err(error) = unsafe { shutdown.Shutdown() } {
                        first_error
                            .get_or_insert_with(|| native_error("shutting down async MFT", &error));
                    }
                }
                Err(error) => {
                    first_error
                        .get_or_insert_with(|| native_error("querying async MFT shutdown", &error));
                }
            }
        }
        self.outputs.clear();
        self.stopped = true;
        first_error.map_or(Ok(()), Err)
    }

    fn ensure_running(&self) -> std::result::Result<(), MediaFoundationCodecError> {
        if self.stopped {
            Err(MediaFoundationCodecError::Stopped)
        } else {
            Ok(())
        }
    }

    fn pump_before_input(&mut self) -> std::result::Result<(), MediaFoundationCodecError> {
        self.pump_outputs()?;
        if self.draining || self.drained {
            return Err(MediaFoundationCodecError::Stopped);
        }
        if self.async_events.is_some() && self.input_credits == 0 {
            return Err(MediaFoundationCodecError::InputNotReady);
        }
        if self.outputs.len() >= self.config.output_queue_capacity {
            return Err(MediaFoundationCodecError::OutputQueueFull);
        }
        Ok(())
    }

    fn accepted_input(&mut self) -> std::result::Result<(), MediaFoundationCodecError> {
        self.metrics.input_samples += 1;
        if self.async_events.is_some() {
            self.input_credits = self.input_credits.saturating_sub(1);
            self.pump_async_events()?;
        } else {
            self.pump_sync_outputs()?;
        }
        Ok(())
    }

    fn pump_outputs(&mut self) -> std::result::Result<(), MediaFoundationCodecError> {
        if self.async_events.is_some() {
            self.pump_async_events()?;
            self.pump_async_outputs()?;
        } else {
            self.pump_sync_outputs()?;
        }
        Ok(())
    }

    fn pump_sync_outputs(&mut self) -> std::result::Result<(), MediaFoundationCodecError> {
        let mut iterations = 0;
        while self.outputs.len() < self.config.output_queue_capacity
            && iterations < MAX_OUTPUTS_PER_PUMP
        {
            iterations += 1;
            match self.process_output_once()? {
                ProcessedOutput::NeedMoreInput => {
                    if self.draining {
                        self.drained = true;
                    }
                    break;
                }
                ProcessedOutput::Sample(sample, incomplete) => {
                    self.push_output(sample)?;
                    if incomplete && self.outputs.len() >= self.config.output_queue_capacity {
                        break;
                    }
                }
            }
        }
        if iterations == MAX_OUTPUTS_PER_PUMP
            && self.outputs.len() < self.config.output_queue_capacity
        {
            return Err(MediaFoundationCodecError::OutputPumpLimit);
        }
        Ok(())
    }

    fn pump_async_events(&mut self) -> std::result::Result<(), MediaFoundationCodecError> {
        let Some(events) = self.async_events.as_ref() else {
            return Ok(());
        };
        for _ in 0..MAX_OUTPUTS_PER_PUMP {
            let event = match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(event) => event,
                Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                Err(error) => return Err(native_error("polling asynchronous MFT event", &error)),
            };
            let event_type = unsafe {
                event
                    .GetType()
                    .map_err(|error| native_error("reading asynchronous MFT event type", &error))?
            };
            let status = unsafe {
                event.GetStatus().map_err(|error| {
                    native_error("reading asynchronous MFT event status", &error)
                })?
            };
            if status.is_err() {
                return Err(MediaFoundationCodecError::Native {
                    stage: "asynchronous MFT event",
                    hresult: status.0 as u32,
                });
            }
            if event_type == METransformNeedInput.0 as u32 {
                self.input_credits = self.input_credits.saturating_add(1);
                self.metrics.asynchronous_input_requests += 1;
            } else if event_type == METransformHaveOutput.0 as u32 {
                self.pending_output_events = self.pending_output_events.saturating_add(1);
                self.metrics.asynchronous_output_events += 1;
            } else if event_type == METransformDrainComplete.0 as u32 {
                self.drained = true;
                self.draining = false;
            } else {
                return Err(MediaFoundationCodecError::UnexpectedMftEvent(event_type));
            }
        }
        Ok(())
    }

    fn pump_async_outputs(&mut self) -> std::result::Result<(), MediaFoundationCodecError> {
        let mut iterations = 0;
        while self.pending_output_events > 0
            && self.outputs.len() < self.config.output_queue_capacity
            && iterations < MAX_OUTPUTS_PER_PUMP
        {
            iterations += 1;
            match self.process_output_once()? {
                ProcessedOutput::NeedMoreInput => {
                    return Err(MediaFoundationCodecError::UnexpectedMftEvent(
                        METransformHaveOutput.0 as u32,
                    ));
                }
                ProcessedOutput::Sample(sample, incomplete) => {
                    self.push_output(sample)?;
                    if !incomplete {
                        self.pending_output_events -= 1;
                    }
                }
            }
        }
        if iterations == MAX_OUTPUTS_PER_PUMP
            && self.pending_output_events > 0
            && self.outputs.len() < self.config.output_queue_capacity
        {
            return Err(MediaFoundationCodecError::OutputPumpLimit);
        }
        Ok(())
    }

    fn process_output_once(
        &mut self,
    ) -> std::result::Result<ProcessedOutput, MediaFoundationCodecError> {
        let stream_info = unsafe {
            self.transform
                .GetOutputStreamInfo(0)
                .map_err(|error| native_error("reading MFT output stream requirements", &error))?
        };
        let flags = stream_info.dwFlags as i32;
        let provides = flags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 != 0;
        let can_provide = flags & MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 != 0;
        let sample = if provides || can_provide {
            None
        } else {
            Some(create_output_sample(
                stream_info.cbSize,
                stream_info.cbAlignment,
            )?)
        };
        let mut output = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(sample),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0;
        let result = unsafe {
            self.transform
                .ProcessOutput(0, std::slice::from_mut(&mut output), &mut status)
        };
        let sample = unsafe { ManuallyDrop::take(&mut output.pSample) };
        let events = unsafe { ManuallyDrop::take(&mut output.pEvents) };
        if let Some(events) = events {
            let count = unsafe {
                events
                    .GetElementCount()
                    .map_err(|error| native_error("counting MFT output events", &error))?
            };
            if count != 0 {
                return Err(MediaFoundationCodecError::UnsupportedMftEventCollection(
                    count,
                ));
            }
        }
        if let Err(error) = result {
            if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
                return Ok(ProcessedOutput::NeedMoreInput);
            }
            if error.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                return Err(MediaFoundationCodecError::MftOutputStreamChanged);
            }
            return Err(native_error("processing MFT output", &error));
        }
        if output.dwStatus as i32 & MFT_OUTPUT_DATA_BUFFER_FORMAT_CHANGE.0 != 0 {
            return Err(MediaFoundationCodecError::MftOutputStreamChanged);
        }
        let sample = sample.ok_or(MediaFoundationCodecError::MftOutputMissingSample)?;
        let incomplete = output.dwStatus as i32 & MFT_OUTPUT_DATA_BUFFER_INCOMPLETE.0 != 0;
        Ok(ProcessedOutput::Sample(sample, incomplete))
    }

    fn push_output(
        &mut self,
        sample: IMFSample,
    ) -> std::result::Result<(), MediaFoundationCodecError> {
        let output = match self.config.direction {
            MediaFoundationCodecDirection::Encode => {
                let (bytes, _) = copy_sample_buffers(&sample)?;
                self.metrics.encoded_output_bytes_copied += bytes.len() as u64;
                let timestamp = optional_sample_time(&sample)?;
                let duration = optional_sample_duration(&sample)?;
                let key_frame = match unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint) } {
                    Ok(value) => Some(value != 0),
                    Err(error) if error.code() == MF_E_ATTRIBUTENOTFOUND => None,
                    Err(error) => {
                        return Err(native_error("reading encoded sample keyframe flag", &error));
                    }
                };
                MediaFoundationCodecOutput::Encoded(MediaFoundationEncodedPacket {
                    data: Arc::from(bytes.into_boxed_slice()),
                    timestamp_100ns: timestamp,
                    duration_100ns: duration,
                    key_frame,
                })
            }
            MediaFoundationCodecDirection::Decode => {
                let timestamp = unsafe {
                    sample
                        .GetSampleTime()
                        .map_err(|error| native_error("reading decoded sample timestamp", &error))?
                };
                if timestamp < 0 {
                    return Err(MediaFoundationCodecError::NegativeTimestamp(timestamp));
                }
                self.sequence = self.sequence.saturating_add(1);
                let format = read_current_output_format(&self.transform, &self.config)?;
                let d3d_buffers = d3d11_buffers(&sample)
                    .map_err(|error| native_error("inspecting decoded D3D11 sample", &error))?;
                if let Some(buffer) = d3d_buffers.first() {
                    let resource = Arc::new(MediaFoundationCodecFrame::register(
                        &sample,
                        NativeResourceKind::GpuSurface,
                        Some(buffer.device_identity().to_owned()),
                        Arc::clone(&self.runtime),
                        Arc::clone(&self.cleanup_stats),
                    )?);
                    self.metrics.d3d11_output_samples += 1;
                    let frame = VideoFrame::from_native(
                        VideoFrameMetadata {
                            sequence: self.sequence,
                            timestamp_ns: (timestamp as u64).saturating_mul(100),
                            clock_domain:
                                superiorteams_media_core::clock::TimestampClockDomain::Unknown,
                            format,
                        },
                        resource,
                    )
                    .map_err(|error| MediaFoundationCodecError::InvalidFrame(error.to_string()))?;
                    MediaFoundationCodecOutput::Decoded(frame)
                } else {
                    match copy_sample_buffers(&sample) {
                        Ok((bytes, lengths)) => {
                            self.metrics.decoded_cpu_output_bytes_copied += bytes.len() as u64;
                            let format = apply_output_plane_offsets(format, &lengths)?;
                            let frame = VideoFrame::from_cpu(
                                VideoFrameMetadata {
                                    sequence: self.sequence,
                                    timestamp_ns: (timestamp as u64).saturating_mul(100),
                                    clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
                                    format,
                                },
                                Arc::from(bytes.into_boxed_slice()),
                            )
                            .map_err(|error| {
                                MediaFoundationCodecError::InvalidFrame(error.to_string())
                            })?;
                            MediaFoundationCodecOutput::Decoded(frame)
                        }
                        Err(_) => {
                            let resource = Arc::new(MediaFoundationCodecFrame::register(
                                &sample,
                                NativeResourceKind::Opaque,
                                None,
                                Arc::clone(&self.runtime),
                                Arc::clone(&self.cleanup_stats),
                            )?);
                            let frame = VideoFrame::from_native(
                                VideoFrameMetadata {
                                    sequence: self.sequence,
                                    timestamp_ns: (timestamp as u64).saturating_mul(100),
                                    clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
                                    format,
                                },
                                resource,
                            )
                            .map_err(|error| {
                                MediaFoundationCodecError::InvalidFrame(error.to_string())
                            })?;
                            MediaFoundationCodecOutput::Decoded(frame)
                        }
                    }
                }
            }
        };
        self.outputs.push_back(output);
        self.metrics.output_samples += 1;
        self.metrics.output_queue_high_water =
            self.metrics.output_queue_high_water.max(self.outputs.len());
        Ok(())
    }

    fn raw_stride(
        &self,
        source_stride: Option<usize>,
    ) -> std::result::Result<u32, MediaFoundationCodecError> {
        let minimum = minimum_stride(self.config.raw_pixel_format, self.config.width)?;
        let stride = source_stride.unwrap_or(minimum as usize);
        if stride < minimum as usize || stride > i32::MAX as usize {
            return Err(MediaFoundationCodecError::InvalidConfiguration(
                "raw frame stride is invalid",
            ));
        }
        Ok(stride as u32)
    }

    fn frame_duration_100ns(&self) -> std::result::Result<i64, MediaFoundationCodecError> {
        let duration = 10_000_000_u64
            .checked_mul(u64::from(self.config.frame_rate_denominator))
            .ok_or(MediaFoundationCodecError::InvalidConfiguration(
                "frame duration overflows",
            ))?
            / u64::from(self.config.frame_rate_numerator);
        i64::try_from(duration).map_err(|_| {
            MediaFoundationCodecError::InvalidConfiguration("frame duration overflows")
        })
    }
}

impl Drop for MediaFoundationCodecSession {
    fn drop(&mut self) {
        if !self.stopped {
            if let Err(MediaFoundationCodecError::Native { hresult, .. }) = self.stop() {
                self.cleanup_stats
                    .cleanup_last_hresult
                    .store(hresult, Ordering::Release);
            }
        }
    }
}

enum NativeSampleRef<'a> {
    Camera(&'a MediaFoundationCameraFrame),
    Codec(&'a MediaFoundationCodecFrame),
}

enum ProcessedOutput {
    NeedMoreInput,
    Sample(IMFSample, bool),
}

impl MediaFoundationCodecSession {
    pub fn is_async(&self) -> bool {
        self.async_events.is_some()
    }
}

fn validate_config(
    config: &MediaFoundationCodecConfig,
) -> std::result::Result<(), MediaFoundationCodecError> {
    if config.width == 0 || config.height == 0 {
        return Err(MediaFoundationCodecError::InvalidConfiguration(
            "width and height must be nonzero",
        ));
    }
    if !config.width.is_multiple_of(2) || !config.height.is_multiple_of(2) {
        return Err(MediaFoundationCodecError::InvalidConfiguration(
            "H.264/HEVC 4:2:0 dimensions must be even",
        ));
    }
    if config.frame_rate_numerator == 0 || config.frame_rate_denominator == 0 {
        return Err(MediaFoundationCodecError::InvalidConfiguration(
            "frame rate numerator and denominator must be nonzero",
        ));
    }
    if config.average_bitrate == 0 && config.direction == MediaFoundationCodecDirection::Encode {
        return Err(MediaFoundationCodecError::InvalidConfiguration(
            "encoder bitrate must be nonzero",
        ));
    }
    if config.output_queue_capacity == 0 || config.output_queue_capacity > 64 {
        return Err(MediaFoundationCodecError::InvalidConfiguration(
            "output queue capacity must be between one and 64 samples",
        ));
    }
    minimum_stride(config.raw_pixel_format, config.width)?;
    Ok(())
}

fn find_transform(
    config: &MediaFoundationCodecConfig,
) -> std::result::Result<(IMFActivate, MediaFoundationMftSelection), MediaFoundationCodecError> {
    let codec_subtype = match config.codec {
        MediaFoundationCodecType::H264 => MFVideoFormat_H264,
        MediaFoundationCodecType::Hevc => MFVideoFormat_HEVC,
    };
    let raw_subtype = pixel_format_subtype(config.raw_pixel_format)?;
    let (input_subtype, output_subtype) = match config.direction {
        MediaFoundationCodecDirection::Encode => (raw_subtype, codec_subtype),
        MediaFoundationCodecDirection::Decode => (codec_subtype, raw_subtype),
    };
    let input_info = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: input_subtype,
    };
    let output_info = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: output_subtype,
    };
    let category = match config.direction {
        MediaFoundationCodecDirection::Encode => MFT_CATEGORY_VIDEO_ENCODER,
        MediaFoundationCodecDirection::Decode => MFT_CATEGORY_VIDEO_DECODER,
    };
    let mut flags = MFT_ENUM_FLAG_SYNCMFT
        | MFT_ENUM_FLAG_ASYNCMFT
        | MFT_ENUM_FLAG_LOCALMFT
        | MFT_ENUM_FLAG_TRANSCODE_ONLY
        | MFT_ENUM_FLAG_SORTANDFILTER;
    if config.policy != MediaFoundationCodecPolicy::SoftwareOnly {
        flags |= MFT_ENUM_FLAG_HARDWARE;
    }
    let mut pointer = ptr::null_mut();
    let mut count = 0_u32;
    unsafe {
        windows::Win32::Media::MediaFoundation::MFTEnumEx(
            category,
            flags,
            Some(&input_info),
            Some(&output_info),
            &mut pointer,
            &mut count,
        )
        .map_err(|error| native_error("enumerating Media Foundation codec transforms", &error))?;
    }
    let mut activations = ActivationArray::new(pointer, count)
        .map_err(|error| native_error("validating MFT activation array", &error))?;
    let mut candidates = Vec::new();
    for activation in activations.take_all() {
        let transform_flags = unsafe {
            activation
                .GetUINT32(&MF_TRANSFORM_FLAGS_Attribute)
                .map_err(|error| native_error("reading MFT activation flags", &error))?
        };
        let hardware = transform_flags & MFT_ENUM_FLAG_HARDWARE.0 as u32 != 0;
        if config.policy == MediaFoundationCodecPolicy::SoftwareOnly && hardware {
            continue;
        }
        if config.policy == MediaFoundationCodecPolicy::RequireHardware && !hardware {
            continue;
        }
        let asynchronous = transform_flags & MFT_ENUM_FLAG_ASYNCMFT.0 as u32 != 0;
        let class_id = unsafe {
            activation
                .GetGUID(&windows::Win32::Media::MediaFoundation::MFT_TRANSFORM_CLSID_Attribute)
                .map_err(|error| native_error("reading MFT class ID", &error))?
        };
        let friendly_name = attribute_string(
            &activation,
            &windows::Win32::Media::MediaFoundation::MFT_FRIENDLY_NAME_Attribute,
        )
        .map_err(|error| native_error("reading MFT friendly name", &error))?;
        candidates.push((
            activation,
            transform_flags,
            MediaFoundationMftSelection {
                friendly_name,
                class_id: format!("{class_id:?}"),
                hardware,
                asynchronous,
                d3d11_aware: false,
                fallback_reason: None,
                adapter_luid: None,
            },
        ));
    }
    if candidates.is_empty() {
        if config.policy == MediaFoundationCodecPolicy::RequireHardware {
            return Err(MediaFoundationCodecError::HardwareTransformRequired);
        }
        return Err(MediaFoundationCodecError::NoMatchingTransform {
            codec: config.codec,
            direction: config.direction,
            hardware_required: false,
        });
    }
    candidates.sort_by_key(|candidate| !candidate.2.hardware);
    let (activation, _flags, mut selection) = candidates.remove(0);
    if config.policy == MediaFoundationCodecPolicy::PreferHardware && !selection.hardware {
        selection.fallback_reason = Some(format!(
            "no registered hardware MFT matched {:?} {:?} {}x{} {:?}; selected software MFT {}",
            config.codec,
            config.direction,
            config.width,
            config.height,
            config.raw_pixel_format,
            selection.friendly_name
        ));
    }
    Ok((activation, selection))
}

fn configure_transform_types(
    transform: &IMFTransform,
    config: &MediaFoundationCodecConfig,
) -> std::result::Result<(), MediaFoundationCodecError> {
    let codec_subtype = match config.codec {
        MediaFoundationCodecType::H264 => MFVideoFormat_H264,
        MediaFoundationCodecType::Hevc => MFVideoFormat_HEVC,
    };
    let raw_subtype = pixel_format_subtype(config.raw_pixel_format)?;
    let (input_subtype, output_subtype) = match config.direction {
        MediaFoundationCodecDirection::Encode => (raw_subtype, codec_subtype),
        MediaFoundationCodecDirection::Decode => (codec_subtype, raw_subtype),
    };
    let input = create_media_type(input_subtype, config, input_subtype == raw_subtype)?;
    let output = create_media_type(output_subtype, config, output_subtype == raw_subtype)?;
    if config.direction == MediaFoundationCodecDirection::Encode {
        unsafe {
            output
                .SetUINT32(&MF_MT_AVG_BITRATE, config.average_bitrate)
                .map_err(|error| native_error("setting encoder average bitrate", &error))?;
        }
    }
    unsafe {
        // Encoders negotiate from the encoded output backwards: setting the
        // compressed output type establishes which raw input types are valid.
        // Decoders negotiate from their compressed input towards the decoded
        // output. Several in-box Windows MFTs return MF_E_TRANSFORM_TYPE_NOT_SET
        // when these stream types are configured in the opposite order.
        match config.direction {
            MediaFoundationCodecDirection::Encode => {
                transform
                    .SetOutputType(0, &output, 0)
                    .map_err(|error| native_error("setting MFT output media type", &error))?;
                transform
                    .SetInputType(0, &input, 0)
                    .map_err(|error| native_error("setting MFT input media type", &error))?;
            }
            MediaFoundationCodecDirection::Decode => {
                transform
                    .SetInputType(0, &input, 0)
                    .map_err(|error| native_error("setting MFT input media type", &error))?;
                transform
                    .SetOutputType(0, &output, 0)
                    .map_err(|error| native_error("setting MFT output media type", &error))?;
            }
        }
    }
    Ok(())
}

fn create_media_type(
    subtype: GUID,
    config: &MediaFoundationCodecConfig,
    raw_video: bool,
) -> std::result::Result<IMFMediaType, MediaFoundationCodecError> {
    let media_type = unsafe {
        MFCreateMediaType().map_err(|error| native_error("creating MFT media type", &error))?
    };
    let frame_size = (u64::from(config.width) << 32) | u64::from(config.height);
    let frame_rate =
        (u64::from(config.frame_rate_numerator) << 32) | u64::from(config.frame_rate_denominator);
    unsafe {
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|error| native_error("setting MFT media major type", &error))?;
        media_type
            .SetGUID(&MF_MT_SUBTYPE, &subtype)
            .map_err(|error| native_error("setting MFT media subtype", &error))?;
        media_type
            .SetUINT64(&MF_MT_FRAME_SIZE, frame_size)
            .map_err(|error| native_error("setting MFT frame size", &error))?;
        media_type
            .SetUINT64(&MF_MT_FRAME_RATE, frame_rate)
            .map_err(|error| native_error("setting MFT frame rate", &error))?;
        media_type
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|error| native_error("setting progressive MFT video", &error))?;
        media_type
            .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1_u64 << 32) | 1)
            .map_err(|error| native_error("setting MFT pixel aspect ratio", &error))?;
        if raw_video {
            let stride = minimum_stride(config.raw_pixel_format, config.width)? as i32;
            media_type
                .SetUINT32(&MF_MT_DEFAULT_STRIDE, stride as u32)
                .map_err(|error| native_error("setting raw MFT frame stride", &error))?;
        }
    }
    Ok(media_type)
}

fn read_current_output_format(
    transform: &IMFTransform,
    config: &MediaFoundationCodecConfig,
) -> std::result::Result<VideoFormat, MediaFoundationCodecError> {
    let media_type = unsafe {
        transform
            .GetOutputCurrentType(0)
            .map_err(|error| native_error("reading decoder output media type", &error))?
    };
    let subtype = unsafe {
        media_type
            .GetGUID(&MF_MT_SUBTYPE)
            .map_err(|error| native_error("reading decoder output subtype", &error))?
    };
    let pixel_format = pixel_format_from_subtype(subtype).ok_or(
        MediaFoundationCodecError::UnsupportedPixelFormat(config.raw_pixel_format),
    )?;
    let frame_size = unsafe {
        media_type
            .GetUINT64(&MF_MT_FRAME_SIZE)
            .map_err(|error| native_error("reading decoder output frame size", &error))?
    };
    let width = (frame_size >> 32) as u32;
    let height = frame_size as u32;
    if width != config.width || height != config.height || pixel_format != config.raw_pixel_format {
        return Err(MediaFoundationCodecError::InputFormatMismatch);
    }
    let stride = match unsafe { media_type.GetUINT32(&MF_MT_DEFAULT_STRIDE) } {
        Ok(value) => {
            let signed = value as i32;
            if signed <= 0 {
                return Err(MediaFoundationCodecError::InvalidSampleBuffer);
            }
            signed as usize
        }
        Err(error) if error.code() == MF_E_ATTRIBUTENOTFOUND => {
            minimum_stride(pixel_format, width)? as usize
        }
        Err(error) => return Err(native_error("reading decoder output stride", &error)),
    };
    let planes = match pixel_format {
        PixelFormat::Nv12 | PixelFormat::P010 => vec![
            VideoPlaneLayout {
                offset: None,
                row_stride: stride,
                rows: height as usize,
            },
            VideoPlaneLayout {
                offset: None,
                row_stride: stride,
                rows: (height as usize).div_ceil(2),
            },
        ],
        PixelFormat::Yuyv => vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: stride,
            rows: height as usize,
        }],
        _ => {
            return Err(MediaFoundationCodecError::UnsupportedPixelFormat(
                pixel_format,
            ));
        }
    };
    let format = VideoFormat {
        pixel_format,
        width,
        height,
        planes,
        colorimetry: Colorimetry::default(),
        bit_depth: if pixel_format == PixelFormat::P010 {
            10
        } else {
            8
        },
    };
    format
        .validate(None)
        .map_err(|error| MediaFoundationCodecError::InvalidFrame(error.to_string()))?;
    Ok(format)
}

fn apply_output_plane_offsets(
    mut format: VideoFormat,
    buffer_lengths: &[u32],
) -> std::result::Result<VideoFormat, MediaFoundationCodecError> {
    if buffer_lengths.is_empty() || format.planes.is_empty() {
        return Err(MediaFoundationCodecError::InvalidSampleBuffer);
    }
    if format.planes.len() == 1 {
        format.planes[0].offset = Some(0);
    } else if buffer_lengths.len() == format.planes.len() {
        let mut offset = 0_usize;
        for (plane, length) in format.planes.iter_mut().zip(buffer_lengths) {
            plane.offset = Some(offset);
            offset = offset
                .checked_add(*length as usize)
                .ok_or(MediaFoundationCodecError::InvalidSampleBuffer)?;
        }
    } else if buffer_lengths.len() == 1 {
        format.planes[0].offset = Some(0);
        format.planes[1].offset = Some(
            format.planes[0]
                .row_stride
                .checked_mul(format.planes[0].rows)
                .ok_or(MediaFoundationCodecError::InvalidSampleBuffer)?,
        );
    } else {
        return Err(MediaFoundationCodecError::InvalidSampleBuffer);
    }
    Ok(format)
}

fn minimum_stride(
    format: PixelFormat,
    width: u32,
) -> std::result::Result<u32, MediaFoundationCodecError> {
    let stride = match format {
        PixelFormat::Nv12 => width,
        PixelFormat::P010 | PixelFormat::Yuyv => {
            width
                .checked_mul(2)
                .ok_or(MediaFoundationCodecError::InvalidConfiguration(
                    "raw stride overflows",
                ))?
        }
        other => return Err(MediaFoundationCodecError::UnsupportedPixelFormat(other)),
    };
    Ok(stride)
}

fn pixel_format_subtype(
    format: PixelFormat,
) -> std::result::Result<GUID, MediaFoundationCodecError> {
    match format {
        PixelFormat::Nv12 => Ok(MFVideoFormat_NV12),
        PixelFormat::P010 => Ok(MFVideoFormat_P010),
        PixelFormat::Yuyv => Ok(MFVideoFormat_YUY2),
        other => Err(MediaFoundationCodecError::UnsupportedPixelFormat(other)),
    }
}

fn pixel_format_from_subtype(subtype: GUID) -> Option<PixelFormat> {
    if subtype == MFVideoFormat_NV12 {
        Some(PixelFormat::Nv12)
    } else if subtype == MFVideoFormat_P010 {
        Some(PixelFormat::P010)
    } else if subtype == MFVideoFormat_YUY2 {
        Some(PixelFormat::Yuyv)
    } else {
        None
    }
}

fn create_output_sample(
    buffer_size: u32,
    alignment: u32,
) -> std::result::Result<IMFSample, MediaFoundationCodecError> {
    let sample = unsafe {
        MFCreateSample().map_err(|error| native_error("allocating MFT output sample", &error))?
    };
    let buffer = unsafe {
        if alignment == 0 {
            MFCreateMemoryBuffer(buffer_size)
        } else {
            MFCreateAlignedMemoryBuffer(buffer_size, alignment)
        }
    }
    .map_err(|error| native_error("allocating MFT output buffer", &error))?;
    unsafe {
        sample
            .AddBuffer(&buffer)
            .map_err(|error| native_error("attaching MFT output buffer", &error))?;
    }
    Ok(sample)
}

fn create_buffered_sample(
    bytes: &[u8],
    timestamp_100ns: Option<i64>,
    duration_100ns: Option<i64>,
    alignment: u32,
) -> std::result::Result<IMFSample, MediaFoundationCodecError> {
    let length =
        u32::try_from(bytes.len()).map_err(|_| MediaFoundationCodecError::InvalidSampleBuffer)?;
    let sample = unsafe {
        MFCreateSample().map_err(|error| native_error("allocating MFT input sample", &error))?
    };
    let buffer = unsafe {
        if alignment == 0 {
            MFCreateMemoryBuffer(length)
        } else {
            MFCreateAlignedMemoryBuffer(length, alignment)
        }
    }
    .map_err(|error| native_error("allocating MFT input buffer", &error))?;
    let mut destination = ptr::null_mut();
    let mut maximum = 0_u32;
    let mut current = 0_u32;
    unsafe {
        buffer
            .Lock(&mut destination, Some(&mut maximum), Some(&mut current))
            .map_err(|error| native_error("locking MFT input buffer", &error))?;
    }
    if destination.is_null() || maximum < length {
        let _ = unsafe { buffer.Unlock() };
        return Err(MediaFoundationCodecError::InvalidSampleBuffer);
    }
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), destination, bytes.len());
        buffer
            .Unlock()
            .map_err(|error| native_error("unlocking MFT input buffer", &error))?;
        buffer
            .SetCurrentLength(length)
            .map_err(|error| native_error("setting MFT input buffer length", &error))?;
        sample
            .AddBuffer(&buffer)
            .map_err(|error| native_error("attaching MFT input buffer", &error))?;
        if let Some(timestamp) = timestamp_100ns {
            sample
                .SetSampleTime(timestamp)
                .map_err(|error| native_error("setting MFT input timestamp", &error))?;
        }
        if let Some(duration) = duration_100ns {
            sample
                .SetSampleDuration(duration)
                .map_err(|error| native_error("setting MFT input duration", &error))?;
        }
    }
    Ok(sample)
}

fn copy_sample_buffers(
    sample: &IMFSample,
) -> std::result::Result<(Vec<u8>, Vec<u32>), MediaFoundationCodecError> {
    let count = unsafe {
        sample
            .GetBufferCount()
            .map_err(|error| native_error("reading MFT output buffer count", &error))?
    };
    if count == 0 {
        return Err(MediaFoundationCodecError::InvalidSampleBuffer);
    }
    let mut buffers = Vec::with_capacity(count as usize);
    let mut capacity = 0_usize;
    for index in 0..count {
        let buffer = unsafe {
            sample
                .GetBufferByIndex(index)
                .map_err(|error| native_error("reading MFT output buffer", &error))?
        };
        let current = unsafe {
            buffer
                .GetCurrentLength()
                .map_err(|error| native_error("reading MFT buffer length", &error))?
        };
        capacity = capacity
            .checked_add(current as usize)
            .ok_or(MediaFoundationCodecError::InvalidSampleBuffer)?;
        buffers.push((buffer, current));
    }
    let mut bytes = Vec::with_capacity(capacity);
    let mut lengths = Vec::with_capacity(buffers.len());
    for (buffer, expected) in buffers {
        let mut data = ptr::null_mut();
        let mut maximum = 0_u32;
        let mut current = 0_u32;
        unsafe {
            buffer
                .Lock(&mut data, Some(&mut maximum), Some(&mut current))
                .map_err(|error| native_error("locking MFT output buffer", &error))?;
        }
        if data.is_null() || current != expected || current > maximum {
            let _ = unsafe { buffer.Unlock() };
            return Err(MediaFoundationCodecError::InvalidSampleBuffer);
        }
        let slice = unsafe { std::slice::from_raw_parts(data, current as usize) };
        bytes.extend_from_slice(slice);
        unsafe {
            buffer
                .Unlock()
                .map_err(|error| native_error("unlocking MFT output buffer", &error))?;
        }
        lengths.push(current);
    }
    if bytes.is_empty() {
        return Err(MediaFoundationCodecError::InvalidSampleBuffer);
    }
    Ok((bytes, lengths))
}

fn optional_sample_time(
    sample: &IMFSample,
) -> std::result::Result<Option<i64>, MediaFoundationCodecError> {
    match unsafe { sample.GetSampleTime() } {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.code() == MF_E_ATTRIBUTENOTFOUND => Ok(None),
        Err(error) => Err(native_error("reading encoded sample timestamp", &error)),
    }
}

fn optional_sample_duration(
    sample: &IMFSample,
) -> std::result::Result<Option<i64>, MediaFoundationCodecError> {
    match unsafe { sample.GetSampleDuration() } {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.code() == MF_E_ATTRIBUTENOTFOUND => Ok(None),
        Err(error) => Err(native_error("reading encoded sample duration", &error)),
    }
}

fn timestamp_ns_to_100ns(timestamp_ns: u64) -> std::result::Result<i64, MediaFoundationCodecError> {
    i64::try_from(timestamp_ns / 100)
        .map_err(|_| MediaFoundationCodecError::InvalidConfiguration("timestamp overflows"))
}

fn activation_flags(
    activation: &IMFActivate,
) -> std::result::Result<u32, MediaFoundationCodecError> {
    unsafe {
        activation
            .GetUINT32(&MF_TRANSFORM_FLAGS_Attribute)
            .map_err(|error| native_error("reading MFT activation flags", &error))
    }
}

fn native_error(stage: &'static str, error: &Error) -> MediaFoundationCodecError {
    MediaFoundationCodecError::Native {
        stage,
        hresult: error.code().0 as u32,
    }
}

fn camera_error_hresult(error: &super::camera_capture::MediaFoundationCameraCaptureError) -> u32 {
    match error {
        super::camera_capture::MediaFoundationCameraCaptureError::Native { hresult, .. }
        | super::camera_capture::MediaFoundationCameraCaptureError::D3dDeviceRequired { hresult }
        | super::camera_capture::MediaFoundationCameraCaptureError::CallbackFailure { hresult } => {
            *hresult
        }
        _ => E_POINTER.0 as u32,
    }
}

pub struct MediaFoundationCodecFrame {
    sample_cookie: u32,
    storage: NativeResourceKind,
    device_identity: Option<String>,
    _runtime: Arc<CameraRuntime>,
    cleanup_stats: Arc<CaptureStats>,
}

impl MediaFoundationCodecFrame {
    fn register(
        sample: &IMFSample,
        storage: NativeResourceKind,
        device_identity: Option<String>,
        runtime: Arc<CameraRuntime>,
        cleanup_stats: Arc<CaptureStats>,
    ) -> std::result::Result<Self, MediaFoundationCodecError> {
        let _apartment = ComApartment::initialize().map_err(|error| {
            native_error("COM initialization while retaining decoded sample", &error)
        })?;
        let git = global_interface_table()
            .map_err(|error| native_error("opening GIT for decoded sample", &error))?;
        let sample_cookie = unsafe {
            git.RegisterInterfaceInGlobal(sample, &IMFSample::IID)
                .map_err(|error| native_error("retaining decoded sample in GIT", &error))?
        };
        Ok(Self {
            sample_cookie,
            storage,
            device_identity,
            _runtime: runtime,
            cleanup_stats,
        })
    }

    pub fn with_sample<T>(&self, callback: impl FnOnce(&IMFSample) -> T) -> Result<T> {
        let _apartment = ComApartment::initialize()?;
        let git = global_interface_table()?;
        let sample = get_interface::<IMFSample>(&git, self.sample_cookie)?;
        Ok(callback(&sample))
    }

    pub fn with_d3d11_buffers<T>(
        &self,
        callback: impl FnOnce(&[MediaFoundationD3d11Buffer]) -> T,
    ) -> Result<Option<T>> {
        let buffers = self.with_sample(d3d11_buffers)??;
        if buffers.is_empty() {
            Ok(None)
        } else {
            Ok(Some(callback(&buffers)))
        }
    }
}

impl NativeFrameResource for MediaFoundationCodecFrame {
    fn resource_kind(&self) -> NativeResourceKind {
        self.storage
    }

    fn device_identity(&self) -> Option<&str> {
        self.device_identity.as_deref()
    }

    fn debug_label(&self) -> &str {
        "Media Foundation decoded IMFSample"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Drop for MediaFoundationCodecFrame {
    fn drop(&mut self) {
        let result = (|| {
            let _apartment = ComApartment::initialize()?;
            let git = global_interface_table()?;
            unsafe { git.RevokeInterfaceFromGlobal(self.sample_cookie) }
        })();
        if let Err(error) = result {
            self.cleanup_stats
                .cleanup_failure_count
                .fetch_add(1, Ordering::Relaxed);
            self.cleanup_stats
                .cleanup_last_hresult
                .store(error.code().0 as u32, Ordering::Release);
        }
    }
}
