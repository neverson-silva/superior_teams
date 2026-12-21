//! Linux execution plan specialized for the bundled square Selfie graph.
//! yscv loads weights and folds activations. Shape-only nodes are constant
//! for this graph. All data-dependent operations run on the selected GPU.
use super::neural_segmentation::{FrameInputPreprocessor, SelfieModelVariant, calibrated_mask};
use crate::application::ports::outbound::{PersonSegmentationPort, SegmentationMask};
use crate::domain::{compute::HardwareBackend, errors::EffectsError};
use std::collections::HashMap;
use superiorteams_media_core::frame::VideoFrame;
use wgpu::util::DeviceExt;
use yscv_onnx::{Attr, OnnxAttribute, load_onnx_model};

const SIDE: usize = 256;
const PIXELS: usize = SIDE * SIDE;

pub struct WgpuOnnxSegmenter {
    adapter: String,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    layers: Vec<(wgpu::BindGroup, u32)>,
    input: wgpu::Buffer,
    output: wgpu::Buffer,
    staging: wgpu::Buffer,
    preprocessor: FrameInputPreprocessor,
    inferences_completed: u64,
}
fn incompatible() -> EffectsError {
    EffectsError::ModelIncompatible("unexpected square Selfie ONNX graph".into())
}
impl WgpuOnnxSegmenter {
    pub fn try_new() -> Result<Self, EffectsError> {
        Self::try_new_with_selector(super::wgpu_compositor::WgpuAdapterSelector::Auto)
    }

    pub fn try_new_with_selector(
        selector: super::wgpu_compositor::WgpuAdapterSelector,
    ) -> Result<Self, EffectsError> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        #[cfg(target_os = "linux")]
        {
            descriptor.backends = wgpu::Backends::VULKAN;
        }
        let instance = wgpu::Instance::new(descriptor);
        let adapter = super::wgpu_compositor::request_adapter_with_selector(&instance, selector)
            .filter(|a| {
                matches!(
                    a.get_info().device_type,
                    wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu
                )
            })
            .ok_or_else(|| EffectsError::BackendUnavailable("no matching hardware GPU".into()))?;
        let (device, queue) = super::wgpu_compositor::request_device_blocking(&adapter)
            .map_err(|e| EffectsError::BackendInitializationFailed(e.to_string()))?;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Selfie"),
            source: wgpu::ShaderSource::Wgsl(include_str!("selfie.wgsl").into()),
        });
        if pollster::block_on(scope.pop()).is_some() {
            return Err(EffectsError::BackendInitializationFailed(format!(
                "{:?}",
                pollster::block_on(module.get_compilation_info())
            )));
        }
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Selfie"),
            layout: None,
            module: &module,
            entry_point: Some("infer"),
            compilation_options: Default::default(),
            cache: None,
        });
        let model = load_onnx_model(SelfieModelVariant::Square.model_bytes())
            .map_err(|_| incompatible())?;
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as U;
        let input = buffer((PIXELS * 12) as u64, U::STORAGE | U::COPY_DST);
        let staging = buffer((PIXELS * 4) as u64, U::MAP_READ | U::COPY_DST);
        let mut tensors =
            HashMap::from([(model.inputs[0].as_str(), (input.clone(), SIDE as u32, 3u32))]);
        let mut layers = Vec::new();
        let layout = pipeline.get_bind_group_layout(0);
        for node in &model.nodes {
            let op = match node.op_type.as_str() {
                "Conv" => 0,
                "Conv_Relu" => 1,
                "Conv_HardSwish" => 2,
                "ReduceMean" => 3,
                "Sigmoid" => 4,
                "Mul" => 5,
                "Add" => 6,
                // The three Shape/Slice/Concat subgraphs only specify 2x upsampling.
                "Shape" | "Slice" | "Concat" => continue,
                "Resize" => 7,
                "DepthToSpace" => 8,
                _ => return Err(incompatible()),
            };
            let (a, side, channels) = tensors
                .get(node.inputs[0].as_str())
                .ok_or_else(incompatible)?;
            let (mut out_side, mut out_channels) = (*side, *channels);
            let (mut n, mut kernel, mut stride, mut pad) = (0, 0, 1, 0);
            let mut b = a.clone();
            let mut bias = a.clone();
            match op {
                0..=2 => {
                    let weights = model
                        .initializers
                        .get(&node.inputs[1])
                        .ok_or_else(incompatible)?;
                    let &[oc, ic, k, kw] = weights.shape() else {
                        return Err(incompatible());
                    };
                    let attr = |key| match node.attributes.get(&key) {
                        Some(OnnxAttribute::Ints(v)) => Ok(v[0] as u32),
                        _ => Err(incompatible()),
                    };
                    stride = attr(Attr::Strides)?;
                    pad = attr(Attr::Pads)?;
                    n = ic as u32;
                    kernel = k as u32;
                    out_channels = oc as u32;
                    if k != kw
                        || !(n == *channels || (n == 1 && out_channels == *channels && k > 1))
                        || !matches!(stride, 1 | 2)
                    {
                        return Err(incompatible());
                    }
                    out_side /= stride;
                    let upload = |data: &[f32]| {
                        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: None,
                            contents: bytemuck::cast_slice(data),
                            usage: U::STORAGE,
                        })
                    };
                    b = upload(weights.data());
                    bias = upload(
                        model
                            .initializers
                            .get(&node.inputs[2])
                            .ok_or_else(incompatible)?
                            .data(),
                    );
                }
                3 => out_side = 1,
                5 | 6 => {
                    let (other, s, c) = tensors
                        .get(node.inputs[1].as_str())
                        .ok_or_else(incompatible)?;
                    if c != channels || *s != if op == 5 { 1 } else { *side } {
                        return Err(incompatible());
                    }
                    b = other.clone();
                }
                7 => out_side *= 2,
                8 if *channels == 4 => {
                    out_side *= 2;
                    out_channels = 1;
                }
                8 => return Err(incompatible()),
                _ => {}
            }
            let count = out_side * out_side * out_channels;
            let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&[
                    op, *side, out_side, count, n, kernel, stride, pad,
                ]),
                usage: U::UNIFORM,
            });
            let dst = buffer(count as u64 * 4, U::STORAGE | U::COPY_SRC);
            let entries = [&params, a, &b, &bias, &dst]
                .into_iter()
                .enumerate()
                .map(|(binding, buf)| wgpu::BindGroupEntry {
                    binding: binding as u32,
                    resource: buf.as_entire_binding(),
                })
                .collect::<Vec<_>>();
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(&node.op_type),
                layout: &layout,
                entries: &entries,
            });
            layers.push((group, count.div_ceil(128)));
            tensors.insert(&node.outputs[0], (dst, out_side, out_channels));
        }
        let (output, side, channels) = tensors
            .remove(model.outputs[0].as_str())
            .ok_or_else(incompatible)?;
        if side != SIDE as u32 || channels != 1 {
            return Err(incompatible());
        }
        let session = Self {
            adapter: adapter.get_info().name,
            device,
            queue,
            pipeline,
            layers,
            input,
            output,
            staging,
            preprocessor: FrameInputPreprocessor::new(),
            inferences_completed: 0,
        };
        session.infer(&vec![0.5; PIXELS * 3], 0)?;
        Ok(session)
    }
    pub fn adapter_name(&self) -> &str {
        &self.adapter
    }
    pub fn inferences_completed(&self) -> u64 {
        self.inferences_completed
    }
    fn infer(&self, input: &[f32], timestamp: u64) -> Result<SegmentationMask, EffectsError> {
        #[cfg(debug_assertions)]
        if crate::blur_trace() {
            eprintln!(
                "blur inference_gpu={} dispatches={} upload_bytes={} readback_bytes={}",
                self.adapter,
                self.layers.len(),
                self.input.size(),
                self.staging.size()
            );
        }
        self.queue
            .write_buffer(&self.input, 0, bytemuck::cast_slice(input));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            for (group, count) in &self.layers {
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(*count, 1, 1);
            }
        }
        encoder.copy_buffer_to_buffer(&self.output, 0, &self.staging, 0, self.output.size());
        self.queue.submit([encoder.finish()]);
        let slice = self.staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| EffectsError::DeviceLost(e.to_string()))?;
        rx.recv()
            .map_err(|e| EffectsError::DeviceLost(e.to_string()))?
            .map_err(|e| EffectsError::DeviceLost(e.to_string()))?;
        let result = {
            let data = slice
                .get_mapped_range()
                .map_err(|e| EffectsError::DeviceLost(e.to_string()))?;
            calibrated_mask(bytemuck::cast_slice(&data), SIDE, SIDE, timestamp)
        };
        self.staging.unmap();
        result
    }
}
impl PersonSegmentationPort for WgpuOnnxSegmenter {
    fn backend(&self) -> HardwareBackend {
        HardwareBackend::Wgpu
    }
    fn segment(&mut self, frame: &VideoFrame) -> Result<SegmentationMask, EffectsError> {
        let meta = frame.metadata();
        #[cfg(debug_assertions)]
        let preprocess_started = std::time::Instant::now();
        self.preprocessor.prepare_input_nchw(
            frame.cpu_bytes().ok_or_else(|| {
                EffectsError::UnsupportedFormat("GPU inference requires mapped pixels".into())
            })?,
            &frame.metadata().format,
            SIDE,
            SIDE,
        )?;
        #[cfg(debug_assertions)]
        {
            super::diagnostics::capture_preprocessed(
                meta.sequence,
                "02-preprocessed",
                self.preprocessor.input(),
                SIDE,
                SIDE,
                0.0,
                1.0,
            );
            super::diagnostics::record_timing(
                meta.sequence,
                "preprocessing",
                preprocess_started.elapsed().as_micros() as u64,
            );
            super::diagnostics::record_metric(
                meta.sequence,
                "execution_provider",
                format!("wgpu:{}", self.adapter),
            );
            super::diagnostics::record_metric(
                meta.sequence,
                "gpu_upload_bytes",
                self.preprocessor.input().len() * std::mem::size_of::<f32>(),
            );
            super::diagnostics::record_metric(
                meta.sequence,
                "gpu_readback_bytes",
                SIDE * SIDE * std::mem::size_of::<f32>(),
            );
        }
        #[cfg(debug_assertions)]
        let inference_started = std::time::Instant::now();
        let result = self.infer(self.preprocessor.input(), meta.timestamp_ns)?;
        #[cfg(debug_assertions)]
        super::diagnostics::record_timing(
            meta.sequence,
            "inference_wgpu_including_readback",
            inference_started.elapsed().as_micros() as u64,
        );
        self.inferences_completed += 1;
        Ok(result)
    }
    fn reset(&mut self) {}
}
