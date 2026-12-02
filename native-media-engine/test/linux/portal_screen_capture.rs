#![cfg(target_os = "linux")]

use std::time::Duration;

use superiorteams_media_platform::capture_portal_screencast;

#[test]
#[ignore = "opens the system ScreenCast picker and requires a Wayland/XDG Portal + PipeWire session"]
fn portal_picker_connects_pipewire_and_delivers_real_screen_frames() {
    let result = capture_portal_screencast(Duration::from_secs(3))
        .expect("select a screen/window in the system picker and allow capture");
    let metrics = result.metrics;

    assert_ne!(metrics.pipewire_node_id, 0);
    assert!(metrics.frames_received > 0);
    assert!(metrics.payload_bytes_received > 0);
    assert!(metrics.width > 0);
    assert!(metrics.height > 0);
    assert_eq!(
        result.frames.len() as u64 + metrics.queue_dropped_oldest,
        metrics.cpu_frames_copied
    );
    for frame in result.frames {
        assert_eq!(frame.metadata().format.width, metrics.width);
        assert_eq!(frame.metadata().format.height, metrics.height);
        assert!(frame.cpu_bytes().is_some());
    }
}
