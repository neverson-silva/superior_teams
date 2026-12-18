//! Inbound adapters: high-level SDK and `native-media-engine` integration.

pub mod native_media_engine;
pub mod sdk;

#[cfg(target_os = "linux")]
pub mod linux_video_frame;
