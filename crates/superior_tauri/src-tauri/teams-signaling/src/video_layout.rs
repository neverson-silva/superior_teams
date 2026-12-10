use serde_json::{Value, json};

pub const CAMERA_MID: &str = "1";
pub const SHARE_MID: &str = "11";
const CAMERA_LINE_LABEL: &str = "main-video";
const SHARE_LINE_LABEL: &str = "applicationsharing-video";

/// Per-line direction told to the mixer through `updateMediaDescriptions`; no SDP renegotiation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaDescription {
    pub mid: String,
    pub direction: &'static str,
    pub label: Option<&'static str>,
}

impl MediaDescription {
    pub fn camera(sending: bool) -> Self {
        Self::camera_line(CAMERA_MID, sending)
    }

    pub fn share(sending: bool) -> Self {
        Self::share_line(SHARE_MID, sending)
    }

    pub fn camera_line(mid: impl Into<String>, sending: bool) -> Self {
        Self::line(mid.into(), sending, CAMERA_LINE_LABEL)
    }

    pub fn share_line(mid: impl Into<String>, sending: bool) -> Self {
        Self::line(mid.into(), sending, SHARE_LINE_LABEL)
    }

    fn line(mid: String, sending: bool, label: &'static str) -> Self {
        if sending {
            MediaDescription {
                mid,
                direction: "sendrecv",
                label: Some(label),
            }
        } else {
            MediaDescription {
                mid,
                direction: "recvonly",
                label: None,
            }
        }
    }

    pub fn wire(&self) -> Value {
        let mut description = json!({"mid": self.mid, "direction": self.direction});
        if let Some(label) = self.label {
            description["label"] = json!(label);
        }
        description
    }
}
