//! Platform-neutral contracts and policy for the standalone media engine.
//!
//! Operating-system APIs belong in adapter crates. This crate must remain
//! usable by platform-neutral policy tests and must not link media or windowing
//! libraries.

pub mod audio;
pub mod capability;
pub mod clock;
pub mod codec;
pub mod frame;
pub mod metrics;
pub mod planner;
pub mod processing;
pub mod session;
pub mod video_queue;
