//! Pure Rust domain layer: configurations, value objects, policies, and errors.
//!
//! This layer has zero dependencies on OS APIs, GPU drivers, audio DSP crates,
//! or inference runtimes.

pub mod audio;
pub mod capabilities;
pub mod compute;
pub mod errors;
pub mod policies;
pub mod video;
