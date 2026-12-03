//! Windows Graphics Capture backed by the DXGI adapter driving the target.
//!
//! Frames stay as BGRA `ID3D11Texture2D` resources. The WinRT capture frame is
//! retained with each core frame so the frame pool cannot recycle its surface
//! while a downstream GPU consumer still owns it.

use std::any::Any;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use superiorteams_media_core::frame::{
    ColorRange, Colorimetry, MatrixCoefficients, NativeFrameResource, NativeStorageKind,
    PixelFormat, TransferFunction, VideoFormat, VideoFrame, VideoFrameMetadata,
    VideoPlaneLayout,
};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
    GraphicsCaptureSession,
};
use windows::Graphics::SizeInt32;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice as WinRtD3d11Device;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11CreateDevice, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_NOT_FOUND, IDXGIAdapter, IDXGIDevice, IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::{
    HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow,
};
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
}

impl Default for WindowsGraphicsCaptureConfig {
    fn default() -> Self {
        Self {
            frame_pool_capacity: CAPTURE_BUFFER_COUNT as usize,
            capture_cursor: true,
        }
    }
}

#[derive(Debug)]
pub enum WindowsGraphicsCaptureError {
    Native { stage: &'static str, hresult: u32 },
    InvalidConfiguration(&'static str),
    TargetAdapterNotFound,
    FrameStopped,
    FrameFormatMismatch { width: u32, height: u32, format: i32 },
    FrameLayout(superiorteams_media_core::frame::VideoFrameError),
}

impl std::fmt::Display for WindowsGraphicsCaptureError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native { stage, hresult } => {
                write!(formatter, "{stage} failed with HRESULT 0x{hresult:08X}")
            }
            Self::InvalidConfiguration(reason) => formatter.write_str(reason),
            Self::TargetAdapterNotFound => {
                formatter.write_str("no DXGI adapter owns the selected capture target")
            }
            Self::FrameStopped => formatter.write_str("Windows Graphics Capture session is stopped"),
            Self::FrameFormatMismatch {
                width,
                height,
                format,
            } => write!(
                formatter,
                "Windows Graphics Capture returned unsupported texture {width}x{height}, DXGI format {format}"
            ),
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
}

#[derive(Default)]
struct AtomicCaptureMetrics {
    frame_notifications: AtomicU64,
    frames_delivered: AtomicU64,
    queue_drops: AtomicU64,
    size_changes: AtomicU64,
}

impl AtomicCaptureMetrics {
    fn snapshot(&self) -> WindowsGraphicsCaptureMetrics {
        WindowsGraphicsCaptureMetrics {
            frame_notifications: self.frame_notifications.load(Ordering::Relaxed),
            frames_delivered: self.frames_delivered.load(Ordering::Relaxed),
            queue_drops: self.queue_drops.load(Ordering::Relaxed),
            size_changes: self.size_changes.load(Ordering::Relaxed),
        }
    }
}

#[derive(Default)]
struct FrameQueueState {
    frames: std::collections::VecDeque<Direct3D11CaptureFrame>,
    stopped: bool,
    callback_failure: Option<u32>,
}

struct FrameQueue {
    state: Mutex<FrameQueueState>,
    ready: Condvar,
    capacity: usize,
}

impl FrameQueue {
    fn push(&self, frame: Direct3D11CaptureFrame, metrics: &AtomicCaptureMetrics) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.stopped {
            let _ = frame.Close();
            return;
        }
        if state.frames.len() == self.capacity {
            if let Some(oldest) = state.frames.pop_front() {
                let _ = oldest.Close();
                metrics.queue_drops.fetch_add(1, Ordering::Relaxed);
            }
        }
        state.frames.push_back(frame);
        metrics.frame_notifications.fetch_add(1, Ordering::Relaxed);
        self.ready.notify_one();
    }

    fn record_callback_failure(&self, hresult: u32) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.callback_failure = Some(hresult);
        self.ready.notify_all();
    }

    fn stop(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.stopped = true;
        for frame in state.frames.drain(..) {
            let _ = frame.Close();
        }
        self.ready.notify_all();
    }
}

/// Retains both the WinRT capture frame and its underlying D3D11 texture.
/// Holding the frame prevents the native frame pool from reusing the texture.
pub struct WindowsGraphicsCaptureFrameResource {
    _frame: Direct3D11CaptureFrame,
    texture: ID3D11Texture2D,
    adapter_luid: String,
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
        let _ = self._frame.Close();
    }
}

impl NativeFrameResource for WindowsGraphicsCaptureFrameResource {
    fn storage_kind(&self) -> NativeStorageKind {
        NativeStorageKind::D3d11Texture
    }

    fn device_identity(&self) -> Option<&str> {
        Some(&self.adapter_luid)
    }

    fn debug_label(&self) -> &str {
        "Windows.Graphics.Capture BGRA8 D3D11 frame"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A headless WGC capture session. Start it only in response to the product's
/// explicit screen/window capture action; Windows owns the visible capture
/// indicator and the caller owns authorization and target selection.
pub struct WindowsGraphicsCaptureSession {
    capture: GraphicsCaptureSession,
    frame_pool: Direct3D11CaptureFramePool,
    event_token: i64,
    device: WinRtD3d11Device,
    target_size: SizeInt32,
    adapter_luid: String,
    queue: Arc<FrameQueue>,
    metrics: Arc<AtomicCaptureMetrics>,
    stopped: bool,
    _apartment: RoApartment,
    _thread_affine: PhantomData<Rc<()>>,
}

impl WindowsGraphicsCaptureSession {
    pub fn start(
        target: WindowsGraphicsCaptureTarget,
        config: WindowsGraphicsCaptureConfig,
    ) -> Result<Self, WindowsGraphicsCaptureError> {
        if !(2..=8).contains(&config.frame_pool_capacity) {
            return Err(WindowsGraphicsCaptureError::InvalidConfiguration(
                "Windows Graphics Capture frame pool capacity must be between 2 and 8",
            ));
        }

        let apartment = RoApartment::initialize()?;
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
        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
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
        let callback_queue = Arc::clone(&queue);
        let callback_metrics = Arc::clone(&metrics);
        let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
            move |sender, _args| {
                let pool = sender.as_ref().ok_or_else(|| {
                    WindowsError::from_hresult(HRESULT(0x80004003_u32 as i32))
                })?;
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
            let _ = capture.Close();
            let _ = frame_pool.Close();
            return Err(native_error("starting Windows Graphics Capture", &error));
        }

        Ok(Self {
            capture,
            frame_pool,
            event_token,
            device,
            target_size,
            adapter_luid,
            queue,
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
        let deadline = std::time::Instant::now() + timeout;
        let mut state = self
            .queue
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while state.frames.is_empty() && state.callback_failure.is_none() && !state.stopped {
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
        if let Some(hresult) = state.callback_failure.take() {
            return Err(WindowsGraphicsCaptureError::Native {
                stage: "retrieving WGC frame from frame pool",
                hresult,
            });
        }
        if state.stopped {
            return Err(WindowsGraphicsCaptureError::FrameStopped);
        }
        let Some(frame) = state.frames.pop_front() else {
            return Ok(None);
        };
        drop(state);

        let content_size = frame
            .ContentSize()
            .map_err(|error| native_error("reading WGC frame content size", &error))?;
        validate_size(content_size)?;
        if content_size.Width != self.target_size.Width
            || content_size.Height != self.target_size.Height
        {
            frame
                .Close()
                .map_err(|error| native_error("closing WGC frame during resize", &error))?;
            self.frame_pool
                .Recreate(
                    &self.device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    self.queue.capacity as i32,
                    content_size,
                )
                .map_err(|error| native_error("recreating WGC frame pool after resize", &error))?;
            self.target_size = content_size;
            self.metrics.size_changes.fetch_add(1, Ordering::Relaxed);
            return Ok(None);
        }

        let surface = frame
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
        if texture_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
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
            .SystemRelativeTime()
            .map_err(|error| native_error("reading WGC frame timestamp", &error))?
            .Duration;
        let timestamp_ns = u64::try_from(relative_time)
            .unwrap_or_default()
            .saturating_mul(100);
        let width = texture_desc.Width;
        let height = texture_desc.Height;
        let resource = Arc::new(WindowsGraphicsCaptureFrameResource {
            _frame: frame,
            texture,
            adapter_luid: self.adapter_luid.clone(),
        });
        let metadata = VideoFrameMetadata {
            sequence: self
                .metrics
                .frames_delivered
                .load(Ordering::Relaxed),
            timestamp_ns,
            format: VideoFormat {
                pixel_format: PixelFormat::Bgra8,
                width,
                height,
                planes: vec![VideoPlaneLayout {
                    offset: None,
                    row_stride: width as usize * 4,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry {
                    primaries: superiorteams_media_core::frame::ColorPrimaries::Unknown,
                    transfer: TransferFunction::Srgb,
                    matrix: MatrixCoefficients::Identity,
                    range: ColorRange::Full,
                },
                bit_depth: 8,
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

    pub fn adapter_luid(&self) -> &str {
        &self.adapter_luid
    }

    pub fn stop(&mut self) -> Result<(), WindowsGraphicsCaptureError> {
        if self.stopped {
            return Ok(());
        }
        self.queue.stop();
        self.stopped = true;
        let mut first_error = None;
        if let Err(error) = self.frame_pool.RemoveFrameArrived(self.event_token) {
            first_error = Some(native_error("removing WGC frame callback", &error));
        }
        if let Err(error) = self.capture.Close() {
            first_error.get_or_insert_with(|| native_error("closing WGC capture session", &error));
        }
        if let Err(error) = self.frame_pool.Close() {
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
    let interop = factory::<GraphicsCaptureItem, windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop>()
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
    for adapter_index in 0..32_u32 {
        let adapter = match unsafe { factory.EnumAdapters1(adapter_index) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(error) => return Err(native_error("enumerating WGC DXGI adapters", &error)),
        };
        for output_index in 0..32_u32 {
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
        }
        if selected_adapter.is_some() {
            break;
        }
    }
    let adapter = selected_adapter.ok_or(WindowsGraphicsCaptureError::TargetAdapterNotFound)?;
    let adapter_desc = unsafe { adapter.GetDesc1() }
        .map_err(|error| native_error("reading WGC adapter LUID", &error))?;
    let adapter_luid = format!(
        "{:08X}:{:08X}",
        adapter_desc.AdapterLuid.HighPart as u32,
        adapter_desc.AdapterLuid.LowPart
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
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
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

fn native_error(stage: &'static str, error: &WindowsError) -> WindowsGraphicsCaptureError {
    WindowsGraphicsCaptureError::Native {
        stage,
        hresult: error.code().0 as u32,
    }
}
