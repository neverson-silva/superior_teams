//! Remote video decoding, track negotiation, and roster media-source mapping.
use super::*;

#[path = "remote_video/decoder.rs"]
mod decoder;
#[path = "remote_video/slots.rs"]
mod slots;
#[path = "remote_video/sources.rs"]
mod sources;

pub(super) use decoder::*;
pub(super) use slots::*;
pub(super) use sources::*;
