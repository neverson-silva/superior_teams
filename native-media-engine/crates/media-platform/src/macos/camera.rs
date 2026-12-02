use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::Instant,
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
use objc2_core_foundation::CFRetained;
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBytesPerRow, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth, kCVPixelFormatType_32BGRA,
    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
};
use objc2_foundation::{NSDictionary, NSObject, NSObjectProtocol, NSString};
use superiorteams_media_core::{
    frame::{
        ColorRange, Colorimetry, NativeFrameResource, NativeStorageKind, PixelFormat, VideoFormat,
        VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
    },
    video_queue::{VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics},
};

use super::{camera_authorization_status, discover_camera_devices};

/// Read-only identity returned by AVFoundation camera discovery.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacCameraDeviceInfo {
    pub name: String,
    pub unique_id: String,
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
                    }
                })
                .collect()
        })
        .map_err(MacCameraCaptureError::CameraDiscovery)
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
        Self::start_with_selector(CameraDeviceSelector::Index(device_index), queue_capacity)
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
        Self::start_with_selector(CameraDeviceSelector::UniqueId(unique_id), queue_capacity)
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
    NoCamera,
    DeviceIndexOutOfRange { requested: usize, count: usize },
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
    release_overflows: AtomicU64,
}

enum CameraCommand {
    Stop,
}

enum CameraDeviceSelector {
    Index(usize),
    UniqueId(String),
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
    let device_index = match selector {
        CameraDeviceSelector::Index(device_index) => device_index,
        CameraDeviceSelector::UniqueId(unique_id) => {
            let found = devices
                .iter()
                .position(|device| unsafe { device.uniqueID().to_string() == unique_id });
            match found {
                Some(index) => index,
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

    let delegate = CameraFrameDelegate::new(CameraFrameDelegateIvars {
        frames,
        stats,
        release_frames: release_tx,
        sequence: AtomicU64::new(0),
        camera_name: name,
        device_identity: identity,
        started_at: Instant::now(),
    });
    let callback_queue = DispatchQueue::new(
        "com.superiorteams.media.avfoundation.video-output",
        DispatchQueueAttr::SERIAL,
    );
    let protocol_delegate: &ProtocolObject<dyn AVCaptureVideoDataOutputSampleBufferDelegate> =
        ProtocolObject::from_ref(&*delegate);
    unsafe {
        output.setSampleBufferDelegate_queue(Some(protocol_delegate), Some(&callback_queue));
        session.beginConfiguration();
        session.addInput(&input);
        session.addOutput(&output);
        session.commitConfiguration();
        session.startRunning();
    }
    if !unsafe { session.isRunning() } {
        let error = MacCameraCaptureError::SessionDidNotStart;
        let _ = ready.send(Err(error));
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
        return Err(MacCameraCaptureError::SessionDidNotStart);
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
    Ok(())
}

struct CameraFrameDelegateIvars {
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    release_frames: SyncSender<VideoFrame>,
    sequence: AtomicU64,
    camera_name: String,
    device_identity: String,
    started_at: Instant,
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
            let result = frame_from_pixel_buffer(
                pixel_buffer,
                &self.ivars().camera_name,
                &self.ivars().device_identity,
                self.ivars()
                    .sequence
                    .fetch_add(1, Ordering::Relaxed)
                    .saturating_add(1),
                unsafe { sample_buffer.presentation_time_stamp() },
                self.ivars().started_at.elapsed().as_nanos(),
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

/// Retained native buffer carried by a camera `VideoFrame`.
///
/// Use [`with_pixel_buffer`](Self::with_pixel_buffer) only for read-only native
/// import/encode operations while the callback is running. CPU access requires
/// Core Video's explicit lock/unlock API and is intentionally not exposed here.
pub struct MacCameraPixelBuffer {
    pixel_buffer: CFRetained<CVPixelBuffer>,
    camera_name: String,
    device_identity: String,
}

// SAFETY: AVFoundation delivers completed sample buffers. This adapter retains
// each pixel buffer and treats it as immutable after delivery; its only safe
// access API lends a reference for a native read/import operation. It never
// maps CPU memory or mutates the surface. The retained CF object can be dropped
// from any consumer thread without tying session control to that thread.
unsafe impl Send for MacCameraPixelBuffer {}

// SAFETY: Same immutability and ownership invariant as `Send`. Consumers must
// synchronize any GPU/codec work they submit against their own command queues.
unsafe impl Sync for MacCameraPixelBuffer {}

impl MacCameraPixelBuffer {
    /// Borrow the retained Core Video buffer for a native operation. The
    /// callback cannot return a borrow tied to the internal handle.
    #[allow(clippy::needless_lifetimes)]
    pub fn with_pixel_buffer<R>(
        &self,
        operation: impl for<'a> FnOnce(&'a CVPixelBuffer) -> R,
    ) -> R {
        operation(&self.pixel_buffer)
    }
}

impl NativeFrameResource for MacCameraPixelBuffer {
    fn storage_kind(&self) -> NativeStorageKind {
        NativeStorageKind::CoreVideoPixelBuffer
    }

    fn device_identity(&self) -> Option<&str> {
        Some(&self.device_identity)
    }

    fn debug_label(&self) -> &str {
        &self.camera_name
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub(super) fn frame_from_pixel_buffer(
    pixel_buffer: CFRetained<CVPixelBuffer>,
    camera_name: &str,
    device_identity: &str,
    sequence: u64,
    presentation_time: objc2_core_media::CMTime,
    arrival_time_ns: u128,
) -> Result<(VideoFrameMetadata, Arc<dyn NativeFrameResource>), ()> {
    let width = u32::try_from(CVPixelBufferGetWidth(&pixel_buffer)).map_err(|_| ())?;
    let height = u32::try_from(CVPixelBufferGetHeight(&pixel_buffer)).map_err(|_| ())?;
    let raw_pixel_format = CVPixelBufferGetPixelFormatType(&pixel_buffer);
    #[allow(non_upper_case_globals)]
    let (pixel_format, bit_depth, range) = match raw_pixel_format {
        kCVPixelFormatType_32BGRA => (PixelFormat::Bgra8, 8, ColorRange::Full),
        kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange => {
            (PixelFormat::Nv12, 8, ColorRange::Limited)
        }
        kCVPixelFormatType_420YpCbCr8BiPlanarFullRange => (PixelFormat::Nv12, 8, ColorRange::Full),
        kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange => {
            (PixelFormat::P010, 10, ColorRange::Limited)
        }
        kCVPixelFormatType_420YpCbCr10BiPlanarFullRange => {
            (PixelFormat::P010, 10, ColorRange::Full)
        }
        _ => return Err(()),
    };
    let plane_count = CVPixelBufferGetPlaneCount(&pixel_buffer);
    let planes = if plane_count == 0 {
        vec![VideoPlaneLayout {
            offset: None,
            row_stride: CVPixelBufferGetBytesPerRow(&pixel_buffer),
            rows: height as usize,
        }]
    } else {
        (0..plane_count)
            .map(|index| VideoPlaneLayout {
                offset: None,
                row_stride: CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, index),
                rows: CVPixelBufferGetHeightOfPlane(&pixel_buffer, index),
            })
            .collect()
    };
    let timestamp_ns = if presentation_time.timescale > 0 && presentation_time.value >= 0 {
        (i128::from(presentation_time.value)
            .saturating_mul(1_000_000_000)
            .checked_div(i128::from(presentation_time.timescale)))
        .and_then(|value| u64::try_from(value).ok())
        .unwrap_or_else(|| u64::try_from(arrival_time_ns).unwrap_or(u64::MAX))
    } else {
        u64::try_from(arrival_time_ns).unwrap_or(u64::MAX)
    };
    let metadata = VideoFrameMetadata {
        sequence,
        timestamp_ns,
        format: VideoFormat {
            pixel_format,
            width,
            height,
            planes,
            colorimetry: Colorimetry {
                range,
                ..Colorimetry::default()
            },
            bit_depth,
        },
    };
    let resource = Arc::new(MacCameraPixelBuffer {
        pixel_buffer,
        camera_name: camera_name.to_owned(),
        device_identity: device_identity.to_owned(),
    });
    Ok((metadata, resource))
}
