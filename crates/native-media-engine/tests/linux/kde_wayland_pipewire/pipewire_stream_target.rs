#![cfg(target_os = "linux")]

use superiorteams_media_platform::linux_model::{
    PipeWireStreamTarget, choose_pipewire_stream_target,
};

#[test]
fn portal_v6_pipewire_serial_is_preferred_over_reusable_node_id() {
    assert_eq!(
        choose_pipewire_stream_target(42, Some(987_654_321)),
        Ok(PipeWireStreamTarget::ObjectSerial(987_654_321))
    );
}

#[test]
fn older_portal_without_serial_uses_its_node_id() {
    assert_eq!(
        choose_pipewire_stream_target(42, None),
        Ok(PipeWireStreamTarget::NodeId(42))
    );
}

#[test]
fn invalid_portal_node_id_is_rejected_even_when_serial_is_present() {
    assert_eq!(
        choose_pipewire_stream_target(0, Some(987_654_321)),
        Err("Portal returned an invalid PipeWire node id (0)")
    );
}
