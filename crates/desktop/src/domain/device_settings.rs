use serde::{Deserialize, Serialize};

/// Durable device routing and media-effect preferences.
///
/// Device IDs are intentionally optional: `None` always means that the native
/// media engine should resolve the operating system's current default route.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSettings {
    pub microphone_id: Option<String>,
    pub speaker_id: Option<String>,
    pub camera_id: Option<String>,
    pub automatic_gain: bool,
    pub noise_suppression: bool,
    pub mirror_local_video: bool,
    pub adjust_brightness: bool,
    pub soft_focus: bool,
    pub save_call_reports: bool,
    pub live_captions_language: String,
    pub live_captions_size: String,
    pub live_captions_position: String,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            microphone_id: None,
            speaker_id: None,
            camera_id: None,
            automatic_gain: true,
            noise_suppression: true,
            mirror_local_video: true,
            adjust_brightness: false,
            soft_focus: false,
            save_call_reports: true,
            live_captions_language: "en-US".to_owned(),
            live_captions_size: "medium".to_owned(),
            live_captions_position: "bottom".to_owned(),
        }
    }
}
