//! Standalone video effects pipeline.
//!
//! This crate owns person segmentation, temporal matte refinement, and background
//! composition. It does not depend on Tauri or on the Native Media Engine at
//! runtime. Hardware-backed tests may use the engine as a dev-dependency.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod adapters;
pub mod application;
pub mod domain;
pub mod ports;
