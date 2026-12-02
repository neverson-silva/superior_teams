use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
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
    AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureOutput, AVCaptureSession,
    AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate,
};
use objc2_core_media::{CMClock, CMSampleBuffer, CMVideoFormatDescriptionGetDimensions};
use objc2_foundation::{NSDictionary, NSObject, NSObjectProtocol, NSString};
use superiorteams_media_core::{
    frame::VideoFrame,
    video_queue::{VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics},
};

use super::clock::{host_clock_now_ns, to_host_clock_time};
use super::core_video::frame_from_pixel_buffer;
use super::{camera_authorization_status, discover_camera_devices};

/// Read-only identity returned by AVFoundation camera discovery.
#[derive(Clone, Debug, PartialEq)]
pub struct MacCameraDeviceInfo {
    pub name: String,
    pub unique_id: String,
    pub active_format: Option<MacCameraFormatInfo>,
    pub formats: Vec<MacCameraFormatInfo>,
}

/// A native AVFoundation camera format advertised by a discovered device.
/// `format_index` is only meaningful for this inventory snapshot; it is not a
/// persistent identifier and is never used to select a capture mode.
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

/// Exact AVFoundation input mode to request for one capture session.
/// `media_subtype` is the numeric Core Media FOURCC (for example `420v`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacCameraFormatRequest {
    pub width: u32,
    pub height: u32,
    pub media_subtype: u32,
}

/// Enumerate cameras without requesting permission or starting a capture session.
pub fn discover_cameras() -> Result<Vec<MacCameraDeviceInfo>, MacCameraCaptureError> {
    discover_camera_devices()
        .map(|devices| {
            devices
                .into_iter()
                .map(|device| unsafe {
                    MacCameraDeviceInfo {
                        name: device.localizedName().to_string(),
                        unique_id: device.uniqueID().to_string(),
                        active_format: describe_active_camera_format(&device),
                        formats: describe_camera_formats(&device),
                    }
                })
                .collect()
        })
        .map_err(MacCameraCaptureError::CameraDiscovery)
}

pub(super) fn describe_camera_formats(device: &AVCaptureDevice) -> Vec<MacCameraFormatInfo> {
    // SAFETY: AVFoundation returns immutable descriptions of formats supported
    // by this discovered device; this does not change activeFormat or start a
    // capture session.
    let formats = unsafe { device.formats() };
    (0..formats.count())
        .filter_map(|format_index| {
            describe_camera_format(&formats.objectAtIndex(format_index), format_index)
        })
        .collect()
}

fn describe_active_camera_format(device: &AVCaptureDevice) -> Option<MacCameraFormatInfo> {
    // SAFETY: These are read-only AVFoundation properties. AVFoundation may
    // return a different Objective-C wrapper for the active format than the
    // one returned by `formats()`, so correlate by the immutable descriptors.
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
    // SAFETY: Each item came from the device's supported video formats.
    let description = unsafe { format.formatDescription() };
    // SAFETY: This is a video description supplied by AVFoundation for the
    // selected camera format.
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

    // SAFETY: The format description and frame-rate objects are owned by
    // AVFoundation and remain retained while their values are read.
    let media_subtype = unsafe { description.media_sub_type() };
    let native_ranges = unsafe { format.videoSupportedFrameRateRanges() };
    let mut frame_rate_ranges = Vec::with_capacity(native_ranges.count());
    for range_index in 0..native_ranges.count() {
        let range = native_ranges.objectAtIndex(range_index);
        // SAFETY: This retained AVFrameRateRange is immutable.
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

/// Request macOS camera authorization without blocking the calling thread.
/// The receiver resolves immediately for an existing decision or when the
/// system completes its permission prompt.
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
            // SAFETY: AVMediaTypeVideo is an immutable AVFoundation constant.
            let Some(media_type) = (unsafe { objc2_av_foundation::AVMediaTypeVideo }) else {
                return Err(MacCameraCaptureError::CameraDiscovery(
                    "AVMediaTypeVideo constant is unavailable".into(),
                ));
            };
            let completion = RcBlock::new(move |granted: Bool| {
                let _ = sender.send(granted.as_bool());
            });
            // SAFETY: AVFoundation may invoke this on an arbitrary dispatch
            // queue. The block only sends through a thread-safe channel.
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
    pub synchronization_clock_available: bool,
    /// Frames whose native timestamp was invalid or could not be converted
    /// to the host clock and therefore used host-clock arrival time.
    pub timestamp_fallbacks: u64,
    pub deferred_release_overflows: u64,
    pub queue: VideoFrameQueueMetrics,
}

pub struct MacCameraCapture {
    commands: Option<SyncSender<CameraCommand>>,
    worker: Option<JoinHandle<Result<(), MacCameraCaptureError>>>,
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
}

impl MacCameraCapture {
    /// Start AVFoundation capture for the enumerated camera index. This only
    /// uses permissions already granted in macOS System Settings; it does not
    /// trigger a permission prompt.
    pub fn start(
        device_index: usize,
        queue_capacity: usize,
    ) -> Result<Self, MacCameraCaptureError> {
        Self::start_with_selector(
            CameraDeviceSelector::Index(device_index, None),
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
            CameraDeviceSelector::Index(device_index, Some(format)),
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
            CameraDeviceSelector::UniqueId(unique_id, None),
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
            CameraDeviceSelector::UniqueId(unique_id, Some(format)),
            queue_capacity,
        )
    }

    fn start_with_selector(
        selector: CameraDeviceSelector,
        queue_capacity: usize,
    ) -> Result<Self, MacCameraCaptureError> {
        let frames = Arc::new(VideoFrameQueue::new(queue_capacity)?);
        let stats = Arc::new(CaptureStats::default());
        let (command_tx, command_rx) = mpsc::sync_channel(1);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(frames.capacity());
        let worker_frames = Arc::clone(&frames);
        let worker_stats = Arc::clone(&stats);
        let worker = thread::Builder::new()
            .name("superiorteams-avfoundation-camera".into())
            .spawn(move || {
                run_camera_session(
                    selector,
                    worker_frames,
                    worker_stats,
                    release_tx,
                    release_rx,
                    command_rx,
                    ready_tx,
                )
            })
            .map_err(|error| MacCameraCaptureError::WorkerStart(error.to_string()))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                commands: Some(command_tx),
                worker: Some(worker),
                frames,
                stats,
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
            synchronization_clock_available: self
                .stats
                .synchronization_clock_available
                .load(Ordering::Relaxed),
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
    CameraFormatConfiguration(String),
    CameraFormatRestore(String),
    NoCamera,
    DeviceIndexOutOfRange {
        requested: usize,
        count: usize,
    },
    EmptyDeviceId,
    DeviceIdNotFound(String),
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
    synchronization_clock_available: std::sync::atomic::AtomicBool,
    timestamp_fallbacks: AtomicU64,
    release_overflows: AtomicU64,
}

enum CameraCommand {
    Stop,
}

enum CameraDeviceSelector {
    Index(usize, Option<MacCameraFormatRequest>),
    UniqueId(String, Option<MacCameraFormatRequest>),
}

fn run_camera_session(
    selector: CameraDeviceSelector,
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    release_tx: SyncSender<VideoFrame>,
    release_rx: Receiver<VideoFrame>,
    commands: Receiver<CameraCommand>,
    ready: SyncSender<Result<(), MacCameraCaptureError>>,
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

    let devices = discover_camera_devices().map_err(MacCameraCaptureError::CameraDiscovery)?;
    if devices.is_empty() {
        let error = MacCameraCaptureError::NoCamera;
        let _ = ready.send(Err(error));
        return Err(MacCameraCaptureError::NoCamera);
    }
    let count = devices.len();
    let (device_index, format_request) = match selector {
        CameraDeviceSelector::Index(device_index, format) => (device_index, format),
        CameraDeviceSelector::UniqueId(unique_id, format) => {
            let found = devices
                .iter()
                .position(|device| unsafe { device.uniqueID().to_string() == unique_id });
            match found {
                Some(index) => (index, format),
                None => {
                    let _ = ready.send(Err(MacCameraCaptureError::DeviceIdNotFound(
                        unique_id.clone(),
                    )));
                    return Err(MacCameraCaptureError::DeviceIdNotFound(unique_id));
                }
            }
        }
    };
    let Some(device) = devices.into_iter().nth(device_index) else {
        let _ = ready.send(Err(MacCameraCaptureError::DeviceIndexOutOfRange {
            requested: device_index,
            count,
        }));
        return Err(MacCameraCaptureError::DeviceIndexOutOfRange {
            requested: device_index,
            count,
        });
    };

    let selected_format = format_request
        .map(|request| {
            find_native_camera_format(&device, request).ok_or(
                MacCameraCaptureError::UnsupportedCameraFormat {
                    width: request.width,
                    height: request.height,
                    media_subtype: request.media_subtype,
                },
            )
        })
        .transpose()?;

    let (name, identity) = unsafe {
        (
            device.localizedName().to_string(),
            device.uniqueID().to_string(),
        )
    };
    let input =
        unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) }.map_err(|error| {
            MacCameraCaptureError::DeviceInput(error.localizedDescription().to_string())
        })?;
    let session = unsafe { AVCaptureSession::new() };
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
    let mut format_lease = if let Some(format) = selected_format {
        match ActiveCameraFormatLease::apply(device.clone(), &format) {
            Ok(lease) => Some(lease),
            Err(error) => {
                unsafe { session.commitConfiguration() };
                while let Ok(frame) = release_rx.try_recv() {
                    drop(frame);
                }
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
    unsafe {
        session.commitConfiguration();
        session.startRunning();
    }
    if !unsafe { session.isRunning() } {
        unsafe { session.stopRunning() };
        while let Ok(frame) = release_rx.try_recv() {
            drop(frame);
        }
        if let Some(lease) = format_lease.as_mut() {
            lease.restore()?;
        }
        let _ = ready.send(Err(MacCameraCaptureError::SessionDidNotStart));
        return Err(MacCameraCaptureError::SessionDidNotStart);
    }
    // AVCaptureOutput timestamps use this session clock. Query it after the
    // session starts; some devices publish it only once the capture graph is
    // active. Normalize its PTS to Core Media's host clock for CoreAudio sync.
    let synchronization_clock = unsafe { session.synchronizationClock() };
    stats
        .synchronization_clock_available
        .store(synchronization_clock.is_some(), Ordering::Relaxed);
    let delegate = CameraFrameDelegate::new(CameraFrameDelegateIvars {
        frames,
        stats,
        release_frames: release_tx,
        sequence: AtomicU64::new(0),
        camera_name: name,
        device_identity: identity,
        synchronization_clock,
    });
    let callback_queue = DispatchQueue::new(
        "com.superiorteams.media.avfoundation.video-output",
        DispatchQueueAttr::SERIAL,
    );
    let protocol_delegate: &ProtocolObject<dyn AVCaptureVideoDataOutputSampleBufferDelegate> =
        ProtocolObject::from_ref(&*delegate);
    unsafe {
        output.setSampleBufferDelegate_queue(Some(protocol_delegate), Some(&callback_queue));
    }
    if ready.send(Ok(())).is_err() {
        unsafe {
            session.stopRunning();
            output.setSampleBufferDelegate_queue(None, None);
        }
        callback_queue.exec_sync(|| {});
        drop(delegate);
        drop(callback_queue);
        while let Ok(frame) = release_rx.try_recv() {
            drop(frame);
        }
        if let Some(lease) = format_lease.as_mut() {
            lease.restore()?;
        }
        return Ok(());
    }

    loop {
        while let Ok(frame) = release_rx.try_recv() {
            drop(frame);
        }
        match commands.recv_timeout(std::time::Duration::from_millis(5)) {
            Ok(CameraCommand::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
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
    while let Ok(frame) = release_rx.try_recv() {
        drop(frame);
    }
    if let Some(lease) = format_lease.as_mut() {
        lease.restore()?;
    }
    Ok(())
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

struct ActiveCameraFormatLease {
    device: Retained<AVCaptureDevice>,
    previous: Retained<objc2_av_foundation::AVCaptureDeviceFormat>,
    locked: bool,
    restored: bool,
}

impl ActiveCameraFormatLease {
    fn apply(
        device: Retained<AVCaptureDevice>,
        selected: &objc2_av_foundation::AVCaptureDeviceFormat,
    ) -> Result<Self, MacCameraCaptureError> {
        // SAFETY: `activeFormat` is read before taking the exclusive
        // configuration lock. The selected format came from this device.
        let previous = unsafe { device.activeFormat() };
        unsafe { device.lockForConfiguration() }.map_err(|error| {
            MacCameraCaptureError::CameraFormatConfiguration(
                error.localizedDescription().to_string(),
            )
        })?;
        // On macOS, AVCaptureSession may otherwise choose a different active
        // format as it starts. Keep the device locked for the capture lifetime
        // because this API promises an exact delivered mode.
        // SAFETY: The device is locked and `selected` is in its `formats` list.
        unsafe { device.setActiveFormat(selected) };
        Ok(Self {
            device,
            previous,
            locked: true,
            restored: false,
        })
    }

    fn restore(&mut self) -> Result<(), MacCameraCaptureError> {
        if self.restored {
            return Ok(());
        }
        if !self.locked {
            // SAFETY: The capture session has stopped; reacquire exclusive
            // device configuration access if the original lock was released.
            unsafe { self.device.lockForConfiguration() }.map_err(|error| {
                MacCameraCaptureError::CameraFormatRestore(error.localizedDescription().to_string())
            })?;
            self.locked = true;
        }
        // SAFETY: Restore only runs after the associated capture session has
        // stopped and uses the exclusive configuration lock.
        unsafe {
            self.device.setActiveFormat(&self.previous);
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

struct CameraFrameDelegateIvars {
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    release_frames: SyncSender<VideoFrame>,
    sequence: AtomicU64,
    camera_name: String,
    device_identity: String,
    synchronization_clock: Option<Retained<CMClock>>,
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
            let source_timestamp = unsafe { sample_buffer.presentation_time_stamp() };
            let presentation_time = self
                .ivars()
                .synchronization_clock
                .as_ref()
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
            let result = frame_from_pixel_buffer(
                pixel_buffer,
                &self.ivars().camera_name,
                &self.ivars().device_identity,
                self.ivars()
                    .sequence
                    .fetch_add(1, Ordering::Relaxed)
                    .saturating_add(1),
                presentation_time,
                u128::from(arrival_time_ns),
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
                match self.ivars().release_frames.try_send(evicted) {
                    Ok(()) => {}
                    Err(TrySendError::Full(frame) | TrySendError::Disconnected(frame)) => {
                        self.ivars()
                            .stats
                            .release_overflows
                            .fetch_add(1, Ordering::Relaxed);
                        drop(frame);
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
