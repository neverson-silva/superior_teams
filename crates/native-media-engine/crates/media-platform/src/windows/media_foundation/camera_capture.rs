use std::any::Any;
use std::marker::PhantomData;
use std::ptr;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use super::{ActivationArray, ComApartment, attribute_string, create_attributes};
use superiorteams_media_core::frame::{
    Colorimetry, NativeFrameResource, NativeResourceKind, PixelFormat, VideoFormat, VideoFrame,
    VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_core::video_queue::{
    VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics,
};
use windows::Win32::Foundation::{E_FAIL, E_NOINTERFACE, E_POINTER, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFDXGIBuffer, IMFMediaSource, IMFMediaType, IMFSample, IMFSourceReader,
    IMFSourceReaderCallback, IMFSourceReaderCallback_Impl, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_E_ATTRIBUTENOTFOUND,
    MF_E_INVALIDMEDIATYPE, MF_E_NO_MORE_TYPES, MF_LOW_LATENCY, MF_MT_DEFAULT_STRIDE,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_SUBTYPE, MF_READWRITE_DISABLE_CONVERTERS,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READER_ASYNC_CALLBACK,
    MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READER_DISABLE_DXVA,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READER_FLAG, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR,
    MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED, MF_VERSION, MFCreateDXGIDeviceManager,
    MFCreateSourceReaderFromMediaSource, MFEnumDeviceSources, MFSTARTUP_FULL, MFShutdown,
    MFStartup, MFVideoFormat_NV12, MFVideoFormat_P010, MFVideoFormat_YUY2,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IGlobalInterfaceTable};
use windows::core::{Error, GUID, HRESULT, Interface, Ref, Result, implement};

const CLSID_STD_GLOBAL_INTERFACE_TABLE: GUID =
    GUID::from_u128(0x00000323_0000_0000_c000_000000000046);
const MAX_NATIVE_MEDIA_TYPES: u32 = 128;
const STOP_FLUSH_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaFoundationD3dPolicy {
    /// Use a hardware D3D11 device when available. If creation fails, the
    /// capture continues with Media Foundation's native sample storage and
    /// reports the D3D initialization HRESULT in its metrics.
    PreferHardware,
    /// Fail capture if a hardware D3D11 device manager cannot be created.
    RequireHardware,
    /// Do not create a D3D11 device manager. Media Foundation samples remain
    /// native and their actual buffer type is reported for each frame.
    SystemMemory,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MediaFoundationVideoFormatRequest {
    pub pixel_format: PixelFormat,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug)]
pub struct MediaFoundationCameraCaptureConfig {
    /// Exact symbolic link returned by the passive Media Foundation inventory.
    /// A stale link is rejected; another camera is never selected silently.
    pub device_symbolic_link: String,
    pub queue_capacity: usize,
    /// When set, the exact native camera media type is required. No conversion
    /// or alternative resolution is selected if it is unavailable.
    pub requested_format: Option<MediaFoundationVideoFormatRequest>,
    pub d3d_policy: MediaFoundationD3dPolicy,
}

impl MediaFoundationCameraCaptureConfig {
    pub fn new(device_symbolic_link: impl Into<String>) -> Self {
        Self {
            device_symbolic_link: device_symbolic_link.into(),
            queue_capacity: 3,
            requested_format: None,
            d3d_policy: MediaFoundationD3dPolicy::PreferHardware,
        }
    }
}

#[derive(Debug)]
pub enum MediaFoundationCameraCaptureError {
    EmptyDeviceSymbolicLink,
    InvalidQueueCapacity(VideoFrameQueueError),
    Native { stage: &'static str, hresult: u32 },
    DeviceNotFound(String),
    NoSupportedNativeFormat,
    RequestedNativeFormatNotFound(MediaFoundationVideoFormatRequest),
    UnsupportedNativeFormat(String),
    D3dDeviceRequired { hresult: u32 },
    RuntimeWorkerStart(String),
    CallbackFailure { hresult: u32 },
    FlushTimeout,
}

impl std::fmt::Display for MediaFoundationCameraCaptureError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyDeviceSymbolicLink => formatter.write_str("camera symbolic link is empty"),
            Self::InvalidQueueCapacity(error) => write!(formatter, "invalid frame queue: {error}"),
            Self::Native { stage, hresult } => {
                write!(formatter, "{stage} failed (HRESULT 0x{hresult:08X})")
            }
            Self::DeviceNotFound(link) => {
                write!(formatter, "Media Foundation camera not found: {link}")
            }
            Self::NoSupportedNativeFormat => formatter
                .write_str("camera exposes no supported native NV12, P010, or YUY2 media type"),
            Self::RequestedNativeFormatNotFound(request) => write!(
                formatter,
                "camera does not expose requested native {:?} {}x{} format",
                request.pixel_format, request.width, request.height
            ),
            Self::UnsupportedNativeFormat(reason) => {
                write!(
                    formatter,
                    "unsupported Media Foundation camera format: {reason}"
                )
            }
            Self::D3dDeviceRequired { hresult } => write!(
                formatter,
                "hardware D3D11 device manager is required but unavailable (HRESULT 0x{hresult:08X})"
            ),
            Self::RuntimeWorkerStart(reason) => {
                write!(
                    formatter,
                    "could not start Media Foundation runtime reaper: {reason}"
                )
            }
            Self::CallbackFailure { hresult } => write!(
                formatter,
                "Media Foundation camera callback failed (HRESULT 0x{hresult:08X})"
            ),
            Self::FlushTimeout => formatter.write_str(
                "Media Foundation did not acknowledge Source Reader Flush within two seconds",
            ),
        }
    }
}

impl std::error::Error for MediaFoundationCameraCaptureError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaFoundationCameraCaptureMetrics {
    pub frames_received: u64,
    pub frames_rejected: u64,
    pub dxgi_samples: u64,
    pub non_dxgi_samples: u64,
    pub device_adapter_mismatch_samples: u64,
    pub d3d_device_manager_enabled: bool,
    pub d3d_device_manager_disabled_by_policy: bool,
    pub d3d_device_manager_failure_hresult: Option<u32>,
    pub requested_adapter_luid: Option<String>,
    pub callback_failure_hresult: Option<u32>,
    pub cleanup_failure_count: u64,
    pub cleanup_last_hresult: Option<u32>,
    pub stream_ended: bool,
    pub stopped: bool,
    pub queue: VideoFrameQueueMetrics,
}

pub struct MediaFoundationCameraCapture {
    frames: Arc<VideoFrameQueue>,
    shared: Arc<CaptureShared>,
    runtime: Option<Arc<CameraRuntime>>,
    d3d_manager: Option<Rc<D3dDeviceManager>>,
    reader_cookie: Option<u32>,
    source_cookie: Option<u32>,
    stopped: bool,
}

impl MediaFoundationCameraCapture {
    /// Opens exactly the camera selected by `device_symbolic_link` and starts
    /// asynchronous Source Reader capture. This explicit API may trigger the
    /// Windows camera privacy consent flow. Passive inventory does not.
    pub fn start(
        config: MediaFoundationCameraCaptureConfig,
    ) -> std::result::Result<Self, MediaFoundationCameraCaptureError> {
        if config.device_symbolic_link.trim().is_empty() {
            return Err(MediaFoundationCameraCaptureError::EmptyDeviceSymbolicLink);
        }
        let frames = Arc::new(
            VideoFrameQueue::new(config.queue_capacity)
                .map_err(MediaFoundationCameraCaptureError::InvalidQueueCapacity)?,
        );
        let stats = Arc::new(CaptureStats::default());
        let _apartment = ComApartment::initialize()
            .map_err(|error| native_error("COM initialization", &error))?;
        let runtime = Arc::new(CameraRuntime::initialize(Arc::clone(&stats))?);

        let activation = find_camera_activation(&config.device_symbolic_link)?;
        let source: IMFMediaSource = unsafe {
            activation
                .ActivateObject()
                .map_err(|error| native_error("camera activation", &error))?
        };
        let mut source_guard = MediaSourceShutdown {
            source: Some(source.clone()),
            stats: Arc::clone(&stats),
        };

        let d3d = match config.d3d_policy {
            MediaFoundationD3dPolicy::SystemMemory => {
                stats
                    .d3d_manager_disabled_by_policy
                    .store(true, Ordering::Release);
                None
            }
            MediaFoundationD3dPolicy::PreferHardware => match create_hardware_device_manager() {
                Ok(manager) => Some(manager),
                Err(error) => {
                    stats
                        .d3d_manager_failure_hresult
                        .store(hresult_value(&error), Ordering::Release);
                    None
                }
            },
            MediaFoundationD3dPolicy::RequireHardware => {
                Some(create_hardware_device_manager().map_err(|error| {
                    MediaFoundationCameraCaptureError::D3dDeviceRequired {
                        hresult: hresult_value(&error),
                    }
                })?)
            }
        }
        .map(Rc::new);
        if let Some(manager) = d3d.as_ref() {
            stats.d3d_manager_enabled.store(true, Ordering::Release);
            *stats
                .requested_adapter_luid
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(manager.adapter_luid.clone());
        }

        let shared = Arc::new(CaptureShared::new(
            Arc::clone(&frames),
            Arc::clone(&stats),
            Arc::clone(&runtime),
        ));
        let callback: IMFSourceReaderCallback = SourceReaderCallback {
            shared: Arc::clone(&shared),
        }
        .into();
        let attributes = create_reader_attributes(&callback, d3d.as_deref())?;
        let reader = unsafe {
            MFCreateSourceReaderFromMediaSource(&source, &attributes)
                .map_err(|error| native_error("MFCreateSourceReaderFromMediaSource", &error))?
        };

        unsafe {
            reader
                .SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true)
                .map_err(|error| native_error("Source Reader video stream selection", &error))?;
        }
        let candidate = select_native_media_type(&reader, config.requested_format)?;
        unsafe {
            reader
                .SetCurrentMediaType(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    None,
                    &candidate.media_type,
                )
                .map_err(|error| {
                    native_error("selecting the exact native camera format", &error)
                })?;
        }
        let current_type = unsafe {
            reader
                .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
                .map_err(|error| native_error("reading selected camera format", &error))?
        };
        let current_format = parse_supported_video_format(&current_type).map_err(|error| {
            MediaFoundationCameraCaptureError::UnsupportedNativeFormat(error.to_string())
        })?;
        if current_format != candidate.format {
            return Err(MediaFoundationCameraCaptureError::UnsupportedNativeFormat(
                "Source Reader changed the selected native media type".to_owned(),
            ));
        }
        *shared.format.lock().unwrap_or_else(|e| e.into_inner()) = Some(candidate.format.clone());

        let git = global_interface_table()
            .map_err(|error| native_error("Global Interface Table creation", &error))?;
        let reader_cookie = unsafe {
            git.RegisterInterfaceInGlobal(&reader, &IMFSourceReader::IID)
                .map_err(|error| {
                    native_error(
                        "registering Source Reader in the Global Interface Table",
                        &error,
                    )
                })?
        };
        let source_cookie =
            match unsafe { git.RegisterInterfaceInGlobal(&source, &IMFMediaSource::IID) } {
                Ok(cookie) => cookie,
                Err(error) => {
                    let _ = unsafe { git.RevokeInterfaceFromGlobal(reader_cookie) };
                    return Err(native_error(
                        "registering camera source in the Global Interface Table",
                        &error,
                    ));
                }
            };
        shared.reader_cookie.store(reader_cookie, Ordering::Release);

        unsafe {
            if let Err(error) = reader.ReadSample(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                0,
                None,
                None,
                None,
                None,
            ) {
                let _ = git.RevokeInterfaceFromGlobal(reader_cookie);
                let _ = git.RevokeInterfaceFromGlobal(source_cookie);
                return Err(native_error(
                    "starting asynchronous Source Reader capture",
                    &error,
                ));
            }
        }
        source_guard.source = None;

        Ok(Self {
            frames,
            shared,
            runtime: Some(runtime),
            d3d_manager: d3d,
            reader_cookie: Some(reader_cookie),
            source_cookie: Some(source_cookie),
            stopped: false,
        })
    }

    pub fn try_next_frame(&self) -> Option<VideoFrame> {
        self.frames.try_pop()
    }

    /// Returns a clone of the exact DXGI device manager supplied to the Source
    /// Reader, so a codec can consume the camera's D3D surfaces on the same
    /// device instead of creating a second device and forcing an interop copy.
    pub fn d3d_device_manager(&self) -> Option<MediaFoundationD3dDeviceManager> {
        self.d3d_manager
            .as_ref()
            .map(|inner| MediaFoundationD3dDeviceManager {
                inner: Rc::clone(inner),
                _thread_affine: PhantomData,
            })
    }

    pub fn metrics(&self) -> MediaFoundationCameraCaptureMetrics {
        let d3d_failure = self
            .shared
            .stats
            .d3d_manager_failure_hresult
            .load(Ordering::Acquire);
        let callback_failure = self
            .shared
            .stats
            .callback_failure_hresult
            .load(Ordering::Acquire);
        let cleanup_hresult = self
            .shared
            .stats
            .cleanup_last_hresult
            .load(Ordering::Acquire);
        MediaFoundationCameraCaptureMetrics {
            frames_received: self.shared.stats.frames_received.load(Ordering::Relaxed),
            frames_rejected: self.shared.stats.frames_rejected.load(Ordering::Relaxed),
            dxgi_samples: self.shared.stats.dxgi_samples.load(Ordering::Relaxed),
            non_dxgi_samples: self.shared.stats.non_dxgi_samples.load(Ordering::Relaxed),
            device_adapter_mismatch_samples: self
                .shared
                .stats
                .device_adapter_mismatch_samples
                .load(Ordering::Relaxed),
            d3d_device_manager_enabled: self
                .shared
                .stats
                .d3d_manager_enabled
                .load(Ordering::Acquire),
            d3d_device_manager_disabled_by_policy: self
                .shared
                .stats
                .d3d_manager_disabled_by_policy
                .load(Ordering::Acquire),
            d3d_device_manager_failure_hresult: nonzero_hresult(d3d_failure),
            requested_adapter_luid: self
                .shared
                .stats
                .requested_adapter_luid
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            callback_failure_hresult: (callback_failure != 0).then_some(callback_failure as u32),
            cleanup_failure_count: self
                .shared
                .stats
                .cleanup_failure_count
                .load(Ordering::Relaxed),
            cleanup_last_hresult: nonzero_hresult(cleanup_hresult),
            stream_ended: self.shared.stats.stream_ended.load(Ordering::Acquire),
            stopped: self.stopped,
            queue: self.frames.metrics(),
        }
    }

    /// Flushes the asynchronous read, shuts down the exact camera source and
    /// unregisters its COM interfaces. It is safe to call more than once.
    pub fn stop(&mut self) -> std::result::Result<(), MediaFoundationCameraCaptureError> {
        if self.stopped {
            return Ok(());
        }
        self.shared.stopping.store(true, Ordering::Release);
        let _apartment = ComApartment::initialize()
            .map_err(|error| native_error("COM initialization during camera stop", &error))?;
        let git = global_interface_table().map_err(|error| {
            native_error("Global Interface Table access during camera stop", &error)
        })?;
        let mut first_error = None;

        if let Some(cookie) = self.reader_cookie.take() {
            match get_interface::<IMFSourceReader>(&git, cookie) {
                Ok(reader) => {
                    *self
                        .shared
                        .flush_completed
                        .0
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = false;
                    let flush_result = {
                        let _request_gate = self
                            .shared
                            .request_gate
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        unsafe { reader.Flush(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32) }
                    };
                    if let Err(error) = flush_result {
                        first_error
                            .get_or_insert_with(|| native_error("Source Reader Flush", &error));
                    } else if !self.shared.wait_for_flush(STOP_FLUSH_TIMEOUT) {
                        first_error.get_or_insert(MediaFoundationCameraCaptureError::FlushTimeout);
                    }
                }
                Err(error) => {
                    first_error.get_or_insert_with(|| {
                        native_error("retrieving Source Reader for stop", &error)
                    });
                }
            }
            if let Err(error) = unsafe { git.RevokeInterfaceFromGlobal(cookie) } {
                self.shared.stats.record_cleanup_failure(&error);
                first_error
                    .get_or_insert_with(|| native_error("unregistering Source Reader", &error));
            }
        }

        if let Some(cookie) = self.source_cookie.take() {
            match get_interface::<IMFMediaSource>(&git, cookie) {
                Ok(source) => {
                    if let Err(error) = unsafe { source.Shutdown() } {
                        first_error.get_or_insert_with(|| {
                            native_error("shutting down camera source", &error)
                        });
                    }
                }
                Err(error) => {
                    first_error.get_or_insert_with(|| {
                        native_error("retrieving camera source for shutdown", &error)
                    });
                }
            }
            if let Err(error) = unsafe { git.RevokeInterfaceFromGlobal(cookie) } {
                self.shared.stats.record_cleanup_failure(&error);
                first_error
                    .get_or_insert_with(|| native_error("unregistering camera source", &error));
            }
        }

        self.runtime.take();
        self.stopped = true;
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Drop for MediaFoundationCameraCapture {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub struct MediaFoundationCameraFrame {
    sample_cookie: u32,
    storage: NativeResourceKind,
    device_identity: Option<String>,
    runtime: Arc<CameraRuntime>,
    stats: Arc<CaptureStats>,
}

impl MediaFoundationCameraFrame {
    /// Retrieves the sample through COM's Global Interface Table on the
    /// calling thread. The callback runs in that thread's apartment, so the
    /// COM interface is never moved across Rust threads.
    pub fn with_sample<T>(&self, callback: impl FnOnce(&IMFSample) -> T) -> Result<T> {
        let _apartment = ComApartment::initialize()?;
        let git = global_interface_table()?;
        let sample = get_interface::<IMFSample>(&git, self.sample_cookie)?;
        Ok(callback(&sample))
    }

    /// Gives a consumer every thread-local D3D11 texture contained in this
    /// sample. `None` means the sample is native but not D3D11; this method
    /// never copies or converts it.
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

/// A D3D11 buffer borrowed from an `IMFSample` for the duration of
/// `with_d3d11_buffers`. COM texture ownership remains apartment-local.
pub struct MediaFoundationD3d11Buffer {
    texture: ID3D11Texture2D,
    subresource_index: u32,
    device_identity: String,
}

/// A retained reference to the camera Source Reader's D3D11 manager. Keep this
/// on its creating thread and pass it to a Media Foundation codec session to
/// preserve device identity across capture and transform.
pub struct MediaFoundationD3dDeviceManager {
    pub(super) inner: Rc<D3dDeviceManager>,
    _thread_affine: PhantomData<Rc<()>>,
}

impl MediaFoundationD3dDeviceManager {
    pub fn adapter_luid(&self) -> &str {
        &self.inner.adapter_luid
    }
}

impl MediaFoundationD3d11Buffer {
    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    pub fn subresource_index(&self) -> u32 {
        self.subresource_index
    }

    pub fn device_identity(&self) -> &str {
        &self.device_identity
    }
}

impl NativeFrameResource for MediaFoundationCameraFrame {
    fn resource_kind(&self) -> NativeResourceKind {
        self.storage
    }

    fn device_identity(&self) -> Option<&str> {
        self.device_identity.as_deref()
    }

    fn debug_label(&self) -> &str {
        "Media Foundation camera IMFSample"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Drop for MediaFoundationCameraFrame {
    fn drop(&mut self) {
        let result = (|| {
            let _apartment = ComApartment::initialize()?;
            let git = global_interface_table()?;
            unsafe { git.RevokeInterfaceFromGlobal(self.sample_cookie) }
        })();
        if let Err(error) = result {
            self.stats.record_cleanup_failure(&error);
        }
        // Keep the Media Foundation runtime alive until after the sample has
        // been revoked from the process-wide COM table.
        let _ = &self.runtime;
    }
}

struct CaptureShared {
    frames: Arc<VideoFrameQueue>,
    stats: Arc<CaptureStats>,
    runtime: Arc<CameraRuntime>,
    format: Mutex<Option<VideoFormat>>,
    sequence: AtomicU64,
    reader_cookie: AtomicU32,
    stopping: AtomicBool,
    request_gate: Mutex<()>,
    flush_completed: (Mutex<bool>, Condvar),
}

impl CaptureShared {
    fn new(
        frames: Arc<VideoFrameQueue>,
        stats: Arc<CaptureStats>,
        runtime: Arc<CameraRuntime>,
    ) -> Self {
        Self {
            frames,
            stats,
            runtime,
            format: Mutex::new(None),
            sequence: AtomicU64::new(0),
            reader_cookie: AtomicU32::new(0),
            stopping: AtomicBool::new(false),
            request_gate: Mutex::new(()),
            flush_completed: (Mutex::new(false), Condvar::new()),
        }
    }

    fn wait_for_flush(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut completed = self
            .flush_completed
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while !*completed {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, timed_out) = self
                .flush_completed
                .1
                .wait_timeout(completed, deadline.saturating_duration_since(now))
                .unwrap_or_else(|error| error.into_inner());
            completed = next;
            if timed_out.timed_out() && !*completed {
                return false;
            }
        }
        true
    }

    fn fail(&self, hresult: HRESULT) {
        self.stats
            .callback_failure_hresult
            .compare_exchange(0, hresult.0, Ordering::AcqRel, Ordering::Acquire)
            .ok();
        self.stopping.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct CaptureStats {
    frames_received: AtomicU64,
    frames_rejected: AtomicU64,
    dxgi_samples: AtomicU64,
    non_dxgi_samples: AtomicU64,
    device_adapter_mismatch_samples: AtomicU64,
    d3d_manager_enabled: AtomicBool,
    d3d_manager_disabled_by_policy: AtomicBool,
    d3d_manager_failure_hresult: AtomicU32,
    requested_adapter_luid: Mutex<Option<String>>,
    callback_failure_hresult: AtomicI32,
    pub(super) cleanup_failure_count: AtomicU64,
    pub(super) cleanup_last_hresult: AtomicU32,
    stream_ended: AtomicBool,
}

impl CaptureStats {
    fn record_cleanup_failure(&self, error: &Error) {
        self.cleanup_failure_count.fetch_add(1, Ordering::Relaxed);
        self.cleanup_last_hresult
            .store(hresult_value(error), Ordering::Release);
    }
}

pub(super) struct CameraRuntime {
    stats: Arc<CaptureStats>,
    manager: SyncSender<RuntimeCommand>,
}

impl CameraRuntime {
    pub(super) fn initialize(
        stats: Arc<CaptureStats>,
    ) -> std::result::Result<Self, MediaFoundationCameraCaptureError> {
        let manager = media_foundation_runtime_manager()?;
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        manager
            .send(RuntimeCommand::Acquire(reply_tx))
            .map_err(|_| MediaFoundationCameraCaptureError::Native {
                stage: "Media Foundation runtime worker disconnected",
                hresult: E_FAIL.0 as u32,
            })?;
        let startup = reply_rx
            .recv()
            .map_err(|_| MediaFoundationCameraCaptureError::Native {
                stage: "Media Foundation runtime worker dropped its startup reply",
                hresult: E_FAIL.0 as u32,
            })?;
        startup.map_err(|hresult| MediaFoundationCameraCaptureError::Native {
            stage: "Media Foundation startup",
            hresult,
        })?;
        Ok(Self { stats, manager })
    }
}

impl Drop for CameraRuntime {
    fn drop(&mut self) {
        if self
            .manager
            .send(RuntimeCommand::Release(Arc::clone(&self.stats)))
            .is_err()
        {
            self.stats
                .record_cleanup_failure(&Error::from_hresult(E_FAIL));
        }
    }
}

enum RuntimeCommand {
    Acquire(SyncSender<std::result::Result<(), u32>>),
    Release(Arc<CaptureStats>),
}

fn media_foundation_runtime_manager()
-> std::result::Result<SyncSender<RuntimeCommand>, MediaFoundationCameraCaptureError> {
    static MANAGER: OnceLock<SyncSender<RuntimeCommand>> = OnceLock::new();
    if let Some(manager) = MANAGER.get() {
        return Ok(manager.clone());
    }

    let (manager, commands) = mpsc::sync_channel(32);
    thread::Builder::new()
        .name("superiorteams-mf-runtime".to_owned())
        .spawn(move || {
            let mut leases = 0_u64;
            while let Ok(command) = commands.recv() {
                match command {
                    RuntimeCommand::Acquire(reply) => {
                        let startup = if leases == 0 {
                            unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }
                                .map_err(|error| hresult_value(&error))
                        } else {
                            Ok(())
                        };
                        if startup.is_ok() {
                            leases += 1;
                        }
                        let _ = reply.send(startup);
                    }
                    RuntimeCommand::Release(stats) => {
                        if leases == 0 {
                            stats.record_cleanup_failure(&Error::from_hresult(E_FAIL));
                            continue;
                        }
                        leases -= 1;
                        if leases == 0 {
                            if let Err(error) = unsafe { MFShutdown() } {
                                stats.record_cleanup_failure(&error);
                            }
                        }
                    }
                }
            }
        })
        .map_err(|error| {
            MediaFoundationCameraCaptureError::RuntimeWorkerStart(error.to_string())
        })?;

    match MANAGER.set(manager.clone()) {
        Ok(()) => Ok(manager),
        Err(manager) => {
            drop(manager);
            MANAGER.get().cloned().ok_or_else(|| {
                MediaFoundationCameraCaptureError::RuntimeWorkerStart(
                    "runtime worker race did not publish an active sender".to_owned(),
                )
            })
        }
    }
}

#[implement(IMFSourceReaderCallback)]
struct SourceReaderCallback {
    shared: Arc<CaptureShared>,
}

impl IMFSourceReaderCallback_Impl for SourceReaderCallback_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _stream_index: u32,
        stream_flags: u32,
        timestamp_100ns: i64,
        sample: Ref<IMFSample>,
    ) -> Result<()> {
        let _apartment = ComApartment::initialize()?;
        if self.shared.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        if status.is_err() {
            self.shared.fail(status);
            return Err(Error::from_hresult(status));
        }
        let flags = MF_SOURCE_READER_FLAG(stream_flags as i32);
        if flags.contains(MF_SOURCE_READERF_ERROR) {
            self.shared.fail(E_FAIL);
            return Err(Error::from_hresult(E_FAIL));
        }
        if flags.contains(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED)
            || flags.contains(MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED)
        {
            match current_source_reader_format_matches(&self.shared) {
                Ok(true) => {}
                Ok(false) => {
                    self.shared.fail(MF_E_INVALIDMEDIATYPE);
                    return Err(Error::from_hresult(MF_E_INVALIDMEDIATYPE));
                }
                Err(error) => {
                    self.shared.fail(error.code());
                    return Err(error);
                }
            }
        }
        if flags.contains(MF_SOURCE_READERF_ENDOFSTREAM) {
            self.shared
                .stats
                .stream_ended
                .store(true, Ordering::Release);
            return Ok(());
        }

        if let Some(sample) = sample.as_ref() {
            if timestamp_100ns < 0 {
                self.shared
                    .stats
                    .frames_rejected
                    .fetch_add(1, Ordering::Relaxed);
            } else if let Err(error) = self.publish_sample(sample, timestamp_100ns as u64) {
                self.shared.fail(error.code());
                return Err(error);
            }
        }

        if self.shared.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        let reader_cookie = self.shared.reader_cookie.load(Ordering::Acquire);
        if reader_cookie == 0 {
            self.shared.fail(E_POINTER);
            return Err(Error::from_hresult(E_POINTER));
        }
        let _request_gate = self
            .shared
            .request_gate
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if self.shared.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        let git = global_interface_table()?;
        let reader = get_interface::<IMFSourceReader>(&git, reader_cookie)?;
        unsafe {
            reader.ReadSample(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                0,
                None,
                None,
                None,
                None,
            )?;
        }
        Ok(())
    }

    fn OnFlush(&self, _stream_index: u32) -> Result<()> {
        *self
            .shared
            .flush_completed
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = true;
        self.shared.flush_completed.1.notify_all();
        Ok(())
    }

    fn OnEvent(
        &self,
        _stream_index: u32,
        _event: Ref<windows::Win32::Media::MediaFoundation::IMFMediaEvent>,
    ) -> Result<()> {
        Ok(())
    }
}

impl SourceReaderCallback_Impl {
    fn publish_sample(&self, sample: &IMFSample, timestamp_100ns: u64) -> Result<()> {
        let format = self
            .shared
            .format
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .ok_or_else(|| Error::from_hresult(E_POINTER))?;
        let timestamp_ns = timestamp_100ns
            .checked_mul(100)
            .ok_or_else(|| Error::from_hresult(E_POINTER))?;
        let buffers = d3d11_buffers(sample)?;
        let device_identity = buffers
            .first()
            .map(|buffer| buffer.device_identity().to_owned())
            .filter(|first| {
                buffers
                    .iter()
                    .all(|buffer| buffer.device_identity() == first)
            });
        let (storage, device_identity) = if buffers.is_empty() {
            self.shared
                .stats
                .non_dxgi_samples
                .fetch_add(1, Ordering::Relaxed);
            (NativeResourceKind::Opaque, None)
        } else {
            let requested_luid = self
                .shared
                .stats
                .requested_adapter_luid
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            let mixed_devices = device_identity.is_none();
            let requested_device_mismatch = requested_luid.as_ref().is_some_and(|requested| {
                buffers
                    .iter()
                    .any(|buffer| buffer.device_identity() != requested)
            });
            if mixed_devices || requested_device_mismatch {
                self.shared
                    .stats
                    .device_adapter_mismatch_samples
                    .fetch_add(1, Ordering::Relaxed);
            }
            self.shared
                .stats
                .dxgi_samples
                .fetch_add(1, Ordering::Relaxed);
            (NativeResourceKind::GpuSurface, device_identity)
        };
        let git = global_interface_table()?;
        let sample_cookie = unsafe { git.RegisterInterfaceInGlobal(sample, &IMFSample::IID)? };
        let resource = Arc::new(MediaFoundationCameraFrame {
            sample_cookie,
            storage,
            device_identity,
            runtime: Arc::clone(&self.shared.runtime),
            stats: Arc::clone(&self.shared.stats),
        });
        let metadata = VideoFrameMetadata {
            sequence: self.shared.sequence.fetch_add(1, Ordering::Relaxed),
            timestamp_ns,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format,
        };
        let frame = match VideoFrame::from_native(metadata, resource) {
            Ok(frame) => frame,
            Err(_) => {
                self.shared
                    .stats
                    .frames_rejected
                    .fetch_add(1, Ordering::Relaxed);
                return Ok(());
            }
        };
        self.shared.frames.push_latest(frame);
        self.shared
            .stats
            .frames_received
            .fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

struct MediaSourceShutdown {
    source: Option<IMFMediaSource>,
    stats: Arc<CaptureStats>,
}

impl Drop for MediaSourceShutdown {
    fn drop(&mut self) {
        if let Some(source) = self.source.take() {
            if let Err(error) = unsafe { source.Shutdown() } {
                self.stats.record_cleanup_failure(&error);
            }
        }
    }
}

pub(super) struct D3dDeviceManager {
    pub(super) manager: windows::Win32::Media::MediaFoundation::IMFDXGIDeviceManager,
    pub(super) adapter_luid: String,
}

pub(super) fn create_hardware_device_manager() -> Result<D3dDeviceManager> {
    let mut device = None;
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    let device: ID3D11Device = device.ok_or_else(|| Error::from_hresult(E_POINTER))?;
    let adapter_luid = device_luid(&device)?;
    let mut token = 0;
    let mut manager = None;
    unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager)? };
    let manager = manager.ok_or_else(|| Error::from_hresult(E_POINTER))?;
    unsafe { manager.ResetDevice(&device, token)? };
    Ok(D3dDeviceManager {
        manager,
        adapter_luid,
    })
}

fn device_luid(device: &ID3D11Device) -> Result<String> {
    let dxgi_device: IDXGIDevice = device.cast()?;
    let adapter = unsafe { dxgi_device.GetAdapter()? };
    let description = unsafe { adapter.GetDesc()? };
    Ok(format!(
        "{:08X}:{:08X}",
        description.AdapterLuid.HighPart as u32, description.AdapterLuid.LowPart
    ))
}

fn create_reader_attributes(
    callback: &IMFSourceReaderCallback,
    d3d: Option<&D3dDeviceManager>,
) -> std::result::Result<
    windows::Win32::Media::MediaFoundation::IMFAttributes,
    MediaFoundationCameraCaptureError,
> {
    let mut attributes = None;
    unsafe { windows::Win32::Media::MediaFoundation::MFCreateAttributes(&mut attributes, 6) }
        .map_err(|error| native_error("MFCreateAttributes for camera Source Reader", &error))?;
    let attributes = attributes.ok_or(MediaFoundationCameraCaptureError::Native {
        stage: "MFCreateAttributes returned a null pointer",
        hresult: E_POINTER.0 as u32,
    })?;
    unsafe {
        attributes
            .SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, callback)
            .map_err(|error| native_error("setting Source Reader callback", &error))?;
        attributes
            .SetUINT32(&MF_LOW_LATENCY, 1)
            .map_err(|error| native_error("enabling low-latency Source Reader", &error))?;
        attributes
            .SetUINT32(&MF_READWRITE_DISABLE_CONVERTERS, 1)
            .map_err(|error| native_error("disabling Source Reader converters", &error))?;
        attributes
            .SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
            .map_err(|error| {
                native_error("enabling hardware Media Foundation transforms", &error)
            })?;
        attributes
            .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 0)
            .map_err(|error| native_error("disabling Source Reader video processing", &error))?;
        attributes
            .SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 0)
            .map_err(|error| native_error("enabling DXVA on the Source Reader", &error))?;
        if let Some(d3d) = d3d {
            attributes
                .SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &d3d.manager)
                .map_err(|error| {
                    native_error("setting Source Reader D3D11 device manager", &error)
                })?;
        }
    }
    Ok(attributes)
}

struct NativeMediaTypeCandidate {
    media_type: IMFMediaType,
    format: VideoFormat,
    frame_rate: (u32, u32),
    preference: u8,
}

fn select_native_media_type(
    reader: &IMFSourceReader,
    requested: Option<MediaFoundationVideoFormatRequest>,
) -> std::result::Result<NativeMediaTypeCandidate, MediaFoundationCameraCaptureError> {
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let mut best: Option<NativeMediaTypeCandidate> = None;
    for index in 0..MAX_NATIVE_MEDIA_TYPES {
        let media_type = match unsafe { reader.GetNativeMediaType(stream, index) } {
            Ok(media_type) => media_type,
            Err(error) if error.code() == MF_E_NO_MORE_TYPES => break,
            Err(error) => {
                return Err(native_error(
                    "enumerating camera native media types",
                    &error,
                ));
            }
        };
        let subtype = unsafe {
            media_type
                .GetGUID(&MF_MT_SUBTYPE)
                .map_err(|error| native_error("reading camera native subtype", &error))?
        };
        let Some(pixel_format) = supported_pixel_format(subtype) else {
            continue;
        };
        let format = build_video_format(&media_type, pixel_format)
            .map_err(|error| native_error("reading supported native camera format", &error))?;
        if let Some(request) = requested {
            if format.pixel_format != request.pixel_format
                || format.width != request.width
                || format.height != request.height
            {
                continue;
            }
        }
        let frame_rate = parse_frame_rate(&media_type);
        let candidate = NativeMediaTypeCandidate {
            media_type,
            preference: format_preference(format.pixel_format),
            format,
            frame_rate,
        };
        if best
            .as_ref()
            .is_none_or(|current| candidate_is_better(&candidate, current))
        {
            best = Some(candidate);
        }
    }
    best.ok_or(match requested {
        Some(request) => MediaFoundationCameraCaptureError::RequestedNativeFormatNotFound(request),
        None => MediaFoundationCameraCaptureError::NoSupportedNativeFormat,
    })
}

fn current_source_reader_format_matches(shared: &CaptureShared) -> Result<bool> {
    let cookie = shared.reader_cookie.load(Ordering::Acquire);
    if cookie == 0 {
        return Err(Error::from_hresult(E_POINTER));
    }
    let git = global_interface_table()?;
    let reader = get_interface::<IMFSourceReader>(&git, cookie)?;
    let media_type =
        unsafe { reader.GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)? };
    let current = parse_supported_video_format(&media_type)?;
    let expected = shared
        .format
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
        .ok_or_else(|| Error::from_hresult(E_POINTER))?;
    Ok(current == expected)
}

fn candidate_is_better(
    candidate: &NativeMediaTypeCandidate,
    current: &NativeMediaTypeCandidate,
) -> bool {
    if candidate.preference != current.preference {
        return candidate.preference < current.preference;
    }
    let candidate_pixels = u64::from(candidate.format.width) * u64::from(candidate.format.height);
    let current_pixels = u64::from(current.format.width) * u64::from(current.format.height);
    if candidate_pixels != current_pixels {
        return candidate_pixels > current_pixels;
    }
    let (candidate_num, candidate_den) = candidate.frame_rate;
    let (current_num, current_den) = current.frame_rate;
    u64::from(candidate_num) * u64::from(current_den)
        > u64::from(current_num) * u64::from(candidate_den)
}

fn format_preference(format: PixelFormat) -> u8 {
    match format {
        PixelFormat::Nv12 => 0,
        PixelFormat::P010 => 1,
        PixelFormat::Yuyv => 2,
        _ => u8::MAX,
    }
}

fn parse_supported_video_format(media_type: &IMFMediaType) -> Result<VideoFormat> {
    let subtype = unsafe { media_type.GetGUID(&MF_MT_SUBTYPE)? };
    let pixel_format =
        supported_pixel_format(subtype).ok_or_else(|| Error::from_hresult(E_NOINTERFACE))?;
    build_video_format(media_type, pixel_format)
}

fn supported_pixel_format(subtype: GUID) -> Option<PixelFormat> {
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

fn build_video_format(media_type: &IMFMediaType, pixel_format: PixelFormat) -> Result<VideoFormat> {
    let dimensions = unsafe { media_type.GetUINT64(&MF_MT_FRAME_SIZE)? };
    let width = (dimensions >> 32) as u32;
    let height = dimensions as u32;
    let minimum_stride = match pixel_format {
        PixelFormat::Nv12 => width as usize,
        PixelFormat::P010 => (width as usize).saturating_mul(2),
        PixelFormat::Yuyv => (width as usize).saturating_mul(2),
        _ => return Err(Error::from_hresult(E_NOINTERFACE)),
    };
    let row_stride = match unsafe { media_type.GetUINT32(&MF_MT_DEFAULT_STRIDE) } {
        Ok(raw) => {
            let signed = raw as i32;
            if signed <= 0 {
                return Err(Error::from_hresult(MF_E_INVALIDMEDIATYPE));
            }
            usize::try_from(signed).map_err(|_| Error::from_hresult(E_POINTER))?
        }
        Err(error) if error.code() == MF_E_ATTRIBUTENOTFOUND => minimum_stride,
        Err(error) => return Err(error),
    };
    let rows = match pixel_format {
        PixelFormat::Nv12 | PixelFormat::P010 => vec![
            VideoPlaneLayout {
                offset: None,
                row_stride,
                rows: height as usize,
            },
            VideoPlaneLayout {
                offset: None,
                row_stride,
                rows: (height as usize).div_ceil(2),
            },
        ],
        PixelFormat::Yuyv => vec![VideoPlaneLayout {
            offset: None,
            row_stride,
            rows: height as usize,
        }],
        _ => return Err(Error::from_hresult(E_NOINTERFACE)),
    };
    let format = VideoFormat {
        pixel_format,
        width,
        height,
        planes: rows,
        colorimetry: Colorimetry::default(),
        bit_depth: if pixel_format == PixelFormat::P010 {
            10
        } else {
            8
        },
    };
    format
        .validate(None)
        .map_err(|_| Error::from_hresult(E_NOINTERFACE))?;
    Ok(format)
}

fn parse_frame_rate(media_type: &IMFMediaType) -> (u32, u32) {
    let Ok(value) = (unsafe { media_type.GetUINT64(&MF_MT_FRAME_RATE) }) else {
        return (0, 1);
    };
    let numerator = (value >> 32) as u32;
    let denominator = (value as u32).max(1);
    (numerator, denominator)
}

fn find_camera_activation(
    requested_link: &str,
) -> std::result::Result<IMFActivate, MediaFoundationCameraCaptureError> {
    let attributes = create_attributes(1)
        .map_err(|error| native_error("creating camera enumeration attributes", &error))?;
    unsafe {
        attributes
            .SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )
            .map_err(|error| native_error("selecting camera sources for enumeration", &error))?;
    }
    let mut raw_activations = ptr::null_mut();
    let mut count = 0;
    unsafe { MFEnumDeviceSources(&attributes, &mut raw_activations, &mut count) }
        .map_err(|error| native_error("MFEnumDeviceSources before camera activation", &error))?;
    let mut activations = ActivationArray::new(raw_activations, count)
        .map_err(|error| native_error("validating the camera activation array", &error))?;
    for activation in activations.take_all() {
        if attribute_string(
            &activation,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
        )
        .is_ok_and(|link| link == requested_link)
        {
            return Ok(activation);
        }
    }
    Err(MediaFoundationCameraCaptureError::DeviceNotFound(
        requested_link.to_owned(),
    ))
}

pub(super) fn global_interface_table() -> Result<IGlobalInterfaceTable> {
    unsafe {
        CoCreateInstance(
            &CLSID_STD_GLOBAL_INTERFACE_TABLE,
            None,
            CLSCTX_INPROC_SERVER,
        )
    }
}

pub(super) fn get_interface<T: Interface>(git: &IGlobalInterfaceTable, cookie: u32) -> Result<T> {
    let mut pointer = ptr::null_mut();
    unsafe { git.GetInterfaceFromGlobal(cookie, &T::IID, &mut pointer)? };
    let pointer = NonNull::new(pointer).ok_or_else(|| Error::from_hresult(E_POINTER))?;
    Ok(unsafe { T::from_raw(pointer.as_ptr()) })
}

pub(super) fn d3d11_buffers(sample: &IMFSample) -> Result<Vec<MediaFoundationD3d11Buffer>> {
    let count = unsafe { sample.GetBufferCount()? };
    let mut resources = Vec::new();
    for index in 0..count {
        let buffer = unsafe { sample.GetBufferByIndex(index)? };
        let dxgi_buffer: IMFDXGIBuffer = match buffer.cast() {
            Ok(buffer) => buffer,
            Err(error) if error.code() == E_NOINTERFACE => continue,
            Err(error) => return Err(error),
        };
        let mut raw_texture = ptr::null_mut();
        if let Err(error) =
            unsafe { dxgi_buffer.GetResource(&ID3D11Texture2D::IID, &mut raw_texture) }
        {
            if error.code() == E_NOINTERFACE {
                continue;
            }
            return Err(error);
        }
        let pointer = NonNull::new(raw_texture).ok_or_else(|| Error::from_hresult(E_POINTER))?;
        let texture = unsafe { ID3D11Texture2D::from_raw(pointer.as_ptr()) };
        let subresource = unsafe { dxgi_buffer.GetSubresourceIndex()? };
        let device = unsafe { texture.GetDevice()? };
        let luid = device_luid(&device)?;
        resources.push(MediaFoundationD3d11Buffer {
            texture,
            subresource_index: subresource,
            device_identity: luid,
        });
    }
    Ok(resources)
}

fn native_error(stage: &'static str, error: &Error) -> MediaFoundationCameraCaptureError {
    MediaFoundationCameraCaptureError::Native {
        stage,
        hresult: hresult_value(error),
    }
}

fn hresult_value(error: &Error) -> u32 {
    error.code().0 as u32
}

fn nonzero_hresult(value: u32) -> Option<u32> {
    (value != 0).then_some(value)
}
