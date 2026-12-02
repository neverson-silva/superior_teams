use std::{
    ffi::c_void,
    fmt,
    sync::atomic::{AtomicU64, Ordering},
};

use metal::foreign_types::ForeignType;
use metal::{
    CommandBuffer, CommandBufferRef, ComputePipelineState, Device, MTLPixelFormat, MTLRegion,
    MTLSize, MTLStorageMode, MTLTextureType, MTLTextureUsage, Texture, TextureDescriptor,
    TextureRef,
};
use objc2::{msg_send, rc::autoreleasepool, runtime::AnyObject};
use superiorteams_media_core::frame::{ColorRange, Colorimetry, MatrixCoefficients};

use super::metal_import::{ImportedMetalFrame, ImportedMetalPixelFormat};
use super::render::MacMetalDrawable;

const MAX_OUTPUT_BYTES: usize = 256 * 1024 * 1024;
const MAX_FRAMES_IN_FLIGHT: usize = 3;
const THREADS_PER_GROUP: u64 = 16;

const NV12_TO_BGRA_SHADER: &str = r#"
using namespace metal;

struct YuvToRgbParameters {
    float y_offset;
    float y_scale;
    float chroma_offset;
    float chroma_scale;
    float red_v;
    float green_u;
    float green_v;
    float blue_u;
};

kernel void nv12_to_bgra(
    texture2d<float, access::read> luma [[texture(0)]],
    texture2d<float, access::read> chroma [[texture(1)]],
    texture2d<float, access::write> output [[texture(2)]],
    constant YuvToRgbParameters& parameters [[buffer(0)]],
    uint2 position [[thread_position_in_grid]]
) {
    if (position.x >= output.get_width() || position.y >= output.get_height()) {
        return;
    }

    const float2 source_size = float2(luma.get_width(), luma.get_height());
    const float2 output_size = float2(output.get_width(), output.get_height());
    const float scale = min(output_size.x / source_size.x, output_size.y / source_size.y);
    const float2 displayed_size = source_size * scale;
    const float2 displayed_origin = (output_size - displayed_size) * 0.5;
    const float2 output_position = float2(position) + 0.5;
    if (any(output_position < displayed_origin)
        || any(output_position >= displayed_origin + displayed_size)) {
        output.write(float4(0.0, 0.0, 0.0, 1.0), position);
        return;
    }
    const uint2 source_position = uint2(
        min((output_position - displayed_origin) / scale, source_size - 1.0)
    );
    const float y_sample = luma.read(source_position).r;
    const float2 chroma_sample = chroma.read(source_position / 2).rg;
    const float y = (y_sample - parameters.y_offset) * parameters.y_scale;
    const float u = (chroma_sample.x - parameters.chroma_offset) * parameters.chroma_scale;
    const float v = (chroma_sample.y - parameters.chroma_offset) * parameters.chroma_scale;

    const float3 rgb = clamp(float3(
        y + parameters.red_v * v,
        y - parameters.green_u * u - parameters.green_v * v,
        y + parameters.blue_u * u
    ), 0.0, 1.0);
    output.write(float4(rgb, 1.0), position);
}
"#;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacMetalYuvMatrix {
    Bt601,
    Bt709,
    Bt2020,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacMetalYuvRange {
    Full,
    Limited,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalYuvConversion {
    pub matrix: MacMetalYuvMatrix,
    pub range: MacMetalYuvRange,
}

impl MacMetalYuvConversion {
    pub const fn bt709_limited() -> Self {
        Self {
            matrix: MacMetalYuvMatrix::Bt709,
            range: MacMetalYuvRange::Limited,
        }
    }

    pub const fn bt709_full() -> Self {
        Self {
            matrix: MacMetalYuvMatrix::Bt709,
            range: MacMetalYuvRange::Full,
        }
    }

    /// Resolve the Core Video frame tags for the Metal YUV conversion. When a
    /// producer omits a matrix or range tag, this returns the explicit
    /// BT.709/limited fallback and records which values were inferred.
    pub fn resolve_colorimetry(colorimetry: Colorimetry) -> MacMetalYuvConversionResolution {
        let (matrix, used_matrix_fallback) = match colorimetry.matrix {
            MatrixCoefficients::Bt601 => (MacMetalYuvMatrix::Bt601, false),
            MatrixCoefficients::Bt709 => (MacMetalYuvMatrix::Bt709, false),
            MatrixCoefficients::Bt2020 => (MacMetalYuvMatrix::Bt2020, false),
            MatrixCoefficients::Identity | MatrixCoefficients::Unknown => {
                (MacMetalYuvMatrix::Bt709, true)
            }
        };
        let (range, used_range_fallback) = match colorimetry.range {
            ColorRange::Full => (MacMetalYuvRange::Full, false),
            ColorRange::Limited => (MacMetalYuvRange::Limited, false),
            ColorRange::Unknown => (MacMetalYuvRange::Limited, true),
        };

        MacMetalYuvConversionResolution {
            conversion: Self { matrix, range },
            used_matrix_fallback,
            used_range_fallback,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalYuvConversionResolution {
    pub conversion: MacMetalYuvConversion,
    pub used_matrix_fallback: bool,
    pub used_range_fallback: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacMetalOutputStorage {
    Private,
    SharedForDiagnostics,
}

pub struct MacMetalOutputTexture {
    texture: Texture,
    width: u32,
    height: u32,
    storage: MacMetalOutputStorage,
}

impl MacMetalOutputTexture {
    pub fn texture(&self) -> &TextureRef {
        &self.texture
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Explicit diagnostic readback. The runtime video path should keep this
    /// texture on the GPU and avoid calling this method.
    pub fn readback_bgra(&self) -> Result<Vec<u8>, MacMetalVideoProcessError> {
        if self.storage != MacMetalOutputStorage::SharedForDiagnostics {
            return Err(MacMetalVideoProcessError::ReadbackRequiresSharedTexture);
        }
        let row_bytes = usize::try_from(self.width)
            .ok()
            .and_then(|width| width.checked_mul(4))
            .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let length = row_bytes
            .checked_mul(self.height as usize)
            .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let mut bytes = vec![0; length];
        self.texture.get_bytes(
            bytes.as_mut_ptr().cast::<c_void>(),
            row_bytes as u64,
            MTLRegion::new_2d(0, 0, self.width as u64, self.height as u64),
            0,
        );
        Ok(bytes)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalVideoMetrics {
    pub compute_dispatches_encoded: u64,
    pub frames_in_flight: usize,
    pub frames_retired: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct YuvToRgbParameters {
    y_offset: f32,
    y_scale: f32,
    chroma_offset: f32,
    chroma_scale: f32,
    red_v: f32,
    green_u: f32,
    green_v: f32,
    blue_u: f32,
}

impl From<MacMetalYuvConversion> for YuvToRgbParameters {
    fn from(conversion: MacMetalYuvConversion) -> Self {
        let (y_offset, y_scale, chroma_offset, chroma_scale) = match conversion.range {
            MacMetalYuvRange::Full => (0.0, 1.0, 0.5, 1.0),
            MacMetalYuvRange::Limited => {
                (16.0 / 255.0, 255.0 / 219.0, 128.0 / 255.0, 255.0 / 224.0)
            }
        };
        let (red_v, green_u, green_v, blue_u) = match conversion.matrix {
            MacMetalYuvMatrix::Bt601 => (1.402, 0.344_136, 0.714_136, 1.772),
            MacMetalYuvMatrix::Bt709 => (1.5748, 0.187_324, 0.468_124, 1.8556),
            MacMetalYuvMatrix::Bt2020 => (1.4746, 0.164_553, 0.571_353, 1.8814),
        };
        Self {
            y_offset,
            y_scale,
            chroma_offset,
            chroma_scale,
            red_v,
            green_u,
            green_v,
            blue_u,
        }
    }
}

pub struct MacMetalVideoProcessor {
    device: Device,
    command_queue: metal::CommandQueue,
    pipeline: ComputePipelineState,
    compute_dispatches: AtomicU64,
    frames_in_flight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    frames_retired: std::sync::Arc<AtomicU64>,
}

/// Owns imported input planes and the output while an asynchronous Metal
/// conversion is in flight. Dropping it waits for GPU completion before the
/// input's Core Video lease is released.
pub struct MacMetalVideoSubmission {
    command_buffer: CommandBuffer,
    input: Option<ImportedMetalFrame>,
    output: Option<MacMetalOutputTexture>,
    permit: Option<MacMetalInFlightPermit>,
}

/// A presented CAMetalLayer drawable whose source planes remain retained
/// until the presentation command buffer completes.
pub struct MacMetalPresentationSubmission {
    command_buffer: CommandBuffer,
    input: Option<ImportedMetalFrame>,
    drawable: Option<MacMetalDrawable>,
    permit: Option<MacMetalInFlightPermit>,
}

struct MacMetalInFlightPermit {
    frames_in_flight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    frames_retired: std::sync::Arc<AtomicU64>,
    submitted: bool,
}

impl MacMetalVideoProcessor {
    pub fn new() -> Result<Self, MacMetalVideoProcessError> {
        autoreleasepool(|_| {
            let device =
                Device::system_default().ok_or(MacMetalVideoProcessError::NoMetalDevice)?;
            let library = device
                .new_library_with_source(NV12_TO_BGRA_SHADER, &metal::CompileOptions::new())
                .map_err(MacMetalVideoProcessError::ShaderCompile)?;
            let function = library
                .get_function("nv12_to_bgra", None)
                .map_err(MacMetalVideoProcessError::ShaderFunction)?;
            let pipeline = device
                .new_compute_pipeline_state_with_function(&function)
                .map_err(MacMetalVideoProcessError::PipelineCreation)?;
            let command_queue = device.new_command_queue();
            Ok(Self {
                device,
                command_queue,
                pipeline,
                compute_dispatches: AtomicU64::new(0),
                frames_in_flight: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                frames_retired: std::sync::Arc::new(AtomicU64::new(0)),
            })
        })
    }

    pub fn device(&self) -> &metal::DeviceRef {
        &self.device
    }

    /// Submit an imported NV12 frame for asynchronous GPU conversion. The
    /// submission owns the imported Core Video textures until Metal reports
    /// completion. At most three output frames may be in flight, bounding
    /// retained input surfaces and GPU output allocations.
    pub fn submit_imported_nv12_to_bgra(
        &self,
        input: ImportedMetalFrame,
        conversion: MacMetalYuvConversion,
    ) -> Result<MacMetalVideoSubmission, MacMetalVideoProcessError> {
        let (width, height) = validate_imported_nv12(&input)?;
        let planes = input.planes();
        let mut permit = self.acquire_in_flight_permit()?;
        let output = self.create_output_texture(width, height, MacMetalOutputStorage::Private)?;
        let command_buffer = self.new_command_buffer();
        self.encode_nv12_to_bgra(
            planes[0].texture(),
            planes[1].texture(),
            &output,
            &command_buffer,
            conversion,
        )?;
        command_buffer.commit();
        permit.submitted = true;

        Ok(MacMetalVideoSubmission {
            command_buffer,
            input: Some(input),
            output: Some(output),
            permit: Some(permit),
        })
    }

    /// Convert and present an imported NV12 frame directly into a retained
    /// CAMetalLayer drawable. This avoids an intermediate BGRA texture and
    /// keeps the source Core Video planes alive until command completion.
    pub fn submit_imported_nv12_to_drawable(
        &self,
        input: ImportedMetalFrame,
        drawable: MacMetalDrawable,
        conversion: MacMetalYuvConversion,
    ) -> Result<MacMetalPresentationSubmission, MacMetalVideoProcessError> {
        validate_imported_nv12(&input)?;
        let drawable_width = u32::try_from(drawable.texture().width())
            .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
        let drawable_height = u32::try_from(drawable.texture().height())
            .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
        validate_output_dimensions(drawable_width, drawable_height)?;

        let planes = input.planes();
        let mut permit = self.acquire_in_flight_permit()?;
        let command_buffer = self.new_command_buffer();
        self.encode_nv12_to_texture(
            planes[0].texture(),
            planes[1].texture(),
            drawable.texture(),
            (drawable_width, drawable_height),
            &command_buffer,
            conversion,
        )?;
        command_buffer.present_drawable(drawable.as_drawable_ref());
        command_buffer.commit();
        permit.submitted = true;

        Ok(MacMetalPresentationSubmission {
            command_buffer,
            input: Some(input),
            drawable: Some(drawable),
            permit: Some(permit),
        })
    }

    fn acquire_in_flight_permit(
        &self,
    ) -> Result<MacMetalInFlightPermit, MacMetalVideoProcessError> {
        self.frames_in_flight
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_FRAMES_IN_FLIGHT).then_some(count + 1)
            })
            .map_err(|_| MacMetalVideoProcessError::FrameInFlightLimitReached)?;
        Ok(MacMetalInFlightPermit {
            frames_in_flight: self.frames_in_flight.clone(),
            frames_retired: self.frames_retired.clone(),
            submitted: false,
        })
    }

    pub fn create_output_texture(
        &self,
        width: u32,
        height: u32,
        storage: MacMetalOutputStorage,
    ) -> Result<MacMetalOutputTexture, MacMetalVideoProcessError> {
        validate_output_dimensions(width, height)?;
        let storage_mode = match storage {
            MacMetalOutputStorage::Private => MTLStorageMode::Private,
            MacMetalOutputStorage::SharedForDiagnostics => MTLStorageMode::Shared,
        };
        autoreleasepool(|_| {
            let descriptor = TextureDescriptor::new();
            descriptor.set_texture_type(MTLTextureType::D2);
            descriptor.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
            descriptor.set_width(width as u64);
            descriptor.set_height(height as u64);
            descriptor.set_depth(1);
            descriptor.set_array_length(1);
            descriptor.set_mipmap_level_count(1);
            descriptor.set_sample_count(1);
            descriptor.set_storage_mode(storage_mode);
            descriptor.set_usage(MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite);
            let texture = self.device.new_texture(&descriptor);
            Ok(MacMetalOutputTexture {
                texture,
                width,
                height,
                storage,
            })
        })
    }

    /// Create a command buffer from the processor's queue. Encoded work stays
    /// asynchronous; the caller decides when to commit and wait for the GPU.
    pub fn new_command_buffer(&self) -> CommandBuffer {
        autoreleasepool(|_| {
            let borrowed = self.command_queue.new_command_buffer();
            // SAFETY: Metal returns an autoreleased command buffer reference.
            // Retain it before this autorelease pool drains, then transfer that
            // +1 reference into metal-rs' owning wrapper.
            let object = borrowed as *const CommandBufferRef as *mut AnyObject;
            let retained_object: *mut AnyObject = unsafe { msg_send![object, retain] };
            let retained = retained_object.cast::<metal::MTLCommandBuffer>();
            unsafe { CommandBuffer::from_ptr(retained) }
        })
    }

    /// Encode NV12-to-BGRA conversion into a caller-owned command buffer.
    /// The caller can encode downstream GPU work before committing the same
    /// command buffer, avoiding a CPU wait or an intermediate readback.
    pub fn encode_nv12_to_bgra(
        &self,
        luma: &TextureRef,
        chroma: &TextureRef,
        output: &MacMetalOutputTexture,
        command_buffer: &CommandBufferRef,
        conversion: MacMetalYuvConversion,
    ) -> Result<(), MacMetalVideoProcessError> {
        self.encode_nv12_to_texture(
            luma,
            chroma,
            &output.texture,
            (output.width, output.height),
            command_buffer,
            conversion,
        )
    }

    fn encode_nv12_to_texture(
        &self,
        luma: &TextureRef,
        chroma: &TextureRef,
        output: &TextureRef,
        output_size: (u32, u32),
        command_buffer: &CommandBufferRef,
        conversion: MacMetalYuvConversion,
    ) -> Result<(), MacMetalVideoProcessError> {
        let (output_width, output_height) = output_size;
        validate_output_dimensions(output_width, output_height)?;
        let width = u64::from(output_width);
        let height = u64::from(output_height);
        if luma.pixel_format() != MTLPixelFormat::R8Unorm
            || chroma.pixel_format() != MTLPixelFormat::RG8Unorm
            || output.pixel_format() != MTLPixelFormat::BGRA8Unorm
        {
            return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
        }
        if luma.width() == 0
            || luma.height() == 0
            || chroma.width() < luma.width().div_ceil(2)
            || chroma.height() < luma.height().div_ceil(2)
            || output.width() != width
            || output.height() != height
        {
            return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
        }
        let device_id = self.device.registry_id();
        if luma.device().registry_id() != device_id
            || chroma.device().registry_id() != device_id
            || output.device().registry_id() != device_id
        {
            return Err(MacMetalVideoProcessError::DeviceMismatch);
        }
        if !luma.usage().contains(MTLTextureUsage::ShaderRead)
            || !chroma.usage().contains(MTLTextureUsage::ShaderRead)
            || !output.usage().contains(MTLTextureUsage::ShaderWrite)
        {
            return Err(MacMetalVideoProcessError::TextureUsageMismatch);
        }

        let parameters = YuvToRgbParameters::from(conversion);
        autoreleasepool(|_| {
            let encoder = command_buffer.new_compute_command_encoder();
            encoder.set_compute_pipeline_state(&self.pipeline);
            encoder.set_texture(0, Some(luma));
            encoder.set_texture(1, Some(chroma));
            encoder.set_texture(2, Some(output));
            encoder.set_bytes(
                0,
                std::mem::size_of::<YuvToRgbParameters>() as u64,
                (&parameters as *const YuvToRgbParameters).cast::<c_void>(),
            );
            encoder.dispatch_threads(
                MTLSize::new(width, height, 1),
                MTLSize::new(THREADS_PER_GROUP, THREADS_PER_GROUP, 1),
            );
            encoder.end_encoding();
        });
        self.compute_dispatches.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    pub fn metrics(&self) -> MacMetalVideoMetrics {
        MacMetalVideoMetrics {
            compute_dispatches_encoded: self.compute_dispatches.load(Ordering::Relaxed),
            frames_in_flight: self.frames_in_flight.load(Ordering::Acquire),
            frames_retired: self.frames_retired.load(Ordering::Acquire),
        }
    }

    /// Run a tiny synthetic NV12 frame through the production shader and
    /// explicitly read the result back for a no-camera GPU diagnostic.
    pub fn synthetic_nv12_diagnostic(
        &self,
    ) -> Result<MacMetalDiagnosticReport, MacMetalVideoProcessError> {
        autoreleasepool(|_| {
            let luma = self.create_input_texture(MTLPixelFormat::R8Unorm, 2, 1, &[16, 235], 2)?;
            let chroma =
                self.create_input_texture(MTLPixelFormat::RG8Unorm, 1, 1, &[128, 128], 2)?;
            let output =
                self.create_output_texture(2, 1, MacMetalOutputStorage::SharedForDiagnostics)?;
            let command_buffer = self.new_command_buffer();
            self.encode_nv12_to_bgra(
                &luma,
                &chroma,
                &output,
                &command_buffer,
                MacMetalYuvConversion::bt709_limited(),
            )?;
            command_buffer.commit();
            command_buffer.wait_until_completed();
            if command_buffer.status() != metal::MTLCommandBufferStatus::Completed {
                return Err(MacMetalVideoProcessError::CommandBufferFailed(
                    command_buffer.status(),
                ));
            }
            let pixels = output.readback_bgra()?;
            let black_pixel_bgra: [u8; 4] = pixels[0..4].try_into().expect("four bytes per pixel");
            let white_pixel_bgra: [u8; 4] = pixels[4..8].try_into().expect("four bytes per pixel");
            if black_pixel_bgra[..3].iter().any(|channel| *channel > 1)
                || black_pixel_bgra[3] < 254
                || white_pixel_bgra[..3].iter().any(|channel| *channel < 254)
                || white_pixel_bgra[3] < 254
            {
                return Err(MacMetalVideoProcessError::DiagnosticPixelMismatch {
                    black: black_pixel_bgra,
                    white: white_pixel_bgra,
                });
            }
            Ok(MacMetalDiagnosticReport {
                width: 2,
                height: 1,
                compute_dispatches: 1,
                cpu_readback_bytes: pixels.len(),
                black_pixel_bgra,
                white_pixel_bgra,
            })
        })
    }

    /// Verify aspect-preserving GPU scaling and opaque black letterboxing on
    /// a synthetic 2x1 NV12 frame rendered into a 4x4 texture.
    pub fn synthetic_nv12_resize_diagnostic(
        &self,
    ) -> Result<MacMetalResizeDiagnosticReport, MacMetalVideoProcessError> {
        autoreleasepool(|_| {
            let luma = self.create_input_texture(MTLPixelFormat::R8Unorm, 2, 1, &[16, 235], 2)?;
            let chroma =
                self.create_input_texture(MTLPixelFormat::RG8Unorm, 1, 1, &[128, 128], 2)?;
            let output =
                self.create_output_texture(4, 4, MacMetalOutputStorage::SharedForDiagnostics)?;
            let command_buffer = self.new_command_buffer();
            self.encode_nv12_to_bgra(
                &luma,
                &chroma,
                &output,
                &command_buffer,
                MacMetalYuvConversion::bt709_limited(),
            )?;
            command_buffer.commit();
            command_buffer.wait_until_completed();
            if command_buffer.status() != metal::MTLCommandBufferStatus::Completed {
                return Err(MacMetalVideoProcessError::CommandBufferFailed(
                    command_buffer.status(),
                ));
            }
            let pixels = output.readback_bgra()?;
            let pixel_at = |x: usize, y: usize| {
                let offset = (y * 4 + x) * 4;
                <[u8; 4]>::try_from(&pixels[offset..offset + 4]).expect("BGRA pixel is four bytes")
            };
            let top_bar = pixel_at(0, 0);
            let fitted_black = pixel_at(0, 1);
            let fitted_white = pixel_at(2, 1);
            let bottom_bar = pixel_at(0, 3);
            if top_bar != [0, 0, 0, 255]
                || bottom_bar != [0, 0, 0, 255]
                || fitted_black[..3].iter().any(|channel| *channel > 1)
                || fitted_black[3] < 254
                || fitted_white[..3].iter().any(|channel| *channel < 254)
                || fitted_white[3] < 254
            {
                return Err(MacMetalVideoProcessError::ResizeDiagnosticPixelMismatch {
                    top_bar,
                    fitted_black,
                    fitted_white,
                    bottom_bar,
                });
            }
            Ok(MacMetalResizeDiagnosticReport {
                input_width: 2,
                input_height: 1,
                output_width: 4,
                output_height: 4,
                cpu_readback_bytes: pixels.len(),
                top_bar,
                fitted_black,
                fitted_white,
                bottom_bar,
            })
        })
    }

    fn create_input_texture(
        &self,
        pixel_format: MTLPixelFormat,
        width: u32,
        height: u32,
        bytes: &[u8],
        row_bytes: usize,
    ) -> Result<Texture, MacMetalVideoProcessError> {
        let required_bytes = row_bytes
            .checked_mul(height as usize)
            .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
        if bytes.len() != required_bytes {
            return Err(MacMetalVideoProcessError::InputBufferSizeMismatch);
        }
        let descriptor = TextureDescriptor::new();
        descriptor.set_texture_type(MTLTextureType::D2);
        descriptor.set_pixel_format(pixel_format);
        descriptor.set_width(width as u64);
        descriptor.set_height(height as u64);
        descriptor.set_depth(1);
        descriptor.set_array_length(1);
        descriptor.set_mipmap_level_count(1);
        descriptor.set_sample_count(1);
        descriptor.set_storage_mode(MTLStorageMode::Shared);
        descriptor.set_usage(MTLTextureUsage::ShaderRead);
        let texture = self.device.new_texture(&descriptor);
        texture.replace_region(
            MTLRegion::new_2d(0, 0, width as u64, height as u64),
            0,
            bytes.as_ptr().cast::<c_void>(),
            row_bytes as u64,
        );
        Ok(texture)
    }
}

impl MacMetalVideoSubmission {
    /// Wait for this conversion and return its GPU-resident output. Realtime
    /// consumers should retire submissions on a worker, not block capture or
    /// audio callbacks.
    pub fn wait(mut self) -> Result<MacMetalOutputTexture, MacMetalVideoProcessError> {
        autoreleasepool(|_| self.command_buffer.wait_until_completed());
        let status = self.command_buffer.status();
        self.input.take();
        self.permit.take();
        if status != metal::MTLCommandBufferStatus::Completed {
            return Err(MacMetalVideoProcessError::CommandBufferFailed(status));
        }
        self.output
            .take()
            .ok_or(MacMetalVideoProcessError::CommandBufferFailed(status))
    }

    pub fn is_complete(&self) -> bool {
        matches!(
            self.command_buffer.status(),
            metal::MTLCommandBufferStatus::Completed | metal::MTLCommandBufferStatus::Error
        )
    }
}

impl Drop for MacMetalVideoSubmission {
    fn drop(&mut self) {
        if self.permit.is_some() {
            autoreleasepool(|_| self.command_buffer.wait_until_completed());
            self.input.take();
            self.permit.take();
        }
    }
}

impl MacMetalPresentationSubmission {
    /// Wait for presentation work to finish. Realtime callers should retire
    /// completed submissions on a worker instead of blocking capture.
    pub fn wait(mut self) -> Result<(), MacMetalVideoProcessError> {
        autoreleasepool(|_| self.command_buffer.wait_until_completed());
        let status = self.command_buffer.status();
        self.input.take();
        self.drawable.take();
        self.permit.take();
        if status == metal::MTLCommandBufferStatus::Completed {
            Ok(())
        } else {
            Err(MacMetalVideoProcessError::CommandBufferFailed(status))
        }
    }

    pub fn is_complete(&self) -> bool {
        matches!(
            self.command_buffer.status(),
            metal::MTLCommandBufferStatus::Completed | metal::MTLCommandBufferStatus::Error
        )
    }
}

impl Drop for MacMetalPresentationSubmission {
    fn drop(&mut self) {
        if self.permit.is_some() {
            autoreleasepool(|_| self.command_buffer.wait_until_completed());
            self.input.take();
            self.drawable.take();
            self.permit.take();
        }
    }
}

impl Drop for MacMetalInFlightPermit {
    fn drop(&mut self) {
        if self.submitted {
            self.frames_retired.fetch_add(1, Ordering::Release);
        }
        self.frames_in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

fn validate_output_dimensions(width: u32, height: u32) -> Result<(), MacMetalVideoProcessError> {
    let bytes = usize::try_from(width)
        .ok()
        .and_then(|width| width.checked_mul(height as usize))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(MacMetalVideoProcessError::InvalidOutputDimensions)?;
    if width == 0 || height == 0 || bytes > MAX_OUTPUT_BYTES {
        return Err(MacMetalVideoProcessError::InvalidOutputDimensions);
    }
    Ok(())
}

fn validate_imported_nv12(
    input: &ImportedMetalFrame,
) -> Result<(u32, u32), MacMetalVideoProcessError> {
    let planes = input.planes();
    if planes.len() != 2
        || planes[0].pixel_format() != ImportedMetalPixelFormat::R8Unorm
        || planes[1].pixel_format() != ImportedMetalPixelFormat::Rg8Unorm
    {
        return Err(MacMetalVideoProcessError::UnexpectedTextureFormat);
    }
    let width = u32::try_from(planes[0].width())
        .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
    let height = u32::try_from(planes[0].height())
        .map_err(|_| MacMetalVideoProcessError::InvalidOutputDimensions)?;
    if width == 0
        || height == 0
        || planes[1].width() < (width as usize).div_ceil(2)
        || planes[1].height() < (height as usize).div_ceil(2)
    {
        return Err(MacMetalVideoProcessError::InputDimensionsMismatch);
    }
    Ok((width, height))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalDiagnosticReport {
    pub width: u32,
    pub height: u32,
    pub compute_dispatches: u64,
    pub cpu_readback_bytes: usize,
    pub black_pixel_bgra: [u8; 4],
    pub white_pixel_bgra: [u8; 4],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacMetalResizeDiagnosticReport {
    pub input_width: u32,
    pub input_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub cpu_readback_bytes: usize,
    pub top_bar: [u8; 4],
    pub fitted_black: [u8; 4],
    pub fitted_white: [u8; 4],
    pub bottom_bar: [u8; 4],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MacMetalVideoProcessError {
    NoMetalDevice,
    ShaderCompile(String),
    ShaderFunction(String),
    PipelineCreation(String),
    InvalidOutputDimensions,
    InputBufferSizeMismatch,
    UnexpectedTextureFormat,
    InputDimensionsMismatch,
    DeviceMismatch,
    TextureUsageMismatch,
    FrameInFlightLimitReached,
    ReadbackRequiresSharedTexture,
    CommandBufferFailed(metal::MTLCommandBufferStatus),
    DiagnosticPixelMismatch {
        black: [u8; 4],
        white: [u8; 4],
    },
    ResizeDiagnosticPixelMismatch {
        top_bar: [u8; 4],
        fitted_black: [u8; 4],
        fitted_white: [u8; 4],
        bottom_bar: [u8; 4],
    },
}

impl fmt::Display for MacMetalVideoProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoMetalDevice => formatter.write_str("Metal has no system default device"),
            Self::ShaderCompile(error) => {
                write!(formatter, "Metal shader compilation failed: {error}")
            }
            Self::ShaderFunction(error) => {
                write!(formatter, "Metal shader function is unavailable: {error}")
            }
            Self::PipelineCreation(error) => {
                write!(formatter, "Metal compute pipeline creation failed: {error}")
            }
            Self::InvalidOutputDimensions => formatter.write_str(
                "Metal output dimensions are empty or exceed the bounded allocation size",
            ),
            Self::InputBufferSizeMismatch => formatter
                .write_str("synthetic Metal input byte length does not match its texture layout"),
            Self::UnexpectedTextureFormat => formatter.write_str(
                "NV12 conversion requires R8 luma, RG8 chroma and BGRA8 output textures",
            ),
            Self::InputDimensionsMismatch => {
                formatter.write_str("NV12 plane or output dimensions do not match")
            }
            Self::DeviceMismatch => formatter.write_str(
                "NV12 input and output textures must belong to the processor's Metal device",
            ),
            Self::TextureUsageMismatch => formatter.write_str(
                "Metal input textures need ShaderRead and output texture needs ShaderWrite usage",
            ),
            Self::FrameInFlightLimitReached => formatter.write_str(
                "Metal frame processing is backpressured because the in-flight frame limit is full",
            ),
            Self::ReadbackRequiresSharedTexture => formatter.write_str(
                "CPU readback is available only for diagnostic shared-storage output textures",
            ),
            Self::CommandBufferFailed(status) => write!(
                formatter,
                "Metal compute command buffer ended with status {status:?}"
            ),
            Self::DiagnosticPixelMismatch { black, white } => write!(
                formatter,
                "NV12 diagnostic output mismatch: black={black:?}, white={white:?}"
            ),
            Self::ResizeDiagnosticPixelMismatch {
                top_bar,
                fitted_black,
                fitted_white,
                bottom_bar,
            } => write!(
                formatter,
                "NV12 resize diagnostic mismatch: bars={top_bar:?}/{bottom_bar:?}, content={fitted_black:?}/{fitted_white:?}"
            ),
        }
    }
}

impl std::error::Error for MacMetalVideoProcessError {}
