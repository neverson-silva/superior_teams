//! Runtime-loaded OpenVINO inference adapter for Linux NPU devices.
//!
//! The build does not link an OpenVINO SDK. The optional runtime-linking crate
//! loads the system runtime only when a Linux effect pipeline is constructed;
//! hosts without a usable NPU simply continue to the next segmenter backend.

use std::sync::OnceLock;
use std::{panic::AssertUnwindSafe, panic::catch_unwind};

use openvino::{Core, DeviceType, Tensor};
use superiorteams_media_core::frame::VideoFrame;

use crate::adapters::outbound::video::neural_segmentation::{
    FrameInputPreprocessor, SelfieModelVariant, calibrated_mask,
};
use crate::application::ports::outbound::{PersonSegmentationPort, SegmentationMask};
use crate::domain::compute::{HardwareBackend, QualityProfile};
use crate::domain::errors::EffectsError;

const VARIANT: SelfieModelVariant = SelfieModelVariant::Square;

/// OpenVINO-backed segmentation session pinned to the Intel NPU plugin.
pub struct OpenVinoNpuSegmenter {
    request: openvino::InferRequest,
    input: Tensor,
    output: Tensor,
    _compiled_model: openvino::CompiledModel,
    _core: Core,
    preprocessor: FrameInputPreprocessor,
    inferences_completed: u64,
}

impl OpenVinoNpuSegmenter {
    /// Detects whether the installed runtime exposes an NPU device. This is a
    /// hardware/runtime candidate check only; model compilation and warm-up are
    /// still required before the segmenter can be active.
    pub fn runtime_exposes_npu() -> bool {
        static AVAILABLE: OnceLock<bool> = OnceLock::new();
        *AVAILABLE.get_or_init(|| {
            catch_unwind(AssertUnwindSafe(|| {
                Core::new().is_ok_and(|core| {
                    core.available_devices().is_ok_and(|devices| {
                        devices.iter().any(|device| {
                            let name = device.as_ref();
                            name == "NPU" || name.starts_with("NPU.")
                        })
                    })
                })
            }))
            .unwrap_or(false)
        })
    }

    /// Initializes and warms up the NPU session. Success means the runtime,
    /// NPU plugin, embedded ONNX model, input/output tensors, and inference all
    /// worked; device-node presence alone never selects this backend.
    pub fn try_new() -> Result<Self, EffectsError> {
        let mut core = Core::new().map_err(|e| {
            EffectsError::BackendUnavailable(format!("OpenVINO runtime unavailable: {e}"))
        })?;
        let devices = core.available_devices().map_err(|e| {
            EffectsError::BackendUnavailable(format!("OpenVINO device query failed: {e}"))
        })?;
        if !devices.iter().any(|device| {
            let name = device.as_ref();
            name == "NPU" || name.starts_with("NPU.")
        }) {
            return Err(EffectsError::BackendUnavailable(
                "OpenVINO loaded but did not expose an NPU device".to_owned(),
            ));
        }

        let model = core
            .read_model_from_buffer(VARIANT.model_bytes(), None)
            .map_err(|e| {
                EffectsError::ModelIncompatible(format!(
                    "OpenVINO could not load the embedded segmentation model: {e}"
                ))
            })?;
        let compiled_model = core.compile_model(&model, DeviceType::NPU).map_err(|e| {
            EffectsError::BackendInitializationFailed(format!(
                "OpenVINO could not compile segmentation on the NPU: {e}"
            ))
        })?;
        let request = compiled_model.create_infer_request().map_err(|e| {
            EffectsError::BackendInitializationFailed(format!(
                "OpenVINO could not create the NPU inference request: {e}"
            ))
        })?;
        let input = request.get_input_tensor().map_err(|e| {
            EffectsError::BackendInitializationFailed(format!(
                "OpenVINO could not access the NPU input tensor: {e}"
            ))
        })?;
        let output = request.get_output_tensor().map_err(|e| {
            EffectsError::BackendInitializationFailed(format!(
                "OpenVINO could not access the NPU output tensor: {e}"
            ))
        })?;

        let (width, height) = VARIANT.dims();
        let expected_input_len = width * height * 3;
        let expected_output_len = width * height;
        if input
            .get_data::<f32>()
            .map_err(|e| {
                EffectsError::BackendInitializationFailed(format!(
                    "OpenVINO NPU input tensor is not f32: {e}"
                ))
            })?
            .len()
            != expected_input_len
            || output
                .get_data::<f32>()
                .map_err(|e| {
                    EffectsError::BackendInitializationFailed(format!(
                        "OpenVINO NPU output tensor is not f32: {e}"
                    ))
                })?
                .len()
                != expected_output_len
        {
            return Err(EffectsError::ModelIncompatible(
                "OpenVINO NPU model tensor dimensions do not match the embedded square model"
                    .to_owned(),
            ));
        }

        let mut segmenter = Self {
            request,
            input,
            output,
            _compiled_model: compiled_model,
            _core: core,
            preprocessor: FrameInputPreprocessor::new(),
            inferences_completed: 0,
        };

        // Force plugin compilation and validate actual device inference before
        // reporting this adapter as usable to the backend selector.
        segmenter
            .input
            .get_data_mut::<f32>()
            .map_err(|e| {
                EffectsError::BackendInitializationFailed(format!(
                    "OpenVINO NPU input tensor is not writable: {e}"
                ))
            })?
            .fill(0.5);
        segmenter.request.infer().map_err(|e| {
            EffectsError::BackendInitializationFailed(format!(
                "OpenVINO NPU warm-up inference failed: {e}"
            ))
        })?;
        let warmup = segmenter.output.get_data::<f32>().map_err(|e| {
            EffectsError::BackendInitializationFailed(format!(
                "OpenVINO NPU output tensor could not be read: {e}"
            ))
        })?;
        if warmup.iter().any(|value| !value.is_finite()) {
            return Err(EffectsError::BackendInitializationFailed(
                "OpenVINO NPU warm-up produced non-finite mask values".to_owned(),
            ));
        }
        Ok(segmenter)
    }

    pub fn inferences_completed(&self) -> u64 {
        self.inferences_completed
    }
}

fn infer(
    request: &mut openvino::InferRequest,
    input_tensor: &mut Tensor,
    output_tensor: &Tensor,
    input: &[f32],
) -> Result<Vec<f32>, EffectsError> {
    let input_data = input_tensor.get_data_mut::<f32>().map_err(|e| {
        EffectsError::InferenceFailed(format!("OpenVINO NPU input access failed: {e}"))
    })?;
    if input_data.len() != input.len() {
        return Err(EffectsError::ModelIncompatible(
            "OpenVINO NPU input tensor changed shape after initialization".to_owned(),
        ));
    }
    input_data.copy_from_slice(input);
    request
        .infer()
        .map_err(|e| EffectsError::DeviceLost(format!("OpenVINO NPU inference failed: {e}")))?;
    let output = output_tensor.get_data::<f32>().map_err(|e| {
        EffectsError::InferenceFailed(format!("OpenVINO NPU output access failed: {e}"))
    })?;
    Ok(output.to_vec())
}

impl PersonSegmentationPort for OpenVinoNpuSegmenter {
    fn backend(&self) -> HardwareBackend {
        HardwareBackend::OpenVinoNpu
    }

    fn set_quality(&mut self, _quality: QualityProfile) {}

    fn segment(&mut self, frame: &VideoFrame) -> Result<SegmentationMask, EffectsError> {
        let metadata = frame.metadata();
        let Some(bytes) = frame.cpu_bytes() else {
            return Err(EffectsError::UnsupportedFormat(
                "OpenVINO NPU segmenter requires CPU-accessible frame bytes".to_owned(),
            ));
        };
        let (width, height) = VARIANT.dims();
        #[cfg(debug_assertions)]
        let preprocess_started = std::time::Instant::now();
        self.preprocessor
            .prepare_input_nchw(bytes, &metadata.format, width, height)?;
        #[cfg(debug_assertions)]
        {
            super::diagnostics::capture_preprocessed(
                metadata.sequence,
                "02-preprocessed",
                self.preprocessor.input(),
                width,
                height,
                0.0,
                1.0,
            );
            super::diagnostics::record_timing(
                metadata.sequence,
                "preprocessing",
                preprocess_started.elapsed().as_micros() as u64,
            );
            super::diagnostics::record_metric(
                metadata.sequence,
                "execution_provider",
                "openvino:NPU",
            );
            super::diagnostics::record_metric(
                metadata.sequence,
                "input_tensor_bytes",
                width * height * 3 * std::mem::size_of::<f32>(),
            );
            super::diagnostics::record_metric(
                metadata.sequence,
                "output_tensor_bytes",
                width * height * std::mem::size_of::<f32>(),
            );
        }
        #[cfg(debug_assertions)]
        let inference_started = std::time::Instant::now();
        let output = infer(
            &mut self.request,
            &mut self.input,
            &self.output,
            self.preprocessor.input(),
        )?;
        #[cfg(debug_assertions)]
        super::diagnostics::record_timing(
            metadata.sequence,
            "inference_openvino_npu",
            inference_started.elapsed().as_micros() as u64,
        );
        self.inferences_completed += 1;
        calibrated_mask(&output, width, height, metadata.timestamp_ns)
    }

    fn reset(&mut self) {}
}
