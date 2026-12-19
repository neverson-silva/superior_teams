#[path = "../src/application/meeting_call/local_video/submissions.rs"]
mod submissions;
#[path = "../src/infrastructure/remote/meeting_rtc/video_send_clock.rs"]
mod video_send_clock;

use bytes::Bytes;
use rtc_rtp::{
    codec::h264::H264Payloader,
    packetizer::{Packetizer, new_packetizer},
    sequence::new_random_sequencer,
};
use std::time::{Duration, Instant};
use submissions::EncoderSubmissions;
use video_send_clock::VideoSendClock;

#[test]
fn rtp_follows_variable_capture_rate_gaps_and_long_running_wrap() {
    let start = Instant::now();
    let mut clock = VideoSendClock::default();
    let mut packetizer = new_packetizer(
        start,
        1200,
        107,
        42,
        Box::<H264Payloader>::default(),
        Box::new(new_random_sequencer()),
        90_000,
    );
    let frame = Bytes::from_static(&[0, 0, 0, 1, 0x65, 1]);
    let mut epoch_rtp = None;
    let mut previous_sequence = None::<u16>;
    // Includes low FPS, overload, restart and the 32-bit RTP wrap (~13 h).
    for ns in [
        0,
        47_619_047,
        95_238_095,
        1_000_000_000,
        1_033_333_333,
        50_000_000_000_000,
        50_000_033_333_333,
    ] {
        let at = start + Duration::from_nanos(ns);
        let duration = clock.advance(at);
        let ticks = (duration.as_secs_f64() * 90_000.0) as u32;
        assert!(
            packetizer
                .packetize(at, &Bytes::new(), ticks)
                .unwrap()
                .is_empty()
        );
        let packets = packetizer.packetize(at, &frame, 0).unwrap();
        assert_eq!(packets.len(), 1);
        let h = &packets[0].header;
        let base = *epoch_rtp.get_or_insert(h.timestamp);
        assert_eq!(
            h.timestamp.wrapping_sub(base),
            ((u128::from(ns) * 90_000) / 1_000_000_000) as u32
        );
        if let Some(seq) = previous_sequence {
            assert_eq!(h.sequence_number, seq.wrapping_add(1));
        }
        previous_sequence = Some(h.sequence_number);
    }
}

#[test]
fn raw_capture_skips_are_safe_but_missing_submitted_output_is_detected() {
    let mut tracker = EncoderSubmissions::default();
    let start = Instant::now();
    tracker.push(10, start);
    tracker.push(14, start + Duration::from_millis(50));
    assert_eq!(tracker.take(10), Some((start, 0)));
    assert_eq!(
        tracker.take(14),
        Some((start + Duration::from_millis(50), 0))
    );
    tracker.push(15, start);
    tracker.push(16, start);
    assert_eq!(tracker.take(16), Some((start, 1)));
    assert!(tracker.take(15).is_none());
}

#[test]
fn stalled_encoder_tracking_is_bounded_and_does_not_invent_timestamps() {
    let mut tracker = EncoderSubmissions::default();
    let start = Instant::now();
    for seq in 0..1000 {
        tracker.push(seq, start);
    }
    assert!(tracker.take(0).is_none());
    assert_eq!(tracker.take(936), Some((start, 0)));
    assert_eq!(tracker.take(999), Some((start, 62)));
}
