#[path = "../src/infrastructure/remote/meeting_rtc/h264.rs"]
mod h264;
use h264::H264Depacketizer;

#[test]
fn missing_slice_must_not_publish_the_tail_of_a_picture() {
    let mut d = H264Depacketizer::default();
    assert!(d.push(10, 1000, false, &[0x61, 1]).is_none());
    assert!(d.push(12, 1000, true, &[0x61, 3]).is_none());
}

#[test]
fn loss_between_frames_must_invalidate_references() {
    let mut d = H264Depacketizer::default();
    assert!(d.push(10, 1000, true, &[0x65, 1]).is_some());
    assert!(d.push(12, 4000, true, &[0x61, 3]).is_none());
}

#[test]
fn duplicate_must_not_destroy_a_fragmented_picture() {
    let mut d = H264Depacketizer::default();
    assert!(d.push(10, 1000, false, &[0x7c, 0x85, 1]).is_none());
    assert!(d.push(10, 1000, false, &[0x7c, 0x85, 1]).is_none());
    let frame = d.push(11, 1000, true, &[0x7c, 0x45, 2]).unwrap();
    assert_eq!(frame.as_ref(), &[0, 0, 0, 1, 0x65, 1, 2]);
}

#[test]
fn sequence_wrap_preserves_a_complete_picture() {
    let mut d = H264Depacketizer::default();
    assert!(
        d.push(u16::MAX, u32::MAX, false, &[0x7c, 0x85, 1])
            .is_none()
    );
    assert!(d.push(0, u32::MAX, true, &[0x7c, 0x45, 2]).is_some());
}

#[test]
fn invalid_fu_start_end_must_be_rejected() {
    assert!(
        H264Depacketizer::default()
            .push(1, 1, true, &[0x7c, 0xc5, 1])
            .is_none()
    );
}

#[test]
fn lost_fragment_does_not_escape_as_a_later_slice() {
    let mut d = H264Depacketizer::default();
    d.push(1, 1, false, &[0x7c, 0x85, 9]);
    assert!(d.push(3, 1, false, &[0x7c, 0x45, 8]).is_none());
    assert!(d.push(4, 1, true, &[0x61, 0]).is_none());
    assert!(d.push(5, 2, true, &[0x65, 1]).is_some());
    assert!(d.discontinuities > 0);
}

#[test]
fn missing_marker_invalidates_previous_picture_but_preserves_new_idr() {
    let mut d = H264Depacketizer::default();
    d.push(1, 1, false, &[0x61, 0]);
    assert!(d.push(2, 2, true, &[0x65, 1]).is_some());
    assert_eq!(d.discontinuities, 1);
}

#[test]
fn malformed_stap_does_not_publish_partial_nals() {
    let mut d = H264Depacketizer::default();
    assert!(d.push(1, 1, true, &[24, 0, 2, 0x65, 1, 0, 9, 1]).is_none());
    assert!(d.push(2, 2, true, &[0x65, 1]).is_some());
}

#[test]
fn late_packet_does_not_destroy_current_picture() {
    let mut d = H264Depacketizer::default();
    d.push(10, 10, true, &[0x65, 1]);
    d.push(11, 20, false, &[0x7c, 0x81, 2]);
    assert!(d.push(9, 10, true, &[0x61, 1]).is_none());
    assert!(d.push(12, 20, true, &[0x7c, 0x41, 3]).is_some());
}

#[test]
fn duplicate_middle_fragment_does_not_destroy_a_picture() {
    let mut d = H264Depacketizer::default();
    d.push(1, 1, false, &[0x7c, 0x85, 1]);
    d.push(2, 1, false, &[0x7c, 0x05, 2]);
    d.push(2, 1, false, &[0x7c, 0x05, 2]);
    assert_eq!(
        d.push(3, 1, true, &[0x7c, 0x45, 3]).unwrap().as_ref(),
        &[0, 0, 0, 1, 0x65, 1, 2, 3]
    );
}

#[test]
fn mismatched_fragment_type_is_rejected() {
    let mut d = H264Depacketizer::default();
    d.push(1, 1, false, &[0x7c, 0x85, 1]);
    assert!(d.push(2, 1, true, &[0x7c, 0x41, 2]).is_none());
}

#[test]
fn sender_pause_with_contiguous_sequence_keeps_reference_generation() {
    let mut d = H264Depacketizer::default();
    assert!(d.push(u16::MAX, 90_000, true, &[0x65, 1]).is_some());
    let generation = d.discontinuities;
    // A paused sender advances media time without allocating packet sequences.
    // A dependent picture remains decodable when no reference was lost.
    let frame = d.push(0, 990_000, true, &[0x61, 2]).unwrap();
    assert_eq!(frame.as_ref(), &[0, 0, 0, 1, 0x61, 2]);
    assert_eq!(d.discontinuities, generation);
}

#[test]
fn sender_pause_with_missing_sequence_still_invalidates_references() {
    let mut d = H264Depacketizer::default();
    d.push(10, 90_000, true, &[0x65, 1]).unwrap();
    assert!(d.push(12, 990_000, true, &[0x61, 2]).is_none());
    assert_eq!(d.discontinuities, 1);
    assert!(d.push(13, 993_000, true, &[0x65, 3]).is_some());
}
