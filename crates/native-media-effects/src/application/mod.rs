//! Application layer: ports, use-case orchestration, and real-time pipelines.
//!
//! Depends only on [`crate::domain`] and platform-neutral media contracts.

pub mod orchestration;
pub mod pipelines;
pub mod ports;
