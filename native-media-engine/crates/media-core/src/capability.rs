use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceLevel {
    Unknown,
    Advertised,
    Probed,
    Active,
    Failed,
}

impl EvidenceLevel {
    pub fn can_transition_to(self, next: Self) -> bool {
        use EvidenceLevel::{Active, Advertised, Failed, Probed, Unknown};
        matches!(
            (self, next),
            (Unknown, Advertised | Probed | Failed)
                | (Advertised, Probed | Failed)
                | (Probed, Active | Failed)
                | (Active, Failed)
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    Session,
    MediaServer,
    Compositor,
    Camera,
    Microphone,
    AudioPlayback,
    SystemAudio,
    ScreenCapture,
    Gpu,
    VideoEncoder,
    VideoDecoder,
    SharedFrame,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CapabilityRecord {
    pub resource: ResourceKind,
    pub backend: String,
    pub evidence: EvidenceLevel,
    pub reason: Option<String>,
    #[serde(default)]
    pub facts: BTreeMap<String, String>,
}

impl CapabilityRecord {
    pub fn new(
        resource: ResourceKind,
        backend: impl Into<String>,
        evidence: EvidenceLevel,
        reason: Option<impl Into<String>>,
    ) -> Self {
        Self {
            resource,
            backend: backend.into(),
            evidence,
            reason: reason.map(Into::into),
            facts: BTreeMap::new(),
        }
    }

    pub fn with_fact(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.facts.insert(key.into(), value.into());
        self
    }

    pub fn transition(&mut self, next: EvidenceLevel) -> Result<(), InvalidEvidenceTransition> {
        if !self.evidence.can_transition_to(next) {
            return Err(InvalidEvidenceTransition {
                from: self.evidence,
                to: next,
            });
        }
        self.evidence = next;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidEvidenceTransition {
    pub from: EvidenceLevel,
    pub to: EvidenceLevel,
}

impl std::fmt::Display for InvalidEvidenceTransition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "invalid evidence transition: {:?} -> {:?}",
            self.from, self.to
        )
    }
}

impl std::error::Error for InvalidEvidenceTransition {}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CapabilityReport {
    pub schema_version: u16,
    pub platform: String,
    pub architecture: String,
    pub os_version: Option<String>,
    pub capabilities: Vec<CapabilityRecord>,
}

impl CapabilityReport {
    pub fn new(platform: impl Into<String>, architecture: impl Into<String>) -> Self {
        Self {
            schema_version: 1,
            platform: platform.into(),
            architecture: architecture.into(),
            os_version: None,
            capabilities: Vec::new(),
        }
    }

    pub fn push(&mut self, record: CapabilityRecord) {
        self.capabilities.push(record);
    }

    pub fn records_for(&self, resource: ResourceKind) -> impl Iterator<Item = &CapabilityRecord> {
        self.capabilities
            .iter()
            .filter(move |record| record.resource == resource)
    }
}
