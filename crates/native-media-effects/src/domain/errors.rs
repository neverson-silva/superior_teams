//! Typed, recoverable domain errors for `native-media-effects`.

use std::fmt;

/// Typed, recoverable error returned by effects configuration, orchestration,
/// and processing operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectsError {
    InvalidConfiguration(String),
    UnsupportedFormat(String),
    UnsupportedEffect(String),
    BackendUnavailable(String),
    BackendInitializationFailed(String),
    ModelUnavailable(String),
    ModelIncompatible(String),
    InferenceFailed(String),
    DeviceLost(String),
    DeadlineExceeded { budget_us: u64, actual_us: u64 },
    ResourceExhausted(String),
    PipelineClosed,
}

impl fmt::Display for EffectsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfiguration(msg) => write!(f, "invalid configuration: {msg}"),
            Self::UnsupportedFormat(msg) => write!(f, "unsupported format: {msg}"),
            Self::UnsupportedEffect(msg) => write!(f, "unsupported effect: {msg}"),
            Self::BackendUnavailable(msg) => write!(f, "backend unavailable: {msg}"),
            Self::BackendInitializationFailed(msg) => {
                write!(f, "backend initialization failed: {msg}")
            }
            Self::ModelUnavailable(msg) => write!(f, "model unavailable: {msg}"),
            Self::ModelIncompatible(msg) => write!(f, "model incompatible: {msg}"),
            Self::InferenceFailed(msg) => write!(f, "inference failed: {msg}"),
            Self::DeviceLost(msg) => write!(f, "device lost: {msg}"),
            Self::DeadlineExceeded {
                budget_us,
                actual_us,
            } => write!(
                f,
                "processing deadline exceeded: budget={budget_us}us actual={actual_us}us"
            ),
            Self::ResourceExhausted(msg) => write!(f, "resource exhausted: {msg}"),
            Self::PipelineClosed => f.write_str("effects pipeline is closed"),
        }
    }
}

impl std::error::Error for EffectsError {}
