use std::ptr::NonNull;
use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr};
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::Retained,
    runtime::{Bool, ProtocolObject},
};
use objc2_av_foundation::{
    AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput,
    AVCaptureDeviceWasDisconnectedNotification, AVCaptureOutput, AVCaptureSession,
    AVCaptureSessionErrorKey, AVCaptureSessionRuntimeErrorNotification, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVError,
};
use objc2_core_media::{CMClock, CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetDimensions};
use objc2_foundation::{
    NSDictionary, NSError, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol,
    NSString,
};
use superiorteams_media_core::{
    frame::{FrameRotation, FrameTransform, VideoFrame},
    video_queue::{VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics},
};

use super::clock::{host_clock_now_ns, to_host_clock_time};
use super::core_video::frame_from_pixel_buffer_with_transform;
use super::usb::usb_camera_is_present;
use super::{camera_authorization_status, discover_camera_devices};

#[derive(Clone, Debug, PartialEq)]
pub struct MacCameraDeviceInfo {
    pub name: String,
    pub unique_id: String,
    pub connected: bool,
    pub in_use_by_another_application: bool,
    pub suspended: bool,
    pub external: bool,
    pub active_format: Option<MacCameraFormatInfo>,
    pub active_frame_rate_fps: Option<f64>,
    pub formats: Vec<MacCameraFormatInfo>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MacCameraFormatInfo {
    pub format_index: usize,
    pub width: u32,
    pub height: u32,
    pub media_subtype: u32,
    pub pixel_format_fourcc: String,
    pub frame_rate_ranges: Vec<MacCameraFrameRateRange>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MacCameraFrameRateRange {
    pub minimum_fps: f64,
    pub maximum_fps: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacCameraFormatRequest {
    pub width: u32,
    pub height: u32,
    pub media_subtype: u32,
    pub frame_rate_fps: Option<u32>,
}

pub fn discover_cameras() -> Result<Vec<MacCameraDeviceInfo>, MacCameraCaptureError> {
    discover_camera_devices()
        .map(|devices| {
            devices
                .into_iter()
                .filter(|device| {
                    let unique_id = unsafe { device.uniqueID().to_string() };
                    usb_camera_is_present(&unique_id).unwrap_or(true)
                })
                .map(|device| unsafe {
                    let active_frame_duration = device.activeVideoMinFrameDuration();
                    let active_frame_rate_fps = active_frame_duration.seconds();
                    MacCameraDeviceInfo {
                        name: device.localizedName().to_string(),
                        unique_id: device.uniqueID().to_string(),
                        connected: device.isConnected(),
                        in_use_by_another_application: device.isInUseByAnotherApplication(),
                        suspended: device.isSuspended(),
                        external: device.deviceType().to_string()
                            == objc2_av_foundation::AVCaptureDeviceTypeExternal.to_string(),
                        active_format: describe_active_camera_format(&device),
                        active_frame_rate_fps: (active_frame_rate_fps.is_finite()
                            && active_frame_rate_fps > 0.0)
                            .then(|| 1.0 / active_frame_rate_fps),
                        formats: describe_camera_formats(&device),
                    }
                })
                .collect()
        })
        .map_err(MacCameraCaptureError::CameraDiscovery)
}

pub(super) fn describe_camera_formats(device: &AVCaptureDevice) -> Vec<MacCameraFormatInfo> {
    let formats = unsafe { device.formats() };
    (0..formats.count())
        .filter_map(|format_index| {
            describe_camera_format(&formats.objectAtIndex(format_index), format_index)
        })
        .collect()
}

fn describe_active_camera_format(device: &AVCaptureDevice) -> Option<MacCameraFormatInfo> {
    let (formats, active) = unsafe { (device.formats(), device.activeFormat()) };
    let active = describe_camera_format(&active, usize::MAX)?;
    (0..formats.count()).find_map(|format_index| {
        let format = describe_camera_format(&formats.objectAtIndex(format_index), format_index)?;
        (format.width == active.width
            && format.height == active.height
            && format.media_subtype == active.media_subtype
            && format.frame_rate_ranges == active.frame_rate_ranges)
            .then_some(format)
    })
}

fn describe_camera_format(
    format: &objc2_av_foundation::AVCaptureDeviceFormat,
    format_index: usize,
) -> Option<MacCameraFormatInfo> {
    let description = unsafe { format.formatDescription() };
    let dimensions = unsafe { CMVideoFormatDescriptionGetDimensions(&description) };
    let (Ok(width), Ok(height)) = (
        u32::try_from(dimensions.width),
        u32::try_from(dimensions.height),
    ) else {
        return None;
    };
    if width == 0 || height == 0 {
        return None;
    }

    let media_subtype = unsafe { description.media_sub_type() };
    let native_ranges = unsafe { format.videoSupportedFrameRateRanges() };
    let mut frame_rate_ranges = Vec::with_capacity(native_ranges.count());
    for range_index in 0..native_ranges.count() {
        let range = native_ranges.objectAtIndex(range_index);
        let (minimum_fps, maximum_fps) = unsafe { (range.minFrameRate(), range.maxFrameRate()) };
        if minimum_fps.is_finite()
            && maximum_fps.is_finite()
            && minimum_fps > 0.0
            && maximum_fps >= minimum_fps
        {
            frame_rate_ranges.push(MacCameraFrameRateRange {
                minimum_fps,
                maximum_fps,
            });
        }
    }

    Some(MacCameraFormatInfo {
        format_index,
        width,
        height,
        media_subtype,
        pixel_format_fourcc: fourcc_string(media_subtype),
        frame_rate_ranges,
    })
}

fn fourcc_string(code: u32) -> String {
    let bytes = code.to_be_bytes();
    if bytes.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        format!("0x{code:08x}")
    }
}

pub fn request_camera_access() -> Result<Receiver<bool>, MacCameraCaptureError> {
    let status = camera_authorization_status().map_err(MacCameraCaptureError::CameraDiscovery)?;
    let (sender, receiver) = mpsc::sync_channel(1);
    match status {
        objc2_av_foundation::AVAuthorizationStatus::Authorized => {
            let _ = sender.send(true);
        }
        objc2_av_foundation::AVAuthorizationStatus::Denied
        | objc2_av_foundation::AVAuthorizationStatus::Restricted => {
            let _ = sender.send(false);
        }
        objc2_av_foundation::AVAuthorizationStatus::NotDetermined => {
            let Some(media_type) = (unsafe { objc2_av_foundation::AVMediaTypeVideo }) else {
                return Err(MacCameraCaptureError::CameraDiscovery(
                    "AVMediaTypeVideo constant is unavailable".into(),
                ));
            };
            let completion = RcBlock::new(move |granted: Bool| {
                let _ = sender.send(granted.as_bool());
            });

            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(
                    media_type,
                    &completion,
                )
            };
        }
        _ => {
            let _ = sender.send(false);
        }
    }
    Ok(receiver)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacCameraCaptureMetrics {
    pub frames_received: u64,
    pub frames_rejected: u64,
    /// Last Core Video four-character pixel format reported by AVFoundation.
    pub last_pixel_format_fourcc: Option<u32>,
    pub synchronization_clock_available: bool,
    /// Rotation and mirror applied by the AVFoundation data-output connection.
    pub frame_transform: Option<FrameTransform>,

    pub timestamp_fallbacks: u64,
    pub deferred_release_overflows: u64,
    pub queue: VideoFrameQueueMetrics,
}

pub struct MacCameraCapture {
    commands: Option<SyncSender<CameraCommand>>,
    worker: Option<JoinHandle<Result<(), MacCameraCaptureError>>>,
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    frame_transform: Option<FrameTransform>,
}

impl MacCameraCapture {
    /// Start AVFoundation's native default camera without building a full
    /// discovery list. This keeps the common preview path off the slower
    /// inventory/format-description path.
    pub fn start_default(queue_capacity: usize) -> Result<Self, MacCameraCaptureError> {
        Self::start_with_selector(
            CameraDeviceSelector::Default(CameraFormatSelection::DeviceDefault),
            queue_capacity,
        )
    }

    /// Start the default camera using a supported mode near 720p at the
    /// requested frame rate. Choosing a bounded camera mode keeps realtime
    /// call capture and preview from moving full 1080p frames through the
    /// renderer and encoder when the device offers a suitable 720p mode.
    pub fn start_default_at_frame_rate(
        queue_capacity: usize,
        frame_rate_fps: u32,
    ) -> Result<Self, MacCameraCaptureError> {
        Self::start_with_selector(
            CameraDeviceSelector::Default(CameraFormatSelection::PreferredFrameRate(
                frame_rate_fps,
            )),
            queue_capacity,
        )
    }

    /// Start AVFoundation capture for the enumerated camera index. This only
    /// uses permissions already granted in macOS System Settings; it does not
    /// trigger a permission prompt.
    pub fn start(
        device_index: usize,
        queue_capacity: usize,
    ) -> Result<Self, MacCameraCaptureError> {
        Self::start_with_selector(
            CameraDeviceSelector::Index(device_index, CameraFormatSelection::DeviceDefault),
            queue_capacity,
        )
    }

    /// Start capture using an exact native AVFoundation format. The request is
    /// matched by dimensions and media subtype; no fallback format is chosen.
    /// The camera's previous active format is restored when capture stops.
    pub fn start_with_format(
        device_index: usize,
        format: MacCameraFormatRequest,
        queue_capacity: usize,
    ) -> Result<Self, MacCameraCaptureError> {
        Self::start_with_selector(
            CameraDeviceSelector::Index(device_index, CameraFormatSelection::Exact(format)),
            queue_capacity,
        )
    }

    /// Start capture using the AVFoundation unique ID returned by
    /// [`discover_cameras`]. If the device disappeared after discovery, the
    /// start fails with `DeviceIdNotFound` instead of selecting another camera.
    pub fn start_with_unique_id(
        unique_id: impl Into<String>,
        queue_capacity: usize,
    ) -> Result<Self, MacCameraCaptureError> {
        let unique_id = unique_id.into();
        if unique_id.trim().is_empty() {
            return Err(MacCameraCaptureError::EmptyDeviceId);
        }
        Self::start_with_selector(
            CameraDeviceSelector::UniqueId(unique_id, CameraFormatSelection::DeviceDefault),
            queue_capacity,
        )
    }

    /// Start the selected camera using a supported mode near 720p at the
    /// requested frame rate, falling back to the device's native mode when
    /// no suitable format is advertised.
    pub fn start_with_unique_id_at_frame_rate(
        unique_id: impl Into<String>,
        queue_capacity: usize,
        frame_rate_fps: u32,
    ) -> Result<Self, MacCameraCaptureError> {
        let unique_id = unique_id.into();
        if unique_id.trim().is_empty() {
            return Err(MacCameraCaptureError::EmptyDeviceId);
        }
        Self::start_with_selector(
            CameraDeviceSelector::UniqueId(
                unique_id,
                CameraFormatSelection::PreferredFrameRate(frame_rate_fps),
            ),
            queue_capacity,
        )
    }

    /// Start capture with an exact native mode on the device selected by its
    /// AVFoundation unique ID. The previous active mode is restored on stop.
    pub fn start_with_unique_id_and_format(
        unique_id: impl Into<String>,
        format: MacCameraFormatRequest,
        queue_capacity: usize,
    ) -> Result<Self, MacCameraCaptureError> {
        let unique_id = unique_id.into();
        if unique_id.trim().is_empty() {
            return Err(MacCameraCaptureError::EmptyDeviceId);
        }
        Self::start_with_selector(
            CameraDeviceSelector::UniqueId(unique_id, CameraFormatSelection::Exact(format)),
            queue_capacity,
        )
    }

    fn start_with_selector(
        selector: CameraDeviceSelector,
        queue_capacity: usize,
    ) -> Result<Self, MacCameraCaptureError> {
        let frames = Arc::new(VideoFrameQueue::new(queue_capacity)?);
        let stats = Arc::new(CaptureStats::default());
        // A single bounded channel wakes the session worker for both stop
        // requests and deferred frame releases. Keep one extra slot for the
        // control message beyond the configured frame-queue capacity.
        let (command_tx, command_rx) = mpsc::sync_channel(frames.capacity().saturating_add(1));
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let worker_frames = Arc::clone(&frames);
        let worker_stats = Arc::clone(&stats);
        let release_tx = command_tx.clone();
        let worker = thread::Builder::new()
            .name("superiorteams-avfoundation-camera".into())
            .spawn(move || {
                run_camera_session(
                    selector,
                    worker_frames,
                    worker_stats,
                    release_tx,
                    command_rx,
                    ready_tx,
                )
            })
            .map_err(|error| MacCameraCaptureError::WorkerStart(error.to_string()))?;

        match ready_rx.recv() {
            Ok(Ok(frame_transform)) => Ok(Self {
                commands: Some(command_tx),
                worker: Some(worker),
                frames,
                stats,
                frame_transform,
            }),
            Ok(Err(error)) => {
                let _ = worker.join();
                Err(error)
            }
            Err(_) => match worker.join() {
                Ok(Err(error)) => Err(error),
                Ok(Ok(())) => Err(MacCameraCaptureError::WorkerDisconnected),
                Err(_) => Err(MacCameraCaptureError::WorkerPanicked),
            },
        }
    }

    pub fn try_next_frame(&self) -> Option<VideoFrame> {
        self.frames.try_pop()
    }

    pub fn metrics(&self) -> MacCameraCaptureMetrics {
        MacCameraCaptureMetrics {
            frames_received: self.stats.received.load(Ordering::Relaxed),
            frames_rejected: self.stats.rejected.load(Ordering::Relaxed),
            last_pixel_format_fourcc: match self
                .stats
                .last_pixel_format_fourcc
                .load(Ordering::Relaxed)
            {
                0 => None,
                value => Some(value),
            },
            synchronization_clock_available: self
                .stats
                .synchronization_clock_available
                .load(Ordering::Relaxed),
            frame_transform: self.frame_transform,
            timestamp_fallbacks: self.stats.timestamp_fallbacks.load(Ordering::Relaxed),
            deferred_release_overflows: self.stats.release_overflows.load(Ordering::Relaxed),
            queue: self.frames.metrics(),
        }
    }

    pub fn stop(&mut self) -> Result<(), MacCameraCaptureError> {
        if let Some(commands) = self.commands.take() {
            let _ = commands.send(CameraCommand::Stop);
        }
        if let Some(worker) = self.worker.take() {
            match worker.join() {
                Ok(result) => result,
                Err(_) => Err(MacCameraCaptureError::WorkerPanicked),
            }
        } else {
            Ok(())
        }
    }
}

impl Drop for MacCameraCapture {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Debug)]
pub enum MacCameraCaptureError {
    Queue(VideoFrameQueueError),
    CameraPermission(String),
    CameraDiscovery(String),
    UnsupportedCameraFormat {
        width: u32,
        height: u32,
        media_subtype: u32,
    },
    UnsupportedCameraFrameRate {
        width: u32,
        height: u32,
        media_subtype: u32,
        frame_rate_fps: u32,
    },
    CameraFormatConfiguration(String),
    CameraFormatRestore(String),
    NoCamera,
    DeviceIndexOutOfRange {
        requested: usize,
        count: usize,
    },
    EmptyDeviceId,
    DeviceIdNotFound(String),
    DeviceBusy(String),
    DeviceDisconnected(String),
    DeviceInput(String),
    SessionRejectedInput,
    SessionRejectedOutput,
    SessionDidNotStart,
    WorkerStart(String),
    WorkerDisconnected,
    WorkerPanicked,
}

impl fmt::Display for MacCameraCaptureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Queue(error) => write!(formatter, "invalid frame queue: {error}"),
            Self::CameraPermission(state) => write!(
                formatter,
                "camera access is not authorized (state: {state}); grant access in System Settings"
            ),
            Self::CameraDiscovery(error) => write!(formatter, "camera discovery failed: {error}"),
            Self::UnsupportedCameraFormat {
                width,
                height,
                media_subtype,
            } => write!(
                formatter,
                "camera does not advertise exact format {width}x{height} {}",
                fourcc_string(*media_subtype)
            ),
            Self::UnsupportedCameraFrameRate {
                width,
                height,
                media_subtype,
                frame_rate_fps,
            } => write!(
                formatter,
                "camera mode {width}x{height} {} does not support {frame_rate_fps} FPS",
                fourcc_string(*media_subtype)
            ),
            Self::CameraFormatConfiguration(error) => {
                write!(formatter, "could not select camera format: {error}")
            }
            Self::CameraFormatRestore(error) => {
                write!(
                    formatter,
                    "could not restore the previous camera format: {error}"
                )
            }
            Self::NoCamera => formatter.write_str("AVFoundation found no available camera"),
            Self::DeviceIndexOutOfRange { requested, count } => write!(
                formatter,
                "camera index {requested} is outside the available range (count: {count})"
            ),
            Self::EmptyDeviceId => formatter.write_str("camera unique ID must not be empty"),
            Self::DeviceIdNotFound(unique_id) => write!(
                formatter,
                "AVFoundation camera with unique ID {unique_id:?} is no longer available"
            ),
            Self::DeviceBusy(name) => write!(
                formatter,
                "camera {name:?} is in use by another application"
            ),
            Self::DeviceDisconnected(unique_id) => write!(
                formatter,
                "AVFoundation camera {unique_id:?} disconnected during capture"
            ),
            Self::DeviceInput(error) => write!(formatter, "could not open camera input: {error}"),
            Self::SessionRejectedInput => {
                formatter.write_str("AVCaptureSession rejected the selected camera input")
            }
            Self::SessionRejectedOutput => {
                formatter.write_str("AVCaptureSession rejected video data output")
            }
            Self::SessionDidNotStart => formatter.write_str("AVCaptureSession did not start"),
            Self::WorkerStart(error) => {
                write!(formatter, "could not start capture worker: {error}")
            }
            Self::WorkerDisconnected => formatter.write_str("camera worker stopped before startup"),
            Self::WorkerPanicked => formatter.write_str("camera worker panicked"),
        }
    }
}

impl std::error::Error for MacCameraCaptureError {}

impl From<VideoFrameQueueError> for MacCameraCaptureError {
    fn from(error: VideoFrameQueueError) -> Self {
        Self::Queue(error)
    }
}

#[derive(Default)]
struct CaptureStats {
    received: AtomicU64,
    rejected: AtomicU64,
    last_pixel_format_fourcc: AtomicU32,
    synchronization_clock_available: std::sync::atomic::AtomicBool,
    timestamp_fallbacks: AtomicU64,
    release_overflows: AtomicU64,
}

enum CameraCommand {
    Stop,
    ReleaseFrame(VideoFrame),
}

enum CameraFormatSelection {
    DeviceDefault,
    Exact(MacCameraFormatRequest),
    PreferredFrameRate(u32),
}

enum CameraDeviceSelector {
    Default(CameraFormatSelection),
    Index(usize, CameraFormatSelection),
    UniqueId(String, CameraFormatSelection),
}

fn run_camera_session(
    selector: CameraDeviceSelector,
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    release_tx: SyncSender<CameraCommand>,
    commands: Receiver<CameraCommand>,
    ready: SyncSender<Result<Option<FrameTransform>, MacCameraCaptureError>>,
) -> Result<(), MacCameraCaptureError> {
    let authorization =
        camera_authorization_status().map_err(MacCameraCaptureError::CameraDiscovery)?;
    if authorization != objc2_av_foundation::AVAuthorizationStatus::Authorized {
        let label = match authorization {
            objc2_av_foundation::AVAuthorizationStatus::NotDetermined => "not_determined",
            objc2_av_foundation::AVAuthorizationStatus::Restricted => "restricted",
            objc2_av_foundation::AVAuthorizationStatus::Denied => "denied",
            _ => "unknown",
        };
        let error = MacCameraCaptureError::CameraPermission(label.into());
        let _ = ready.send(Err(error));
        return Err(MacCameraCaptureError::CameraPermission(label.into()));
    }

    let (device, format_selection) = match selector {
        CameraDeviceSelector::Default(format_selection) => {
            let Some(media_type) = (unsafe { objc2_av_foundation::AVMediaTypeVideo }) else {
                let error = MacCameraCaptureError::CameraDiscovery(
                    "AVMediaTypeVideo constant is unavailable".into(),
                );
                let _ = ready.send(Err(error));
                return Err(MacCameraCaptureError::CameraDiscovery(
                    "AVMediaTypeVideo constant is unavailable".into(),
                ));
            };
            let device = unsafe { AVCaptureDevice::defaultDeviceWithMediaType(media_type) }
                .filter(|device| unsafe { device.isConnected() });
            let Some(device) = device else {
                let _ = ready.send(Err(MacCameraCaptureError::NoCamera));
                return Err(MacCameraCaptureError::NoCamera);
            };
            (device, format_selection)
        }
        CameraDeviceSelector::UniqueId(unique_id, format_selection) => {
            let identifier = NSString::from_str(&unique_id);
            let device = unsafe { AVCaptureDevice::deviceWithUniqueID(&identifier) }
                .filter(|device| unsafe { device.isConnected() });
            let Some(device) = device else {
                let error = MacCameraCaptureError::DeviceIdNotFound(unique_id.clone());
                let _ = ready.send(Err(error));
                return Err(MacCameraCaptureError::DeviceIdNotFound(unique_id));
            };
            (device, format_selection)
        }
        CameraDeviceSelector::Index(device_index, format_selection) => {
            let devices = match discover_camera_devices() {
                Ok(devices) => devices,
                Err(detail) => {
                    let message = detail.to_string();
                    let error = MacCameraCaptureError::CameraDiscovery(detail);
                    let _ = ready.send(Err(error));
                    return Err(MacCameraCaptureError::CameraDiscovery(message));
                }
            }
            .into_iter()
            .filter(|device| unsafe { device.isConnected() })
            .collect::<Vec<_>>();
            let count = devices.len();
            let Some(device) = devices.into_iter().nth(device_index) else {
                if count == 0 {
                    let _ = ready.send(Err(MacCameraCaptureError::NoCamera));
                    return Err(MacCameraCaptureError::NoCamera);
                } else {
                    let error = MacCameraCaptureError::DeviceIndexOutOfRange {
                        requested: device_index,
                        count,
                    };
                    let _ = ready.send(Err(error));
                    return Err(MacCameraCaptureError::DeviceIndexOutOfRange {
                        requested: device_index,
                        count,
                    });
                }
            };
            (device, format_selection)
        }
    };

    let format_request = match format_selection {
        CameraFormatSelection::DeviceDefault => None,
        CameraFormatSelection::Exact(format) => Some(format),
        CameraFormatSelection::PreferredFrameRate(frame_rate_fps) => {
            preferred_native_camera_format(&device, frame_rate_fps)
        }
    };

    let selected_format = format_request
        .map(|request| {
            let format = find_native_camera_format(&device, request).ok_or(
                MacCameraCaptureError::UnsupportedCameraFormat {
                    width: request.width,
                    height: request.height,
                    media_subtype: request.media_subtype,
                },
            )?;
            if let Some(frame_rate_fps) = request.frame_rate_fps {
                if frame_rate_fps == 0
                    || frame_rate_fps > i32::MAX as u32
                    || !native_camera_format_supports_fps(&format, frame_rate_fps)
                {
                    return Err(MacCameraCaptureError::UnsupportedCameraFrameRate {
                        width: request.width,
                        height: request.height,
                        media_subtype: request.media_subtype,
                        frame_rate_fps,
                    });
                }
            }
            Ok((format, request.frame_rate_fps))
        })
        .transpose()?;

    let (name, identity) = unsafe {
        (
            device.localizedName().to_string(),
            device.uniqueID().to_string(),
        )
    };
    let disconnected = Arc::new(AtomicBool::new(false));
    let disconnect_observation =
        CameraDisconnectionObservation::for_device(&device, Arc::clone(&disconnected));
    if camera_was_disconnected(&device, &disconnected) {
        let error = MacCameraCaptureError::DeviceDisconnected(identity.clone());
        let _ = ready.send(Err(error));
        return Err(MacCameraCaptureError::DeviceDisconnected(identity));
    }
    if unsafe { device.isInUseByAnotherApplication() } {
        let error = MacCameraCaptureError::DeviceBusy(name.clone());
        let _ = ready.send(Err(error));
        return Err(MacCameraCaptureError::DeviceBusy(name));
    }
    let input =
        unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) }.map_err(|error| {
            if unsafe { device.isInUseByAnotherApplication() } {
                MacCameraCaptureError::DeviceBusy(name.clone())
            } else {
                MacCameraCaptureError::DeviceInput(error.localizedDescription().to_string())
            }
        })?;
    let session = unsafe { AVCaptureSession::new() };
    let session_error_observation =
        CameraRuntimeErrorObservation::for_session(&session, Arc::clone(&disconnected));
    if !unsafe { session.canAddInput(&input) } {
        let error = MacCameraCaptureError::SessionRejectedInput;
        let _ = ready.send(Err(error));
        return Err(MacCameraCaptureError::SessionRejectedInput);
    }
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    // An empty settings dictionary asks AVFoundation for the device-native
    // output format instead of forcing a BGRA conversion.
    let video_settings: Retained<NSDictionary<NSString, objc2::runtime::AnyObject>> =
        NSDictionary::new();
    unsafe {
        output.setVideoSettings(Some(&video_settings));
        output.setAlwaysDiscardsLateVideoFrames(true);
    }
    if !unsafe { session.canAddOutput(&output) } {
        let error = MacCameraCaptureError::SessionRejectedOutput;
        let _ = ready.send(Err(error));
        return Err(MacCameraCaptureError::SessionRejectedOutput);
    }

    unsafe {
        session.beginConfiguration();
        session.addInput(&input);
        session.addOutput(&output);
    }
    let mut format_lease = if let Some((format, frame_rate_fps)) = selected_format {
        match ActiveCameraFormatLease::apply(device.clone(), &format, frame_rate_fps) {
            Ok(lease) => Some(lease),
            Err(error) => {
                unsafe { session.commitConfiguration() };
                let message = match error {
                    MacCameraCaptureError::CameraFormatConfiguration(message) => message,
                    other => other.to_string(),
                };
                let _ = ready.send(Err(MacCameraCaptureError::CameraFormatConfiguration(
                    message.clone(),
                )));
                return Err(MacCameraCaptureError::CameraFormatConfiguration(message));
            }
        }
    } else {
        None
    };
    unsafe { session.commitConfiguration() };
    let frame_transform = camera_video_connection_transform(&output);
    let sync_clock_slot = Arc::new(std::sync::OnceLock::<Retained<CMClock>>::new());
    let delegate = CameraFrameDelegate::new(CameraFrameDelegateIvars {
        frames,
        stats: Arc::clone(&stats),
        release_frames: release_tx,
        sequence: AtomicU64::new(0),
        camera_name: name,
        device_identity: identity.clone(),
        synchronization_clock: Arc::clone(&sync_clock_slot),
        frame_transform,
    });
    let callback_queue = DispatchQueue::new(
        "com.superiorteams.media.avfoundation.video-output",
        DispatchQueueAttr::SERIAL,
    );
    let protocol_delegate: &ProtocolObject<dyn AVCaptureVideoDataOutputSampleBufferDelegate> =
        ProtocolObject::from_ref(&*delegate);
    // Attach the sample-buffer delegate BEFORE `startRunning()` so AVFoundation
    // delivers the very first sensor frame immediately without dropping initial
    // frames or reconfiguring the live capture graph.
    unsafe {
        output.setSampleBufferDelegate_queue(Some(protocol_delegate), Some(&callback_queue));
    }

    let cleanup_delegate = |output: &AVCaptureVideoDataOutput,
                            callback_queue: &DispatchQueue,
                            commands: &Receiver<CameraCommand>| {
        unsafe {
            output.setSampleBufferDelegate_queue(None, None);
        }
        callback_queue.exec_sync(|| {});
        drain_camera_release_frames(commands);
    };

    if format_lease.is_some() && inject_session_start_failure_after_format_lease() {
        cleanup_delegate(&output, &callback_queue, &commands);
        drop(delegate);
        drop(callback_queue);
        if let Some(lease) = format_lease.as_mut() {
            lease.restore()?;
        }
        let _ = ready.send(Err(MacCameraCaptureError::SessionDidNotStart));
        return Err(MacCameraCaptureError::SessionDidNotStart);
    }
    unsafe { session.startRunning() };
    if !unsafe { session.isRunning() } {
        unsafe { session.stopRunning() };
        cleanup_delegate(&output, &callback_queue, &commands);
        drop(delegate);
        drop(callback_queue);
        if let Some(lease) = format_lease.as_mut() {
            lease.restore()?;
        }
        if camera_was_disconnected(&device, &disconnected) {
            let _ = ready.send(Err(MacCameraCaptureError::DeviceDisconnected(
                identity.clone(),
            )));
            return Err(MacCameraCaptureError::DeviceDisconnected(identity));
        } else {
            let _ = ready.send(Err(MacCameraCaptureError::SessionDidNotStart));
            return Err(MacCameraCaptureError::SessionDidNotStart);
        }
    }
    if let Some(lease) = format_lease.as_mut() {
        lease.release_configuration_lock();
    }
    if camera_was_disconnected(&device, &disconnected) {
        unsafe {
            session.stopRunning();
        }
        cleanup_delegate(&output, &callback_queue, &commands);
        drop(delegate);
        drop(callback_queue);
        if let Some(lease) = format_lease.as_mut() {
            lease.restore()?;
        }
        let error = MacCameraCaptureError::DeviceDisconnected(identity.clone());
        let _ = ready.send(Err(error));
        return Err(MacCameraCaptureError::DeviceDisconnected(identity));
    }
    // AVCaptureOutput timestamps use this session clock. Query it after the
    // session starts; some devices publish it only once the capture graph is
    // active. Normalize its PTS to Core Media's host clock for CoreAudio sync.
    let synchronization_clock = unsafe { session.synchronizationClock() };
    stats
        .synchronization_clock_available
        .store(synchronization_clock.is_some(), Ordering::Relaxed);
    if let Some(clock) = synchronization_clock {
        let _ = sync_clock_slot.set(clock);
    }
    if ready.send(Ok(frame_transform)).is_err() {
        unsafe {
            session.stopRunning();
        }
        cleanup_delegate(&output, &callback_queue, &commands);
        drop(delegate);
        drop(callback_queue);
        if let Some(lease) = format_lease.as_mut() {
            lease.restore()?;
        }
        return Ok(());
    }

    let mut termination_error = None;
    let mut last_frame_count = stats.received.load(Ordering::Relaxed);
    let mut last_frame_at = std::time::Instant::now();
    let mut last_usb_presence_check = std::time::Instant::now();
    loop {
        let stop_requested = match commands.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(CameraCommand::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => true,
            Ok(CameraCommand::ReleaseFrame(frame)) => {
                drop(frame);
                false
            }
            Err(mpsc::RecvTimeoutError::Timeout) => false,
        };

        let frame_count = stats.received.load(Ordering::Relaxed);
        if frame_count != last_frame_count {
            last_frame_count = frame_count;
            last_frame_at = std::time::Instant::now();
        }

        let avfoundation_reports_disconnect = camera_was_disconnected(&device, &disconnected);
        let usb_registry_reports_disconnect = if stop_requested {
            usb_camera_is_present(&identity) == Some(false)
        } else if last_frame_at.elapsed() >= std::time::Duration::from_secs(2)
            && last_usb_presence_check.elapsed() >= std::time::Duration::from_secs(1)
        {
            last_usb_presence_check = std::time::Instant::now();
            usb_camera_is_present(&identity) == Some(false)
        } else {
            false
        };

        if avfoundation_reports_disconnect || usb_registry_reports_disconnect {
            termination_error = Some(MacCameraCaptureError::DeviceDisconnected(identity.clone()));
            break;
        }
        if stop_requested {
            break;
        }
    }
    unsafe {
        session.stopRunning();
        output.setSampleBufferDelegate_queue(None, None);
    }
    // The callback queue is serial. A synchronous no-op waits until any
    // already enqueued delegate call has returned before the delegate drops.
    callback_queue.exec_sync(|| {});
    drop(delegate);
    drop(callback_queue);
    drain_camera_release_frames(&commands);
    // Some USB devices keep reporting `isConnected` while their active
    // AVCaptureSession still owns the input. Recheck after stopping the graph
    // and refreshing AVFoundation's device inventory so unplug events are not
    // lost just because the session had not released the device yet.
    let missing_from_inventory = discover_camera_devices()
        .map(|devices| {
            !devices
                .iter()
                .any(|candidate| unsafe { candidate.uniqueID().to_string() } == identity)
        })
        .unwrap_or(false);
    let missing_from_usb_registry = usb_camera_is_present(&identity) == Some(false);
    if termination_error.is_none()
        && (camera_was_disconnected(&device, &disconnected)
            || missing_from_inventory
            || missing_from_usb_registry)
    {
        termination_error = Some(MacCameraCaptureError::DeviceDisconnected(identity.clone()));
    }
    drop(disconnect_observation);
    drop(session_error_observation);
    if let Some(lease) = format_lease.as_mut() {
        lease.restore()?;
    }
    termination_error.map_or(Ok(()), Err)
}

fn inject_session_start_failure_after_format_lease() -> bool {
    #[cfg(feature = "test-fault-injection")]
    {
        return std::env::var_os("SUPERIORTEAMS_TEST_CAMERA_FAIL_AFTER_FORMAT_LEASE").is_some();
    }
    #[cfg(not(feature = "test-fault-injection"))]
    {
        false
    }
}

fn drain_camera_release_frames(commands: &Receiver<CameraCommand>) {
    while let Ok(command) = commands.try_recv() {
        if let CameraCommand::ReleaseFrame(frame) = command {
            drop(frame);
        }
    }
}

fn camera_was_disconnected(device: &AVCaptureDevice, notification: &AtomicBool) -> bool {
    notification.load(Ordering::Acquire) || !unsafe { device.isConnected() }
}

struct CameraDisconnectionObservation {
    center: Retained<NSNotificationCenter>,
    token: Retained<objc2::runtime::ProtocolObject<dyn NSObjectProtocol>>,
}

impl CameraDisconnectionObservation {
    fn for_device(device: &AVCaptureDevice, disconnected: Arc<AtomicBool>) -> Self {
        let center = NSNotificationCenter::defaultCenter();
        let expected_unique_id: Arc<str> = unsafe { device.uniqueID().to_string() }.into();
        let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
            // AVFoundation may post a different wrapper instance for the
            // disconnected notification. Match its stable unique ID instead
            // of filtering NSNotificationCenter by Objective-C object pointer.
            let Some(object) = (unsafe { _notification.as_ref() }).object() else {
                return;
            };
            let Ok(disconnected_device) = object.downcast::<AVCaptureDevice>() else {
                return;
            };
            let unique_id = unsafe { disconnected_device.uniqueID().to_string() };
            if unique_id == expected_unique_id.as_ref() {
                disconnected.store(true, Ordering::Release);
            }
        });
        // SAFETY: AVFoundation posts this notification with the device as its
        // object. The callback is thread-safe and only flips an atomic flag;
        // it performs no AVFoundation calls or blocking work.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(AVCaptureDeviceWasDisconnectedNotification),
                None,
                None,
                &block,
            )
        };
        Self { center, token }
    }
}

impl Drop for CameraDisconnectionObservation {
    fn drop(&mut self) {
        let observer: Retained<objc2::runtime::AnyObject> = self.token.clone().into();
        // SAFETY: `token` is the observer returned by this center and is still
        // retained for the full registration lifetime.
        unsafe { self.center.removeObserver(&observer) };
    }
}

struct CameraRuntimeErrorObservation {
    center: Retained<NSNotificationCenter>,
    token: Retained<objc2::runtime::ProtocolObject<dyn NSObjectProtocol>>,
}

impl CameraRuntimeErrorObservation {
    fn for_session(session: &AVCaptureSession, disconnected: Arc<AtomicBool>) -> Self {
        let center = NSNotificationCenter::defaultCenter();
        let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
            let Some(user_info) = (unsafe { notification.as_ref() }).userInfo() else {
                return;
            };
            // AVCaptureSession documents this entry as an NSError.
            let user_info: &NSDictionary<NSString, objc2::runtime::AnyObject> =
                unsafe { user_info.cast_unchecked() };
            let Some(error) = (unsafe { user_info.objectForKey(AVCaptureSessionErrorKey) }) else {
                return;
            };
            let Ok(error) = error.downcast::<NSError>() else {
                return;
            };
            if error.code() == AVError::DeviceWasDisconnected.0
                || error.code() == AVError::DeviceNotConnected.0
            {
                disconnected.store(true, Ordering::Release);
            }
        });
        // SAFETY: the notification object is this AVCaptureSession instance;
        // the callback only reads its documented NSError payload and sets an
        // atomic flag for the capture worker.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(AVCaptureSessionRuntimeErrorNotification),
                Some(session),
                None,
                &block,
            )
        };
        Self { center, token }
    }
}

impl Drop for CameraRuntimeErrorObservation {
    fn drop(&mut self) {
        let observer: Retained<objc2::runtime::AnyObject> = self.token.clone().into();
        // SAFETY: `token` is the observer returned by this center and is still
        // retained for the full registration lifetime.
        unsafe { self.center.removeObserver(&observer) };
    }
}

fn find_native_camera_format(
    device: &AVCaptureDevice,
    request: MacCameraFormatRequest,
) -> Option<Retained<objc2_av_foundation::AVCaptureDeviceFormat>> {
    // SAFETY: This reads the device's advertised format list and descriptions.
    let formats = unsafe { device.formats() };
    (0..formats.count()).find_map(|index| {
        let format = formats.objectAtIndex(index);
        let description = unsafe { format.formatDescription() };
        let dimensions = unsafe { CMVideoFormatDescriptionGetDimensions(&description) };
        let media_subtype = unsafe { description.media_sub_type() };
        (u32::try_from(dimensions.width).ok() == Some(request.width)
            && u32::try_from(dimensions.height).ok() == Some(request.height)
            && media_subtype == request.media_subtype)
            .then_some(format)
    })
}

fn preferred_native_camera_format(
    device: &AVCaptureDevice,
    frame_rate_fps: u32,
) -> Option<MacCameraFormatRequest> {
    if frame_rate_fps == 0 {
        return None;
    }
    let formats = unsafe { device.formats() };
    let mut candidates = Vec::new();
    for index in 0..formats.count() {
        let format = formats.objectAtIndex(index);
        if !native_camera_format_supports_fps(&format, frame_rate_fps) {
            continue;
        }
        let description = unsafe { format.formatDescription() };
        let dimensions = unsafe { CMVideoFormatDescriptionGetDimensions(&description) };
        let (Ok(width), Ok(height)) = (
            u32::try_from(dimensions.width),
            u32::try_from(dimensions.height),
        ) else {
            continue;
        };
        if width == 0 || height == 0 {
            continue;
        }
        candidates.push(MacCameraFormatRequest {
            width,
            height,
            media_subtype: unsafe { description.media_sub_type() },
            frame_rate_fps: Some(frame_rate_fps),
        });
    }

    const TARGET_PIXELS: u64 = 1280 * 720;
    let pixel_count =
        |format: &MacCameraFormatRequest| u64::from(format.width) * u64::from(format.height);
    candidates
        .iter()
        .find(|format| format.width == 1280 && format.height == 720)
        .or_else(|| {
            candidates
                .iter()
                .filter(|format| {
                    pixel_count(format) <= TARGET_PIXELS
                        && format.width >= 960
                        && format.height >= 540
                })
                .max_by_key(|format| pixel_count(format))
        })
        .or_else(|| candidates.iter().min_by_key(|format| pixel_count(format)))
        .copied()
}

fn native_camera_format_supports_fps(
    format: &objc2_av_foundation::AVCaptureDeviceFormat,
    frame_rate_fps: u32,
) -> bool {
    let ranges = unsafe { format.videoSupportedFrameRateRanges() };
    (0..ranges.count()).any(|index| {
        let range = ranges.objectAtIndex(index);
        let (minimum, maximum) = unsafe { (range.minFrameRate(), range.maxFrameRate()) };
        f64::from(frame_rate_fps) >= minimum && f64::from(frame_rate_fps) <= maximum
    })
}

struct ActiveCameraFormatLease {
    device: Retained<AVCaptureDevice>,
    previous: Retained<objc2_av_foundation::AVCaptureDeviceFormat>,
    previous_min_frame_duration: CMTime,
    previous_max_frame_duration: CMTime,
    locked: bool,
    restored: bool,
}

impl ActiveCameraFormatLease {
    fn apply(
        device: Retained<AVCaptureDevice>,
        selected: &objc2_av_foundation::AVCaptureDeviceFormat,
        frame_rate_fps: Option<u32>,
    ) -> Result<Self, MacCameraCaptureError> {
        unsafe { device.lockForConfiguration() }.map_err(|error| {
            MacCameraCaptureError::CameraFormatConfiguration(
                error.localizedDescription().to_string(),
            )
        })?;
        let (previous, previous_min_frame_duration, previous_max_frame_duration) = unsafe {
            (
                device.activeFormat(),
                device.activeVideoMinFrameDuration(),
                device.activeVideoMaxFrameDuration(),
            )
        };
        let lease = Self {
            device,
            previous,
            previous_min_frame_duration,
            previous_max_frame_duration,
            locked: true,
            restored: false,
        };
        unsafe {
            lease.device.setActiveFormat(selected);
            if let Some(frame_rate_fps) = frame_rate_fps {
                let duration = CMTime::new(1, frame_rate_fps as i32);
                lease.device.setActiveVideoMinFrameDuration(duration);
                lease.device.setActiveVideoMaxFrameDuration(duration);
            }
        }
        Ok(lease)
    }

    fn release_configuration_lock(&mut self) {
        if self.locked {
            unsafe { self.device.unlockForConfiguration() };
            self.locked = false;
        }
    }

    fn restore(&mut self) -> Result<(), MacCameraCaptureError> {
        if self.restored {
            return Ok(());
        }
        if !unsafe { self.device.isConnected() } {
            self.release_configuration_lock();
            self.restored = true;
            return Ok(());
        }
        if !self.locked {
            unsafe { self.device.lockForConfiguration() }.map_err(|error| {
                MacCameraCaptureError::CameraFormatRestore(error.localizedDescription().to_string())
            })?;
            self.locked = true;
        }
        unsafe {
            self.device.setActiveFormat(&self.previous);
            self.device
                .setActiveVideoMinFrameDuration(self.previous_min_frame_duration);
            self.device
                .setActiveVideoMaxFrameDuration(self.previous_max_frame_duration);
            self.device.unlockForConfiguration();
        }
        self.locked = false;
        self.restored = true;
        Ok(())
    }
}

impl Drop for ActiveCameraFormatLease {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

/// Pin AVFoundation's video-data output to native sensor orientation and
/// unmirrored pixels before the session starts. This transform is attached to
/// each retained Core Video frame so consumers never infer selfie semantics.
fn camera_video_connection_transform(output: &AVCaptureVideoDataOutput) -> Option<FrameTransform> {
    let connection = unsafe { output.connections() }.firstObject()?;
    unsafe {
        if !connection.isVideoRotationAngleSupported(0.0) {
            return None;
        }
        connection.setVideoRotationAngle(0.0);

        if connection.isVideoMirroringSupported() {
            connection.setAutomaticallyAdjustsVideoMirroring(false);
            connection.setVideoMirrored(false);
        }

        let rotation = match connection.videoRotationAngle() {
            0.0 => FrameRotation::Degrees0,
            90.0 => FrameRotation::Degrees90,
            180.0 => FrameRotation::Degrees180,
            270.0 => FrameRotation::Degrees270,
            _ => return None,
        };
        Some(FrameTransform {
            rotation,
            mirrored: connection.isVideoMirrored(),
        })
    }
}

struct CameraFrameDelegateIvars {
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    release_frames: SyncSender<CameraCommand>,
    sequence: AtomicU64,
    camera_name: String,
    device_identity: String,
    synchronization_clock: Arc<std::sync::OnceLock<Retained<CMClock>>>,
    frame_transform: Option<FrameTransform>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[ivars = CameraFrameDelegateIvars]
    struct CameraFrameDelegate;

    unsafe impl NSObjectProtocol for CameraFrameDelegate {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for CameraFrameDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        unsafe fn capture_output_did_output_sample_buffer_from_connection(
            &self,
            _output: &AVCaptureOutput,
            sample_buffer: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            self.ivars().stats.received.fetch_add(1, Ordering::Relaxed);
            let Some(pixel_buffer) = (unsafe { sample_buffer.image_buffer() }) else {
                self.ivars().stats.rejected.fetch_add(1, Ordering::Relaxed);
                return;
            };
            self.ivars().stats.last_pixel_format_fourcc.store(
                objc2_core_video::CVPixelBufferGetPixelFormatType(&pixel_buffer),
                Ordering::Relaxed,
            );
            let source_timestamp = unsafe { sample_buffer.presentation_time_stamp() };
            let presentation_time = self
                .ivars()
                .synchronization_clock
                .get()
                .and_then(|clock| to_host_clock_time(source_timestamp, clock));
            let Some(arrival_time_ns) = host_clock_now_ns() else {
                self.ivars().stats.rejected.fetch_add(1, Ordering::Relaxed);
                return;
            };
            if presentation_time.is_none() {
                self.ivars()
                    .stats
                    .timestamp_fallbacks
                    .fetch_add(1, Ordering::Relaxed);
            }
            // SAFETY: kCMTimeInvalid is an immutable Core Media constant. The
            // frame helper uses `arrival_time_ns`, which is already host-clock
            // time, when a source timestamp could not be normalized.
            let invalid_timestamp = unsafe { objc2_core_media::kCMTimeInvalid };
            let presentation_time = presentation_time.unwrap_or(invalid_timestamp);
            let result = frame_from_pixel_buffer_with_transform(
                pixel_buffer,
                &self.ivars().camera_name,
                &self.ivars().device_identity,
                self.ivars()
                    .sequence
                    .fetch_add(1, Ordering::Relaxed)
                    .saturating_add(1),
                presentation_time,
                u128::from(arrival_time_ns),
                self.ivars().frame_transform,
            );
            let Ok((frame, resource)) = result else {
                self.ivars().stats.rejected.fetch_add(1, Ordering::Relaxed);
                return;
            };
            let frame = match VideoFrame::from_native(frame, resource) {
                Ok(frame) => frame,
                Err(_) => {
                    self.ivars().stats.rejected.fetch_add(1, Ordering::Relaxed);
                    return;
                }
            };
            if let Some(evicted) = self.ivars().frames.push_latest(frame) {
                match self
                    .ivars()
                    .release_frames
                    .try_send(CameraCommand::ReleaseFrame(evicted))
                {
                    Ok(()) => {}
                    Err(TrySendError::Full(command) | TrySendError::Disconnected(command)) => {
                        self.ivars()
                            .stats
                            .release_overflows
                            .fetch_add(1, Ordering::Relaxed);
                        if let CameraCommand::ReleaseFrame(frame) = command {
                            drop(frame);
                        }
                    }
                }
            }
        }
    }
);

impl CameraFrameDelegate {
    fn new(ivars: CameraFrameDelegateIvars) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ivars);
        // SAFETY: NSObject's init method is valid for this NSObject subclass.
        unsafe { msg_send![super(this), init] }
    }
}
