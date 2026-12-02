//! Windows-specific native media adapters.
//!
//! The first Windows slice probes Media Foundation without activating a camera
//! or creating a stream. COM interfaces remain local to this call and are not
//! moved into the cross-platform frame contract.

mod media_foundation;

pub use media_foundation::collect_host_report;
