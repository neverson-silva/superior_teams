use superiorteams_media_core::capability::{
    CapabilityRecord, CapabilityReport, EvidenceLevel, ResourceKind,
};

#[test]
fn evidence_transition_matrix_allows_only_forward_proof_or_failure() {
    use EvidenceLevel::*;
    let states = [Unknown, Advertised, Probed, Active, Failed];
    let allowed = [
        (Unknown, Advertised),
        (Unknown, Probed),
        (Unknown, Failed),
        (Advertised, Probed),
        (Advertised, Failed),
        (Probed, Active),
        (Probed, Failed),
        (Active, Failed),
    ];

    for from in states {
        for to in states {
            assert_eq!(from.can_transition_to(to), allowed.contains(&(from, to)));
        }
    }
}

#[test]
fn a_record_rejects_skipping_backwards_or_reusing_failed_evidence() {
    let mut record = CapabilityRecord::new(
        ResourceKind::Gpu,
        "vulkan",
        EvidenceLevel::Advertised,
        None::<String>,
    );
    assert!(record.transition(EvidenceLevel::Active).is_err());
    assert_eq!(record.evidence, EvidenceLevel::Advertised);
    record.transition(EvidenceLevel::Probed).unwrap();
    record.transition(EvidenceLevel::Failed).unwrap();
    assert!(record.transition(EvidenceLevel::Active).is_err());
}

#[test]
fn report_filters_capabilities_by_resource_and_preserves_evidence() {
    let mut report = CapabilityReport::new("linux", "x86_64");
    report.push(CapabilityRecord::new(
        ResourceKind::Gpu,
        "vulkan",
        EvidenceLevel::Probed,
        None::<String>,
    ));
    report.push(CapabilityRecord::new(
        ResourceKind::Camera,
        "v4l2",
        EvidenceLevel::Failed,
        Some("permission denied"),
    ));
    assert_eq!(report.records_for(ResourceKind::Gpu).count(), 1);
    assert_eq!(report.records_for(ResourceKind::ScreenCapture).count(), 0);
    assert_eq!(
        report
            .records_for(ResourceKind::Camera)
            .next()
            .unwrap()
            .reason
            .as_deref(),
        Some("permission denied")
    );
}
