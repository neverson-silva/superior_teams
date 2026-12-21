//! Development-only GPU readback helpers for explicit diagnostics.
use image::{GrayImage, RgbaImage};
use std::path::Path;

pub(super) fn capture(
    dir: &Path,
    original: &[u8],
    mask: &[u8],
    background: &[u8],
    w: u32,
    h: u32,
) -> image::ImageResult<()> {
    let mut foreground = RgbaImage::new(w, h);
    let mut overlay = foreground.clone();
    for (((fg, tint), src), &alpha) in foreground
        .pixels_mut()
        .zip(overlay.pixels_mut())
        .zip(original.chunks_exact(4))
        .zip(mask)
    {
        for c in 0..3 {
            fg[c] = (src[c] as u16 * alpha as u16 / 255) as u8;
            tint[c] = ((src[c] as u32 * (510 - alpha as u32) + [0, 255, 128][c] * alpha as u32)
                / 510) as u8;
        }
        fg[3] = 255;
        tint[3] = 255;
    }
    foreground.save(dir.join("foreground.png"))?;
    overlay.save(dir.join("overlay.png"))?;
    image::save_buffer(
        dir.join("background.png"),
        background,
        w,
        h,
        image::ColorType::Rgba8,
    )?;
    GrayImage::from_raw(w, h, mask.to_vec())
        .unwrap()
        .save(dir.join("refined.png"))
}

pub(super) fn read_floats(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    src: &wgpu::Buffer,
) -> Result<Vec<u8>, String> {
    Ok(read_float_values(device, queue, src)?
        .into_iter()
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect())
}

pub(super) fn read_float_values(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    src: &wgpu::Buffer,
) -> Result<Vec<f32>, String> {
    let dst = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("blur inspection"),
        size: src.size(),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(src, 0, &dst, 0, src.size());
    queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    dst.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    rx.recv()
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let data = dst
        .slice(..)
        .get_mapped_range()
        .map_err(|e| e.to_string())?;
    Ok(data
        .chunks_exact(4)
        .map(|v| f32::from_ne_bytes(v.try_into().unwrap()))
        .collect())
}
