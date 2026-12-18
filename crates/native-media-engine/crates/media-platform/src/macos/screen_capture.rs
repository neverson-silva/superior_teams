//! ScreenCaptureKit display capture for the macOS adapter.
//!
//! Inventory checks the Screen Recording TCC grant without prompting. A
//! capture stream starts only through the explicit API and only when access is
//! already granted. Frames retain ScreenCaptureKit's native CVPixelBuffer.

use std::{
    ffi::c_void,
    fmt,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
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
use objc2_core_media::{CMClock, CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBufferGetPixelFormatType, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
};
use objc2_foundation::{
    NSArray, NSError, NSObject, NSObjectProtocol, NSOperatingSystemVersion, NSProcessInfo, NSThread,
};
use objc2_screen_capture_kit::{
    SCCaptureDynamicRange, SCContentFilter, SCContentSharingPicker,
    SCContentSharingPickerConfiguration, SCContentSharingPickerMode,
    SCContentSharingPickerObserver, SCDisplay, SCFrameStatus, SCShareableContent,
    SCShareableContentStyle, SCStream, SCStreamConfiguration, SCStreamConfigurationPreset,
    SCStreamDelegate, SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType, SCWindow,
};
use superiorteams_media_core::{
    capability::{CapabilityRecord, EvidenceLevel, ResourceKind},
    frame::VideoFrame,
    video_queue::{VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics},
};

use super::callback_timing::CallbackDurationHistogram;
use super::clock::MacTimestampClockDomain;
use super::clock::{host_clock_now_ns, to_host_clock_time};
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacScreenWindow {
    /// Runtime Core Graphics window identifier; rediscover it before capture.
    pub window_id: u32,
    pub title: Option<String>,
    pub application_name: Option<String>,
    pub bundle_identifier: Option<String>,
    /// Inventory estimate from the display with the largest window overlap.
    /// A started capture target uses ScreenCaptureKit's exact filter scale.
    pub width_pixels: usize,
    /// Inventory estimate from the display with the largest window overlap.
    pub height_pixels: usize,
    pub on_screen: bool,
    pub active: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacScreenApplication {
    pub application_name: String,
    pub bundle_identifier: String,
    pub width_pixels: usize,
    pub height_pixels: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MacScreenCaptureTarget {
    Display(MacScreenDisplay),
    Window(MacScreenWindow),
    Application(MacScreenApplication),
}

impl MacScreenCaptureTarget {
    pub fn width_pixels(&self) -> usize {
        match self {
            Self::Display(display) => display.width_pixels,
            Self::Window(window) => window.width_pixels,
            Self::Application(application) => application.width_pixels,
        }
    }

    pub fn height_pixels(&self) -> usize {
        match self {
            Self::Display(display) => display.height_pixels,
            Self::Window(window) => window.height_pixels,
            Self::Application(application) => application.height_pixels,
        }
    }

    fn source_name(&self) -> String {
        match self {
            Self::Display(display) => format!("Display {}", display.display_id),
            Self::Window(window) => window
                .title
                .clone()
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| format!("Window {}", window.window_id)),
            Self::Application(application) => {
                format!("Application {}", application.application_name)
            }
        }
    }

    fn source_identity(&self) -> String {
        match self {
            Self::Display(display) => display.display_id.to_string(),
            Self::Window(window) => window.window_id.to_string(),
            Self::Application(application) => application.bundle_identifier.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacScreenCaptureConfig {
    queue_capacity: usize,
    frames_per_second: u32,
    dynamic_range: MacScreenCaptureDynamicRange,
    shows_cursor: bool,
}

/// ScreenCaptureKit output range. HDR modes require macOS 15+ on Apple Silicon.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MacScreenCaptureDynamicRange {
    #[default]
    Sdr,
    HdrLocalDisplay,
    HdrCanonicalDisplay,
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
            dynamic_range: MacScreenCaptureDynamicRange::Sdr,
            shows_cursor: true,
        })
    }

    /// Select the ScreenCaptureKit transfer range. SDR remains the default.
    pub fn with_dynamic_range(mut self, dynamic_range: MacScreenCaptureDynamicRange) -> Self {
        self.dynamic_range = dynamic_range;
        self
    }

    /// Include the system cursor in captured frames. Defaults to `true`.
    pub fn with_cursor_visible(mut self, shows_cursor: bool) -> Self {
        self.shows_cursor = shows_cursor;
        self
    }

    pub fn queue_capacity(self) -> usize {
        self.queue_capacity
    }

    pub fn frames_per_second(self) -> u32 {
        self.frames_per_second
    }

    pub fn dynamic_range(self) -> MacScreenCaptureDynamicRange {
        self.dynamic_range
    }

    pub fn cursor_visible(self) -> bool {
        self.shows_cursor
    }
}

impl Default for MacScreenCaptureConfig {
    fn default() -> Self {
        Self {
            queue_capacity: 3,
            frames_per_second: 30,
            dynamic_range: MacScreenCaptureDynamicRange::Sdr,
            shows_cursor: true,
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
    pub callback_duration_samples: u64,
    pub callback_duration_p50_ns: u64,
    pub callback_duration_p95_ns: u64,
    pub callback_duration_p99_ns: u64,
    pub callback_duration_max_ns: u64,
    pub is_capturing: bool,
    /// Cursor visibility value read back from the SCStreamConfiguration.
    pub shows_cursor: bool,
    pub frames_received: u64,
    /// Frames with complete new screen content; excludes lifecycle/idle samples.
    pub frames_complete: u64,
    /// Samples whose status does not represent newly generated content.
    pub frames_non_complete: u64,
    /// Samples without the ScreenCaptureKit status attachment.
    pub frames_missing_status: u64,
    /// Samples with an unknown status value; these fail closed and are skipped.
    pub frames_unknown_status: u64,
    pub frames_rejected: u64,
    /// Last Core Video pixel format rejected by the frame wrapper, if any.
    pub last_rejected_pixel_format: Option<u32>,
    pub synchronization_clock_available: bool,
    /// Frames whose ScreenCaptureKit timestamp was invalid or could not be
    /// converted to the host clock and therefore used host-clock arrival time.
    pub timestamp_fallbacks: u64,
    pub deferred_release_overflows: u64,
    pub stream_failures: u64,
    pub last_stream_error: Option<String>,
    pub queue: VideoFrameQueueMetrics,
}

#[derive(Default)]
struct CaptureStats {
    callback_duration: CallbackDurationHistogram,
    received: AtomicU64,
    complete: AtomicU64,
    non_complete: AtomicU64,
    missing_status: AtomicU64,
    unknown_status: AtomicU64,
    rejected: AtomicU64,
    last_rejected_pixel_format: AtomicU64,
    synchronization_clock_available: AtomicBool,
    timestamp_fallbacks: AtomicU64,
    release_overflows: AtomicU64,
    stream_failures: AtomicU64,
    last_stream_error: Mutex<Option<String>>,
}

/// Check the existing Screen Recording privacy decision without prompting.
pub fn screen_capture_access_granted() -> bool {
    #[cfg(feature = "test-fault-injection")]
    if std::env::var("SUPERIORTEAMS_TEST_MACOS_SCREEN_AUTHORIZATION")
        .is_ok_and(|status| matches!(status.as_str(), "denied" | "restricted"))
    {
        return false;
    }

    CGPreflightScreenCaptureAccess()
}

/// Explicitly ask macOS to show its Screen Recording authorization flow.
/// This function is never called by inventory or by `MacScreenCapture::start`.
pub fn request_screen_capture_access() -> bool {
    CGRequestScreenCaptureAccess()
}

/// Report whether the system sharing picker API exists on this macOS release.
pub fn screen_content_picker_is_supported() -> bool {
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
        majorVersion: 14,
        minorVersion: 0,
        patchVersion: 0,
    })
}

/// Report whether this host can request ScreenCaptureKit HDR output.
/// Apple only supports this capture mode on Apple Silicon and macOS 15+.
pub fn screen_capture_hdr_is_supported() -> bool {
    cfg!(target_arch = "aarch64")
        && NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
            majorVersion: 15,
            minorVersion: 0,
            patchVersion: 0,
        })
}

enum PickerResult {
    Pending,
    Cancelled,
    Failed(String),
    Selected(PickerFilterToken),
}

/// A retained Objective-C object transferred through a thread-safe mailbox.
/// The picker callback only handles its opaque address; ScreenCaptureKit
/// methods are called after the token is taken back on the AppKit main thread.
struct PickerFilterToken(Option<usize>);

impl PickerFilterToken {
    fn retain(filter: &SCContentFilter) -> Option<Self> {
        let pointer = std::ptr::from_ref(filter).cast_mut();
        // SAFETY: the callback supplies a live Objective-C object for this
        // invocation. Retain it before the callback returns.
        let filter = unsafe { Retained::retain(pointer) }?;
        Some(Self(Some(Retained::into_raw(filter) as usize)))
    }

    fn take(mut self) -> Option<Retained<SCContentFilter>> {
        let pointer = self.0.take()? as *mut SCContentFilter;
        // SAFETY: `retain` created this +1 reference and the token transfers it
        // exactly once to the main-thread caller.
        unsafe { Retained::from_raw(pointer) }
    }
}

impl Drop for PickerFilterToken {
    fn drop(&mut self) {
        let Some(pointer) = self.0.take() else {
            return;
        };
        // SAFETY: this token exclusively owns the +1 reference created by
        // `retain`; reconstructing and dropping releases it exactly once.
        drop(unsafe { Retained::<SCContentFilter>::from_raw(pointer as *mut _) });
    }
}

struct ScreenContentPickerObserverIvars {
    result: Arc<Mutex<PickerResult>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[ivars = ScreenContentPickerObserverIvars]
    struct ScreenContentPickerObserver;

    unsafe impl NSObjectProtocol for ScreenContentPickerObserver {}

    unsafe impl SCContentSharingPickerObserver for ScreenContentPickerObserver {
        #[unsafe(method(contentSharingPicker:didCancelForStream:))]
        unsafe fn content_sharing_picker_did_cancel_for_stream(
            &self,
            _picker: &SCContentSharingPicker,
            _stream: Option<&SCStream>,
        ) {
            self.store_result(PickerResult::Cancelled);
        }

        #[unsafe(method(contentSharingPicker:didUpdateWithFilter:forStream:))]
        unsafe fn content_sharing_picker_did_update_with_filter_for_stream(
            &self,
            _picker: &SCContentSharingPicker,
            filter: &SCContentFilter,
            _stream: Option<&SCStream>,
        ) {
            match PickerFilterToken::retain(filter) {
                Some(filter) => self.store_result(PickerResult::Selected(filter)),
                None => self.store_result(PickerResult::Failed(
                    "could not retain the selected ScreenCaptureKit filter".into(),
                )),
            }
        }

        #[unsafe(method(contentSharingPickerStartDidFailWithError:))]
        unsafe fn content_sharing_picker_start_did_fail_with_error(&self, error: &NSError) {
            self.store_result(PickerResult::Failed(
                error.localizedDescription().to_string(),
            ));
        }
    }
);

impl ScreenContentPickerObserver {
    fn new(result: Arc<Mutex<PickerResult>>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ScreenContentPickerObserverIvars { result });
        // SAFETY: NSObject's init method is valid for this NSObject subclass.
        unsafe { msg_send![super(this), init] }
    }

    fn store_result(&self, result: PickerResult) {
        let mut state = self
            .ivars()
            .result
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(*state, PickerResult::Pending) {
            *state = result;
        }
    }
}

/// Main-thread owner for Apple's system content-sharing picker.
///
/// Create, present, poll and drop this value on the AppKit main thread. A
/// selected filter is started as a normal bounded ScreenCaptureKit stream.
pub struct MacScreenCapturePicker {
    picker: Retained<SCContentSharingPicker>,
    observer: Retained<ScreenContentPickerObserver>,
    result: Arc<Mutex<PickerResult>>,
    registered: bool,
    active: bool,
    _main_thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl MacScreenCapturePicker {
    pub fn new() -> Result<Self, MacScreenCaptureError> {
        if !NSThread::isMainThread_class() {
            return Err(MacScreenCaptureError::PickerMustRunOnMainThread);
        }
        if !screen_content_picker_is_supported() {
            return Err(MacScreenCaptureError::PickerUnavailable);
        }
        let result = Arc::new(Mutex::new(PickerResult::Pending));
        let observer = ScreenContentPickerObserver::new(Arc::clone(&result));
        // SAFETY: the runtime availability check above guards this macOS 14+
        // API, and construction occurs on the AppKit main thread.
        let picker = unsafe { SCContentSharingPicker::sharedPicker() };
        Ok(Self {
            picker,
            observer,
            result,
            registered: false,
            active: false,
            _main_thread: std::marker::PhantomData,
        })
    }

    /// Present Apple's picker for one display, app, or window selection.
    /// User selection is the authorization boundary for this capture path.
    pub fn present(&mut self) -> Result<(), MacScreenCaptureError> {
        self.present_using_style(None)
    }

    /// Present Apple's picker directly in application-selection mode.
    pub fn present_application(&mut self) -> Result<(), MacScreenCaptureError> {
        self.present_using_style(Some(SCShareableContentStyle::Application))
    }

    fn present_using_style(
        &mut self,
        content_style: Option<SCShareableContentStyle>,
    ) -> Result<(), MacScreenCaptureError> {
        if !NSThread::isMainThread_class() {
            return Err(MacScreenCaptureError::PickerMustRunOnMainThread);
        }
        if self.registered || self.active {
            return Err(MacScreenCaptureError::PickerAlreadyPresented);
        }
        // SAFETY: construction is available on macOS 14+ and this picker is
        // used only on the main thread.
        let configuration = unsafe { SCContentSharingPickerConfiguration::new() };
        let modes = if content_style == Some(SCShareableContentStyle::Application) {
            SCContentSharingPickerMode::SingleApplication
        } else {
            SCContentSharingPickerMode::SingleDisplay
                | SCContentSharingPickerMode::SingleApplication
                | SCContentSharingPickerMode::SingleWindow
        };
        let observer: &ProtocolObject<dyn SCContentSharingPickerObserver> =
            ProtocolObject::from_ref(&*self.observer);
        // SAFETY: configuration and observer remain retained by this object;
        // the singleton picker copies its default configuration.
        unsafe {
            configuration.setAllowedPickerModes(modes);
            self.picker.setDefaultConfiguration(&configuration);
            self.picker.addObserver(observer);
            self.registered = true;
            self.picker.setActive(true);
            self.active = true;
            if let Some(content_style) = content_style {
                self.picker.presentPickerUsingContentStyle(content_style);
            } else {
                self.picker.present();
            }
        }
        Ok(())
    }

    /// Poll the callback mailbox from the AppKit event loop. The returned
    /// capture already owns a running stream and its native frame queue.
    pub fn try_start_capture(
        &mut self,
        config: MacScreenCaptureConfig,
    ) -> Result<Option<MacScreenCapture>, MacScreenCaptureError> {
        if !NSThread::isMainThread_class() {
            return Err(MacScreenCaptureError::PickerMustRunOnMainThread);
        }
        if !self.registered || !self.active {
            return Err(MacScreenCaptureError::PickerNotPresented);
        }
        let result = {
            let mut state = self
                .result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::replace(&mut *state, PickerResult::Pending)
        };
        match result {
            PickerResult::Pending => Ok(None),
            PickerResult::Cancelled => {
                self.finish();
                Err(MacScreenCaptureError::PickerCancelled)
            }
            PickerResult::Failed(error) => {
                self.finish();
                Err(MacScreenCaptureError::PickerStart(error))
            }
            PickerResult::Selected(filter_token) => {
                self.finish();
                let filter = filter_token.take().ok_or_else(|| {
                    MacScreenCaptureError::PickerSelectionInvalid(
                        "selected filter ownership was already consumed".into(),
                    )
                })?;
                let target = screen_target_from_picker_filter(&filter)?;
                MacScreenCapture::start_with_filter(filter, target, config).map(Some)
            }
        }
    }

    fn finish(&mut self) {
        if self.active {
            // SAFETY: this object enabled the singleton picker's active state.
            unsafe { self.picker.setActive(false) };
            self.active = false;
        }
        if self.registered {
            let observer: &ProtocolObject<dyn SCContentSharingPickerObserver> =
                ProtocolObject::from_ref(&*self.observer);
            // SAFETY: this is the same observer registered in `present`.
            unsafe { self.picker.removeObserver(observer) };
            self.registered = false;
        }
    }
}

impl Drop for MacScreenCapturePicker {
    fn drop(&mut self) {
        self.finish();
    }
}

fn screen_target_from_picker_filter(
    filter: &SCContentFilter,
) -> Result<MacScreenCaptureTarget, MacScreenCaptureError> {
    let style = unsafe { filter.style() };
    let displays = unsafe { filter.includedDisplays() };
    let applications = unsafe { filter.includedApplications() };
    let windows = unsafe { filter.includedWindows() };

    // ScreenCaptureKit can express an application selection as a display
    // filter constrained to that application's windows. Preserve the actual
    // content scope instead of labeling it as a full-display capture.
    if style == SCShareableContentStyle::Application
        || (style == SCShareableContentStyle::Display
            && applications.count() > 0
            && windows.count() == 0)
    {
        if applications.count() != 1 {
            return Err(MacScreenCaptureError::PickerSelectionInvalid(format!(
                "application filter must include exactly one application, got {}",
                applications.count()
            )));
        }
        if windows.count() != 0 {
            return Err(MacScreenCaptureError::PickerSelectionInvalid(format!(
                "application filter must not include individual window exceptions, got {}",
                windows.count()
            )));
        }
        if style == SCShareableContentStyle::Display && displays.count() != 1 {
            return Err(MacScreenCaptureError::PickerSelectionInvalid(format!(
                "application filter must target exactly one display, got {}",
                displays.count()
            )));
        }
        let application = applications.objectAtIndex(0);
        let content_rect = unsafe { filter.contentRect() };
        let scale = f64::from(unsafe { filter.pointPixelScale() });
        let (width_pixels, height_pixels) =
            picked_content_dimensions(content_rect.size.width, content_rect.size.height, scale)?;
        return Ok(MacScreenCaptureTarget::Application(MacScreenApplication {
            application_name: unsafe { application.applicationName() }.to_string(),
            bundle_identifier: unsafe { application.bundleIdentifier() }.to_string(),
            width_pixels,
            height_pixels,
        }));
    }

    match style {
        SCShareableContentStyle::Display => {
            if windows.count() == 1 {
                let window = windows.objectAtIndex(0);
                let content_rect = unsafe { filter.contentRect() };
                let target = screen_window(
                    &window,
                    content_rect.size.width,
                    content_rect.size.height,
                    f64::from(unsafe { filter.pointPixelScale() }),
                )?;
                return Ok(MacScreenCaptureTarget::Window(target));
            }
            if windows.count() > 1 {
                return Err(MacScreenCaptureError::PickerSelectionInvalid(format!(
                    "display filter includes {} individual windows; this adapter supports one selected window",
                    windows.count()
                )));
            }
            if displays.count() == 0 {
                return Err(MacScreenCaptureError::PickerSelectionInvalid(
                    "the picker returned a display filter without a display".into(),
                ));
            }
            let display = screen_display(&displays.objectAtIndex(0));
            if display.width_pixels == 0 || display.height_pixels == 0 {
                return Err(MacScreenCaptureError::InvalidDisplayDimensions {
                    width: display.width_pixels,
                    height: display.height_pixels,
                });
            }
            Ok(MacScreenCaptureTarget::Display(display))
        }
        SCShareableContentStyle::Window => {
            if windows.count() != 1 {
                return Err(MacScreenCaptureError::PickerSelectionInvalid(format!(
                    "the picker must return exactly one window filter, got {}",
                    windows.count()
                )));
            }
            let window = windows.objectAtIndex(0);
            let content_rect = unsafe { filter.contentRect() };
            let target = screen_window(
                &window,
                content_rect.size.width,
                content_rect.size.height,
                f64::from(unsafe { filter.pointPixelScale() }),
            )?;
            Ok(MacScreenCaptureTarget::Window(target))
        }
        SCShareableContentStyle::Application => unreachable!(
            "application filters are handled using their included application list above"
        ),
        style => Err(MacScreenCaptureError::PickerSelectionInvalid(format!(
            "unsupported ScreenCaptureKit content style {style:?}"
        ))),
    }
}

fn picked_content_dimensions(
    width_points: f64,
    height_points: f64,
    point_pixel_scale: f64,
) -> Result<(usize, usize), MacScreenCaptureError> {
    let width_pixels = screen_dimension_pixels(width_points, point_pixel_scale);
    let height_pixels = screen_dimension_pixels(height_points, point_pixel_scale);
    match (width_pixels, height_pixels) {
        (Some(width), Some(height)) => Ok((width, height)),
        _ => Err(MacScreenCaptureError::InvalidPickerDimensions {
            width_points,
            height_points,
            point_pixel_scale,
        }),
    }
}

/// Discover displays available to ScreenCaptureKit without requesting access.
pub fn discover_screen_displays() -> Result<Vec<MacScreenDisplay>, MacScreenCaptureError> {
    if !screen_capture_access_granted() {
        return Err(MacScreenCaptureError::PermissionNotGranted);
    }
    let content = query_shareable_content()?;
    Ok(screen_displays_from_content(&content))
}

/// Discover on-screen application windows available to ScreenCaptureKit.
/// This reads Screen Recording authorization and shareable-content metadata;
/// it never starts a stream or requests permission.
pub fn discover_screen_windows() -> Result<Vec<MacScreenWindow>, MacScreenCaptureError> {
    if !screen_capture_access_granted() {
        return Err(MacScreenCaptureError::PermissionNotGranted);
    }
    let content = query_shareable_content()?;
    screen_windows_from_content(&content)
}

fn screen_displays_from_content(content: &SCShareableContent) -> Vec<MacScreenDisplay> {
    let displays = unsafe { content.displays() };
    let mut results = Vec::with_capacity(displays.count());
    for index in 0..displays.count() {
        let display = displays.objectAtIndex(index);
        results.push(screen_display(&display));
    }
    results
}

fn screen_windows_from_content(
    content: &SCShareableContent,
) -> Result<Vec<MacScreenWindow>, MacScreenCaptureError> {
    let windows = unsafe { content.windows() };
    let mut results = Vec::with_capacity(windows.count());
    for index in 0..windows.count() {
        let window = windows.objectAtIndex(index);
        // Layer zero is the normal application-window layer. Excluding hidden
        // windows and system overlays keeps IDs usable for interactive capture.
        if !unsafe { window.isOnScreen() } || unsafe { window.windowLayer() } != 0 {
            continue;
        }
        let point_pixel_scale = screen_window_point_pixel_scale(content, &window).ok_or(
            MacScreenCaptureError::WindowDisplayScaleUnavailable(unsafe { window.windowID() }),
        )?;
        let frame = unsafe { window.frame() };
        let info = screen_window(
            &window,
            frame.size.width,
            frame.size.height,
            point_pixel_scale,
        )?;
        if info.width_pixels > 0 && info.height_pixels > 0 {
            results.push(info);
        }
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

    match query_shareable_content().and_then(|content| {
        let displays = screen_displays_from_content(&content);
        let windows = screen_windows_from_content(&content)?;
        Ok((displays, windows))
    }) {
        Ok((displays, windows)) => {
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
                .with_fact("window_count", windows.len().to_string())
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
            for window in windows {
                records.push(
                    CapabilityRecord::new(
                        ResourceKind::ScreenCapture,
                        "screen-capture-kit",
                        EvidenceLevel::Probed,
                        None::<String>,
                    )
                    .with_fact("window_id", window.window_id.to_string())
                    .with_fact("title", window.title.unwrap_or_default())
                    .with_fact(
                        "application_name",
                        window.application_name.unwrap_or_default(),
                    )
                    .with_fact(
                        "bundle_identifier",
                        window.bundle_identifier.unwrap_or_default(),
                    )
                    .with_fact("width_pixels", window.width_pixels.to_string())
                    .with_fact("height_pixels", window.height_pixels.to_string())
                    .with_fact("on_screen", window.on_screen.to_string())
                    .with_fact("active", window.active.to_string())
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

fn desktop_independent_window_filter(window: &SCWindow) -> Retained<SCContentFilter> {
    // SAFETY: `window` is retained by its `SCShareableContent` owner and the
    // filter initializer retains the window for the lifetime of the stream.
    unsafe { SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), window) }
}

fn screen_window_point_pixel_scale(content: &SCShareableContent, window: &SCWindow) -> Option<f64> {
    // Shareable-content window frames and display frames are both in points.
    // Derive inventory dimensions from the display with the largest overlap;
    // capture itself uses ScreenCaptureKit's exact filter scale below.
    let window_frame = unsafe { window.frame() };
    if !window_frame.origin.x.is_finite()
        || !window_frame.origin.y.is_finite()
        || !window_frame.size.width.is_finite()
        || !window_frame.size.height.is_finite()
        || window_frame.size.width <= 0.0
        || window_frame.size.height <= 0.0
    {
        return None;
    }

    let displays = unsafe { content.displays() };
    let mut best: Option<(f64, f64)> = None;
    for index in 0..displays.count() {
        let display = displays.objectAtIndex(index);
        let display_frame = unsafe { display.frame() };
        let display_id = unsafe { display.displayID() };
        let display_width_points = unsafe { display.width() } as f64;
        let display_height_points = unsafe { display.height() } as f64;
        if display_width_points <= 0.0 || display_height_points <= 0.0 {
            continue;
        }
        let scale_x = CGDisplayPixelsWide(display_id) as f64 / display_width_points;
        let scale_y = CGDisplayPixelsHigh(display_id) as f64 / display_height_points;
        if !scale_x.is_finite() || !scale_y.is_finite() || scale_x <= 0.0 || scale_y <= 0.0 {
            continue;
        }

        let overlap_width = (window_frame.origin.x + window_frame.size.width)
            .min(display_frame.origin.x + display_frame.size.width)
            - window_frame.origin.x.max(display_frame.origin.x);
        let overlap_height = (window_frame.origin.y + window_frame.size.height)
            .min(display_frame.origin.y + display_frame.size.height)
            - window_frame.origin.y.max(display_frame.origin.y);
        let overlap_area = overlap_width.max(0.0) * overlap_height.max(0.0);
        if overlap_area > best.map_or(0.0, |(area, _)| area) {
            best = Some((overlap_area, (scale_x + scale_y) / 2.0));
        }
    }
    best.filter(|(overlap, _)| *overlap > 0.0)
        .map(|(_, scale)| scale)
}

fn screen_window(
    window: &SCWindow,
    width_points: f64,
    height_points: f64,
    point_pixel_scale: f64,
) -> Result<MacScreenWindow, MacScreenCaptureError> {
    // SAFETY: ScreenCaptureKit owns these immutable metadata objects while
    // their containing shareable-content instance remains alive.
    let window_id = unsafe { window.windowID() };
    let title = unsafe { window.title() }.map(|title| title.to_string());
    let application = unsafe { window.owningApplication() };
    let application_name = application
        .as_ref()
        .map(|application| unsafe { application.applicationName() }.to_string());
    let bundle_identifier = application
        .as_ref()
        .map(|application| unsafe { application.bundleIdentifier() }.to_string());
    let width_pixels = screen_dimension_pixels(width_points, point_pixel_scale);
    let height_pixels = screen_dimension_pixels(height_points, point_pixel_scale);
    let Some(width_pixels) = width_pixels else {
        return Err(MacScreenCaptureError::InvalidWindowDimensions {
            window_id,
            width_points,
            height_points,
            point_pixel_scale,
        });
    };
    let Some(height_pixels) = height_pixels else {
        return Err(MacScreenCaptureError::InvalidWindowDimensions {
            window_id,
            width_points,
            height_points,
            point_pixel_scale,
        });
    };
    Ok(MacScreenWindow {
        window_id,
        title,
        application_name,
        bundle_identifier,
        width_pixels,
        height_pixels,
        on_screen: unsafe { window.isOnScreen() },
        active: unsafe { window.isActive() },
    })
}

fn screen_dimension_pixels(points: f64, point_pixel_scale: f64) -> Option<usize> {
    if !points.is_finite()
        || points <= 0.0
        || !point_pixel_scale.is_finite()
        || point_pixel_scale <= 0.0
    {
        return None;
    }
    let pixels = (points * point_pixel_scale).ceil();
    if !pixels.is_finite() || pixels > usize::MAX as f64 {
        None
    } else {
        Some(pixels as usize)
    }
}

pub struct MacScreenCapture {
    stream: Option<Retained<SCStream>>,
    output: Option<Retained<ScreenStreamOutput>>,
    callback_queue: Option<DispatchRetained<DispatchQueue>>,
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    target: MacScreenCaptureTarget,
    shows_cursor: bool,
    release_sender: Option<SyncSender<VideoFrame>>,
    release_worker: Option<JoinHandle<()>>,
    is_capturing: bool,
    capture_state_uncertain: bool,
}

impl MacScreenCapture {
    /// Clock domain used for `VideoFrameMetadata::timestamp_ns` produced by
    /// this ScreenCaptureKit stream.
    pub fn timestamp_clock_domain(&self) -> MacTimestampClockDomain {
        MacTimestampClockDomain::HostClockNanoseconds
    }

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
        Self::start_with_filter(
            filter,
            MacScreenCaptureTarget::Display(display_info),
            config,
        )
    }

    /// Start a desktop-independent window stream by the `window_id` returned
    /// by [`discover_screen_windows`]. This does not open the system picker.
    /// The host must have completed AppKit initialization on the main thread;
    /// command-line hosts should run their AppKit launch lifecycle first.
    pub fn start_window(
        window_id: u32,
        config: MacScreenCaptureConfig,
    ) -> Result<Self, MacScreenCaptureError> {
        if !screen_capture_access_granted() {
            return Err(MacScreenCaptureError::PermissionNotGranted);
        }
        let content = query_shareable_content()?;
        let windows = unsafe { content.windows() };
        let window = (0..windows.count())
            .map(|index| windows.objectAtIndex(index))
            .find(|window| unsafe { window.windowID() } == window_id)
            .ok_or(MacScreenCaptureError::WindowIdNotFound(window_id))?;
        if !unsafe { window.isOnScreen() } || unsafe { window.windowLayer() } != 0 {
            return Err(MacScreenCaptureError::WindowNotCapturable(window_id));
        }
        let filter = desktop_independent_window_filter(&window);
        let content_rect = unsafe { filter.contentRect() };
        let window_info = screen_window(
            &window,
            content_rect.size.width,
            content_rect.size.height,
            f64::from(unsafe { filter.pointPixelScale() }),
        )?;
        Self::start_with_filter(filter, MacScreenCaptureTarget::Window(window_info), config)
    }

    fn start_with_filter(
        filter: Retained<SCContentFilter>,
        target: MacScreenCaptureTarget,
        config: MacScreenCaptureConfig,
    ) -> Result<Self, MacScreenCaptureError> {
        if config.dynamic_range != MacScreenCaptureDynamicRange::Sdr
            && !screen_capture_hdr_is_supported()
        {
            return Err(MacScreenCaptureError::HdrCaptureUnavailable);
        }
        // SAFETY: HDR presets are reached only after checking the documented
        // Apple-Silicon/macOS-15 availability; SDR uses the stable initializer.
        let stream_configuration = unsafe {
            match config.dynamic_range {
                MacScreenCaptureDynamicRange::Sdr => SCStreamConfiguration::new(),
                MacScreenCaptureDynamicRange::HdrLocalDisplay => {
                    SCStreamConfiguration::streamConfigurationWithPreset(
                        SCStreamConfigurationPreset::CaptureHDRStreamLocalDisplay,
                    )
                }
                MacScreenCaptureDynamicRange::HdrCanonicalDisplay => {
                    SCStreamConfiguration::streamConfigurationWithPreset(
                        SCStreamConfigurationPreset::CaptureHDRStreamCanonicalDisplay,
                    )
                }
            }
        };
        unsafe {
            stream_configuration.setWidth(target.width_pixels());
            stream_configuration.setHeight(target.height_pixels());
            match config.dynamic_range {
                MacScreenCaptureDynamicRange::Sdr => {
                    stream_configuration
                        .setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
                    stream_configuration.setCaptureDynamicRange(SCCaptureDynamicRange::SDR);
                }
                MacScreenCaptureDynamicRange::HdrLocalDisplay => {
                    stream_configuration
                        .setCaptureDynamicRange(SCCaptureDynamicRange::HDRLocalDisplay);
                    stream_configuration
                        .setPixelFormat(kCVPixelFormatType_420YpCbCr10BiPlanarFullRange);
                }
                MacScreenCaptureDynamicRange::HdrCanonicalDisplay => {
                    stream_configuration
                        .setCaptureDynamicRange(SCCaptureDynamicRange::HDRCanonicalDisplay);
                    stream_configuration
                        .setPixelFormat(kCVPixelFormatType_420YpCbCr10BiPlanarFullRange);
                }
            }
            stream_configuration.setQueueDepth(3);
            stream_configuration.setShowsCursor(config.shows_cursor);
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
            source_name: target.source_name(),
            source_identity: target.source_identity(),
            synchronization_clock: OnceLock::new(),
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
        // ScreenCaptureKit timestamps are expressed in this stream's own
        // synchronization clock. Retain it before capture starts so callbacks
        // can normalize their frames to the same host clock as CoreAudio.
        if let Some(clock) = unsafe { stream.synchronizationClock() } {
            let _ = output.ivars().synchronization_clock.set(clock);
            stats
                .synchronization_clock_available
                .store(true, Ordering::Relaxed);
        }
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
        // The cursor is a separate SCStreamConfiguration property (not part
        // of the pixel-format preset). Report the native configuration value.
        let shows_cursor = unsafe { stream_configuration.showsCursor() };

        let mut capture = Self {
            stream: Some(stream),
            output: Some(output),
            callback_queue: Some(callback_queue),
            frames,
            stats,
            target,
            shows_cursor,
            release_sender: Some(release_sender),
            release_worker: Some(release_worker),
            is_capturing: false,
            capture_state_uncertain: false,
        };
        if let Err(error) = capture.resume() {
            let _ = capture.stop();
            return Err(error);
        }
        Ok(capture)
    }

    pub fn target(&self) -> &MacScreenCaptureTarget {
        &self.target
    }

    pub fn display(&self) -> Option<&MacScreenDisplay> {
        match &self.target {
            MacScreenCaptureTarget::Display(display) => Some(display),
            MacScreenCaptureTarget::Window(_) | MacScreenCaptureTarget::Application(_) => None,
        }
    }

    pub fn window(&self) -> Option<&MacScreenWindow> {
        match &self.target {
            MacScreenCaptureTarget::Display(_) | MacScreenCaptureTarget::Application(_) => None,
            MacScreenCaptureTarget::Window(window) => Some(window),
        }
    }

    pub fn application(&self) -> Option<&MacScreenApplication> {
        match &self.target {
            MacScreenCaptureTarget::Application(application) => Some(application),
            MacScreenCaptureTarget::Display(_) | MacScreenCaptureTarget::Window(_) => None,
        }
    }

    pub fn try_next_frame(&self) -> Option<VideoFrame> {
        self.frames.try_pop()
    }

    pub fn metrics(&self) -> MacScreenCaptureMetrics {
        let callback_duration = self.stats.callback_duration.snapshot();
        MacScreenCaptureMetrics {
            callback_duration_samples: callback_duration.samples,
            callback_duration_p50_ns: callback_duration.p50_ns,
            callback_duration_p95_ns: callback_duration.p95_ns,
            callback_duration_p99_ns: callback_duration.p99_ns,
            callback_duration_max_ns: callback_duration.maximum_ns,
            is_capturing: self.is_capturing
                && self.stats.stream_failures.load(Ordering::Relaxed) == 0,
            shows_cursor: self.shows_cursor,
            frames_received: self.stats.received.load(Ordering::Relaxed),
            frames_complete: self.stats.complete.load(Ordering::Relaxed),
            frames_non_complete: self.stats.non_complete.load(Ordering::Relaxed),
            frames_missing_status: self.stats.missing_status.load(Ordering::Relaxed),
            frames_unknown_status: self.stats.unknown_status.load(Ordering::Relaxed),
            frames_rejected: self.stats.rejected.load(Ordering::Relaxed),
            last_rejected_pixel_format: match self
                .stats
                .last_rejected_pixel_format
                .load(Ordering::Relaxed)
            {
                0 => None,
                pixel_format => u32::try_from(pixel_format).ok(),
            },
            synchronization_clock_available: self
                .stats
                .synchronization_clock_available
                .load(Ordering::Relaxed),
            timestamp_fallbacks: self.stats.timestamp_fallbacks.load(Ordering::Relaxed),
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

    pub fn is_capturing(&self) -> bool {
        self.is_capturing && self.stats.stream_failures.load(Ordering::Relaxed) == 0
    }

    /// Stop the native ScreenCaptureKit stream while retaining its filter,
    /// output callback, synchronization clock and bounded queues for resume.
    pub fn pause(&mut self) -> Result<(), MacScreenCaptureError> {
        if self.stream_has_failed() {
            self.is_capturing = false;
            self.capture_state_uncertain = false;
            if let Some(callback_queue) = self.callback_queue.as_ref() {
                callback_queue.exec_sync(|| {});
            }
            self.release_queued_frames();
            return Ok(());
        }
        if !self.is_capturing && !self.capture_state_uncertain {
            return Ok(());
        }
        let stream = self
            .stream
            .as_ref()
            .expect("capturing screen session owns its ScreenCaptureKit stream");
        stop_stream(stream)?;
        if let Some(callback_queue) = self.callback_queue.as_ref() {
            callback_queue.exec_sync(|| {});
        }
        self.is_capturing = false;
        self.capture_state_uncertain = false;
        self.release_queued_frames();
        Ok(())
    }

    /// Restart the retained ScreenCaptureKit stream after a pause.
    pub fn resume(&mut self) -> Result<(), MacScreenCaptureError> {
        if self.stream_has_failed() {
            self.is_capturing = false;
            self.capture_state_uncertain = false;
            return Err(MacScreenCaptureError::StreamTerminated(
                self.stream_failure_message(),
            ));
        }
        if self.is_capturing {
            return Ok(());
        }
        if self.capture_state_uncertain {
            let stream = self
                .stream
                .as_ref()
                .expect("uncertain screen session owns its ScreenCaptureKit stream");
            stop_stream(stream)?;
            if let Some(callback_queue) = self.callback_queue.as_ref() {
                callback_queue.exec_sync(|| {});
            }
            self.capture_state_uncertain = false;
        }
        match self.start_stream() {
            Ok(()) => {
                self.is_capturing = true;
                if inject_startup_failure_after_stream_start() {
                    return Err(MacScreenCaptureError::StreamStart(
                        "injected startup failure after native stream start".to_owned(),
                    ));
                }
                Ok(())
            }
            Err(error) => {
                // A start timeout can leave the native state uncertain. A
                // later bounded retry first confirms stop before starting it.
                self.capture_state_uncertain = true;
                Err(error)
            }
        }
    }

    fn release_queued_frames(&self) {
        while let Some(frame) = self.frames.try_pop() {
            let Some(sender) = self.release_sender.as_ref() else {
                drop(frame);
                continue;
            };
            if let Err(TrySendError::Full(frame) | TrySendError::Disconnected(frame)) =
                sender.try_send(frame)
            {
                self.stats.release_overflows.fetch_add(1, Ordering::Relaxed);
                drop(frame);
            }
        }
    }

    pub fn stop(&mut self) -> Result<(), MacScreenCaptureError> {
        let mut first_error = None;
        if let Some(stream) = self.stream.take() {
            if self.is_capturing || self.capture_state_uncertain {
                // ScreenCaptureKit can stop a stream itself after its display
                // disappears. Calling stopCapture again then returns an error
                // even though the native stream is already gone.
                if !self.stream_has_failed()
                    && let Err(error) = stop_stream(&stream)
                    && !self.stream_has_failed()
                {
                    first_error = Some(error);
                }
            }
            self.is_capturing = false;
            self.capture_state_uncertain = false;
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
                } && !self.stream_has_failed()
                {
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

    fn stream_has_failed(&self) -> bool {
        self.stats.stream_failures.load(Ordering::Acquire) > 0
    }

    fn stream_failure_message(&self) -> String {
        self.stats
            .last_stream_error
            .lock()
            .expect("screen capture error mutex poisoned")
            .clone()
            .unwrap_or_else(|| "ScreenCaptureKit ended the stream".to_owned())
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

fn inject_startup_failure_after_stream_start() -> bool {
    #[cfg(feature = "test-fault-injection")]
    {
        static INJECTED: AtomicBool = AtomicBool::new(false);
        return std::env::var_os("SUPERIORTEAMS_TEST_SCREEN_FAIL_AFTER_STREAM_START").is_some()
            && !INJECTED.swap(true, Ordering::AcqRel);
    }
    #[cfg(not(feature = "test-fault-injection"))]
    {
        false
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
    source_name: String,
    source_identity: String,
    synchronization_clock: OnceLock<Retained<CMClock>>,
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
            stream: &SCStream,
            sample_buffer: &CMSampleBuffer,
            output_type: SCStreamOutputType,
        ) {
            if output_type != SCStreamOutputType::Screen {
                return;
            }
            let _callback_duration = self.ivars().stats.callback_duration.measure();
            self.ivars().stats.received.fetch_add(1, Ordering::Relaxed);
            match screen_sample_status(sample_buffer) {
                Some(SCFrameStatus::Complete) => {
                    self.ivars().stats.complete.fetch_add(1, Ordering::Relaxed);
                }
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
            let source_timestamp = unsafe { sample_buffer.presentation_time_stamp() };
            let mut synchronization_clock = self.ivars().synchronization_clock.get();
            if synchronization_clock.is_none()
                && let Some(clock) = unsafe { stream.synchronizationClock() }
            {
                let _ = self.ivars().synchronization_clock.set(clock);
                synchronization_clock = self.ivars().synchronization_clock.get();
                self.ivars()
                    .stats
                    .synchronization_clock_available
                    .store(synchronization_clock.is_some(), Ordering::Relaxed);
            }
            let presentation_time =
                synchronization_clock.and_then(|clock| to_host_clock_time(source_timestamp, clock));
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
            // helper uses the host-clock arrival timestamp when conversion is
            // unavailable.
            let invalid_timestamp = unsafe { objc2_core_media::kCMTimeInvalid };
            let presentation_time = presentation_time.unwrap_or(invalid_timestamp);
            let input_pixel_format = CVPixelBufferGetPixelFormatType(&pixel_buffer);
            let result = frame_from_pixel_buffer(
                pixel_buffer,
                &self.ivars().source_name,
                &self.ivars().source_identity,
                self.ivars()
                    .sequence
                    .fetch_add(1, Ordering::Relaxed)
                    .saturating_add(1),
                presentation_time,
                u128::from(arrival_time_ns),
            );
            let Ok((metadata, resource)) = result else {
                self.ivars()
                    .stats
                    .last_rejected_pixel_format
                    .store(u64::from(input_pixel_format), Ordering::Relaxed);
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

#[derive(Clone, Debug, PartialEq)]
pub enum MacScreenCaptureError {
    PermissionNotGranted,
    HdrCaptureUnavailable,
    PickerUnavailable,
    PickerMustRunOnMainThread,
    PickerAlreadyPresented,
    PickerNotPresented,
    PickerCancelled,
    PickerStart(String),
    PickerSelectionInvalid(String),
    InvalidPickerDimensions {
        width_points: f64,
        height_points: f64,
        point_pixel_scale: f64,
    },
    ContentQuery(String),
    ContentQueryTimeout,
    ContentQueryDisconnected,
    NoShareableDisplay,
    DisplayIndexOutOfRange {
        requested: usize,
        count: usize,
    },
    InvalidDisplayDimensions {
        width: usize,
        height: usize,
    },
    WindowIdNotFound(u32),
    WindowNotCapturable(u32),
    WindowDisplayScaleUnavailable(u32),
    InvalidWindowDimensions {
        window_id: u32,
        width_points: f64,
        height_points: f64,
        point_pixel_scale: f64,
    },
    Queue(VideoFrameQueueError),
    ReleaseWorkerStart(String),
    ReleaseWorkerPanicked,
    StreamSetup(String),
    StreamStart(String),
    StreamStartTimeout,
    StreamStartDisconnected,
    StreamTerminated(String),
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
            Self::HdrCaptureUnavailable => formatter.write_str(
                "ScreenCaptureKit HDR capture requires Apple Silicon and macOS 15 or later",
            ),
            Self::PickerUnavailable => formatter.write_str("the macOS system content-sharing picker requires macOS 14 or later"),
            Self::PickerMustRunOnMainThread => formatter.write_str("the macOS system content-sharing picker must run on the AppKit main thread"),
            Self::PickerAlreadyPresented => formatter.write_str("the ScreenCaptureKit content picker is already presented"),
            Self::PickerNotPresented => formatter.write_str("present the ScreenCaptureKit content picker before polling for a selection"),
            Self::PickerCancelled => formatter.write_str("ScreenCaptureKit content selection was cancelled"),
            Self::PickerStart(error) => write!(formatter, "macOS could not start the ScreenCaptureKit content picker: {error}"),
            Self::PickerSelectionInvalid(error) => write!(formatter, "ScreenCaptureKit returned an unusable picker selection: {error}"),
            Self::InvalidPickerDimensions { width_points, height_points, point_pixel_scale } => write!(formatter, "ScreenCaptureKit picker selection has invalid dimensions {width_points}x{height_points} points at scale {point_pixel_scale}"),
            Self::ContentQuery(error) => write!(formatter, "ScreenCaptureKit content query failed: {error}"),
            Self::ContentQueryTimeout => formatter.write_str("ScreenCaptureKit content query timed out"),
            Self::ContentQueryDisconnected => formatter.write_str("ScreenCaptureKit content query ended without a result"),
            Self::NoShareableDisplay => formatter.write_str("ScreenCaptureKit found no shareable display"),
            Self::DisplayIndexOutOfRange { requested, count } => write!(formatter, "display index {requested} is outside the available range (count: {count})"),
            Self::InvalidDisplayDimensions { width, height } => write!(formatter, "ScreenCaptureKit display has invalid pixel dimensions {width}x{height}"),
            Self::WindowIdNotFound(window_id) => write!(formatter, "ScreenCaptureKit window ID {window_id} is no longer available"),
            Self::WindowNotCapturable(window_id) => write!(formatter, "ScreenCaptureKit window ID {window_id} is not an on-screen application window"),
            Self::WindowDisplayScaleUnavailable(window_id) => write!(formatter, "could not determine the display scale for ScreenCaptureKit window {window_id}"),
            Self::InvalidWindowDimensions { window_id, width_points, height_points, point_pixel_scale } => write!(formatter, "ScreenCaptureKit window {window_id} has invalid dimensions {width_points}x{height_points} points at scale {point_pixel_scale}"),
            Self::Queue(error) => write!(formatter, "invalid screen frame queue: {error}"),
            Self::ReleaseWorkerStart(error) => write!(formatter, "could not start screen-frame release worker: {error}"),
            Self::ReleaseWorkerPanicked => formatter.write_str("screen-frame release worker panicked"),
            Self::StreamSetup(error) => write!(formatter, "ScreenCaptureKit stream setup failed: {error}"),
            Self::StreamStart(error) => write!(formatter, "ScreenCaptureKit could not start capture: {error}"),
            Self::StreamStartTimeout => formatter.write_str("ScreenCaptureKit capture start timed out"),
            Self::StreamStartDisconnected => formatter.write_str("ScreenCaptureKit capture start ended without a result"),
            Self::StreamTerminated(error) => write!(formatter, "ScreenCaptureKit stream ended before it could be resumed: {error}"),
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
