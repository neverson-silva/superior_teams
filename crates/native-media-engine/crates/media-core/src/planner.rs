use crate::capability::EvidenceLevel;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageKind {
    CpuBuffer,
    NativeSurface,
    SharedSurface,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BackendCandidate {
    pub name: String,
    pub evidence: EvidenceLevel,
    pub format_supported: bool,
    pub pipeline_compatible: bool,
    pub hardware_accelerated: bool,
    pub active_in_pipeline: bool,
    pub measured_score: i64,
    pub rejection_reason: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Selection {
    pub selected: Option<String>,
    pub rejected: Vec<(String, String)>,
}

pub fn choose_backend(candidates: &[BackendCandidate], prefer_hardware: bool) -> Selection {
    let mut viable = Vec::new();
    let mut rejected = Vec::new();

    for candidate in candidates {
        let reason = if !candidate.format_supported {
            Some("active format is unsupported")
        } else if !candidate.pipeline_compatible {
            Some("resource or synchronization path is incompatible")
        } else if !matches!(
            candidate.evidence,
            EvidenceLevel::Probed | EvidenceLevel::Active
        ) {
            Some("backend has not passed a runtime probe")
        } else if candidate.rejection_reason.is_some() {
            candidate.rejection_reason.as_deref()
        } else {
            None
        };

        if let Some(reason) = reason {
            rejected.push((candidate.name.clone(), reason.to_owned()));
        } else {
            viable.push(candidate);
        }
    }

    viable.sort_by(|a, b| {
        b.active_in_pipeline
            .cmp(&a.active_in_pipeline)
            .then_with(|| {
                (prefer_hardware && b.hardware_accelerated)
                    .cmp(&(prefer_hardware && a.hardware_accelerated))
            })
            .then_with(|| b.measured_score.cmp(&a.measured_score))
            .then_with(|| a.name.cmp(&b.name))
    });

    Selection {
        selected: viable.first().map(|candidate| candidate.name.clone()),
        rejected,
    }
}
