mod cosmic_text_system;
#[cfg(feature = "dev-profiling")]
mod gpu_trace_output;
mod wgpu_atlas;
mod wgpu_context;
mod wgpu_renderer;

// Keep the shipped renderer on the GPUI-pinned wgpu. The optional profiling
// build compiles this renderer against wgpu 30, the version supported by
// wgpu-profiler 0.28.
#[cfg(feature = "dev-profiling")]
pub extern crate wgpu30 as wgpu;
#[cfg(not(feature = "dev-profiling"))]
pub extern crate wgpu31 as wgpu;

pub use cosmic_text_system::*;
pub use wgpu_atlas::*;
pub use wgpu_context::*;
#[cfg(all(
    not(target_family = "wasm"),
    any(test, feature = "bench-support", feature = "test-support")
))]
pub use wgpu_renderer::WgpuHeadlessRenderer;
pub use wgpu_renderer::{GpuContext, WgpuRenderer, WgpuSurfaceConfig};
