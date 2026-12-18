//! WGPU ONNX inference adapter for Linux segmentation.
//!
//! The ONNX graph and preprocessing are shared with the CPU segmenter. The GPU
//! session, compiled execution plan, and model weights are retained across
//! frames; only the live input tensor changes on the hot path.

use rustc_hash::FxHashMap;
use superiorteams_media_core::frame::VideoFrame;
use yscv_kernels::GpuBackend;
use yscv_onnx::{
    CompiledGpuPlan, GpuWeightCache, OnnxModel, compile_gpu_plan, load_onnx_model,
    plan_gpu_execution, run_compiled_gpu, run_onnx_model_gpu_cached,
};
use yscv_tensor::Tensor;

use crate::adapters::outbound::video::neural_segmentation::{
    FrameInputPreprocessor, SelfieModelVariant, calibrated_mask,
};
use crate::application::ports::outbound::{PersonSegmentationPort, SegmentationMask};
use crate::domain::compute::{HardwareBackend, QualityProfile};
use crate::domain::errors::EffectsError;

const VARIANT: SelfieModelVariant = SelfieModelVariant::Landscape;

/// Reusable WGPU execution session for the embedded landscape segmentation
/// model. Construction includes a real warm-up inference and plan compilation.
pub struct WgpuOnnxSegmenter {
    _model: OnnxModel,
    compiled: CompiledGpuPlan,
    gpu: GpuBackend,
    output_name: String,
    preprocessor: FrameInputPreprocessor,
    inferences_completed: u64,
}

impl WgpuOnnxSegmenter {
    pub fn try_new() -> Result<Self, EffectsError> {
        Self::initialize().map_err(|error| match error {
            EffectsError::BackendUnavailable(_) => error,
            _ => EffectsError::BackendInitializationFailed(error.to_string()),
        })
    }

    fn initialize() -> Result<Self, EffectsError> {
        let model = load_onnx_model(VARIANT.model_bytes()).map_err(|e| {
            EffectsError::ModelIncompatible(format!("WGPU ONNX model load failed: {e}"))
        })?;
        let input_name = model.inputs.first().cloned().ok_or_else(|| {
            EffectsError::ModelIncompatible("segmentation model has no input tensor".to_owned())
        })?;
        let output_name = model.outputs.first().cloned().ok_or_else(|| {
            EffectsError::ModelIncompatible("segmentation model has no output tensor".to_owned())
        })?;

        let gpu = GpuBackend::new().map_err(|e| {
            EffectsError::BackendUnavailable(format!("WGPU inference device unavailable: {e}"))
        })?;
        let adapter_name = gpu.adapter_name().to_ascii_lowercase();
        if ["llvmpipe", "lavapipe", "swiftshader", "software rasterizer"]
            .iter()
            .any(|marker| adapter_name.contains(marker))
        {
            return Err(EffectsError::BackendUnavailable(format!(
                "WGPU selected a software adapter ({})",
                gpu.adapter_name()
            )));
        }

        let (width, height) = VARIANT.dims();
        let input = Tensor::from_vec(vec![1, 3, height, width], vec![0.5; width * height * 3])
            .map_err(|e| {
                EffectsError::ModelIncompatible(format!("WGPU input tensor creation failed: {e}"))
            })?;
        let plan = plan_gpu_execution(&model);
        let mut weight_cache = GpuWeightCache::new();
        let mut warmup_inputs = rustc_hash::FxHashMap::default();
        warmup_inputs.insert(input_name.clone(), input.clone());
        let warmup =
            run_onnx_model_gpu_cached(&gpu, &model, warmup_inputs, &mut weight_cache, Some(&plan))
                .map_err(|e| {
                    EffectsError::BackendInitializationFailed(format!(
                        "WGPU segmentation warm-up failed: {e}"
                    ))
                })?;
        validate_output(&warmup, &output_name, width * height)?;
        if gpu.take_dispatch_count() == 0 {
            return Err(EffectsError::BackendUnavailable(
                "WGPU ONNX runtime produced a CPU-only warm-up; no GPU inference nodes were dispatched"
                    .to_owned(),
            ));
        }

        let compiled =
            compile_gpu_plan(&gpu, &model, &plan, &mut weight_cache, &input_name, &input).map_err(
                |e| {
                    EffectsError::BackendInitializationFailed(format!(
                        "WGPU segmentation plan compilation failed: {e}"
                    ))
                },
            )?;
        if compiled.ops_count() == 0 {
            return Err(EffectsError::BackendUnavailable(
                "WGPU ONNX graph compiled without GPU compute operations".to_owned(),
            ));
        }
        let compiled_warmup = run_compiled_gpu(&gpu, &compiled, input.data()).map_err(|e| {
            EffectsError::BackendInitializationFailed(format!(
                "WGPU compiled plan warm-up failed: {e}"
            ))
        })?;
        validate_output(&compiled_warmup, &output_name, width * height)?;

        Ok(Self {
            _model: model,
            compiled,
            gpu,
            output_name,
            preprocessor: FrameInputPreprocessor::new(),
            inferences_completed: 0,
        })
    }

    pub fn adapter_name(&self) -> &str {
        self.gpu.adapter_name()
    }

    pub fn inferences_completed(&self) -> u64 {
        self.inferences_completed
    }

    fn infer(&self, data: &[f32]) -> Result<Vec<f32>, EffectsError> {
        let outputs = run_compiled_gpu(&self.gpu, &self.compiled, data).map_err(|e| {
            EffectsError::DeviceLost(format!("WGPU segmentation inference failed: {e}"))
        })?;
        validate_output(
            &outputs,
            &self.output_name,
            VARIANT.dims().0 * VARIANT.dims().1,
        )?;
        outputs
            .get(&self.output_name)
            .map(|tensor| tensor.data().to_vec())
            .ok_or_else(|| {
                EffectsError::InferenceFailed("WGPU output tensor disappeared".to_owned())
            })
    }
}

fn validate_output(
    outputs: &FxHashMap<String, Tensor>,
    output_name: &str,
    expected_elements: usize,
) -> Result<(), EffectsError> {
    let output = outputs.get(output_name).ok_or_else(|| {
        EffectsError::ModelIncompatible(format!(
            "WGPU inference omitted segmentation output {output_name:?}"
        ))
    })?;
    if output.data().len() != expected_elements
        || output.data().iter().any(|value| !value.is_finite())
    {
        return Err(EffectsError::ModelIncompatible(format!(
            "WGPU segmentation output has {} values; expected {expected_elements} finite values",
            output.data().len()
        )));
    }
    Ok(())
}

impl PersonSegmentationPort for WgpuOnnxSegmenter {
    fn backend(&self) -> HardwareBackend {
        HardwareBackend::Wgpu
    }

    fn set_quality(&mut self, _quality: QualityProfile) {}

    fn segment(&mut self, frame: &VideoFrame) -> Result<SegmentationMask, EffectsError> {
        let metadata = frame.metadata();
        let Some(bytes) = frame.cpu_bytes() else {
            return Err(EffectsError::UnsupportedFormat(
                "WGPU segmenter requires CPU-accessible frame bytes".to_owned(),
            ));
        };
        let (width, height) = VARIANT.dims();
        self.preprocessor
            .prepare_input_nchw(bytes, &metadata.format, width, height)?;
        let input = self.preprocessor.input().to_vec();
        let output = self.infer(&input)?;
        self.inferences_completed += 1;
        calibrated_mask(&output, width, height, metadata.timestamp_ns)
    }

    fn reset(&mut self) {}
}
