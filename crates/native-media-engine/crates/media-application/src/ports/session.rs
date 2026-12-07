/// Shared control-plane contract for an active native session. Frame/sample
/// delivery stays on capability-specific traits and native types.
pub trait ManagedMediaSessionPort {
    type Metrics;
    type Error: std::fmt::Debug + std::fmt::Display + 'static;

    fn metrics(&self) -> Self::Metrics;
    fn stop(&mut self) -> Result<(), Self::Error>;
}
