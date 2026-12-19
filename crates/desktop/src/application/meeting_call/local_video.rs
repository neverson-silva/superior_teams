//! Local video capture, effects, encoding, and worker lifecycle.
use super::*;

#[path = "local_video/capture.rs"]
mod capture;
#[path = "local_video/effects.rs"]
mod effects;
#[path = "local_video/encoding.rs"]
mod encoding;
#[path = "local_video/submissions.rs"]
mod submissions;
#[path = "local_video/worker.rs"]
mod worker;

pub use capture::discover_screen_share_sources;
pub(crate) use capture::resolve_screen_share_source;
pub(super) use capture::{start_local_camera_worker, start_local_video_worker};
pub(super) use effects::*;
pub(super) use encoding::*;
pub(super) use worker::*;
