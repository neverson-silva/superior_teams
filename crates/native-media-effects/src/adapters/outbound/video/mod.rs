//! Video segmentation and compositing outbound adapters.

pub mod cpu_compositor;
pub mod cpu_segmentation;
pub mod neural_segmentation;
#[cfg(all(target_os = "linux", feature = "linux-openvino"))]
pub mod openvino_segmentation;
pub mod wgpu_compositor;
#[cfg(all(target_os = "linux", feature = "linux-wgpu-inference"))]
pub mod wgpu_segmentation;

#[cfg(debug_assertions)]
pub(crate) mod diagnostics;
#[cfg(debug_assertions)]
mod inspection;

#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    feature = "linux-cuda-matting"
))]
pub mod cuda_matting;
