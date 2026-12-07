use superiorteams_media_core::{
    capability::CapabilityReport,
    planner::{BackendCandidate, Selection, choose_backend},
};

use crate::ports::foundation::{CapabilityDiscoveryPort, DeviceInventoryPort, PermissionPort};

/// Enumerates devices and sources through the host's native inventory adapter.
#[derive(Clone, Copy, Debug)]
pub struct DeviceService<D> {
    inventory: D,
}

impl<D> DeviceService<D> {
    pub fn new(inventory: D) -> Self {
        Self { inventory }
    }

    pub fn discover_devices<R>(&self, request: R) -> Result<D::Output, D::Error>
    where
        D: DeviceInventoryPort<R>,
    {
        self.inventory.discover_devices(request)
    }
}

/// Performs explicit native permission requests. Inventory and permission
/// status remain separate operations so passive diagnostics never prompt.
#[derive(Clone, Copy, Debug)]
pub struct PermissionService<P> {
    permissions: P,
}

impl<P> PermissionService<P> {
    pub fn new(permissions: P) -> Self {
        Self { permissions }
    }

    pub fn request_permission<R>(&self, request: R) -> Result<P::Decision, P::Error>
    where
        P: PermissionPort<R>,
    {
        self.permissions.request_permission(request)
    }
}

/// Reports observed host capabilities and applies the domain's backend policy
/// to already-probed candidates.
#[derive(Clone, Copy, Debug)]
pub struct DiagnosticsService<C> {
    capabilities: C,
}

impl<C> DiagnosticsService<C> {
    pub fn new(capabilities: C) -> Self {
        Self { capabilities }
    }

    pub fn discover_capabilities(&self) -> CapabilityReport
    where
        C: CapabilityDiscoveryPort,
    {
        self.capabilities.collect_host_report()
    }

    pub fn select_backend(
        &self,
        candidates: &[BackendCandidate],
        prefer_hardware: bool,
    ) -> Selection {
        choose_backend(candidates, prefer_hardware)
    }
}
