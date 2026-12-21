//! PP-MattingV2 through ONNX Runtime's CUDA execution provider.
use std::{
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, Instant},
};

use ort::{ep, session::Session, value::TensorRef};
use superiorteams_media_core::frame::VideoFrame;

use super::neural_segmentation::{FrameInputPreprocessor, calibrated_mask};
use crate::{
    application::ports::outbound::{PersonSegmentationPort, SegmentationMask},
    domain::{compute::HardwareBackend, errors::EffectsError},
};

// Multiples of 32 required by PP-MattingV2. This size kept both shoulders
// opaque in the office replay and left time for Vulkan composition on MX450.
const WIDTH: usize = 384;
const HEIGHT: usize = 224;
const INPUT_SHAPE: [usize; 4] = [1, 3, HEIGHT, WIDTH];
const WARM_INFERENCE_BUDGET: Duration = Duration::from_millis(25);

pub struct CudaPortraitMatting {
    session: Session,
    preprocessor: FrameInputPreprocessor,
    signed_rgb: Vec<f32>,
}

impl CudaPortraitMatting {
    pub fn try_new() -> Result<Self, EffectsError> {
        let model = std::env::var_os("SUPERIOR_PP_MATTING_MODEL")
            .map(PathBuf::from)
            .filter(|path| path.is_file())
            .ok_or_else(|| {
                EffectsError::BackendUnavailable(
                    "set SUPERIOR_PP_MATTING_MODEL to the PP-MattingV2 ONNX file".into(),
                )
            })?;
        let runtime = std::env::var_os("ORT_DYLIB_PATH")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() && path.is_file())
            .ok_or_else(|| {
                EffectsError::BackendUnavailable(
                    "set ORT_DYLIB_PATH to a CUDA-enabled ONNX Runtime library".into(),
                )
            })?;
        static RUNTIME: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
        let env = RUNTIME
            .get_or_init(|| {
                ort::init_from(&runtime)
                    .map_err(|err| err.to_string())?
                    .with_name("Superior PP-MattingV2")
                    .with_telemetry(false)
                    .build()
                    .map_err(|err| err.to_string())
            })
            .as_ref()
            .map_err(|err| EffectsError::BackendInitializationFailed(err.clone()))?;

        let cuda = ep::CUDA::default()
            .with_conv_algorithm_search(ep::cuda::ConvAlgorithmSearch::Heuristic)
            .with_tf32(false)
            .build()
            .error_on_failure();
        let mut session = Session::builder(env)
            .and_then(|builder| {
                builder
                    .with_execution_providers([cuda])
                    .map_err(ort::Error::from)
            })
            .and_then(|builder| {
                builder
                    .with_config_entry("session.disable_cpu_ep_fallback", "1")
                    .map_err(ort::Error::from)
            })
            .and_then(|builder| builder.with_intra_threads(1).map_err(ort::Error::from))
            .and_then(|builder| {
                builder
                    .with_dimension_override("batch", 1)
                    .map_err(ort::Error::from)
            })
            .and_then(|builder| {
                builder
                    .with_dimension_override("height", HEIGHT as i64)
                    .map_err(ort::Error::from)
            })
            .and_then(|builder| {
                builder
                    .with_dimension_override("width", WIDTH as i64)
                    .map_err(ort::Error::from)
            })
            .and_then(|mut builder| builder.commit_from_file(model))
            .map_err(|err| EffectsError::BackendInitializationFailed(err.to_string()))?;

        let signed_rgb = vec![0.0; 3 * HEIGHT * WIDTH];
        // Warm the actual, strict CUDA graph before publishing it as active.
        infer(&mut session, &signed_rgb, 0)?;
        let mut warm = [Duration::ZERO; 5];
        for elapsed in &mut warm {
            let start = Instant::now();
            infer(&mut session, &signed_rgb, 0)?;
            *elapsed = start.elapsed();
        }
        warm.sort_unstable();
        if warm[2] > WARM_INFERENCE_BUDGET {
            return Err(EffectsError::BackendUnavailable(format!(
                "PP-MattingV2 CUDA warm median {:?} exceeds {:?}",
                warm[2], WARM_INFERENCE_BUDGET,
            )));
        }
        tracing::info!(
            backend = "CUDA",
            model = "PP-MattingV2",
            width = WIDTH,
            height = HEIGHT,
            warm_inference_us = warm[2].as_micros() as u64,
            "Activated portrait matting with CPU operator fallback disabled"
        );
        Ok(Self {
            session,
            preprocessor: FrameInputPreprocessor::new(),
            signed_rgb,
        })
    }
}

impl PersonSegmentationPort for CudaPortraitMatting {
    fn backend(&self) -> HardwareBackend {
        HardwareBackend::Cuda
    }

    fn segment(&mut self, frame: &VideoFrame) -> Result<SegmentationMask, EffectsError> {
        let meta = frame.metadata();
        let bytes = frame.cpu_bytes().ok_or_else(|| {
            EffectsError::UnsupportedFormat(
                "PP-MattingV2 requires a CPU-readable camera frame".into(),
            )
        })?;
        #[cfg(debug_assertions)]
        let preprocess_started = Instant::now();
        self.preprocessor
            .prepare_input_nchw(bytes, &meta.format, WIDTH, HEIGHT)?;
        for (dst, &src) in self.signed_rgb.iter_mut().zip(self.preprocessor.input()) {
            *dst = src * 2.0 - 1.0;
        }
        #[cfg(debug_assertions)]
        {
            super::diagnostics::capture_preprocessed(
                meta.sequence,
                "02-preprocessed-signed",
                &self.signed_rgb,
                WIDTH,
                HEIGHT,
                -1.0,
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
                "onnxruntime:CUDA",
            );
            super::diagnostics::record_metric(
                meta.sequence,
                "input_tensor_bytes",
                INPUT_SHAPE.iter().product::<usize>() * std::mem::size_of::<f32>(),
            );
            super::diagnostics::record_metric(
                meta.sequence,
                "output_tensor_bytes",
                WIDTH * HEIGHT * std::mem::size_of::<f32>(),
            );
        }
        #[cfg(debug_assertions)]
        let inference_started = Instant::now();
        let output = infer(&mut self.session, &self.signed_rgb, meta.timestamp_ns);
        #[cfg(debug_assertions)]
        super::diagnostics::record_timing(
            meta.sequence,
            "inference_cuda_pp_matting_v2",
            inference_started.elapsed().as_micros() as u64,
        );
        output
    }

    fn reset(&mut self) {}
}

fn infer(
    session: &mut Session,
    rgb: &[f32],
    timestamp_ns: u64,
) -> Result<SegmentationMask, EffectsError> {
    let error = |err: ort::Error| EffectsError::InferenceFailed(err.to_string());
    let input = TensorRef::from_array_view((INPUT_SHAPE, rgb)).map_err(error)?;
    let outputs = session.run(ort::inputs![input]).map_err(error)?;
    let alpha = outputs
        .get("alpha")
        .or_else(|| (outputs.len() == 1).then(|| &outputs[0]))
        .ok_or_else(|| EffectsError::ModelIncompatible("missing PP-MattingV2 alpha".into()))?;
    let (shape, values) = alpha.try_extract_tensor::<f32>().map_err(error)?;
    if &**shape != [1, 1, HEIGHT as i64, WIDTH as i64] {
        return Err(EffectsError::ModelIncompatible(format!(
            "unexpected PP-MattingV2 alpha shape {shape:?}"
        )));
    }
    let mut mask = calibrated_mask(values, WIDTH, HEIGHT, timestamp_ns)?;
    mask.is_alpha_matte = true;
    Ok(mask)
}
