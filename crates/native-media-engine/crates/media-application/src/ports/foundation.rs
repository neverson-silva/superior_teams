use superiorteams_media_core::capability::CapabilityReport;

/// Supplies passive host capability evidence to the application layer.
/// Implementations must not open media streams or request user permission.
pub trait CapabilityDiscoveryPort {
    fn collect_host_report(&self) -> CapabilityReport;
}

/// Enumerates devices or capture sources for a requested capability.
pub trait DeviceInventoryPort<R> {
    type Output;
    type Error;

    fn discover_devices(&self, request: R) -> Result<Self::Output, Self::Error>;
}

/// Called only on an explicit consent path. The adapter may return a
/// platform-owned pending decision for the host to drive on its UI thread.
pub trait PermissionPort<R> {
    type Decision;
    type Error;

    fn request_permission(&self, request: R) -> Result<Self::Decision, Self::Error>;
}

#[derive(Clone, Copy, Debug)]
pub struct CameraAccess;

#[derive(Clone, Copy, Debug)]
pub struct MicrophoneAccess;

/// Passive inventory of audio input and output endpoints.
#[derive(Clone, Copy, Debug)]
pub struct AudioEndpoints;
