use superiorteams_media_core::capability::EvidenceLevel;
use superiorteams_media_core::metrics::TransferLedger;
use superiorteams_media_core::planner::{BackendCandidate, choose_backend};
use superiorteams_media_engine::MediaEngine;

fn candidate(name: &str, evidence: EvidenceLevel, score: i64, hardware: bool) -> BackendCandidate {
    BackendCandidate {
        name: name.into(),
        evidence,
        format_supported: true,
        pipeline_compatible: true,
        hardware_accelerated: hardware,
        active_in_pipeline: false,
        measured_score: score,
        rejection_reason: None,
    }
}

#[test]
fn advertised_candidate_is_not_selectable() {
    let selection = MediaEngine::with_adapters(()).diagnostics().select_backend(
        &[candidate("metal", EvidenceLevel::Advertised, 100, true)],
        true,
    );
    assert_eq!(selection.selected, None);
    assert_eq!(
        selection.rejected[0].1,
        "backend has not passed a runtime probe"
    );
}

#[test]
fn format_and_pipeline_constraints_reject_incompatible_candidates() {
    let mut wrong_format = candidate("h264", EvidenceLevel::Probed, 100, true);
    wrong_format.format_supported = false;
    let mut wrong_surface = candidate("vulkan", EvidenceLevel::Probed, 90, true);
    wrong_surface.pipeline_compatible = false;
    let fallback = candidate("cpu", EvidenceLevel::Probed, 10, false);
    let selection = choose_backend(&[wrong_format, wrong_surface, fallback], true);
    assert_eq!(selection.selected.as_deref(), Some("cpu"));
    assert_eq!(selection.rejected.len(), 2);
    assert_eq!(selection.rejected[0].1, "active format is unsupported");
    assert_eq!(
        selection.rejected[1].1,
        "resource or synchronization path is incompatible"
    );
}

#[test]
fn explicit_rejection_reason_is_retained() {
    let mut unstable = candidate("hardware", EvidenceLevel::Probed, 100, true);
    unstable.rejection_reason = Some("driver reset during probe".into());
    let selection = choose_backend(&[unstable], true);
    assert_eq!(selection.selected, None);
    assert_eq!(selection.rejected[0].1, "driver reset during probe");
}

#[test]
fn an_active_pipeline_is_not_displaced_by_a_better_unproven_score() {
    let mut active = candidate("active-cpu", EvidenceLevel::Active, 1, false);
    active.active_in_pipeline = true;
    let newer = candidate("new-gpu", EvidenceLevel::Probed, 100, true);
    assert_eq!(
        choose_backend(&[newer, active], true).selected.as_deref(),
        Some("active-cpu")
    );
}

#[test]
fn measured_score_selects_between_equivalent_paths() {
    let lower = candidate("cpu", EvidenceLevel::Probed, 10, false);
    let higher = candidate("metal", EvidenceLevel::Probed, 20, true);
    assert_eq!(
        choose_backend(&[lower, higher], false).selected.as_deref(),
        Some("metal")
    );
}

#[test]
fn hardware_preference_only_breaks_a_score_tie() {
    let cpu = candidate("cpu", EvidenceLevel::Probed, 10, false);
    let gpu = candidate("gpu", EvidenceLevel::Probed, 10, true);
    assert_eq!(
        choose_backend(&[cpu.clone(), gpu.clone()], true)
            .selected
            .as_deref(),
        Some("gpu")
    );
    assert_eq!(
        choose_backend(&[gpu, cpu], false).selected.as_deref(),
        Some("cpu")
    );
}

#[test]
fn no_compatible_probe_results_in_no_selected_backend() {
    let selection = choose_backend(
        &[candidate("software", EvidenceLevel::Failed, 0, false)],
        false,
    );
    assert_eq!(selection.selected, None);
    assert_eq!(
        selection.rejected[0].1,
        "backend has not passed a runtime probe"
    );
}

#[test]
fn transfer_ledger_counts_reference_import_blit_copy_and_readback_separately() {
    let mut ledger = TransferLedger::default();
    ledger.record_reference();
    ledger.record_gpu_import();
    ledger.record_gpu_blit();
    ledger.record_cpu_copy(1024);
    ledger.record_cpu_readback(2048);
    assert_eq!(ledger.shared_references, 1);
    assert_eq!(ledger.gpu_imports, 1);
    assert_eq!(ledger.gpu_blits, 1);
    assert_eq!(ledger.cpu_copies, 1);
    assert_eq!(ledger.cpu_copy_bytes, 1024);
    assert_eq!(ledger.cpu_readbacks, 1);
    assert_eq!(ledger.cpu_readback_bytes, 2048);
}

#[test]
fn transfer_counters_saturate_instead_of_wrapping() {
    let mut ledger = TransferLedger {
        cpu_copies: u64::MAX,
        cpu_copy_bytes: u64::MAX,
        ..Default::default()
    };
    ledger.record_cpu_copy(u64::MAX);
    assert_eq!(ledger.cpu_copies, u64::MAX);
    assert_eq!(ledger.cpu_copy_bytes, u64::MAX);
}
