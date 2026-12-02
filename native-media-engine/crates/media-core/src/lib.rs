//! Platform-neutral contracts and policy for the standalone media engine.
//!
//! Operating-system APIs belong in adapter crates. This crate remains usable by
//! Linux scenario tests on macOS and must not link media or windowing libraries.

pub mod audio;
pub mod capability;
pub mod codec;
pub mod frame;
pub mod linux;
pub mod metrics;
pub mod planner;
pub mod session;
pub mod video_queue;
