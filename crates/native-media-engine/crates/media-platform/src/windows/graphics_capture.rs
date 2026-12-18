//! Windows Graphics Capture backed by the DXGI adapter driving the target.
//!
//! Frames stay as BGRA `ID3D11Texture2D` resources. The WinRT capture frame is
//! retained with each core frame so the frame pool cannot recycle its surface
//! while a downstream GPU consumer still owns it.

use std::any::Any;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use superiorteams_media_core::frame::{
    ColorRange, Colorimetry, MatrixCoefficients, NativeFrameResource, NativeResourceKind,
    PixelFormat, TransferFunction, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice as WinRtD3d11Device;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11CreateDevice, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_NOT_FOUND, IDXGIAdapter, IDXGIDevice, IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::core::{Error as WindowsError, HRESULT, IInspectable, Interface, factory};

const CAPTURE_BUFFER_COUNT: i32 = 3;

#[derive(Clone, Copy, Debug)]
pub enum WindowsGraphicsCaptureTarget {
    Monitor(HMONITOR),
    Window(HWND),
}

#[derive(Clone, Copy, Debug)]
pub struct WindowsGraphicsCaptureConfig {
    /// Capacity of the native frame pool. Oldest queued frames are released
    /// when this limit is reached, keeping memory bounded and latency recent.
    pub frame_pool_capacity: usize,
    pub capture_cursor: bool,
    pub pixel_format: WindowsGraphicsCapturePixelFormat,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowsGraphicsCapturePixelFormat {
    Bgra8,
    Rgba16Float,
}

impl Default for WindowsGraphicsCaptureConfig {
    fn default() -> Self {
        Self {
            frame_pool_capacity: CAPTURE_BUFFER_COUNT as usize,
            capture_cursor: true,
            pixel_format: WindowsGraphicsCapturePixelFormat::Bgra8,
        }
    }
}

#[derive(Debug)]
pub enum WindowsGraphicsCaptureError {
    Native {
        stage: &'static str,
        hresult: u32,
    },
    Unsupported,
    InvalidConfiguration(&'static str),
    TargetAdapterNotFound,
    TargetClosed,
    FrameStopped,
    FrameFormatMismatch {
        width: u32,
        height: u32,
        format: i32,
    },
    FrameSizeChanged {
        width: u32,
        height: u32,
    },
    InvalidTimestamp(i64),
    TimestampOverflow,
    FrameLayout(superiorteams_media_core::frame::VideoFrameError),
}

impl std::fmt::Display for WindowsGraphicsCaptureError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native { stage, hresult } => {
                write!(formatter, "{stage} failed with HRESULT 0x{hresult:08X}")
            }
            Self::Unsupported => {
                formatter.write_str("Windows Graphics Capture is not supported by this device")
            }
            Self::InvalidConfiguration(reason) => formatter.write_str(reason),
            Self::TargetAdapterNotFound => {
                formatter.write_str("no DXGI adapter owns the selected capture target")
            }
            Self::TargetClosed => formatter.write_str("Windows Graphics Capture target was closed"),
            Self::FrameStopped => {
                formatter.write_str("Windows Graphics Capture session is stopped")
            }
            Self::FrameFormatMismatch {
                width,
                height,
                format,
            } => write!(
                formatter,
                "Windows Graphics Capture returned unsupported texture {width}x{height}, DXGI format {format}"
            ),
            Self::FrameSizeChanged { width, height } => write!(
                formatter,
                "Windows Graphics Capture target resized to {width}x{height}; frame pool was recreated"
            ),
            Self::InvalidTimestamp(value) => {
                write!(
                    formatter,
                    "Windows Graphics Capture returned invalid timestamp {value}"
                )
            }
            Self::TimestampOverflow => {
                formatter.write_str("Windows Graphics Capture timestamp overflowed nanoseconds")
            }
            Self::FrameLayout(error) => write!(formatter, "invalid captured frame layout: {error}"),
        }
    }
}

impl std::error::Error for WindowsGraphicsCaptureError {}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WindowsGraphicsCaptureMetrics {
    pub frame_notifications: u64,
    pub frames_delivered: u64,
    pub queue_drops: u64,
    pub size_changes: u64,
    pub cleanup_failures: u64,
    pub cleanup_last_hresult: Option<u32>,
}

#[derive(Default)]
struct AtomicCaptureMetrics {
    frame_notifications: AtomicU64,
    frames_delivered: AtomicU64,
    queue_drops: AtomicU64,
    size_changes: AtomicU64,
    cleanup_failures: AtomicU64,
    cleanup_last_hresult: AtomicU32,
}

impl AtomicCaptureMetrics {
    fn snapshot(&self) -> WindowsGraphicsCaptureMetrics {
        WindowsGraphicsCaptureMetrics {
            frame_notifications: self.frame_notifications.load(Ordering::Relaxed),
            frames_delivered: self.frames_delivered.load(Ordering::Relaxed),
            queue_drops: self.queue_drops.load(Ordering::Relaxed),
            size_changes: self.size_changes.load(Ordering::Relaxed),
            cleanup_failures: self.cleanup_failures.load(Ordering::Relaxed),
            cleanup_last_hresult: match self.cleanup_last_hresult.load(Ordering::Relaxed) {
                0 => None,
                hresult => Some(hresult),
            },
        }
    }

    fn record_cleanup_failure(&self, error: &WindowsError) {
        self.cleanup_failures.fetch_add(1, Ordering::Relaxed);
        self.cleanup_last_hresult
            .store(error.code().0 as u32, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct FrameQueueState {
    frames: std::collections::VecDeque<Direct3D11CaptureFrame>,
    target_closed: bool,
    stopped: bool,
    callback_failure: Option<u32>,
}

struct FrameQueue {
    state: Mutex<FrameQueueState>,
    ready: Condvar,
    capacity: usize,
}

impl FrameQueue {
    fn is_stopped(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .stopped
    }

    fn push(&self, frame: Direct3D11CaptureFrame, metrics: &AtomicCaptureMetrics) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.stopped {
            if let Err(error) = frame.Close() {
                metrics.record_cleanup_failure(&error);
            }
            return;
        }
        if state.frames.len() == self.capacity {
            if let Some(oldest) = state.frames.pop_front() {
                if let Err(error) = oldest.Close() {
                    metrics.record_cleanup_failure(&error);
                }
                metrics.queue_drops.fetch_add(1, Ordering::Relaxed);
            }
        }
        state.frames.push_back(frame);
        self.ready.notify_one();
    }

    fn record_callback_failure(&self, hresult: u32) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.callback_failure = Some(hresult);
        self.ready.notify_all();
    }

    fn mark_target_closed(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.target_closed = true;
        self.ready.notify_all();
    }

    fn stop(&self, metrics: &AtomicCaptureMetrics) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.stopped = true;
        for frame in state.frames.drain(..) {
            if let Err(error) = frame.Close() {
                metrics.record_cleanup_failure(&error);
            }
        }
        self.ready.notify_all();
    }

    fn clear(&self, metrics: &AtomicCaptureMetrics) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let dropped = state.frames.len() as u64;
        for frame in state.frames.drain(..) {
            if let Err(error) = frame.Close() {
                metrics.record_cleanup_failure(&error);
            }
        }
        metrics.queue_drops.fetch_add(dropped, Ordering::Relaxed);
    }
}

struct CaptureFrameGuard {
    frame: Option<Direct3D11CaptureFrame>,
    metrics: Arc<AtomicCaptureMetrics>,
}

impl CaptureFrameGuard {
    fn frame(&self) -> &Direct3D11CaptureFrame {
        self.frame
            .as_ref()
            .expect("capture frame guard is populated")
    }

    fn take(&mut self) -> Direct3D11CaptureFrame {
        self.frame.take().expect("capture frame guard is populated")
    }
}

impl Drop for CaptureFrameGuard {
    fn drop(&mut self) {
        if let Some(frame) = self.frame.take() {
            if let Err(error) = frame.Close() {
                self.metrics.record_cleanup_failure(&error);
            }
        }
    }
}

/// Retains both the WinRT capture frame and its underlying D3D11 texture.
/// Holding the frame prevents the native frame pool from reusing the texture.
pub struct WindowsGraphicsCaptureFrameResource {
    _frame: Direct3D11CaptureFrame,
    texture: ID3D11Texture2D,
    adapter_luid: String,
    pixel_format: WindowsGraphicsCapturePixelFormat,
    metrics: Arc<AtomicCaptureMetrics>,
}

impl WindowsGraphicsCaptureFrameResource {
    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    pub fn adapter_luid(&self) -> &str {
        &self.adapter_luid
    }
}

impl Drop for WindowsGraphicsCaptureFrameResource {
    fn drop(&mut self) {
        if let Err(error) = self._frame.Close() {
            self.metrics.record_cleanup_failure(&error);
        }
    }
}

impl NativeFrameResource for WindowsGraphicsCaptureFrameResource {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::GpuSurface
    }

    fn device_identity(&self) -> Option<&str> {
        Some(&self.adapter_luid)
    }

    fn debug_label(&self) -> &str {
        match self.pixel_format {
            WindowsGraphicsCapturePixelFormat::Bgra8 => {
                "Windows.Graphics.Capture BGRA8 D3D11 frame"
            }
            WindowsGraphicsCapturePixelFormat::Rgba16Float => {
                "Windows.Graphics.Capture RGBA16F D3D11 frame"
            }
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A headless WGC capture session. Start it only in response to the product's
/// explicit screen/window capture action; Windows owns the visible capture
/// indicator and the caller owns authorization and target selection.
pub struct WindowsGraphicsCaptureSession {
    target: WindowsGraphicsCaptureTarget,
    item: GraphicsCaptureItem,
    closed_token: i64,
    capture: GraphicsCaptureSession,
    frame_pool: Direct3D11CaptureFramePool,
    event_token: i64,
    device: WinRtD3d11Device,
    target_size: SizeInt32,
    pixel_format: WindowsGraphicsCapturePixelFormat,
    adapter_luid: String,
    queue: Arc<FrameQueue>,
    pool_gate: Arc<Mutex<()>>,
    metrics: Arc<AtomicCaptureMetrics>,
    stopped: bool,
    _apartment: RoApartment,
    _thread_affine: PhantomData<Rc<()>>,
}

impl WindowsGraphicsCaptureSession {
    /// Queries the native WGC runtime without opening a capture session or
    /// requesting screen-capture consent.
    pub fn is_supported() -> Result<bool, WindowsGraphicsCaptureError> {
        let _apartment = RoApartment::initialize()?;
        Self::is_supported_in_current_apartment()
    }

    fn is_supported_in_current_apartment() -> Result<bool, WindowsGraphicsCaptureError> {
        GraphicsCaptureSession::IsSupported()
            .map_err(|error| native_error("probing Windows Graphics Capture support", &error))
    }

    pub fn start(
        target: WindowsGraphicsCaptureTarget,
        config: WindowsGraphicsCaptureConfig,
    ) -> Result<Self, WindowsGraphicsCaptureError> {
        if !(2..=8).contains(&config.frame_pool_capacity) {
            return Err(WindowsGraphicsCaptureError::InvalidConfiguration(
                "Windows Graphics Capture frame pool capacity must be between 2 and 8",
            ));
        }
        match target {
            WindowsGraphicsCaptureTarget::Monitor(monitor) if monitor.0.is_null() => {
                return Err(WindowsGraphicsCaptureError::InvalidConfiguration(
                    "Windows Graphics Capture monitor handle is null",
                ));
            }
            WindowsGraphicsCaptureTarget::Window(window) if window.0.is_null() => {
                return Err(WindowsGraphicsCaptureError::InvalidConfiguration(
                    "Windows Graphics Capture window handle is null",
                ));
            }
            _ => {}
        }

        let apartment = RoApartment::initialize()?;
        if !Self::is_supported_in_current_apartment()? {
            return Err(WindowsGraphicsCaptureError::Unsupported);
        }
        let item = create_capture_item(target)?;
        let target_size = item
            .Size()
            .map_err(|error| native_error("reading WGC target size", &error))?;
        validate_size(target_size)?;
        let monitor = match target {
            WindowsGraphicsCaptureTarget::Monitor(monitor) => monitor,
            WindowsGraphicsCaptureTarget::Window(window) => unsafe {
                MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST)
            },
        };
        let (device, adapter_luid) = create_capture_device(monitor)?;
        let directx_pixel_format = directx_pixel_format(config.pixel_format);
        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            directx_pixel_format,
            config.frame_pool_capacity as i32,
            target_size,
        )
        .map_err(|error| native_error("creating free-threaded WGC frame pool", &error))?;
        let capture = frame_pool
            .CreateCaptureSession(&item)
            .map_err(|error| native_error("creating WGC capture session", &error))?;
        capture
            .SetIsCursorCaptureEnabled(config.capture_cursor)
            .map_err(|error| native_error("configuring WGC cursor capture", &error))?;
        // Preserve Windows' system capture indicator and border.
        capture
            .SetIsBorderRequired(true)
            .map_err(|error| native_error("preserving WGC capture indicator", &error))?;

        let metrics = Arc::new(AtomicCaptureMetrics::default());
        let queue = Arc::new(FrameQueue {
            state: Mutex::new(FrameQueueState::default()),
            ready: Condvar::new(),
            capacity: config.frame_pool_capacity,
        });
        let closed_queue = Arc::clone(&queue);
        let closed_handler =
            TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                closed_queue.mark_target_closed();
                Ok(())
            });
        let closed_token = item
            .Closed(&closed_handler)
            .map_err(|error| native_error("registering WGC target-close callback", &error))?;
        let callback_queue = Arc::clone(&queue);
        let pool_gate = Arc::new(Mutex::new(()));
        let callback_pool_gate = Arc::clone(&pool_gate);
        let callback_metrics = Arc::clone(&metrics);
        let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
            move |sender, _args| {
                callback_metrics
                    .frame_notifications
                    .fetch_add(1, Ordering::Relaxed);
                let _pool_guard = callback_pool_gate
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if callback_queue.is_stopped() {
                    return Ok(());
                }
                let pool = sender
                    .as_ref()
                    .ok_or_else(|| WindowsError::from_hresult(HRESULT(0x80004003_u32 as i32)))?;
                match pool.TryGetNextFrame() {
                    Ok(frame) => callback_queue.push(frame, &callback_metrics),
                    Err(error) => callback_queue.record_callback_failure(error.code().0 as u32),
                }
                Ok(())
            },
        );
        let event_token = frame_pool
            .FrameArrived(&handler)
            .map_err(|error| native_error("registering WGC frame callback", &error))?;
        if let Err(error) = capture.StartCapture() {
            let _ = frame_pool.RemoveFrameArrived(event_token);
            let _ = item.RemoveClosed(closed_token);
            let _ = capture.Close();
            let _ = frame_pool.Close();
            return Err(native_error("starting Windows Graphics Capture", &error));
        }

        Ok(Self {
            target,
            item,
            closed_token,
            capture,
            frame_pool,
            event_token,
            device,
            target_size,
            pixel_format: config.pixel_format,
            adapter_luid,
            queue,
            pool_gate,
            metrics,
            stopped: false,
            _apartment: apartment,
            _thread_affine: PhantomData,
        })
    }

    /// Waits for one frame without polling. Captured textures remain native
    /// D3D11 BGRA resources and are not read back or copied to CPU memory.
    pub fn next_frame(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<VideoFrame>, WindowsGraphicsCaptureError> {
        if self.stopped {
            return Err(WindowsGraphicsCaptureError::FrameStopped);
        }
        let deadline = std::time::Instant::now().checked_add(timeout).ok_or(
            WindowsGraphicsCaptureError::InvalidConfiguration(
                "Windows Graphics Capture timeout exceeds the monotonic clock range",
            ),
        )?;
        let mut state = self
            .queue
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while state.frames.is_empty()
            && state.callback_failure.is_none()
            && !state.target_closed
            && !state.stopped
        {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            let (next_state, wait) = self
                .queue
                .ready
                .wait_timeout(state, remaining)
                .unwrap_or_else(|error| error.into_inner());
            state = next_state;
            if wait.timed_out() && state.frames.is_empty() {
                return Ok(None);
            }
        }
        if let Some(hresult) = state.callback_failure {
            return Err(WindowsGraphicsCaptureError::Native {
                stage: "retrieving WGC frame from frame pool",
                hresult,
            });
        }
        if state.target_closed && state.frames.is_empty() {
            return Err(WindowsGraphicsCaptureError::TargetClosed);
        }
        if state.stopped {
            return Err(WindowsGraphicsCaptureError::FrameStopped);
        }
        let Some(frame) = state.frames.pop_front() else {
            return Ok(None);
        };
        drop(state);
        let mut frame = CaptureFrameGuard {
            frame: Some(frame),
            metrics: Arc::clone(&self.metrics),
        };

        let content_size = frame
            .frame()
            .ContentSize()
            .map_err(|error| native_error("reading WGC frame content size", &error))?;
        validate_size(content_size)?;
        if content_size.Width != self.target_size.Width
            || content_size.Height != self.target_size.Height
        {
            drop(frame);
            let _pool_guard = self
                .pool_gate
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            self.queue.clear(&self.metrics);
            self.frame_pool
                .Recreate(
                    &self.device,
                    directx_pixel_format(self.pixel_format),
                    self.queue.capacity as i32,
                    content_size,
                )
                .map_err(|error| native_error("recreating WGC frame pool after resize", &error))?;
            self.target_size = content_size;
            self.metrics.size_changes.fetch_add(1, Ordering::Relaxed);
            return Err(WindowsGraphicsCaptureError::FrameSizeChanged {
                width: content_size.Width as u32,
                height: content_size.Height as u32,
            });
        }

        let surface = frame
            .frame()
            .Surface()
            .map_err(|error| native_error("reading WGC D3D surface", &error))?;
        let access = surface
            .cast::<IDirect3DDxgiInterfaceAccess>()
            .map_err(|error| native_error("opening WGC DXGI surface access", &error))?;
        let texture: ID3D11Texture2D = unsafe {
            access
                .GetInterface()
                .map_err(|error| native_error("retaining WGC D3D11 texture", &error))?
        };
        let mut texture_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut texture_desc) };
        let (core_pixel_format, expected_dxgi_format, bytes_per_pixel, bit_depth, transfer) =
            match self.pixel_format {
                WindowsGraphicsCapturePixelFormat::Bgra8 => (
                    PixelFormat::Bgra8,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    4,
                    8,
                    TransferFunction::Srgb,
                ),
                WindowsGraphicsCapturePixelFormat::Rgba16Float => (
                    PixelFormat::Rgba16Float,
                    DXGI_FORMAT_R16G16B16A16_FLOAT,
                    8,
                    16,
                    TransferFunction::Linear,
                ),
            };
        if texture_desc.Format != expected_dxgi_format
            || texture_desc.Width != content_size.Width as u32
            || texture_desc.Height != content_size.Height as u32
        {
            return Err(WindowsGraphicsCaptureError::FrameFormatMismatch {
                width: texture_desc.Width,
                height: texture_desc.Height,
                format: texture_desc.Format.0,
            });
        }
        let relative_time = frame
            .frame()
            .SystemRelativeTime()
            .map_err(|error| native_error("reading WGC frame timestamp", &error))?
            .Duration;
        let timestamp_ns = u64::try_from(relative_time)
            .map_err(|_| WindowsGraphicsCaptureError::InvalidTimestamp(relative_time))?
            .checked_mul(100)
            .ok_or(WindowsGraphicsCaptureError::TimestampOverflow)?;
        let width = texture_desc.Width;
        let height = texture_desc.Height;
        let resource = Arc::new(WindowsGraphicsCaptureFrameResource {
            _frame: frame.take(),
            texture,
            adapter_luid: self.adapter_luid.clone(),
            pixel_format: self.pixel_format,
            metrics: Arc::clone(&self.metrics),
        });
        let metadata = VideoFrameMetadata {
            sequence: self.metrics.frames_delivered.load(Ordering::Relaxed),
            timestamp_ns,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format: VideoFormat {
                pixel_format: core_pixel_format,
                width,
                height,
                planes: vec![VideoPlaneLayout {
                    offset: None,
                    row_stride: width as usize * bytes_per_pixel,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry {
                    primaries: superiorteams_media_core::frame::ColorPrimaries::Unknown,
                    transfer,
                    matrix: MatrixCoefficients::Identity,
                    range: ColorRange::Full,
                },
                bit_depth,
            },
        };
        let video_frame = VideoFrame::from_native(metadata, resource)
            .map_err(WindowsGraphicsCaptureError::FrameLayout)?;
        self.metrics
            .frames_delivered
            .fetch_add(1, Ordering::Relaxed);
        Ok(Some(video_frame))
    }

    pub fn metrics(&self) -> WindowsGraphicsCaptureMetrics {
        self.metrics.snapshot()
    }

    pub fn target(&self) -> &WindowsGraphicsCaptureTarget {
        &self.target
    }

    pub fn adapter_luid(&self) -> &str {
        &self.adapter_luid
    }

    pub fn stop(&mut self) -> Result<(), WindowsGraphicsCaptureError> {
        if self.stopped {
            return Ok(());
        }
        self.queue.stop(&self.metrics);
        self.stopped = true;
        let _pool_guard = self
            .pool_gate
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut first_error = None;
        if let Err(error) = self.item.RemoveClosed(self.closed_token) {
            self.metrics.record_cleanup_failure(&error);
            first_error = Some(native_error("removing WGC target-close callback", &error));
        }
        if let Err(error) = self.frame_pool.RemoveFrameArrived(self.event_token) {
            self.metrics.record_cleanup_failure(&error);
            first_error.get_or_insert_with(|| native_error("removing WGC frame callback", &error));
        }
        if let Err(error) = self.capture.Close() {
            self.metrics.record_cleanup_failure(&error);
            first_error.get_or_insert_with(|| native_error("closing WGC capture session", &error));
        }
        if let Err(error) = self.frame_pool.Close() {
            self.metrics.record_cleanup_failure(&error);
            first_error.get_or_insert_with(|| native_error("closing WGC frame pool", &error));
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Drop for WindowsGraphicsCaptureSession {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct RoApartment;

impl RoApartment {
    fn initialize() -> Result<Self, WindowsGraphicsCaptureError> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .map_err(|error| native_error("initializing WinRT MTA", &error))?;
        Ok(Self)
    }
}

impl Drop for RoApartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn create_capture_item(
    target: WindowsGraphicsCaptureTarget,
) -> Result<GraphicsCaptureItem, WindowsGraphicsCaptureError> {
    let interop = factory::<
        GraphicsCaptureItem,
        windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop,
    >()
    .map_err(|error| native_error("activating WGC item interop", &error))?;
    unsafe {
        match target {
            WindowsGraphicsCaptureTarget::Monitor(monitor) => interop
                .CreateForMonitor(monitor)
                .map_err(|error| native_error("creating WGC monitor item", &error)),
            WindowsGraphicsCaptureTarget::Window(window) => interop
                .CreateForWindow(window)
                .map_err(|error| native_error("creating WGC window item", &error)),
        }
    }
}

fn create_capture_device(
    monitor: HMONITOR,
) -> Result<(WinRtD3d11Device, String), WindowsGraphicsCaptureError> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
        .map_err(|error| native_error("creating DXGI factory for WGC", &error))?;
    let mut selected_adapter = None;
    let mut adapter_index = 0_u32;
    loop {
        let adapter = match unsafe { factory.EnumAdapters1(adapter_index) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(error) => return Err(native_error("enumerating WGC DXGI adapters", &error)),
        };
        let mut output_index = 0_u32;
        loop {
            let output = match unsafe { adapter.EnumOutputs(output_index) } {
                Ok(output) => output,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(error) => return Err(native_error("enumerating WGC DXGI outputs", &error)),
            };
            let description = unsafe { output.GetDesc() }
                .map_err(|error| native_error("reading WGC DXGI output", &error))?;
            if description.Monitor == monitor {
                selected_adapter = Some(adapter.clone());
                break;
            }
            output_index = output_index
                .checked_add(1)
                .ok_or(WindowsGraphicsCaptureError::TargetAdapterNotFound)?;
        }
        if selected_adapter.is_some() {
            break;
        }
        adapter_index = adapter_index
            .checked_add(1)
            .ok_or(WindowsGraphicsCaptureError::TargetAdapterNotFound)?;
    }
    let adapter = selected_adapter.ok_or(WindowsGraphicsCaptureError::TargetAdapterNotFound)?;
    let adapter_desc = unsafe { adapter.GetDesc1() }
        .map_err(|error| native_error("reading WGC adapter LUID", &error))?;
    let adapter_luid = format!(
        "{:08X}:{:08X}",
        adapter_desc.AdapterLuid.HighPart as u32, adapter_desc.AdapterLuid.LowPart
    );
    let d3d_adapter: IDXGIAdapter = adapter
        .cast()
        .map_err(|error| native_error("opening WGC D3D11 adapter", &error))?;
    let mut device: Option<ID3D11Device> = None;
    unsafe {
        D3D11CreateDevice(
            Some(&d3d_adapter),
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
        .map_err(|error| native_error("creating WGC D3D11 device", &error))?;
    }
    let device = device.ok_or(WindowsGraphicsCaptureError::Native {
        stage: "D3D11CreateDevice returned a null WGC device",
        hresult: 0x80004003,
    })?;
    let dxgi_device: IDXGIDevice = device
        .cast()
        .map_err(|error| native_error("querying WGC DXGI device", &error))?;
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
        .map_err(|error| native_error("projecting WGC WinRT D3D11 device", &error))?;
    let winrt_device: WinRtD3d11Device = inspectable
        .cast()
        .map_err(|error| native_error("querying WGC WinRT D3D11 device", &error))?;
    Ok((winrt_device, adapter_luid))
}

fn validate_size(size: SizeInt32) -> Result<(), WindowsGraphicsCaptureError> {
    if size.Width <= 0 || size.Height <= 0 {
        return Err(WindowsGraphicsCaptureError::InvalidConfiguration(
            "Windows Graphics Capture target has empty dimensions",
        ));
    }
    Ok(())
}

fn directx_pixel_format(format: WindowsGraphicsCapturePixelFormat) -> DirectXPixelFormat {
    match format {
        WindowsGraphicsCapturePixelFormat::Bgra8 => DirectXPixelFormat::B8G8R8A8UIntNormalized,
        WindowsGraphicsCapturePixelFormat::Rgba16Float => DirectXPixelFormat::R16G16B16A16Float,
    }
}

fn native_error(stage: &'static str, error: &WindowsError) -> WindowsGraphicsCaptureError {
    WindowsGraphicsCaptureError::Native {
        stage,
        hresult: error.code().0 as u32,
    }
}
