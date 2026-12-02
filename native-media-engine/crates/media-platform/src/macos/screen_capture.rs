//! ScreenCaptureKit display capture for the macOS adapter.
//!
//! Inventory checks the Screen Recording TCC grant without prompting. A
//! capture stream starts only through the explicit API and only when access is
//! already granted. Frames retain ScreenCaptureKit's native CVPixelBuffer.

use std::{
    ffi::c_void,
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType};
use objc2_core_graphics::{
    CGDisplayPixelsHigh, CGDisplayPixelsWide, CGPreflightScreenCaptureAccess,
    CGRequestScreenCaptureAccess,
};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCFrameStatus, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamDelegate, SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType,
};
use superiorteams_media_core::{
    capability::{CapabilityRecord, EvidenceLevel, ResourceKind},
    frame::VideoFrame,
    video_queue::{VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics},
};

use super::core_video::frame_from_pixel_buffer;

const MAX_QUEUE_CAPACITY: usize = 8;
const MAX_CAPTURE_FPS: u32 = 60;
const CONTENT_QUERY_TIMEOUT: Duration = Duration::from_secs(15);
const STREAM_START_TIMEOUT: Duration = Duration::from_secs(15);
const STREAM_STOP_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacScreenDisplay {
    /// Runtime `CGDirectDisplayID`; rediscover it after display topology changes.
    pub display_id: u32,
    pub width_pixels: usize,
    pub height_pixels: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacScreenCaptureConfig {
    queue_capacity: usize,
    frames_per_second: u32,
}

impl MacScreenCaptureConfig {
    pub fn new(
        queue_capacity: usize,
        frames_per_second: u32,
    ) -> Result<Self, MacScreenCaptureConfigError> {
        if queue_capacity == 0 {
            return Err(MacScreenCaptureConfigError::ZeroQueueCapacity);
        }
        if queue_capacity > MAX_QUEUE_CAPACITY {
            return Err(MacScreenCaptureConfigError::QueueCapacityTooLarge {
                requested: queue_capacity,
                maximum: MAX_QUEUE_CAPACITY,
            });
        }
        if frames_per_second == 0 {
            return Err(MacScreenCaptureConfigError::ZeroFrameRate);
        }
        if frames_per_second > MAX_CAPTURE_FPS {
            return Err(MacScreenCaptureConfigError::FrameRateTooHigh {
                requested: frames_per_second,
                maximum: MAX_CAPTURE_FPS,
            });
        }
        Ok(Self {
            queue_capacity,
            frames_per_second,
        })
    }

    pub fn queue_capacity(self) -> usize {
        self.queue_capacity
    }

    pub fn frames_per_second(self) -> u32 {
        self.frames_per_second
    }
}

impl Default for MacScreenCaptureConfig {
    fn default() -> Self {
        Self {
            queue_capacity: 3,
            frames_per_second: 30,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacScreenCaptureConfigError {
    ZeroQueueCapacity,
    QueueCapacityTooLarge { requested: usize, maximum: usize },
    ZeroFrameRate,
    FrameRateTooHigh { requested: u32, maximum: u32 },
}

impl fmt::Display for MacScreenCaptureConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroQueueCapacity => formatter.write_str("screen frame queue must be non-zero"),
            Self::QueueCapacityTooLarge { requested, maximum } => write!(
                formatter,
                "screen frame queue capacity {requested} exceeds the maximum of {maximum}"
            ),
            Self::ZeroFrameRate => {
                formatter.write_str("screen capture frame rate must be non-zero")
            }
            Self::FrameRateTooHigh { requested, maximum } => write!(
                formatter,
                "screen capture frame rate {requested} exceeds the maximum of {maximum} FPS"
            ),
        }
    }
}

impl std::error::Error for MacScreenCaptureConfigError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacScreenCaptureMetrics {
    pub frames_received: u64,
    /// Samples whose status does not represent newly generated content.
    pub frames_non_complete: u64,
    /// Samples without the ScreenCaptureKit status attachment.
    pub frames_missing_status: u64,
    /// Samples with an unknown status value; these fail closed and are skipped.
    pub frames_unknown_status: u64,
    pub frames_rejected: u64,
    pub deferred_release_overflows: u64,
    pub stream_failures: u64,
    pub last_stream_error: Option<String>,
    pub queue: VideoFrameQueueMetrics,
}

#[derive(Default)]
struct CaptureStats {
    received: AtomicU64,
    non_complete: AtomicU64,
    missing_status: AtomicU64,
    unknown_status: AtomicU64,
    rejected: AtomicU64,
    release_overflows: AtomicU64,
    stream_failures: AtomicU64,
    last_stream_error: Mutex<Option<String>>,
}

/// Check the existing Screen Recording privacy decision without prompting.
pub fn screen_capture_access_granted() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Explicitly ask macOS to show its Screen Recording authorization flow.
/// This function is never called by inventory or by `MacScreenCapture::start`.
pub fn request_screen_capture_access() -> bool {
    CGRequestScreenCaptureAccess()
}

/// Discover displays available to ScreenCaptureKit without requesting access.
pub fn discover_screen_displays() -> Result<Vec<MacScreenDisplay>, MacScreenCaptureError> {
    if !screen_capture_access_granted() {
        return Err(MacScreenCaptureError::PermissionNotGranted);
    }
    let content = query_shareable_content()?;
    let displays = unsafe { content.displays() };
    let mut results = Vec::with_capacity(displays.count());
    for index in 0..displays.count() {
        let display = displays.objectAtIndex(index);
        results.push(screen_display(&display));
    }
    Ok(results)
}

pub(super) fn screen_capture_inventory_report() -> Vec<CapabilityRecord> {
    if !screen_capture_access_granted() {
        return vec![
            CapabilityRecord::new(
                ResourceKind::ScreenCapture,
                "screen-capture-kit",
                EvidenceLevel::Unknown,
                Some("Screen Recording access is not granted; inventory did not request it"),
            )
            .with_fact("authorization", "not_authorized")
            .with_fact("display_count", "unknown")
            .with_fact("permission_requested", "false")
            .with_fact("capture_started", "false"),
        ];
    }

    match discover_screen_displays() {
        Ok(displays) => {
            let mut records = vec![
                CapabilityRecord::new(
                    ResourceKind::ScreenCapture,
                    "screen-capture-kit",
                    EvidenceLevel::Probed,
                    if displays.is_empty() {
                        Some("ScreenCaptureKit returned no shareable displays")
                    } else {
                        None::<&str>
                    },
                )
                .with_fact("authorization", "authorized")
                .with_fact("display_count", displays.len().to_string())
                .with_fact("permission_requested", "false")
                .with_fact("capture_started", "false"),
            ];
            for (index, display) in displays.into_iter().enumerate() {
                records.push(
                    CapabilityRecord::new(
                        ResourceKind::ScreenCapture,
                        "screen-capture-kit",
                        EvidenceLevel::Probed,
                        None::<String>,
                    )
                    .with_fact("index", index.to_string())
                    .with_fact("display_id", display.display_id.to_string())
                    .with_fact("width_pixels", display.width_pixels.to_string())
                    .with_fact("height_pixels", display.height_pixels.to_string())
                    .with_fact("capture_started", "false")
                    .with_fact("permission_requested", "false"),
                );
            }
            records
        }
        Err(error) => vec![
            CapabilityRecord::new(
                ResourceKind::ScreenCapture,
                "screen-capture-kit",
                EvidenceLevel::Failed,
                Some(error.to_string()),
            )
            .with_fact("authorization", "authorized")
            .with_fact("display_count", "unknown")
            .with_fact("permission_requested", "false")
            .with_fact("capture_started", "false"),
        ],
    }
}

fn query_shareable_content() -> Result<Retained<SCShareableContent>, MacScreenCaptureError> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let completion = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            if !error.is_null() {
                // SAFETY: ScreenCaptureKit provides a valid NSError for the
                // duration of this completion call.
                let message = unsafe { &*error }.localizedDescription().to_string();
                let _ = sender.send(Err(message));
                return;
            }
            let Some(content) = std::ptr::NonNull::new(content) else {
                let _ = sender.send(Err("ScreenCaptureKit returned no content".into()));
                return;
            };
            // SAFETY: The completion argument is a live Objective-C object. Retain
            // it before returning from the callback so the receiver owns it.
            let content = unsafe { Retained::retain(content.as_ptr()) }
                .expect("non-null ScreenCaptureKit content remains retainable in its callback");
            let _ = sender.send(Ok(content));
        },
    );
    // SAFETY: The completion block copies/retains callback values before it
    // returns and sends a single result over a bounded channel.
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&completion) };
    receiver
        .recv_timeout(CONTENT_QUERY_TIMEOUT)
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => MacScreenCaptureError::ContentQueryTimeout,
            mpsc::RecvTimeoutError::Disconnected => MacScreenCaptureError::ContentQueryDisconnected,
        })?
        .map_err(MacScreenCaptureError::ContentQuery)
}

fn screen_display(display: &SCDisplay) -> MacScreenDisplay {
    // SAFETY: ScreenCaptureKit owns this shareable display and its immutable
    // identifier is accepted by CoreGraphics display-dimension queries.
    let display_id = unsafe { display.displayID() };
    MacScreenDisplay {
        display_id,
        width_pixels: CGDisplayPixelsWide(display_id),
        height_pixels: CGDisplayPixelsHigh(display_id),
    }
}

pub struct MacScreenCapture {
    stream: Option<Retained<SCStream>>,
    output: Option<Retained<ScreenStreamOutput>>,
    callback_queue: Option<DispatchRetained<DispatchQueue>>,
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    display: MacScreenDisplay,
    release_sender: Option<SyncSender<VideoFrame>>,
    release_worker: Option<JoinHandle<()>>,
}

impl MacScreenCapture {
    /// Start a display stream using existing Screen Recording authorization.
    /// This explicit method never requests permission or shows the system picker.
    pub fn start_display(
        display_index: usize,
        config: MacScreenCaptureConfig,
    ) -> Result<Self, MacScreenCaptureError> {
        if !screen_capture_access_granted() {
            return Err(MacScreenCaptureError::PermissionNotGranted);
        }
        let content = query_shareable_content()?;
        let displays = unsafe { content.displays() };
        let count = displays.count();
        if display_index >= count {
            return Err(if count == 0 {
                MacScreenCaptureError::NoShareableDisplay
            } else {
                MacScreenCaptureError::DisplayIndexOutOfRange {
                    requested: display_index,
                    count,
                }
            });
        }
        let display = displays.objectAtIndex(display_index);
        let display_info = screen_display(&display);
        if display_info.width_pixels == 0 || display_info.height_pixels == 0 {
            return Err(MacScreenCaptureError::InvalidDisplayDimensions {
                width: display_info.width_pixels,
                height: display_info.height_pixels,
            });
        }

        let excluded_windows = NSArray::<objc2_screen_capture_kit::SCWindow>::new();
        // SAFETY: The selected display is retained by `content`; the filter
        // initializer retains the display/windows it needs for the stream.
        let filter = unsafe {
            SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                &display,
                &excluded_windows,
            )
        };
        // SAFETY: SCStreamConfiguration is initialized by its documented
        // Objective-C initializer before its properties are configured.
        let stream_configuration = unsafe { SCStreamConfiguration::new() };
        unsafe {
            stream_configuration.setWidth(display_info.width_pixels);
            stream_configuration.setHeight(display_info.height_pixels);
            stream_configuration.setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            stream_configuration.setQueueDepth(3);
            stream_configuration.setMinimumFrameInterval(CMTime::new(
                1,
                i32::try_from(config.frames_per_second)
                    .expect("validated frame rate fits CoreMedia timescale"),
            ));
            stream_configuration.setCapturesAudio(false);
        }

        let frames = Arc::new(VideoFrameQueue::new(config.queue_capacity)?);
        let stats = Arc::new(CaptureStats::default());
        let (release_sender, release_receiver) = mpsc::sync_channel(config.queue_capacity);
        let release_worker = thread::Builder::new()
            .name("superiorteams-screencapture-release".into())
            .spawn(move || release_worker(release_receiver))
            .map_err(|error| MacScreenCaptureError::ReleaseWorkerStart(error.to_string()))?;
        let output = ScreenStreamOutput::new(ScreenStreamOutputIvars {
            frames: Arc::clone(&frames),
            stats: Arc::clone(&stats),
            release_frames: release_sender.clone(),
            sequence: AtomicU64::new(0),
            display_name: format!("Display {}", display_info.display_id),
            display_identity: display_info.display_id.to_string(),
            started_at: std::time::Instant::now(),
        });
        let callback_queue = DispatchQueue::new(
            "com.superiorteams.native-media-engine.screencapture",
            DispatchQueueAttr::SERIAL,
        );
        let output_protocol: &ProtocolObject<dyn SCStreamOutput> =
            ProtocolObject::from_ref(&*output);
        let delegate_protocol: &ProtocolObject<dyn SCStreamDelegate> =
            ProtocolObject::from_ref(&*output);
        // SAFETY: The filter/configuration and output delegate remain retained
        // by this capture object until SCStream has stopped and its callback
        // queue has drained.
        let stream = unsafe {
            SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &stream_configuration,
                Some(delegate_protocol),
            )
        };
        // SAFETY: The serial dispatch queue and output delegate are retained
        // for the full stream lifetime; callbacks use bounded queue operations.
        unsafe {
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    output_protocol,
                    SCStreamOutputType::Screen,
                    Some(&callback_queue),
                )
                .map_err(|error| {
                    MacScreenCaptureError::StreamSetup(error.localizedDescription().to_string())
                })?;
        }

        let mut capture = Self {
            stream: Some(stream),
            output: Some(output),
            callback_queue: Some(callback_queue),
            frames,
            stats,
            display: display_info,
            release_sender: Some(release_sender),
            release_worker: Some(release_worker),
        };
        if let Err(error) = capture.start_stream() {
            let _ = capture.stop();
            return Err(error);
        }
        Ok(capture)
    }

    pub fn display(&self) -> &MacScreenDisplay {
        &self.display
    }

    pub fn try_next_frame(&self) -> Option<VideoFrame> {
        self.frames.try_pop()
    }

    pub fn metrics(&self) -> MacScreenCaptureMetrics {
        MacScreenCaptureMetrics {
            frames_received: self.stats.received.load(Ordering::Relaxed),
            frames_non_complete: self.stats.non_complete.load(Ordering::Relaxed),
            frames_missing_status: self.stats.missing_status.load(Ordering::Relaxed),
            frames_unknown_status: self.stats.unknown_status.load(Ordering::Relaxed),
            frames_rejected: self.stats.rejected.load(Ordering::Relaxed),
            deferred_release_overflows: self.stats.release_overflows.load(Ordering::Relaxed),
            stream_failures: self.stats.stream_failures.load(Ordering::Relaxed),
            last_stream_error: self
                .stats
                .last_stream_error
                .lock()
                .expect("screen capture error mutex poisoned")
                .clone(),
            queue: self.frames.metrics(),
        }
    }

    pub fn stop(&mut self) -> Result<(), MacScreenCaptureError> {
        let mut first_error = None;
        if let Some(stream) = self.stream.take() {
            if let Err(error) = stop_stream(&stream) {
                first_error = Some(error);
            }
            if let (Some(output), Some(callback_queue)) =
                (self.output.as_ref(), self.callback_queue.as_ref())
            {
                let output_protocol: &ProtocolObject<dyn SCStreamOutput> =
                    ProtocolObject::from_ref(&**output);
                // Removing an output after stop prevents further callbacks;
                // the queue barrier below waits for any in-flight call.
                if let Err(error) = unsafe {
                    stream
                        .removeStreamOutput_type_error(output_protocol, SCStreamOutputType::Screen)
                } {
                    first_error.get_or_insert_with(|| {
                        MacScreenCaptureError::StreamStop(error.localizedDescription().to_string())
                    });
                }
                callback_queue.exec_sync(|| {});
            }
            drop(stream);
        }
        self.output.take();
        self.callback_queue.take();
        self.release_sender.take();
        if let Some(worker) = self.release_worker.take()
            && worker.join().is_err()
        {
            first_error.get_or_insert(MacScreenCaptureError::ReleaseWorkerPanicked);
        }
        first_error.map_or(Ok(()), Err)
    }

    fn start_stream(&mut self) -> Result<(), MacScreenCaptureError> {
        let stream = self
            .stream
            .as_ref()
            .expect("started capture owns its ScreenCaptureKit stream");
        let (sender, receiver) = mpsc::sync_channel(1);
        let completion = RcBlock::new(move |error: *mut NSError| {
            let result = if error.is_null() {
                Ok(())
            } else {
                // SAFETY: ScreenCaptureKit provides a valid NSError for this
                // completion invocation.
                Err(unsafe { &*error }.localizedDescription().to_string())
            };
            let _ = sender.send(result);
        });
        // SAFETY: The block only sends a result over a bounded channel and is
        // retained by ScreenCaptureKit until completion.
        unsafe { stream.startCaptureWithCompletionHandler(Some(&completion)) };
        receiver
            .recv_timeout(STREAM_START_TIMEOUT)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => MacScreenCaptureError::StreamStartTimeout,
                mpsc::RecvTimeoutError::Disconnected => {
                    MacScreenCaptureError::StreamStartDisconnected
                }
            })?
            .map_err(MacScreenCaptureError::StreamStart)
    }
}

impl Drop for MacScreenCapture {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn stop_stream(stream: &SCStream) -> Result<(), MacScreenCaptureError> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let completion = RcBlock::new(move |error: *mut NSError| {
        let result = if error.is_null() {
            Ok(())
        } else {
            // SAFETY: ScreenCaptureKit provides a valid NSError for this
            // completion invocation.
            Err(unsafe { &*error }.localizedDescription().to_string())
        };
        let _ = sender.send(result);
    });
    // SAFETY: The completion block only reports whether the system stream
    // stopped and is retained until ScreenCaptureKit completes the operation.
    unsafe { stream.stopCaptureWithCompletionHandler(Some(&completion)) };
    receiver
        .recv_timeout(STREAM_STOP_TIMEOUT)
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => MacScreenCaptureError::StreamStopTimeout,
            mpsc::RecvTimeoutError::Disconnected => MacScreenCaptureError::StreamStopDisconnected,
        })?
        .map_err(MacScreenCaptureError::StreamStop)
}

fn release_worker(receiver: Receiver<VideoFrame>) {
    while let Ok(frame) = receiver.recv() {
        drop(frame);
    }
}

struct ScreenStreamOutputIvars {
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    release_frames: SyncSender<VideoFrame>,
    sequence: AtomicU64,
    display_name: String,
    display_identity: String,
    started_at: std::time::Instant,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[ivars = ScreenStreamOutputIvars]
    struct ScreenStreamOutput;

    unsafe impl NSObjectProtocol for ScreenStreamOutput {}

    unsafe impl SCStreamOutput for ScreenStreamOutput {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        unsafe fn stream_did_output_sample_buffer_of_type(
            &self,
            _stream: &SCStream,
            sample_buffer: &CMSampleBuffer,
            output_type: SCStreamOutputType,
        ) {
            if output_type != SCStreamOutputType::Screen {
                return;
            }
            self.ivars().stats.received.fetch_add(1, Ordering::Relaxed);
            match screen_sample_status(sample_buffer) {
                Some(SCFrameStatus::Complete) => {}
                Some(
                    SCFrameStatus::Idle
                    | SCFrameStatus::Blank
                    | SCFrameStatus::Suspended
                    | SCFrameStatus::Started
                    | SCFrameStatus::Stopped,
                ) => {
                    self.ivars()
                        .stats
                        .non_complete
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                Some(_) => {
                    self.ivars()
                        .stats
                        .unknown_status
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                None => {
                    self.ivars()
                        .stats
                        .missing_status
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
            }
            let Some(pixel_buffer) = (unsafe { sample_buffer.image_buffer() }) else {
                self.ivars().stats.rejected.fetch_add(1, Ordering::Relaxed);
                return;
            };
            let presentation_time = unsafe { sample_buffer.presentation_time_stamp() };
            let result = frame_from_pixel_buffer(
                pixel_buffer,
                &self.ivars().display_name,
                &self.ivars().display_identity,
                self.ivars()
                    .sequence
                    .fetch_add(1, Ordering::Relaxed)
                    .saturating_add(1),
                presentation_time,
                self.ivars().started_at.elapsed().as_nanos(),
            );
            let Ok((metadata, resource)) = result else {
                self.ivars().stats.rejected.fetch_add(1, Ordering::Relaxed);
                return;
            };
            let frame = match VideoFrame::from_native(metadata, resource) {
                Ok(frame) => frame,
                Err(_) => {
                    self.ivars().stats.rejected.fetch_add(1, Ordering::Relaxed);
                    return;
                }
            };
            if let Some(evicted) = self.ivars().frames.push_latest(frame) {
                if let Err(TrySendError::Full(frame) | TrySendError::Disconnected(frame)) =
                    self.ivars().release_frames.try_send(evicted)
                {
                    self.ivars()
                        .stats
                        .release_overflows
                        .fetch_add(1, Ordering::Relaxed);
                    drop(frame);
                }
            }
        }
    }

    unsafe impl SCStreamDelegate for ScreenStreamOutput {
        #[unsafe(method(stream:didStopWithError:))]
        unsafe fn stream_did_stop_with_error(&self, _stream: &SCStream, error: &NSError) {
            self.ivars()
                .stats
                .stream_failures
                .fetch_add(1, Ordering::Relaxed);
            *self
                .ivars()
                .stats
                .last_stream_error
                .lock()
                .expect("screen capture error mutex poisoned") =
                Some(error.localizedDescription().to_string());
        }
    }
);

/// Read ScreenCaptureKit's per-sample status while the sample buffer is alive.
fn screen_sample_status(sample_buffer: &CMSampleBuffer) -> Option<SCFrameStatus> {
    // SAFETY: This returns a retained view of existing attachments; `false`
    // ensures the capture callback does not create or mutate attachment data.
    let attachments = unsafe { sample_buffer.sample_attachments_array(false) }?;
    if attachments.count() == 0 {
        return None;
    }
    // SAFETY: ScreenCaptureKit stores one CFDictionary per sample. The pointer
    // remains valid for the lifetime of the retained attachment array.
    let dictionary = unsafe {
        attachments
            .value_at_index(0)
            .cast::<CFDictionary>()
            .as_ref()?
    };
    // SAFETY: ScreenCaptureKit owns this process-lifetime status-key object.
    let key = unsafe { std::ptr::from_ref(SCStreamFrameInfoStatus).cast::<c_void>() };
    // SAFETY: The key is ScreenCaptureKit's documented status key and the
    // dictionary uses Core Foundation string equality.
    let number = unsafe { dictionary.value(key) }.cast::<CFNumber>();
    let number = unsafe { number.as_ref()? };
    let mut raw_status = 0_i32;
    // SAFETY: `raw_status` is writable storage matching the requested SInt32.
    let converted = unsafe {
        number.value(
            CFNumberType::SInt32Type,
            (&mut raw_status as *mut i32).cast::<c_void>(),
        )
    };
    converted.then_some(SCFrameStatus(raw_status as _))
}

impl ScreenStreamOutput {
    fn new(ivars: ScreenStreamOutputIvars) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ivars);
        // SAFETY: NSObject's init method is valid for this NSObject subclass.
        unsafe { msg_send![super(this), init] }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MacScreenCaptureError {
    PermissionNotGranted,
    ContentQuery(String),
    ContentQueryTimeout,
    ContentQueryDisconnected,
    NoShareableDisplay,
    DisplayIndexOutOfRange { requested: usize, count: usize },
    InvalidDisplayDimensions { width: usize, height: usize },
    Queue(VideoFrameQueueError),
    ReleaseWorkerStart(String),
    ReleaseWorkerPanicked,
    StreamSetup(String),
    StreamStart(String),
    StreamStartTimeout,
    StreamStartDisconnected,
    StreamStop(String),
    StreamStopTimeout,
    StreamStopDisconnected,
}

impl fmt::Display for MacScreenCaptureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PermissionNotGranted => formatter.write_str(
                "Screen Recording access is not granted; enable it for media-engine-lab in System Settings, then restart the lab",
            ),
            Self::ContentQuery(error) => write!(formatter, "ScreenCaptureKit content query failed: {error}"),
            Self::ContentQueryTimeout => formatter.write_str("ScreenCaptureKit content query timed out"),
            Self::ContentQueryDisconnected => formatter.write_str("ScreenCaptureKit content query ended without a result"),
            Self::NoShareableDisplay => formatter.write_str("ScreenCaptureKit found no shareable display"),
            Self::DisplayIndexOutOfRange { requested, count } => write!(formatter, "display index {requested} is outside the available range (count: {count})"),
            Self::InvalidDisplayDimensions { width, height } => write!(formatter, "ScreenCaptureKit display has invalid pixel dimensions {width}x{height}"),
            Self::Queue(error) => write!(formatter, "invalid screen frame queue: {error}"),
            Self::ReleaseWorkerStart(error) => write!(formatter, "could not start screen-frame release worker: {error}"),
            Self::ReleaseWorkerPanicked => formatter.write_str("screen-frame release worker panicked"),
            Self::StreamSetup(error) => write!(formatter, "ScreenCaptureKit stream setup failed: {error}"),
            Self::StreamStart(error) => write!(formatter, "ScreenCaptureKit could not start capture: {error}"),
            Self::StreamStartTimeout => formatter.write_str("ScreenCaptureKit capture start timed out"),
            Self::StreamStartDisconnected => formatter.write_str("ScreenCaptureKit capture start ended without a result"),
            Self::StreamStop(error) => write!(formatter, "ScreenCaptureKit could not stop capture: {error}"),
            Self::StreamStopTimeout => formatter.write_str("ScreenCaptureKit capture stop timed out"),
            Self::StreamStopDisconnected => formatter.write_str("ScreenCaptureKit capture stop ended without a result"),
        }
    }
}

impl std::error::Error for MacScreenCaptureError {}

impl From<VideoFrameQueueError> for MacScreenCaptureError {
    fn from(error: VideoFrameQueueError) -> Self {
        Self::Queue(error)
    }
}
