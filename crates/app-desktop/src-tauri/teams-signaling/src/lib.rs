//! Teams signaling contracts adapted from rusty-teams calling (MIT, see LICENSE).
//! Transport, native media, application UI, and authentication storage live outside this crate.

pub mod background;
pub mod breakout;
pub mod candidates;
pub mod captions;
pub mod end;
pub mod error;
pub mod join;
pub mod organizer;
pub mod reaction;
pub mod recording;
pub mod relay;
pub mod roster;
pub mod sdp;
pub mod signaling;
pub mod timeline;
pub mod transfer;
pub mod trouter_events;
pub mod video_layout;
