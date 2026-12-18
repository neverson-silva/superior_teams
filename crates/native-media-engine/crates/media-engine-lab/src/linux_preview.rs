use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use superiorteams_media_engine::{
    LinuxCameraCaptureRequest, LinuxVulkanDmaBufImporter, LinuxVulkanVideoProcessRequest,
    LinuxVulkanVideoProcessor, ManagedCameraCapture, MediaEngine,
    core::{
        capability::{EvidenceLevel, ResourceKind},
        frame::{PixelFormat, VideoFrame},
    },
    host::LinuxV4l2Capture,
};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Fullscreen, Window, WindowId},
};

type CameraSession = ManagedCameraCapture<LinuxV4l2Capture>;

pub fn run_camera_preview(
    device_index: usize,
    device_id: Option<&str>,
    seconds: u64,
    window_validation: bool,
) -> Result<(), String> {
    if device_id.is_some() {
        return Err("--device-id is currently supported only for macOS cameras".into());
    }
    if window_validation && (seconds > 0 && seconds < 8) {
        return Err("--window-validation requires at least 8 seconds".into());
    }
    let preview_seconds = if window_validation {
        seconds.max(8)
    } else {
        seconds
    };
    let engine = MediaEngine::for_host();
    let report = engine.diagnostics().discover_capabilities();
    let camera_paths: Vec<_> = report
        .records_for(ResourceKind::Camera)
        .filter(|record| {
            record.backend == "v4l2/pipewire" && record.evidence == EvidenceLevel::Probed
        })
        .filter_map(|record| record.facts.get("path").cloned())
        .collect();
    let device_path = camera_paths.get(device_index).ok_or_else(|| {
        if camera_paths.is_empty() {
            "no V4L2 camera could be opened; inspect `capabilities` for permission and device errors".to_owned()
        } else {
            format!(
                "camera index {device_index} is out of range ({} usable V4L2 cameras)",
                camera_paths.len()
            )
        }
    })?;
    let device_path = PathBuf::from(device_path);
    let processor = engine
        .video()
        .open_processor()
        .map_err(|error| format!("could not open the Vulkan preview processor: {error}"))?;
    let importer = engine
        .video()
        .open_frame_importer()
        .map_err(|error| format!("could not open the Vulkan preview readback adapter: {error}"))?;
    let capture = engine
        .camera()
        .start_capture(
            "lab-linux-camera-preview",
            LinuxCameraCaptureRequest {
                device_path: device_path.clone(),
                queue_capacity: 3,
                mode: None,
            },
        )
        .map_err(|error| format!("could not start {}: {error}", device_path.display()))?;

    let event_loop = EventLoop::new()
        .map_err(|error| format!("could not create the Wayland preview event loop: {error}"))?;
    event_loop.set_control_flow(ControlFlow::WaitUntil(
        Instant::now() + Duration::from_millis(16),
    ));
    let mut app = CameraPreviewApp {
        engine,
        capture: Some(capture),
        processor,
        importer,
        device_path,
        duration: (preview_seconds > 0).then(|| Duration::from_secs(preview_seconds)),
        window_validation,
        validation_stage: 0,
        resize_requests: 0,
        resize_events: 0,
        fullscreen_requests: 0,
        minimize_requests: 0,
        scale_factor_events: 0,
        occlusion_events: 0,
        occlusion_true_events: 0,
        occlusion_false_events: 0,
        fullscreen_enter_confirmed: false,
        fullscreen_exit_confirmed: false,
        started_at: None,
        window: None,
        renderer: None,
        frames_processed: 0,
        source_bytes_read: 0,
        row_pack_bytes_copied: 0,
        vulkan_upload_bytes: 0,
        preview_readback_bytes: 0,
        preview_texture_upload_bytes: 0,
        error: None,
    };
    let event_loop_result = event_loop
        .run_app(&mut app)
        .map_err(|error| format!("camera preview event loop failed: {error}"));
    let stop_result = app.stop_capture();
    if let Some(error) = app.error.take() {
        return Err(error);
    }
    event_loop_result?;
    stop_result?;
    let metrics = app
        .capture
        .as_ref()
        .ok_or_else(|| "camera preview exited without a capture session".to_owned())?
        .metrics();
    let format = app
        .capture
        .as_ref()
        .and_then(CameraSession::negotiated_camera_format)
        .cloned();
    println!("Camera: {}", app.device_path.display());
    if let Some(format) = format {
        println!(
            "Capture format: {}x{} {:?}, {} bit",
            format.width, format.height, format.pixel_format, format.bit_depth
        );
    }
    println!(
        "Vulkan processor: {} ({}; {})",
        app.processor.adapter_name(),
        app.processor.adapter_driver(),
        app.processor.adapter_backend()
    );
    if let Some(renderer) = app.renderer.as_ref() {
        println!("Vulkan presentation adapter: {}", renderer.adapter_name);
        println!("Frames presented: {}", renderer.frames_presented);
    }
    println!("Frames processed: {}", app.frames_processed);
    println!("Source bytes read: {}", app.source_bytes_read);
    println!("CPU row-pack copy bytes: {}", app.row_pack_bytes_copied);
    println!("Vulkan upload bytes: {}", app.vulkan_upload_bytes);
    println!(
        "Preview frame readback bytes: {}",
        app.preview_readback_bytes
    );
    println!(
        "Preview texture upload bytes: {}",
        app.preview_texture_upload_bytes
    );
    println!("Camera frames received: {}", metrics.frames_received);
    println!("Camera queue drops: {}", metrics.queue.dropped_oldest);
    println!("Camera CPU-copy bytes: {}", metrics.owned_cpu_copy_bytes);
    if app.window_validation {
        println!(
            "Window validation: resize requests={}, resize events={}, fullscreen requests={}, minimize requests={}, scale-factor events={}, occlusion events={} (occluded={}, visible={})",
            app.resize_requests,
            app.resize_events,
            app.fullscreen_requests,
            app.minimize_requests,
            app.scale_factor_events,
            app.occlusion_events,
            app.occlusion_true_events,
            app.occlusion_false_events
        );
        println!(
            "Wayland fullscreen configure confirmed: enter={}, exit={}",
            app.fullscreen_enter_confirmed, app.fullscreen_exit_confirmed
        );
        let minimized = app.window.as_ref().and_then(|window| window.is_minimized());
        println!(
            "Minimized state reported by winit: {minimized:?} (Wayland may not expose this state)"
        );
    }
    if app.frames_processed == 0 {
        return Err("no camera frame was presented before the preview ended".into());
    }
    Ok(())
}

struct CameraPreviewApp {
    engine: MediaEngine,
    capture: Option<CameraSession>,
    processor: LinuxVulkanVideoProcessor,
    importer: LinuxVulkanDmaBufImporter,
    device_path: PathBuf,
    duration: Option<Duration>,
    window_validation: bool,
    validation_stage: u8,
    resize_requests: u64,
    resize_events: u64,
    fullscreen_requests: u64,
    minimize_requests: u64,
    scale_factor_events: u64,
    occlusion_events: u64,
    occlusion_true_events: u64,
    occlusion_false_events: u64,
    fullscreen_enter_confirmed: bool,
    fullscreen_exit_confirmed: bool,
    started_at: Option<Instant>,
    window: Option<Arc<Window>>,
    renderer: Option<PreviewRenderer>,
    frames_processed: u64,
    source_bytes_read: u64,
    row_pack_bytes_copied: u64,
    vulkan_upload_bytes: u64,
    preview_readback_bytes: u64,
    preview_texture_upload_bytes: u64,
    error: Option<String>,
}

impl CameraPreviewApp {
    fn run_window_validation_step(&mut self) {
        if !self.window_validation {
            return;
        }
        let Some(started_at) = self.started_at else {
            return;
        };
        let Some(window) = self.window.as_ref().cloned() else {
            return;
        };
        let elapsed = started_at.elapsed();
        match self.validation_stage {
            0 if elapsed >= Duration::from_secs(1) => {
                let _ = window.request_inner_size(PhysicalSize::new(1280, 720));
                self.resize_requests += 1;
                self.validation_stage = 1;
            }
            1 if elapsed >= Duration::from_secs(2) => {
                window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                self.fullscreen_requests += 1;
                self.validation_stage = 2;
            }
            2 if elapsed >= Duration::from_secs(3) => {
                window.set_fullscreen(None);
                self.fullscreen_requests += 1;
                let _ = window.request_inner_size(PhysicalSize::new(800, 600));
                self.resize_requests += 1;
                self.validation_stage = 3;
            }
            3 if elapsed >= Duration::from_secs(4) => {
                window.set_minimized(true);
                self.minimize_requests += 1;
                self.validation_stage = 4;
            }
            4 if elapsed >= Duration::from_secs(5) => {
                self.validation_stage = 5;
            }
            5 if elapsed >= Duration::from_secs(6) => {
                let _ = window.request_inner_size(PhysicalSize::new(960, 540));
                self.resize_requests += 1;
                self.validation_stage = 6;
            }
            _ => {}
        }
        if self.validation_stage == 2 && window.fullscreen().is_some() {
            self.fullscreen_enter_confirmed = true;
        }
        if self.validation_stage >= 3
            && self.fullscreen_enter_confirmed
            && window.fullscreen().is_none()
        {
            self.fullscreen_exit_confirmed = true;
        }
    }

    fn stop_capture(&mut self) -> Result<(), String> {
        let Some(capture) = self.capture.as_mut() else {
            return Ok(());
        };
        capture
            .stop()
            .map_err(|error| format!("could not stop V4L2 capture: {error}"))
    }

    fn set_error(&mut self, event_loop: &ActiveEventLoop, message: String) {
        self.error = Some(message);
        event_loop.exit();
    }

    fn process_newest_camera_frame(&mut self, event_loop: &ActiveEventLoop) {
        let Some(capture) = self.capture.as_ref() else {
            return;
        };
        let mut newest = None;
        while let Some(frame) = capture.try_next_frame() {
            newest = Some(frame);
        }
        let Some(frame) = newest else {
            return;
        };
        let submission = match self
            .engine
            .video()
            .submit_processing(&self.processor, LinuxVulkanVideoProcessRequest { frame })
        {
            Ok(submission) => submission,
            Err(error) => {
                self.set_error(
                    event_loop,
                    format!("Vulkan camera frame processing failed: {error}"),
                );
                return;
            }
        };
        if self.renderer.is_none() {
            self.set_error(event_loop, "Vulkan preview renderer is not ready".into());
            return;
        }
        // Keep CPU-backed outputs on the existing direct path. Native Vulkan
        // outputs cross one explicit readback boundary for WGPU's CPU upload;
        // only the newest capture frame reaches this point, so readback stays
        // bounded to one frame per event-loop iteration.
        let (readback_frame, frame_readback_bytes) = if submission.frame.cpu_bytes().is_some() {
            (None, 0)
        } else {
            match self.importer.readback_nv12_frame(&submission.frame) {
                Ok(frame) => {
                    let bytes = frame.cpu_bytes().map_or(0, |bytes| bytes.len() as u64);
                    (Some(frame), bytes)
                }
                Err(error) => {
                    self.set_error(
                        event_loop,
                        format!("Vulkan NV12 camera frame readback failed: {error}"),
                    );
                    return;
                }
            }
        };
        let render_frame = readback_frame.as_ref().unwrap_or(&submission.frame);
        let renderer = self
            .renderer
            .as_mut()
            .expect("preview renderer checked before the frame readback");
        let upload_result = match render_frame.metadata().format.pixel_format {
            PixelFormat::Nv12 => renderer.upload_nv12(render_frame),
            PixelFormat::Bgra8 => renderer.upload_bgra(render_frame),
            pixel_format => Err(format!(
                "Vulkan preview renderer does not support {pixel_format:?} output"
            )),
        };
        match upload_result {
            Ok(upload_bytes) => {
                self.frames_processed += submission.metrics.frames_processed;
                self.source_bytes_read += submission.metrics.source_bytes_read;
                self.row_pack_bytes_copied += submission.metrics.row_pack_bytes_copied;
                self.vulkan_upload_bytes += submission.metrics.upload_bytes;
                self.preview_readback_bytes +=
                    submission.metrics.readback_bytes + frame_readback_bytes;
                self.preview_texture_upload_bytes += upload_bytes;
                if let Some(window) = self.window.as_ref() {
                    window.request_redraw();
                }
            }
            Err(error) => self.set_error(event_loop, error),
        }
    }
}

impl ApplicationHandler for CameraPreviewApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = match event_loop.create_window(
            Window::default_attributes()
                .with_title("SuperiorTeams Linux Vulkan camera preview")
                .with_inner_size(PhysicalSize::new(960, 540))
                .with_visible(true),
        ) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                self.set_error(
                    event_loop,
                    format!("could not create Wayland preview window: {error}"),
                );
                return;
            }
        };
        match PreviewRenderer::new(Arc::clone(&window)) {
            Ok(renderer) => {
                self.renderer = Some(renderer);
                self.window = Some(window);
                self.started_at = Some(Instant::now());
            }
            Err(error) => self.set_error(event_loop, error),
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                self.resize_events += 1;
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.resize(size);
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => self.scale_factor_events += 1,
            WindowEvent::Occluded(occluded) => {
                self.occlusion_events += 1;
                if occluded {
                    self.occlusion_true_events += 1;
                } else {
                    self.occlusion_false_events += 1;
                }
            }
            WindowEvent::RedrawRequested => {
                if let Some(renderer) = self.renderer.as_mut() {
                    if let Err(error) = renderer.render() {
                        self.set_error(event_loop, error);
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self
            .duration
            .zip(self.started_at)
            .is_some_and(|(duration, started)| started.elapsed() >= duration)
        {
            event_loop.exit();
            return;
        }
        self.run_window_validation_step();
        self.process_newest_camera_frame(event_loop);
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(16),
        ));
    }
}

struct PreviewRenderer {
    _instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    bgra_pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    bgra_bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bgra_sampler: wgpu::Sampler,
    textures: Option<Nv12Textures>,
    bgra_texture: Option<BgraTexture>,
    adapter_name: String,
    frames_presented: u64,
}

struct Nv12Textures {
    luma: wgpu::Texture,
    chroma: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
}

struct BgraTexture {
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
}

impl PreviewRenderer {
    fn new(window: Arc<Window>) -> Result<Self, String> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(descriptor);
        let surface = instance
            .create_surface(Arc::clone(&window))
            .map_err(|error| format!("could not create Vulkan Wayland surface: {error}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            ..Default::default()
        }))
        .map_err(|error| {
            format!("no Vulkan adapter can present to the Wayland surface: {error}")
        })?;
        let adapter_name = adapter.get_info().name;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("SuperiorTeams Linux camera preview device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            default_queue: wgpu::QueueDescriptor {
                label: Some("SuperiorTeams Linux camera preview queue"),
            },
            experimental_features: Default::default(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|error| format!("could not open Vulkan presentation device: {error}"))?;
        let capabilities = surface.get_capabilities(&adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| {
                matches!(
                    format,
                    wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
                )
            })
            .or_else(|| capabilities.formats.first().copied())
            .ok_or_else(|| "Wayland surface has no Vulkan presentation format".to_owned())?;
        let present_mode = if capabilities
            .present_modes
            .contains(&wgpu::PresentMode::Fifo)
        {
            wgpu::PresentMode::Fifo
        } else {
            *capabilities
                .present_modes
                .first()
                .ok_or_else(|| "Wayland surface has no Vulkan present mode".to_owned())?
        };
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode: capabilities.alpha_modes[0],
            view_formats: vec![],
        };
        surface.configure(&device, &config);
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("NV12 preview texture bindings"),
            entries: &[
                texture_binding(0),
                texture_binding(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("NV12 preview linear sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("NV12 to sRGB preview shader"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(NV12_PREVIEW_SHADER)),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("NV12 preview pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("NV12 preview render pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let bgra_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("BGRA preview texture bindings"),
                entries: &[
                    texture_binding(0),
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let bgra_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("BGRA preview linear sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let bgra_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sRGB BGRA preview shader"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(BGRA_PREVIEW_SHADER)),
        });
        let bgra_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("BGRA preview pipeline layout"),
            bind_group_layouts: &[Some(&bgra_bind_group_layout)],
            immediate_size: 0,
        });
        let bgra_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sRGB BGRA preview render pipeline"),
            layout: Some(&bgra_layout),
            vertex: wgpu::VertexState {
                module: &bgra_shader,
                entry_point: Some("vertex_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &bgra_shader,
                entry_point: Some("fragment_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Ok(Self {
            _instance: instance,
            surface,
            device,
            queue,
            config,
            pipeline,
            bgra_pipeline,
            bind_group_layout,
            bgra_bind_group_layout,
            sampler,
            bgra_sampler,
            textures: None,
            bgra_texture: None,
            adapter_name,
            frames_presented: 0,
        })
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.device, &self.config);
    }

    fn upload_nv12(&mut self, frame: &VideoFrame) -> Result<u64, String> {
        let format = &frame.metadata().format;
        if format.pixel_format != PixelFormat::Nv12 {
            return Err(format!(
                "Vulkan preview renderer expects NV12, got {:?}",
                format.pixel_format
            ));
        }
        let [luma_layout, chroma_layout] = format.planes.as_slice() else {
            return Err("NV12 preview frame must have exactly two planes".into());
        };
        let bytes = frame
            .cpu_bytes()
            .ok_or_else(|| "Vulkan preview renderer requires read-back NV12 bytes".to_owned())?;
        let width = format.width;
        let height = format.height;
        let luma_offset = luma_layout
            .offset
            .ok_or_else(|| "NV12 luma plane has no CPU offset".to_owned())?;
        let chroma_offset = chroma_layout
            .offset
            .ok_or_else(|| "NV12 chroma plane has no CPU offset".to_owned())?;
        let luma_len = luma_layout
            .row_stride
            .checked_mul(height as usize)
            .ok_or_else(|| "NV12 luma byte count overflow".to_owned())?;
        let chroma_len = chroma_layout
            .row_stride
            .checked_mul((height / 2) as usize)
            .ok_or_else(|| "NV12 chroma byte count overflow".to_owned())?;
        let luma = bytes
            .get(luma_offset..luma_offset.saturating_add(luma_len))
            .ok_or_else(|| "NV12 luma plane is shorter than its declared layout".to_owned())?;
        let chroma = bytes
            .get(chroma_offset..chroma_offset.saturating_add(chroma_len))
            .ok_or_else(|| "NV12 chroma plane is shorter than its declared layout".to_owned())?;
        if self
            .textures
            .as_ref()
            .is_none_or(|textures| textures.width != width || textures.height != height)
        {
            self.create_textures(width, height);
        }
        self.bgra_texture = None;
        let textures = self
            .textures
            .as_ref()
            .ok_or_else(|| "NV12 textures were not created".to_owned())?;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &textures.luma,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            luma,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(luma_layout.row_stride as u32),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &textures.chroma,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            chroma,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(chroma_layout.row_stride as u32),
                rows_per_image: Some(height / 2),
            },
            wgpu::Extent3d {
                width: width / 2,
                height: height / 2,
                depth_or_array_layers: 1,
            },
        );
        Ok(luma_len.saturating_add(chroma_len) as u64)
    }

    fn upload_bgra(&mut self, frame: &VideoFrame) -> Result<u64, String> {
        let format = &frame.metadata().format;
        if format.pixel_format != PixelFormat::Bgra8 {
            return Err(format!(
                "Vulkan preview renderer expects BGRA8, got {:?}",
                format.pixel_format
            ));
        }
        let [layout] = format.planes.as_slice() else {
            return Err("BGRA preview frame must have exactly one plane".into());
        };
        let bytes = frame
            .cpu_bytes()
            .ok_or_else(|| "Vulkan preview renderer requires CPU-backed BGRA bytes".to_owned())?;
        let width = format.width;
        let height = format.height;
        let visible_row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| "BGRA preview row size overflow".to_owned())?;
        if width == 0 || height == 0 || layout.row_stride < visible_row_bytes {
            return Err("BGRA preview layout is empty or has an undersized row stride".into());
        }
        let offset = layout
            .offset
            .ok_or_else(|| "BGRA preview plane has no CPU offset".to_owned())?;
        let required = layout
            .row_stride
            .checked_mul(height.saturating_sub(1) as usize)
            .and_then(|prefix| prefix.checked_add(visible_row_bytes))
            .ok_or_else(|| "BGRA preview plane range overflow".to_owned())?;
        let end = offset
            .checked_add(required)
            .ok_or_else(|| "BGRA preview plane range overflow".to_owned())?;
        let visible = bytes
            .get(offset..end)
            .ok_or_else(|| "BGRA preview plane is shorter than its declared layout".to_owned())?;
        if self
            .bgra_texture
            .as_ref()
            .is_none_or(|texture| texture.width != width || texture.height != height)
        {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sRGB BGRA preview texture"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                texture_binding_view_dimension: None,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sRGB BGRA preview bind group"),
                layout: &self.bgra_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.bgra_sampler),
                    },
                ],
            });
            self.bgra_texture = Some(BgraTexture {
                _texture: texture,
                bind_group,
                width,
                height,
            });
        }
        self.textures = None;
        let texture = self
            .bgra_texture
            .as_ref()
            .ok_or_else(|| "BGRA preview texture was not created".to_owned())?;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture._texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            visible,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(layout.row_stride as u32),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Ok(required as u64)
    }

    fn create_textures(&mut self, width: u32, height: u32) {
        let luma = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("NV12 luma texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let chroma = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("NV12 chroma texture"),
            size: wgpu::Extent3d {
                width: width / 2,
                height: height / 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let luma_view = luma.create_view(&wgpu::TextureViewDescriptor::default());
        let chroma_view = chroma.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("NV12 preview bind group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&luma_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&chroma_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.textures = Some(Nv12Textures {
            luma,
            chroma,
            bind_group,
            width,
            height,
        });
    }

    fn render(&mut self) -> Result<(), String> {
        if self.textures.is_none() && self.bgra_texture.is_none() {
            return Ok(());
        }
        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(surface_texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(surface_texture) => surface_texture,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("Vulkan surface validation failed".into());
            }
        };
        let view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("NV12 preview render commands"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("NV12 preview render pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some(texture) = self.bgra_texture.as_ref() {
                pass.set_pipeline(&self.bgra_pipeline);
                pass.set_bind_group(0, &texture.bind_group, &[]);
            } else if let Some(textures) = self.textures.as_ref() {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &textures.bind_group, &[]);
            }
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(surface_texture);
        self.frames_presented += 1;
        Ok(())
    }
}

fn texture_binding(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

const NV12_PREVIEW_SHADER: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) texcoord: vec2<f32>,
};

@group(0) @binding(0) var luma_texture: texture_2d<f32>;
@group(0) @binding(1) var chroma_texture: texture_2d<f32>;
@group(0) @binding(2) var frame_sampler: sampler;

@vertex
fn vertex_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    let position = positions[index];
    var output: VertexOutput;
    output.position = vec4<f32>(position, 0.0, 1.0);
    output.texcoord = vec2<f32>((position.x + 1.0) * 0.5, (1.0 - position.y) * 0.5);
    return output;
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let y_sample = textureSample(luma_texture, frame_sampler, input.texcoord).r;
    let uv_sample = textureSample(chroma_texture, frame_sampler, input.texcoord);
    let y = (y_sample * 255.0 - 16.0) / 219.0;
    let u = (uv_sample.r * 255.0 - 128.0) / 224.0;
    let v = (uv_sample.g * 255.0 - 128.0) / 224.0;
    let red = y + 1.793 * v;
    let green = y - 0.213 * u - 0.533 * v;
    let blue = y + 2.112 * u;
    return vec4<f32>(clamp(vec3<f32>(red, green, blue), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

const BGRA_PREVIEW_SHADER: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) texcoord: vec2<f32>,
};

@group(0) @binding(0) var bgra_texture: texture_2d<f32>;
@group(0) @binding(1) var frame_sampler: sampler;

@vertex
fn vertex_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    let position = positions[index];
    var output: VertexOutput;
    output.position = vec4<f32>(position, 0.0, 1.0);
    output.texcoord = vec2<f32>((position.x + 1.0) * 0.5, (1.0 - position.y) * 0.5);
    return output;
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(bgra_texture, frame_sampler, input.texcoord);
}
"#;
