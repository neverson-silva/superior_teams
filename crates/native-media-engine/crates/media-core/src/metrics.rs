use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct TransferLedger {
    pub shared_references: u64,
    pub gpu_imports: u64,
    pub gpu_blits: u64,
    pub cpu_copies: u64,
    pub cpu_readbacks: u64,
    pub cpu_copy_bytes: u64,
    pub cpu_readback_bytes: u64,
}

impl TransferLedger {
    pub fn record_reference(&mut self) {
        self.shared_references = self.shared_references.saturating_add(1);
    }

    pub fn record_gpu_import(&mut self) {
        self.gpu_imports = self.gpu_imports.saturating_add(1);
    }

    pub fn record_gpu_blit(&mut self) {
        self.gpu_blits = self.gpu_blits.saturating_add(1);
    }

    pub fn record_cpu_copy(&mut self, bytes: u64) {
        self.cpu_copies = self.cpu_copies.saturating_add(1);
        self.cpu_copy_bytes = self.cpu_copy_bytes.saturating_add(bytes);
    }

    pub fn record_cpu_readback(&mut self, bytes: u64) {
        self.cpu_readbacks = self.cpu_readbacks.saturating_add(1);
        self.cpu_readback_bytes = self.cpu_readback_bytes.saturating_add(bytes);
    }
}
