use std::env;
use superiorteams_media_engine::MediaEngine;
use superiorteams_media_engine::core::capability::CapabilityReport;
#[cfg(target_os = "linux")]
use superiorteams_media_engine::core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_engine::host::linux_model::{LinuxRuntimeSnapshot, build_report};
#[cfg(target_os = "linux")]
use superiorteams_media_engine_lab::linux_benchmark;

#[cfg(target_os = "linux")]
mod linux_preview;
#[cfg(target_os = "linux")]
mod linux_screen_picker;
#[cfg(target_os = "macos")]
mod macos_benchmark;
#[cfg(target_os = "macos")]
mod macos_encode_benchmark;
#[cfg(target_os = "macos")]
mod macos_playback;
#[cfg(target_os = "macos")]
mod macos_preview;
#[cfg(target_os = "macos")]
mod macos_screen_picker;
#[cfg(target_os = "macos")]
mod macos_system_audio;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        print_help();

        return;
    }
    let json = args.iter().any(|arg| arg == "--json");
    let command = args
        .iter()
        .find(|arg| !arg.starts_with('-'))
        .map(String::as_str);

    if command == Some("camera-capture") {
        let (device_index, device_id) = match camera_device_options(&args) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let seconds = match option_u64(&args, "--seconds", 5) {
            Ok(0) => {
                eprintln!("--seconds must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let metal_import = args.iter().any(|arg| arg == "--metal");
        let metal_process = args.iter().any(|arg| arg == "--metal-process");
        if let Err(error) = run_camera_capture(
            device_index,
            device_id.as_deref(),
            seconds,
            metal_import,
            metal_process,
        ) {
            eprintln!("camera capture failed: {error}");
            std::process::exit(1);
        }

        return;
    }

    if command == Some("camera-roundtrip") {
        let (device_index, device_id) = match camera_device_options(&args) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let frame_limit = match option_u64(&args, "--frames", 30) {
            Ok(0) => {
                eprintln!("--frames must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let seconds = match option_u64(&args, "--seconds", 15) {
            Ok(0) => {
                eprintln!("--seconds must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let require_vulkan = args.iter().any(|arg| arg == "--require-vulkan");
        let cpu_only = args.iter().any(|arg| arg == "--cpu-only");
        if require_vulkan && cpu_only {
            eprintln!("--require-vulkan and --cpu-only cannot be used together");
            std::process::exit(2);
        }
        if let Err(error) = run_linux_camera_roundtrip(
            device_index,
            device_id.as_deref(),
            frame_limit,
            seconds,
            require_vulkan,
            cpu_only,
        ) {
            eprintln!("camera roundtrip failed: {error}");
            std::process::exit(1);
        }
        return;
    }

    if command == Some("camera-benchmark") {
        let (device_index, device_id) = match camera_device_options(&args) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let seconds = match option_u64(&args, "--seconds", 30) {
            Ok(0) => {
                eprintln!("--seconds must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let warmup_seconds = match option_u64(&args, "--warmup-seconds", 3) {
            Ok(0) => {
                eprintln!("--warmup-seconds must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let output_path = match option_optional_string(&args, "--output") {
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        #[cfg(target_os = "macos")]
        {
            let format_request = match macos_benchmark::camera_format_request(&args) {
                Ok(value) => value,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(2);
                }
            };
            if args.iter().any(|arg| arg == "--encode-route") {
                let result = (|| {
                    let route = option_optional_string(&args, "--encode-route")?
                        .ok_or("missing encode route")?;
                    let default_fps = format_request
                        .and_then(|format| format.frame_rate_fps)
                        .unwrap_or(24);
                    let fps =
                        u32::try_from(option_u64(&args, "--encode-fps", u64::from(default_fps))?)
                            .map_err(|_| "encode FPS out of range")?;
                    let mut request = superiorteams_media_engine::MacCameraCaptureRequest::by_index(
                        device_index,
                        4,
                    );
                    request.device_id = device_id;
                    request.format = format_request;
                    macos_encode_benchmark::run(
                        request,
                        &route,
                        fps,
                        warmup_seconds,
                        seconds,
                        output_path.as_deref(),
                    )
                })();
                if let Err(error) = result {
                    eprintln!("camera encode benchmark failed: {error}");
                    std::process::exit(1);
                }
                return;
            }
            if let Err(error) = macos_benchmark::run_camera_benchmark(
                device_index,
                device_id.as_deref(),
                format_request,
                warmup_seconds,
                seconds,
                output_path.as_deref(),
            ) {
                eprintln!("camera benchmark failed: {error}");
                std::process::exit(1);
            }
        }
        #[cfg(target_os = "linux")]
        {
            let require_vulkan = args.iter().any(|arg| arg == "--require-vulkan");
            let prefer_dma_buf = args.iter().any(|arg| arg == "--prefer-dma-buf");
            if let Err(error) = linux_benchmark::run_camera_benchmark(
                device_index,
                device_id.as_deref(),
                warmup_seconds,
                seconds,
                output_path.as_deref(),
                require_vulkan,
                prefer_dma_buf,
            ) {
                eprintln!("camera benchmark failed: {error}");
                std::process::exit(1);
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            #[cfg(not(target_os = "linux"))]
            {
                let _ = (
                    device_index,
                    device_id,
                    warmup_seconds,
                    seconds,
                    output_path,
                );
                eprintln!("camera-benchmark is currently implemented for macOS and Linux");
                std::process::exit(1);
            }
        }
        return;
    }

    if command == Some("pipewire-video-capture") {
        let target_object = match option_optional_string(&args, "--device") {
            Ok(Some(value)) => value,
            Ok(None) => {
                eprintln!("PipeWire video capture requires --device NODE");
                std::process::exit(2);
            }
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let seconds = match option_u64(&args, "--seconds", 5) {
            Ok(0) => {
                eprintln!("--seconds must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        if let Err(error) = run_pipewire_video_capture(seconds, &target_object) {
            eprintln!("PipeWire video capture failed: {error}");
            std::process::exit(1);
        }

        return;
    }

    if command == Some("camera-preview") {
        let (device_index, device_id) = match camera_device_options(&args) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let seconds = match option_u64(&args, "--seconds", 0) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let window_validation = args.iter().any(|arg| arg == "--window-validation");
        #[cfg(target_os = "macos")]
        if let Err(error) = macos_preview::run_camera_preview(
            device_index,
            device_id.as_deref(),
            seconds,
            window_validation,
        ) {
            eprintln!("camera preview failed: {error}");
            std::process::exit(1);
        }
        #[cfg(target_os = "linux")]
        if let Err(error) = linux_preview::run_camera_preview(
            device_index,
            device_id.as_deref(),
            seconds,
            window_validation,
        ) {
            eprintln!("camera preview failed: {error}");
            std::process::exit(1);
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (device_index, device_id, seconds, window_validation);
            eprintln!("camera-preview is currently implemented for macOS and Linux");
            std::process::exit(1);
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        return;
    }

    if command == Some("audio-capture") {
        let seconds = match option_u64(&args, "--seconds", 5) {
            Ok(0) => {
                eprintln!("--seconds must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let target_object = match option_optional_string(&args, "--device") {
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        let system_audio = args.iter().any(|argument| argument == "--system-audio");
        if let Err(error) = run_audio_capture(seconds, target_object.as_deref(), system_audio) {
            eprintln!("audio capture failed: {error}");
            std::process::exit(1);
        }
        return;
    }

    if command == Some("audio-playback") {
        let seconds = match option_u64(&args, "--seconds", 3) {
            Ok(0) => {
                eprintln!("--seconds must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        #[cfg(not(target_os = "macos"))]
        let target_object = match option_optional_string(&args, "--device") {
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        #[cfg(target_os = "macos")]
        if let Err(error) = macos_playback::run_audio_playback(seconds) {
            eprintln!("audio playback failed: {error}");
            std::process::exit(1);
        }
        #[cfg(target_os = "linux")]
        if let Err(error) = run_linux_audio_playback(seconds, target_object.as_deref()) {
            eprintln!("audio playback failed: {error}");
            std::process::exit(1);
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (seconds, target_object);
            eprintln!("audio-playback is currently implemented for macOS and Linux only");
            std::process::exit(1);
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        return;
    }

    if command == Some("audio-system-capture") {
        let seconds = match option_u64(&args, "--seconds", 5) {
            Ok(0) => {
                eprintln!("--seconds must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        #[cfg(target_os = "macos")]
        if let Err(error) = macos_system_audio::run_system_audio_capture(seconds) {
            eprintln!("system-audio capture failed: {error}");
            std::process::exit(1);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = seconds;
            eprintln!("audio-system-capture is currently implemented for macOS only");
            std::process::exit(1);
        }
        #[cfg(target_os = "macos")]
        return;
    }

    if command == Some("metal-self-test") {
        #[cfg(target_os = "macos")]
        if let Err(error) = run_metal_self_test() {
            eprintln!("Metal self-test failed: {error}");
            std::process::exit(1);
        }
        #[cfg(not(target_os = "macos"))]
        {
            eprintln!("metal-self-test is currently implemented for macOS only");
            std::process::exit(1);
        }
        #[cfg(target_os = "macos")]
        return;
    }

    if command == Some("screen-capture") {
        let seconds = match option_u64(&args, "--seconds", 5) {
            Ok(0) => {
                eprintln!("--seconds must be greater than zero");
                std::process::exit(2);
            }
            Ok(value) => value,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        };
        #[cfg(target_os = "macos")]
        {
            let has_window = args.iter().any(|arg| arg == "--window");
            let has_display = args.iter().any(|arg| arg == "--display");
            let use_picker = args.iter().any(|arg| arg == "--pick");
            if (has_window && has_display) || (use_picker && (has_window || has_display)) {
                eprintln!("use exactly one of --display, --window, or --pick");
                std::process::exit(2);
            }
            let window_id = if has_window {
                match option_u64(&args, "--window", 0) {
                    Ok(0) => {
                        eprintln!("--window must be a non-zero ScreenCaptureKit window ID");
                        std::process::exit(2);
                    }
                    Ok(value) => match u32::try_from(value) {
                        Ok(value) => Some(value),
                        Err(_) => {
                            eprintln!("--window is outside the supported window ID range");
                            std::process::exit(2);
                        }
                    },
                    Err(error) => {
                        eprintln!("{error}");
                        std::process::exit(2);
                    }
                }
            } else {
                None
            };
            let display_index = match option_usize(&args, "--display", 0) {
                Ok(value) => value,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(2);
                }
            };
            let metal_import = args.iter().any(|arg| arg == "--metal");
            let metal_process = args.iter().any(|arg| arg == "--metal-process");
            if let Err(error) = run_macos_screen_capture(
                display_index,
                window_id,
                use_picker,
                seconds,
                metal_import || metal_process,
                metal_process,
            ) {
                eprintln!("screen capture failed: {error}");
                std::process::exit(1);
            }
            return;
        }
        #[cfg(target_os = "linux")]
        {
            let window_only = args.iter().any(|arg| arg == "--window-only");
            let continuous = args.iter().any(|arg| arg == "--continuous");
            if continuous {
                let system_audio = args.iter().any(|arg| arg == "--system-audio");
                let sink = if system_audio {
                    match option_optional_string(&args, "--device") {
                        Ok(Some(value)) => Some(value),
                        Ok(None) => {
                            eprintln!(
                                "Linux continuous screen/audio capture requires --device SINK"
                            );
                            std::process::exit(2);
                        }
                        Err(error) => {
                            eprintln!("{error}");
                            std::process::exit(2);
                        }
                    }
                } else {
                    None
                };
                let result = match sink.as_deref() {
                    Some(sink) => {
                        run_linux_continuous_screen_audio_capture(seconds, window_only, sink)
                    }
                    None => run_linux_portal_screen_session(seconds, window_only),
                };
                if let Err(error) = result {
                    eprintln!("continuous screen capture failed: {error}");
                    std::process::exit(1);
                }
                return;
            }
            if args.iter().any(|arg| arg == "--system-audio") {
                if window_only {
                    eprintln!("--window-only cannot be combined with --system-audio");
                    std::process::exit(2);
                }
                let sink = match option_optional_string(&args, "--device") {
                    Ok(Some(value)) => value,
                    Ok(None) => {
                        eprintln!("Linux screen system-audio capture requires --device SINK");
                        std::process::exit(2);
                    }
                    Err(error) => {
                        eprintln!("{error}");
                        std::process::exit(2);
                    }
                };
                if let Err(error) = run_linux_screen_system_audio_capture(seconds, &sink) {
                    eprintln!("screen and system-audio capture failed: {error}");
                    std::process::exit(1);
                }
                return;
            }
            let duration = std::time::Duration::from_secs(seconds);
            let result = if window_only || args.iter().any(|arg| arg == "--pick") {
                linux_screen_picker::select_source_and_capture(duration, window_only)
            } else {
                MediaEngine::for_host()
                    .screen_sharing()
                    .capture_snapshot(duration)
            };
            match result {
                Ok(result) => {
                    let metrics = result.metrics;
                    println!("Portal PipeWire node: {}", metrics.pipewire_node_id);
                    println!("Portal selected source: {:?}", metrics.selected_source_kind);
                    if let Some(stream_id) = &metrics.portal_stream_id {
                        println!("Portal stream id (opaque): {stream_id}");
                    }
                    if let Some(mapping_id) = &metrics.portal_mapping_id {
                        println!("Portal mapping id (opaque): {mapping_id}");
                    }
                    if let Some(position) = metrics.source_position {
                        println!("Portal source position: {}, {}", position.0, position.1);
                    }
                    if let Some(size) = metrics.source_size {
                        println!("Portal source size: {}x{}", size.0, size.1);
                    }
                    if let Some(serial) = metrics.pipewire_serial {
                        println!("Portal PipeWire object serial: {serial}");
                    }
                    println!("Frames received: {}", metrics.frames_received);
                    println!("Payload bytes received: {}", metrics.payload_bytes_received);
                    println!("Owned CPU frames retained: {}", result.frames.len());
                    println!("CPU frames copied: {}", metrics.cpu_frames_copied);
                    println!("CPU copy bytes: {}", metrics.cpu_copy_bytes);
                    println!("Frame copy failures: {}", metrics.frame_copy_failures);
                    println!(
                        "Oldest frames dropped from bounded queue: {}",
                        metrics.queue_dropped_oldest
                    );
                    println!("Portal recovery attempts: {}", metrics.recovery_attempts);
                    println!(
                        "PipeWire data blocks: MemPtr={} MemFd={} DmaBuf={} MemId={} Invalid={} Unknown={} (first unknown raw type: {})",
                        metrics.buffer_data.mem_ptr,
                        metrics.buffer_data.mem_fd,
                        metrics.buffer_data.dma_buf,
                        metrics.buffer_data.mem_id,
                        metrics.buffer_data.invalid,
                        metrics.buffer_data.unknown,
                        metrics
                            .buffer_data
                            .first_unknown_raw_type
                            .map_or_else(|| "none".to_owned(), |value| value.to_string())
                    );
                    println!(
                        "Last format: {}x{}, SPA video format {}",
                        metrics.width, metrics.height, metrics.video_format_raw
                    );
                }
                Err(error) => {
                    eprintln!("screen capture failed: {error}");
                    std::process::exit(1);
                }
            }
            return;
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = seconds;
            eprintln!("screen-capture is currently implemented for macOS and Linux");
            std::process::exit(1);
        }
    }

    let report = match command.unwrap_or("capabilities") {
        "capabilities" => MediaEngine::for_host()
            .diagnostics()
            .discover_capabilities(),
        "linux-model" => {
            let desktop_hint = superiorteams_media_engine::host::linux_desktop_hint(
                env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
            );
            let snapshot = LinuxRuntimeSnapshot {
                desktop_hint,
                ..Default::default()
            };
            build_report(&snapshot, env::consts::ARCH)
        }
        "help" | "--help" | "-h" => {
            print_help();
            return;
        }
        unknown => {
            eprintln!("unknown command: {unknown}");
            print_help();
            std::process::exit(2);
        }
    };

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).expect("report serialization")
        );
    } else {
        print_report(&report);
    }
}

fn print_report(report: &CapabilityReport) {
    println!("SuperiorTeams Native Media Engine lab");
    println!("Host: {} / {}", report.platform, report.architecture);
    println!("Schema: {}", report.schema_version);
    for item in &report.capabilities {
        println!(
            "- {:?}: {} — {:?}",
            item.resource, item.backend, item.evidence
        );
        if let Some(reason) = &item.reason {
            println!("  {reason}");
        }
        for (key, value) in &item.facts {
            println!("  {key}: {value}");
        }
    }
}

fn print_help() {
    println!(
        "Usage: media-engine-lab [capabilities|linux-model|camera-capture|camera-roundtrip|camera-benchmark|pipewire-video-capture|camera-preview|audio-capture|audio-playback|audio-system-capture|screen-capture|metal-self-test] [options]"
    );
    println!("  capabilities  probe the current host without opening media permissions");
    println!(
        "                Linux also tries bounded synthetic VA-API/NVENC/Vulkan Video H.264 probes when tools are installed"
    );
    println!("  linux-model   report the Linux evidence model without probing Linux APIs");
    println!("  camera-capture open a local camera stream and report received frames");
    println!(
        "  camera-roundtrip capture a real Linux camera, process YUYV with Vulkan when available, then H.264 encode/decode locally"
    );
    println!("  camera-benchmark run a headless native camera/video pipeline sample");
    println!("  pipewire-video-capture capture a PipeWire Video/Source node");
    println!("  camera-preview show the local camera in a native Metal/Vulkan window");
    println!("  audio-capture capture bounded microphone or system-audio blocks");
    println!("  audio-playback play a quiet 440 Hz tone through the default output");
    println!("  audio-system-capture capture system output with a native CoreAudio process tap");
    println!("  screen-capture capture a macOS display or Linux Portal stream");
    println!("  metal-self-test run an NV12-to-BGRA Metal compute diagnostic on synthetic pixels");
    println!("    --device N  camera index from the host capability report (default: 0)");
    println!("    camera-roundtrip accepts --frames N (default: 30) and --seconds N (default: 15)");
    println!(
        "    --require-vulkan fail instead of using the CPU fallback when Vulkan is unavailable"
    );
    println!(
        "    --cpu-only skip Vulkan video import/compute to exercise the CPU fallback explicitly"
    );
    println!(
        "    Linux mic: audio-capture --device SOURCE; system audio: audio-capture --system-audio --device SINK"
    );
    println!("    Linux audio-playback accepts optional --device SINK (PipeWire node id or name)");
    println!("    Linux pipewire-video-capture requires --device NODE (id, serial, or node name)");
    println!("    --device-id ID select a macOS camera by AVFoundation unique ID");
    println!("    camera-benchmark accepts --warmup-seconds N (default: 3)");
    println!("    camera-benchmark accepts --seconds N (default: 30) and --output PATH for JSON");
    #[cfg(target_os = "macos")]
    println!(
        "    camera-benchmark accepts --encode-route auto|direct|metal with --encode-fps N for H.264 Main"
    );
    println!(
        "    Linux camera-benchmark accepts --require-vulkan and measures camera→Vulkan→H.264 roundtrip"
    );
    println!(
        "    Linux camera-benchmark accepts --prefer-dma-buf to process native camera buffers directly when supported, with a measured fallback"
    );
    println!(
        "    macOS camera-benchmark accepts --pixel-format FOURCC --width N --height N [--fps N] to request an exact camera mode and optional fixed rate"
    );
    println!("    camera-preview accepts --seconds N (default: 0, until the window closes)");
    println!(
        "    --window-validation runs resize/fullscreen/minimize preview lifecycle checks (macOS and Linux)"
    );
    println!("    --display N macOS display index from capabilities (default: 0)");
    println!(
        "    --window ID capture an on-screen macOS application window by ScreenCaptureKit ID"
    );
    println!("    --seconds N capture duration in seconds (default: 5)");
    println!("    --metal     import each consumed frame into native Metal textures");
    println!("    --metal-process submit NV12 camera frames to bounded Metal compute");
    println!("    screen-capture accepts --display N, --window ID, or --pick on macOS");
    println!("    --pick opens Apple's system picker for a display, app, or window");
    println!("    discover ScreenCaptureKit window IDs with the capabilities command");
    println!("    camera-capture requests macOS camera authorization when needed");
    println!("    audio-capture requests macOS microphone authorization when needed");
    println!("    audio-playback generates a diagnostic tone; stop it with Ctrl-C");
    println!("    audio-system-capture requires macOS 14.2+ and system-audio recording permission");
    println!("    --display/--window require existing Screen Recording authorization");
    println!("    --pick opens the native picker and may show the macOS privacy prompt");
    println!("    Linux screen-capture opens the system Portal picker");
    println!("    screen-capture --window-only restricts the Portal picker to windows");
    println!(
        "    Linux screen-capture --continuous exercises the managed live Portal session for --seconds"
    );
    println!(
        "    Linux screen-capture --system-audio --device SINK captures screen and sink monitor together and reports PTS skew"
    );
    println!("    Linux camera capture uses V4L2 MMAP and reports owned CPU-copy bytes");
    println!(
        "    Linux camera-roundtrip reports DMA-BUF import, Vulkan YUYV→NV12, transfer copies, and H.264 backend metrics"
    );
}

#[cfg(target_os = "linux")]
fn run_linux_screen_system_audio_capture(seconds: u64, sink: &str) -> Result<(), String> {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
        time::Duration,
    };
    use superiorteams_media_engine::LinuxPipeWireAudioCaptureRequest;

    let duration = Duration::from_secs(seconds);
    let stop_audio = Arc::new(AtomicBool::new(false));
    let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
    let (audio_sender, audio_receiver) = mpsc::sync_channel(1);
    let worker_stop = Arc::clone(&stop_audio);
    let worker_sink = sink.to_owned();
    let audio_worker = thread::Builder::new()
        .name("lab-screen-audio-pipewire".to_owned())
        .spawn(move || {
            let mut audio = match MediaEngine::for_host().audio().start_system_audio_capture(
                "lab-screen-system-audio",
                LinuxPipeWireAudioCaptureRequest {
                    target_object: worker_sink.clone(),
                },
            ) {
                Ok(audio) => audio,
                Err(error) => {
                    let _ = ready_sender.send(Err(format!(
                        "could not start PipeWire sink monitor {worker_sink}: {error}"
                    )));
                    return;
                }
            };
            let _ = ready_sender.send(Ok(()));
            let mut timestamps: Vec<superiorteams_media_engine::core::audio::AudioBlockMetadata> =
                Vec::new();
            while !worker_stop.load(Ordering::Acquire) {
                match audio.next_audio_block(Duration::from_millis(25)) {
                    Ok(Some(block)) => timestamps.push(block.metadata()),
                    Ok(None) => {}
                    Err(_) if worker_stop.load(Ordering::Acquire) => break,
                    Err(error) => {
                        let _ = audio.stop();
                        let _ = audio_sender.send(Err(format!(
                            "PipeWire system-audio capture failed: {error}"
                        )));
                        return;
                    }
                }
            }
            let stop_result = audio
                .stop()
                .map_err(|error| format!("could not stop PipeWire sink monitor: {error}"));
            while let Some(block) = audio.try_next_block() {
                timestamps.push(block.metadata());
            }
            let _ = audio_sender.send(stop_result.map(|()| (audio.metrics(), timestamps)));
        })
        .map_err(|error| format!("could not start PipeWire audio worker: {error}"))?;
    ready_receiver
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| format!("PipeWire audio worker did not start: {error}"))??;

    // Keep the main-thread Wayland event loop alive while the unparented Portal
    // picker presents; the Portal owns the system consent window.
    let screen_result = linux_screen_picker::select_source_and_capture(duration, false)
        .map_err(|error| format!("Portal screen capture failed: {error}"));
    stop_audio.store(true, Ordering::Release);
    let audio_result = audio_receiver
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| format!("PipeWire audio worker did not stop: {error}"))?;
    audio_worker
        .join()
        .map_err(|_| "PipeWire audio worker panicked".to_owned())?;
    let (audio_metrics, audio_pts) = audio_result?;
    let screen = screen_result?;
    if audio_pts.is_empty() {
        return Err(format!(
            "PipeWire sink monitor {sink} returned no timestamped audio blocks"
        ));
    }

    let mut synchronization = superiorteams_media_engine::core::clock::AvSyncMonitor::default();
    let mut nearest_skew_ns = Vec::new();
    for frame in &screen.frames {
        let video = frame.metadata();
        if let Some(audio) = audio_pts
            .iter()
            .min_by_key(|audio| video.timestamp_ns.abs_diff(audio.timestamp_ns))
            && let Ok(observation) = synchronization.observe_pair(*audio, video)
        {
            nearest_skew_ns.push(observation.absolute_skew_ns);
        }
    }
    nearest_skew_ns.sort_unstable();

    println!(
        "Portal capture: {} frames returned, {}x{}",
        screen.metrics.frames_received, screen.metrics.width, screen.metrics.height
    );
    println!(
        "PipeWire sink monitor: {sink}; {} blocks, {} Hz, {} channel(s)",
        audio_metrics.blocks_received, audio_metrics.sample_rate_hz, audio_metrics.channels
    );
    println!(
        "PipeWire timestamps: screen metadata={} graph-clock={} local-fallback={}; audio metadata={} graph-clock={} local-fallback={}",
        screen.metrics.timestamp_metadata_buffers,
        screen.metrics.timestamp_pipewire_clock_buffers,
        screen.metrics.timestamp_fallbacks,
        audio_metrics.timestamp_metadata_buffers,
        audio_metrics.timestamp_pipewire_clock_buffers,
        audio_metrics.timestamp_fallbacks
    );
    if screen.metrics.timestamp_metadata_buffers + screen.metrics.timestamp_pipewire_clock_buffers
        > 0
        && audio_metrics.timestamp_metadata_buffers + audio_metrics.timestamp_pipewire_clock_buffers
            > 0
        && !nearest_skew_ns.is_empty()
    {
        let median = nearest_skew_ns[nearest_skew_ns.len() / 2];
        let maximum_nearest = nearest_skew_ns.last().copied().unwrap_or_default();
        let synchronization_metrics = synchronization.metrics();
        println!(
            "Nearest screen-frame to sink-audio PipeWire timestamp delta: median {:.3} ms, max {:.3} ms, max jitter {:.3} ms across {} known-clock pairs",
            median as f64 / 1_000_000.0,
            maximum_nearest as f64 / 1_000_000.0,
            synchronization_metrics.max_jitter_ns as f64 / 1_000_000.0,
            synchronization_metrics.samples,
        );
        println!(
            "This compares PipeWire buffer PTS or graph-clock timestamps; it does not measure acoustic/display end-to-end latency."
        );
    } else {
        let synchronization_metrics = synchronization.metrics();
        println!(
            "A/V skew is unverified because no screen/audio pair had a shared known clock domain ({} unknown-clock pairs, {} mismatched-clock pairs).",
            synchronization_metrics.unknown_clock_samples,
            synchronization_metrics.clock_domain_mismatches,
        );
    }
    println!(
        "Screen CPU copy bytes: {}; audio queue overflows: {}",
        screen.metrics.cpu_copy_bytes, audio_metrics.queue_overflows
    );
    if audio_metrics.blocks_received == 0 || screen.metrics.frames_received == 0 {
        return Err("one of the screen or system-audio streams delivered no buffers".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn run_linux_portal_screen_session(seconds: u64, window_only: bool) -> Result<(), String> {
    use std::{thread, time::Instant};
    use superiorteams_media_engine::{LinuxPortalScreenCaptureRequest, LinuxPortalSourceSelection};

    let request = LinuxPortalScreenCaptureRequest {
        selection: if window_only {
            LinuxPortalSourceSelection::Window
        } else {
            LinuxPortalSourceSelection::MonitorOrWindow
        },
    };
    let engine = MediaEngine::for_host();
    let mut capture = engine
        .screen_sharing()
        .start_capture("lab-linux-portal-session", request)
        .map_err(|error| format!("could not start the Portal screen session: {error}"))?;
    let deadline = Instant::now() + std::time::Duration::from_secs(seconds);
    let mut received_frames = 0_u64;
    let mut last_sequence = None;
    let mut last_size = None;
    while Instant::now() < deadline {
        match capture.try_next_screen_frame() {
            Ok(Some(frame)) => {
                let metadata = frame.metadata();
                received_frames = received_frames.saturating_add(1);
                last_sequence = Some(metadata.sequence);
                last_size = Some((metadata.format.width, metadata.format.height));
            }
            Ok(None) => thread::sleep(std::time::Duration::from_millis(2)),
            Err(error) => {
                let cleanup = capture.stop().err();
                return Err(match cleanup {
                    Some(cleanup) => format!("{error}; session cleanup also failed: {cleanup}"),
                    None => error.to_string(),
                });
            }
        }
    }
    let metrics = capture.metrics();
    capture
        .stop()
        .map_err(|error| format!("could not stop the Portal screen session: {error}"))?;
    println!("Portal source: {:?}", capture.screen_source());
    println!("Frames consumed: {received_frames}");
    println!(
        "Last sequence: {}",
        last_sequence.map_or_else(|| "none".to_owned(), |sequence| sequence.to_string())
    );
    println!(
        "Last frame size: {}",
        last_size.map_or_else(
            || "none".to_owned(),
            |(width, height)| format!("{width}x{height}")
        )
    );
    println!("Frames received by PipeWire: {}", metrics.frames_received);
    println!(
        "Frames dropped from bounded queue: {}",
        metrics.queue_dropped_oldest
    );
    println!("Native buffers held: {}", metrics.native_buffers_held);
    println!(
        "Native buffers released: {}",
        metrics.native_buffers_released
    );
    if received_frames == 0 {
        return Err("Portal session remained active but delivered no frames".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn run_linux_continuous_screen_audio_capture(
    seconds: u64,
    window_only: bool,
    sink: &str,
) -> Result<(), String> {
    use std::{collections::VecDeque, thread, time::Instant};
    use superiorteams_media_engine::NativePlatformAdapters;
    use superiorteams_media_engine::{
        LinuxPipeWireAudioCaptureRequest, LinuxPortalScreenCaptureRequest,
        LinuxPortalSourceSelection,
    };

    let adapters = NativePlatformAdapters;
    let engine = MediaEngine::for_host();
    let request = LinuxPortalScreenCaptureRequest {
        selection: if window_only {
            LinuxPortalSourceSelection::Window
        } else {
            LinuxPortalSourceSelection::MonitorOrWindow
        },
    };
    let mut capture = engine
        .screen_sharing()
        .start_capture_with_system_audio(
            &adapters,
            "lab-linux-screen-system-audio-session",
            request,
            LinuxPipeWireAudioCaptureRequest {
                target_object: sink.to_owned(),
            },
        )
        .map_err(|error| format!("could not start screen + PipeWire system audio: {error}"))?;

    let deadline = Instant::now() + std::time::Duration::from_secs(seconds);
    let mut recent_audio = VecDeque::with_capacity(128);
    let mut audio_blocks = 0_u64;
    let mut screen_frames = 0_u64;
    while Instant::now() < deadline {
        let mut made_progress = false;
        while let Some(block) = capture.try_next_system_audio_block() {
            made_progress = true;
            audio_blocks = audio_blocks.saturating_add(1);
            if recent_audio.len() == 128 {
                recent_audio.pop_front();
            }
            recent_audio.push_back(block.metadata());
        }
        match capture.try_next_screen_frame() {
            Ok(Some(frame)) => {
                made_progress = true;
                screen_frames = screen_frames.saturating_add(1);
                if let Some(audio) = recent_audio
                    .iter()
                    .min_by_key(|audio| audio.timestamp_ns.abs_diff(frame.metadata().timestamp_ns))
                {
                    let _ = capture.observe_synchronization_pair(*audio, frame.metadata());
                }
            }
            Ok(None) => {}
            Err(error) => {
                let cleanup = capture.stop().err();
                return Err(match cleanup {
                    Some(cleanup) => format!("{error}; session cleanup also failed: {cleanup}"),
                    None => error.to_string(),
                });
            }
        }
        if !made_progress {
            thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    let screen_metrics = capture.screen().metrics();
    let audio_metrics = capture.system_audio().metrics();
    let sync = capture.synchronization_metrics();
    capture
        .stop()
        .map_err(|error| format!("could not stop screen + system audio: {error}"))?;
    println!("Portal source: {:?}", capture.screen().screen_source());
    println!("PipeWire sink monitor: {sink}");
    println!("Continuous screen frames consumed: {screen_frames}");
    println!("Continuous system-audio blocks consumed: {audio_blocks}");
    println!(
        "PipeWire frames/blocks received: {}/{}",
        screen_metrics.frames_received, audio_metrics.blocks_received
    );
    println!(
        "Shared-clock A/V pairs: {}; mean absolute skew: {} ns; maximum skew: {} ns; maximum jitter: {} ns",
        sync.samples,
        sync.mean_absolute_skew_ns
            .map_or_else(|| "unavailable".into(), |value| value.to_string()),
        sync.max_absolute_skew_ns,
        sync.max_jitter_ns
    );
    println!(
        "Unverified pairs: {} unknown-clock, {} mismatched-clock, {} regressed",
        sync.unknown_clock_samples, sync.clock_domain_mismatches, sync.timestamp_regressions
    );
    println!(
        "Screen queue drops: {}; screen CPU-copy bytes: {}; audio queue overflows: {}",
        screen_metrics.queue_dropped_oldest,
        screen_metrics.cpu_copy_bytes,
        audio_metrics.queue_overflows
    );
    if screen_frames == 0 || audio_blocks == 0 {
        return Err(
            "one of the continuous screen or system-audio streams delivered no data".into(),
        );
    }
    Ok(())
}

fn run_pipewire_video_capture(seconds: u64, target_object: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let result = MediaEngine::for_host()
            .video()
            .capture_source((std::time::Duration::from_secs(seconds), target_object))?;
        let metrics = result.metrics;
        println!("PipeWire stream node: {}", metrics.stream_node_id);
        println!("Selected Video/Source: {target_object}");
        println!(
            "Negotiated format: {}x{}, SPA format {}",
            metrics.width, metrics.height, metrics.video_format_raw
        );
        println!("PipeWire buffers received: {}", metrics.frames_received);
        println!("CPU frames copied: {}", metrics.cpu_frames_copied);
        println!("Recent frames retained: {}", result.frames.len());
        println!("Payload bytes received: {}", metrics.payload_bytes_received);
        println!("Owned CPU copy bytes: {}", metrics.cpu_copy_bytes);
        println!("Frame copy failures: {}", metrics.frame_copy_failures);
        println!("Malformed buffers: {}", metrics.malformed_buffers);
        println!(
            "Buffers with PipeWire timestamp metadata: {}; fallback timestamps: {}",
            metrics.timestamp_metadata_buffers, metrics.timestamp_fallbacks
        );
        println!("Queue replaced oldest: {}", metrics.queue_dropped_oldest);
        println!(
            "Memory buffers: MemPtr {}, MemFd {}, DMA-BUF {}, MemId {}, invalid {}, unknown {}",
            metrics.buffer_data.mem_ptr,
            metrics.buffer_data.mem_fd,
            metrics.buffer_data.dma_buf,
            metrics.buffer_data.mem_id,
            metrics.buffer_data.invalid,
            metrics.buffer_data.unknown,
        );
        if result.frames.is_empty() {
            return Err("PipeWire stream delivered no mapped packed frames".into());
        }
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (seconds, target_object);
        Err("pipewire-video-capture is available only on Linux".into())
    }
}

#[cfg(target_os = "macos")]
fn run_metal_self_test() -> Result<(), String> {
    let processor = MediaEngine::for_host()
        .video()
        .open_processor()
        .map_err(|error| error.to_string())?;
    let result = processor
        .synthetic_nv12_diagnostic()
        .map_err(|error| error.to_string())?;
    println!("Metal compute: NV12 -> BGRA");
    println!("Synthetic frame: {}x{}", result.width, result.height);
    println!(
        "Compute dispatches completed: {}",
        result.compute_dispatches
    );
    println!(
        "Diagnostic CPU copies: {} bytes",
        result.adapter_cpu_copy_bytes
    );
    println!("Black BGRA: {:?}", result.black_pixel_bgra);
    println!("White BGRA: {:?}", result.white_pixel_bgra);
    println!(
        "Encoded dispatches: {}",
        processor.metrics().compute_dispatches_encoded
    );
    Ok(())
}

#[cfg(target_os = "linux")]
fn run_linux_audio_playback(seconds: u64, target_object: Option<&str>) -> Result<(), String> {
    let metrics = MediaEngine::for_host().audio().play_diagnostic_tone(
        std::time::Duration::from_secs(seconds),
        target_object.map(str::to_owned),
    )?;
    println!("PipeWire output stream node: {}", metrics.stream_node_id);
    println!(
        "PipeWire output: {} Hz, {} channel(s)",
        metrics.sample_rate_hz, metrics.channels
    );
    println!("Frames submitted: {}", metrics.frames_submitted);
    println!("Frames played: {}", metrics.frames_played);
    println!("Frames requested by PipeWire: {}", metrics.frames_requested);
    println!(
        "Silence frames due to underrun: {}",
        metrics.callback_silence_frames
    );
    println!("PipeWire callbacks: {}", metrics.callbacks);
    println!("Callback underflows: {}", metrics.callback_underflows);
    println!("Queue overflows: {}", metrics.queue_overflows);
    println!(
        "Buffer pool starvations: {}",
        metrics.buffer_pool_starvations
    );
    println!("Output buffer failures: {}", metrics.output_buffer_failures);
    Ok(())
}

fn run_audio_capture(
    seconds: u64,
    target_object: Option<&str>,
    system_audio: bool,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if system_audio {
            return Err("--system-audio is currently supported on Linux PipeWire only".into());
        }
        let _ = target_object;
        use std::time::{Duration, Instant};
        use superiorteams_media_engine::MacAudioCaptureConfig;

        eprintln!("Requesting macOS microphone authorization");
        let authorized = macos_preview::request_microphone_access_with_appkit()
            .map_err(|error| format!("could not request microphone access: {error}"))?;
        if !authorized {
            return Err("macOS microphone access was denied; allow it in System Settings".into());
        }
        eprintln!("Microphone authorization granted; starting CoreAudio input");

        let mut capture = MediaEngine::for_host()
            .audio()
            .start_microphone_capture("lab-microphone", MacAudioCaptureConfig::default())
            .map_err(|error| error.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut blocks = 0_u64;
        let mut frames = 0_u64;
        let mut peak = 0.0_f32;
        while Instant::now() < deadline {
            while let Some(block) = capture.try_next_block() {
                blocks += 1;
                frames += block.metadata().frames_per_channel as u64;
                for sample in block.samples() {
                    peak = peak.max(sample.abs());
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        capture.stop().map_err(|error| error.to_string())?;
        while let Some(block) = capture.try_next_block() {
            blocks += 1;
            frames += block.metadata().frames_per_channel as u64;
            for sample in block.samples() {
                peak = peak.max(sample.abs());
            }
        }
        let metrics = capture.metrics();
        if let Some(format) = capture.format() {
            println!(
                "CoreAudio input: {} Hz, {} channel(s)",
                format.sample_rate_hz(),
                format.channels()
            );
        }
        println!("Audio blocks consumed: {blocks}");
        println!("Frames per channel: {frames}");
        println!("Peak absolute sample: {peak:.6}");
        println!("CoreAudio callbacks: {}", metrics.callbacks);
        println!("Buffer pool starvations: {}", metrics.buffer_starvations);
        println!("Queue overflows: {}", metrics.queue_overflows);
        println!("Render failures: {}", metrics.render_failures);
        println!(
            "Last AudioUnitRender status: {}",
            metrics.last_render_status
        );
        println!(
            "Last AudioUnitRender bus: {}",
            metrics.last_render_bus_number
        );
        println!(
            "Last AudioUnitRender frame count: {}",
            metrics.last_render_frame_count
        );
        println!("Oversized callbacks: {}", metrics.oversized_callbacks);
        println!("Timestamp fallbacks: {}", metrics.timestamp_fallbacks);
        if blocks == 0 {
            return Err("no microphone blocks arrived during the capture interval".into());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    {
        let target_object = target_object.ok_or_else(|| {
            if system_audio {
                "Linux system audio capture requires --device SINK; use capabilities to find a PipeWire Audio/Sink node".to_owned()
            } else {
                "Linux microphone capture requires --device NODE; use capabilities to find a PipeWire Audio/Source node".to_owned()
            }
        })?;
        use std::time::{Duration, Instant};
        use superiorteams_media_engine::LinuxPipeWireAudioCaptureRequest;

        let engine = MediaEngine::for_host();
        let request = LinuxPipeWireAudioCaptureRequest {
            target_object: target_object.to_owned(),
        };
        let capture = if system_audio {
            engine
                .audio()
                .start_system_audio_capture("lab-system-audio", request)
        } else {
            engine
                .audio()
                .start_microphone_capture("lab-microphone", request)
        };
        let mut capture = capture.map_err(|error| error.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            if remaining.is_zero() {
                break;
            }
            let _ = capture.next_audio_block(remaining)?;
        }
        capture.stop().map_err(|error| error.to_string())?;
        while capture.try_next_block().is_some() {}
        let metrics = capture.metrics();
        if metrics.blocks_received == 0 {
            return Err(format!(
                "PipeWire {} stream delivered no F32LE blocks during {:?} (callbacks={}, negotiated_rate={}, negotiated_channels={}, malformed_buffers={})",
                if system_audio {
                    "sink monitor"
                } else {
                    "microphone"
                },
                Duration::from_secs(seconds),
                metrics.callbacks,
                metrics.sample_rate_hz,
                metrics.channels,
                metrics.malformed_buffers
            ));
        }
        println!(
            "PipeWire stream node: {}; selected {}: {target_object}",
            metrics.stream_node_id,
            if system_audio {
                "sink monitor"
            } else {
                "source"
            },
        );
        println!(
            "PipeWire input: {} Hz, {} channel(s)",
            metrics.sample_rate_hz, metrics.channels
        );
        println!("Audio blocks received: {}", metrics.blocks_received);
        println!("Frames per channel: {}", metrics.frames_per_channel);
        println!("Peak absolute sample: {:.6}", metrics.peak());
        println!("PipeWire callbacks: {}", metrics.callbacks);
        println!("Queue overflows: {}", metrics.queue_overflows);
        println!(
            "Buffer pool starvations: {}",
            metrics.buffer_pool_starvations
        );
        println!("Malformed buffers: {}", metrics.malformed_buffers);
        println!(
            "Buffers with PipeWire timestamp metadata: {}",
            metrics.timestamp_metadata_buffers
        );
        println!("Timestamp fallbacks: {}", metrics.timestamp_fallbacks);
        println!("PipeWire recovery attempts: {}", metrics.recovery_attempts);
        Ok(())
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (seconds, target_object, system_audio);
        Err("audio-capture is currently implemented for macOS and Linux only".into())
    }
}

#[cfg(target_os = "macos")]
fn run_macos_screen_capture(
    display_index: usize,
    window_id: Option<u32>,
    use_picker: bool,
    seconds: u64,
    metal_import: bool,
    metal_process: bool,
) -> Result<(), String> {
    use std::time::{Duration, Instant};
    use superiorteams_media_engine::host::MacScreenCaptureTarget;
    use superiorteams_media_engine::{MacScreenCaptureConfig, MacScreenCaptureRequest};

    let engine = MediaEngine::for_host();
    let importer = if metal_import {
        Some(
            engine
                .video()
                .open_frame_importer()
                .map_err(|error| format!("could not initialize Metal import: {error}"))?,
        )
    } else {
        None
    };
    let processor = if metal_process {
        Some(
            engine
                .video()
                .open_processor()
                .map_err(|error| format!("could not initialize Metal compute: {error}"))?,
        )
    } else {
        None
    };
    let mut capture = if use_picker {
        macos_screen_picker::select_content_and_start_capture(MacScreenCaptureConfig::default())?
    } else {
        // Window-specific ScreenCaptureKit filters use WindowServer APIs that
        // require AppKit to complete its launch lifecycle on the process main
        // thread. The CLI display-capture path remains headless.
        let _appkit_host = window_id
            .map(|_| macos_preview::initialize_appkit_host())
            .transpose()?;
        let config = MacScreenCaptureConfig::default();
        let request = match window_id {
            Some(id) => MacScreenCaptureRequest::Window(id, config),
            None => MacScreenCaptureRequest::Display(display_index, config),
        };
        engine
            .screen_sharing()
            .start_capture("lab-screen", request)
            .map_err(|error| error.to_string())?
    };
    let target = capture.screen_source().clone();
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut frames = 0_u64;
    let mut last_format = None;
    let mut imported = 0_u64;
    let mut last_plane_count = None;
    let mut pending_submissions = Vec::with_capacity(3);
    let mut pipeline_metrics = MetalPipelineLabMetrics::default();

    while Instant::now() < deadline {
        retire_metal_submissions(&mut pending_submissions, &mut pipeline_metrics, false)?;
        let (received, format, imports, plane_count) = consume_screen_frames(
            &engine,
            &mut capture,
            importer.as_ref(),
            processor.as_ref(),
            &mut pending_submissions,
            &mut pipeline_metrics,
        )?;
        frames += received;
        if format.is_some() {
            last_format = format;
        }
        imported += imports;
        if plane_count.is_some() {
            last_plane_count = plane_count;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    capture.stop().map_err(|error| error.to_string())?;
    retire_metal_submissions(&mut pending_submissions, &mut pipeline_metrics, false)?;
    let (received, format, imports, plane_count) = consume_screen_frames(
        &engine,
        &mut capture,
        importer.as_ref(),
        processor.as_ref(),
        &mut pending_submissions,
        &mut pipeline_metrics,
    )?;
    frames += received;
    if format.is_some() {
        last_format = format;
    }
    imported += imports;
    if plane_count.is_some() {
        last_plane_count = plane_count;
    }

    let metrics = capture.metrics();
    match &target {
        MacScreenCaptureTarget::Display(display) => println!(
            "ScreenCaptureKit display {}: {}x{} pixels",
            display.display_id, display.width_pixels, display.height_pixels
        ),
        MacScreenCaptureTarget::Window(window) => println!(
            "ScreenCaptureKit window {} ({}) from {}: {}x{} pixels",
            window.window_id,
            window.title.as_deref().unwrap_or("untitled"),
            window.application_name.as_deref().unwrap_or("unknown app"),
            window.width_pixels,
            window.height_pixels
        ),
        MacScreenCaptureTarget::Application(application) => println!(
            "ScreenCaptureKit application {} ({}) : {}x{} pixels",
            application.application_name,
            application.bundle_identifier,
            application.width_pixels,
            application.height_pixels
        ),
    }
    println!("Screen frames consumed: {frames}");
    println!("ScreenCaptureKit callbacks: {}", metrics.frames_received);
    println!(
        "ScreenCaptureKit non-complete callbacks: {}",
        metrics.frames_non_complete
    );
    println!(
        "ScreenCaptureKit callbacks missing status: {}",
        metrics.frames_missing_status
    );
    println!(
        "ScreenCaptureKit callbacks with unknown status: {}",
        metrics.frames_unknown_status
    );
    println!("Rejected screen frames: {}", metrics.frames_rejected);
    println!(
        "Frame queue replaced oldest: {}",
        metrics.queue.dropped_oldest
    );
    println!(
        "Deferred release queue overflows: {}",
        metrics.deferred_release_overflows
    );
    println!(
        "ScreenCaptureKit stream failures: {}",
        metrics.stream_failures
    );
    if let Some(error) = metrics.last_stream_error {
        println!("Last stream error: {error}");
    }
    if metal_import {
        println!("Metal texture imports: {imported}");
        if let Some(plane_count) = last_plane_count {
            println!("Last Metal frame planes: {plane_count}");
        }
    }
    if let Some(processor) = processor.as_ref() {
        retire_metal_submissions(&mut pending_submissions, &mut pipeline_metrics, true)?;
        let metrics = processor.metrics();
        println!(
            "Metal compute dispatches encoded: {}",
            metrics.compute_dispatches_encoded
        );
        println!("Metal frames submitted: {}", pipeline_metrics.submitted);
        println!("Metal GPU outputs retired: {}", pipeline_metrics.retired);
        println!(
            "Frames rejected by Metal in-flight limit: {}",
            pipeline_metrics.backpressured
        );
        println!("Metal frames still in flight: {}", metrics.frames_in_flight);
        print_color_conversion_resolution(&pipeline_metrics);
        if let Some((width, height)) = pipeline_metrics.last_output_size {
            println!("Last Metal output: {width}x{height} BGRA8 (GPU resident)");
        }
    }
    if let Some(format) = last_format {
        println!(
            "Last frame: {}x{} {:?}, {} bit, colorimetry {:?}",
            format.width, format.height, format.pixel_format, format.bit_depth, format.colorimetry
        );
    }
    if frames == 0 {
        return Err("no screen frames arrived during the capture interval".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn consume_screen_frames(
    engine: &MediaEngine,
    capture: &mut superiorteams_media_engine::ManagedScreenCapture<
        superiorteams_media_engine::host::MacScreenCapture,
    >,
    importer: Option<&superiorteams_media_engine::host::MacMetalFrameImporter>,
    processor: Option<&superiorteams_media_engine::host::MacMetalVideoProcessor>,
    pending_submissions: &mut Vec<superiorteams_media_engine::host::MacMetalVideoSubmission>,
    pipeline_metrics: &mut MetalPipelineLabMetrics,
) -> Result<
    (
        u64,
        Option<superiorteams_media_engine::core::frame::VideoFormat>,
        u64,
        Option<usize>,
    ),
    String,
> {
    let mut received = 0;
    let mut last_format = None;
    let mut imported = 0;
    let mut last_plane_count = None;
    while let Some(frame) = capture
        .try_next_screen_frame()
        .map_err(|error| error.to_string())?
    {
        received += 1;
        last_format = Some(frame.metadata().format.clone());
        let conversion =
            superiorteams_media_engine::host::MacMetalYuvConversion::resolve_colorimetry(
                frame.metadata().format.colorimetry,
            );
        if let Some(importer) = importer {
            let metal_frame = engine
                .video()
                .import_native_frame(importer, &frame)
                .map_err(|error| format!("Metal screen-frame import failed: {error}"))?;
            imported += 1;
            last_plane_count = Some(metal_frame.planes().len());
            if let Some(processor) = processor {
                pipeline_metrics.record_color_conversion(conversion);
                match engine
                    .video()
                    .submit_processing(processor, (metal_frame, conversion.conversion))
                {
                    Ok(submission) => {
                        pending_submissions.push(submission);
                        pipeline_metrics.submitted += 1;
                    }
                    Err(
                        superiorteams_media_engine::host::MacMetalVideoProcessError::FrameInFlightLimitReached,
                    ) => pipeline_metrics.backpressured += 1,
                    Err(error) => {
                        return Err(format!("Metal screen-frame processing failed: {error}"));
                    }
                }
            }
        }
    }
    Ok((received, last_format, imported, last_plane_count))
}

fn option_usize(args: &[String], name: &str, default: usize) -> Result<usize, String> {
    option_value(args, name, default)
}

fn camera_device_options(args: &[String]) -> Result<(usize, Option<String>), String> {
    let has_index = args.iter().any(|arg| arg == "--device");
    let device_id = option_optional_string(args, "--device-id")?;
    if has_index && device_id.is_some() {
        return Err("use either --device or --device-id, not both".into());
    }
    Ok((option_usize(args, "--device", 0)?, device_id))
}

fn option_optional_string(args: &[String], name: &str) -> Result<Option<String>, String> {
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(None);
    };
    let value = args
        .get(index + 1)
        .ok_or_else(|| format!("{name} requires a value"))?;
    if value.trim().is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    Ok(Some(value.clone()))
}

fn option_u64(args: &[String], name: &str, default: u64) -> Result<u64, String> {
    option_value(args, name, default)
}

fn option_value<T>(args: &[String], name: &str, default: T) -> Result<T, String>
where
    T: std::str::FromStr,
{
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(default);
    };
    let value = args
        .get(index + 1)
        .ok_or_else(|| format!("{name} requires a value"))?;
    value
        .parse()
        .map_err(|_| format!("invalid value for {name}: {value}"))
}

fn run_camera_capture(
    device_index: usize,
    device_id: Option<&str>,
    seconds: u64,
    metal_import: bool,
    metal_process: bool,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use std::time::{Duration, Instant};
        use superiorteams_media_engine::host::MacMetalVideoSubmission;
        use superiorteams_media_engine::{CameraAccess, MacCameraCaptureRequest};

        let engine = MediaEngine::for_host();
        let permission = engine
            .permissions()
            .request_permission(CameraAccess)
            .map_err(|error| format!("could not request camera access: {error}"))?;
        let authorized = permission
            .recv_timeout(Duration::from_secs(120))
            .map_err(|error| format!("waiting for macOS camera authorization failed: {error}"))?;
        if !authorized {
            return Err("macOS camera access was denied; allow access in System Settings".into());
        }
        let import_metal = metal_import || metal_process;
        let importer = if import_metal {
            Some(
                engine
                    .video()
                    .open_frame_importer()
                    .map_err(|error| format!("could not initialize Metal import: {error}"))?,
            )
        } else {
            None
        };
        let processor = if metal_process {
            Some(
                engine
                    .video()
                    .open_processor()
                    .map_err(|error| format!("could not initialize Metal compute: {error}"))?,
            )
        } else {
            None
        };
        let request = match device_id {
            Some(unique_id) => MacCameraCaptureRequest::by_unique_id(unique_id, 4),
            None => MacCameraCaptureRequest::by_index(device_index, 4),
        };
        let mut capture = engine
            .camera()
            .start_capture("lab-camera-capture", request)
            .map_err(|error| error.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut consumed = 0_u64;
        let mut last_format = None;
        let mut imported = 0_u64;
        let mut last_metal_planes = None;
        let mut pending_submissions: Vec<MacMetalVideoSubmission> = Vec::with_capacity(3);
        let mut pipeline_metrics = MetalPipelineLabMetrics::default();
        while Instant::now() < deadline {
            retire_metal_submissions(&mut pending_submissions, &mut pipeline_metrics, false)?;
            let (frames, format, imports, plane_count) = consume_camera_frames(
                &engine,
                &capture,
                importer.as_ref(),
                processor.as_ref(),
                &mut pending_submissions,
                &mut pipeline_metrics,
            )?;
            consumed += frames;
            if format.is_some() {
                last_format = format;
            }
            imported += imports;
            if plane_count.is_some() {
                last_metal_planes = plane_count;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        capture.stop().map_err(|error| error.to_string())?;
        let (frames, format, imports, plane_count) = consume_camera_frames(
            &engine,
            &capture,
            importer.as_ref(),
            processor.as_ref(),
            &mut pending_submissions,
            &mut pipeline_metrics,
        )?;
        consumed += frames;
        if format.is_some() {
            last_format = format;
        }
        imported += imports;
        if plane_count.is_some() {
            last_metal_planes = plane_count;
        }
        let metrics = capture.metrics();
        println!("Captured frames consumed: {consumed}");
        println!("AVFoundation callbacks: {}", metrics.frames_received);
        println!("Rejected frames: {}", metrics.frames_rejected);
        if let Some(fourcc) = metrics.last_pixel_format_fourcc {
            println!("Last AVFoundation Core Video pixel format: 0x{fourcc:08X}");
        }
        println!("Queue replaced oldest: {}", metrics.queue.dropped_oldest);
        println!(
            "Deferred release queue overflows: {}",
            metrics.deferred_release_overflows
        );
        if import_metal {
            println!("Metal texture imports: {imported}");
            if let Some(plane_count) = last_metal_planes {
                println!("Last Metal frame planes: {plane_count}");
            }
        }
        if let Some(processor) = processor.as_ref() {
            retire_metal_submissions(&mut pending_submissions, &mut pipeline_metrics, true)?;
            let metrics = processor.metrics();
            println!(
                "Metal compute dispatches encoded: {}",
                metrics.compute_dispatches_encoded
            );
            println!("Metal frames submitted: {}", pipeline_metrics.submitted);
            println!("Metal GPU outputs retired: {}", pipeline_metrics.retired);
            println!(
                "Frames rejected by Metal in-flight limit: {}",
                pipeline_metrics.backpressured
            );
            println!("Metal frames still in flight: {}", metrics.frames_in_flight);
            print_color_conversion_resolution(&pipeline_metrics);
            if let Some((width, height)) = pipeline_metrics.last_output_size {
                println!("Last Metal output: {width}x{height} BGRA8 (GPU resident)");
            }
        }
        if let Some(format) = last_format {
            println!(
                "Last frame: {}x{} {:?}, {} bit, colorimetry {:?}",
                format.width,
                format.height,
                format.pixel_format,
                format.bit_depth,
                format.colorimetry
            );
        }
        if consumed == 0 {
            return Err("no frames arrived during the capture interval".into());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    {
        use std::time::{Duration, Instant};
        use superiorteams_media_engine::LinuxCameraCaptureRequest;

        if device_id.is_some() {
            return Err("--device-id is currently supported only for macOS cameras".into());
        }
        if metal_import || metal_process {
            return Err(
                "--metal and --metal-process are currently available for macOS capture only".into(),
            );
        }
        let report = MediaEngine::for_host()
            .diagnostics()
            .discover_capabilities();
        let camera_paths: Vec<_> = report
            .records_for(ResourceKind::Camera)
            .filter(|record| {
                record.backend == "v4l2/pipewire" && record.evidence == EvidenceLevel::Probed
            })
            .filter_map(|record| record.facts.get("path").cloned())
            .collect();
        let path = camera_paths.get(device_index).ok_or_else(|| {
            if camera_paths.is_empty() {
                "no V4L2 camera could be opened; inspect `capabilities` for permission and device errors".to_owned()
            } else {
                format!(
                    "camera index {device_index} is out of range ({} usable V4L2 cameras)",
                    camera_paths.len()
                )
            }
        })?;
        let request_path = std::path::PathBuf::from(path);
        let mut capture = MediaEngine::for_host()
            .camera()
            .start_capture(
                "lab-camera-capture",
                LinuxCameraCaptureRequest {
                    device_path: request_path.clone(),
                    queue_capacity: 4,
                    mode: None,
                },
            )
            .map_err(|error| format!("could not start {path}: {error}"))?;
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut consumed = 0_u64;
        while Instant::now() < deadline {
            while capture.try_next_frame().is_some() {
                consumed += 1;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        capture
            .stop()
            .map_err(|error| format!("could not stop V4L2 stream: {error}"))?;
        while capture.try_next_frame().is_some() {
            consumed += 1;
        }
        let metrics = capture.metrics();
        println!("V4L2 device: {}", request_path.display());
        if let Some(format) = capture.negotiated_camera_format() {
            println!(
                "Last format: {}x{} {:?}, {} bit",
                format.width, format.height, format.pixel_format, format.bit_depth
            );
        }
        println!("Frames consumed: {consumed}");
        println!("Frames received: {}", metrics.frames_received);
        println!("Frames rejected: {}", metrics.frames_rejected);
        println!("Queue replaced oldest: {}", metrics.queue.dropped_oldest);
        println!("Owned CPU copy bytes: {}", metrics.owned_cpu_copy_bytes);
        println!(
            "Driver monotonic timestamps: {}; fallback timestamps: {}",
            metrics.driver_monotonic_timestamps, metrics.fallback_timestamps
        );
        println!(
            "V4L2 recovery: attempts={}, successes={}, failures={}, stable-identity path redirects={}, stale frames flushed={}",
            metrics.recovery_attempts,
            metrics.successful_recoveries,
            metrics.recovery_failures,
            metrics.recovery_path_redirects,
            metrics.recovery_stale_frames_flushed
        );
        if consumed == 0 {
            return Err("no camera frames arrived during the capture interval".into());
        }
        Ok(())
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (
            device_index,
            device_id,
            seconds,
            metal_import,
            metal_process,
        );
        Err("camera-capture is not implemented for this operating system".into())
    }
}

#[cfg(target_os = "linux")]
fn run_linux_camera_roundtrip(
    device_index: usize,
    device_id: Option<&str>,
    frame_limit: u64,
    seconds: u64,
    require_vulkan: bool,
    cpu_only: bool,
) -> Result<(), String> {
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };
    use superiorteams_media_engine::LinuxVulkanDmaBufImporter;
    use superiorteams_media_engine::{
        LinuxCameraCaptureRequest, LinuxVideoEncoderRequest, LinuxVulkanVideoProcessRequest,
        core::codec::{
            HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
        },
    };

    if device_id.is_some() {
        return Err("--device-id is currently supported only for macOS cameras".into());
    }
    let engine = MediaEngine::for_host();
    let report = engine.diagnostics().discover_capabilities();
    let camera_paths: Vec<_> = report
        .records_for(ResourceKind::Camera)
        .filter(|record| {
            record.backend == "v4l2/pipewire" && record.evidence == EvidenceLevel::Probed
        })
        .filter_map(|record| record.facts.get("path").cloned())
        .collect();
    let path = camera_paths.get(device_index).ok_or_else(|| {
        if camera_paths.is_empty() {
            "no V4L2 camera could be opened; inspect `capabilities` for permission and device errors".to_owned()
        } else {
            format!("camera index {device_index} is out of range ({} usable V4L2 cameras)", camera_paths.len())
        }
    })?;
    let path = PathBuf::from(path);
    let importer = (!cpu_only).then(LinuxVulkanDmaBufImporter::default);
    let importer_prepare_error = importer
        .as_ref()
        .and_then(|importer| importer.prepare().err());
    let (processor, processor_open_error) = if cpu_only {
        (None, Some("disabled by --cpu-only".to_owned()))
    } else {
        match engine.video().open_processor() {
            Ok(processor) => (Some(processor), None),
            Err(error) => (None, Some(error)),
        }
    };
    let mut capture = engine
        .camera()
        .start_capture(
            "lab-linux-camera-roundtrip",
            LinuxCameraCaptureRequest {
                device_path: path.clone(),
                queue_capacity: 6,
                mode: None,
            },
        )
        .map_err(|error| format!("could not start {}: {error}", path.display()))?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut encoder = None;
    let mut decoder = None;
    let mut input_frames = 0_u64;
    let mut packet_count = 0_u64;
    let mut decoded_count = 0_u64;
    let mut import_succeeded = 0_u64;
    let mut import_failed = 0_u64;
    let mut last_import_error = importer_prepare_error;
    let mut gpu_processed_frames = 0_u64;
    let mut gpu_process_failures = 0_u64;
    let mut gpu_source_bytes_read = 0_u64;
    let mut gpu_dmabuf_source_bytes_read = 0_u64;
    let mut gpu_dmabuf_adapter: Option<(String, String)> = None;
    let mut gpu_row_pack_bytes_copied = 0_u64;
    let mut gpu_upload_bytes = 0_u64;
    let mut gpu_readback_bytes = 0_u64;
    let mut gpu_last_error = None;

    while Instant::now() < deadline && input_frames < frame_limit {
        let mut saw_frame = false;
        while input_frames < frame_limit {
            let Some(frame) = capture.try_next_frame() else {
                break;
            };
            saw_frame = true;
            let native_submission = if let Some(importer) = importer.as_ref() {
                match engine.video().submit_native_processing(importer, &frame) {
                    Ok(submission) => {
                        import_succeeded += 1;
                        Some(submission)
                    }
                    Err(error) => {
                        import_failed += 1;
                        last_import_error = Some(error.clone());
                        if require_vulkan && processor.is_none() {
                            return Err(format!(
                                "required Vulkan processing could not import camera frame {}: {error}",
                                input_frames + 1
                            ));
                        }
                        None
                    }
                }
            } else {
                None
            };
            let encode_frame = if let Some(submission) = native_submission {
                gpu_dmabuf_adapter.get_or_insert_with(|| {
                    (
                        submission.metrics.adapter_name.clone(),
                        submission.metrics.adapter_driver.clone(),
                    )
                });
                gpu_processed_frames += submission.metrics.frames_processed;
                gpu_source_bytes_read += submission.metrics.source_bytes_read;
                gpu_dmabuf_source_bytes_read += submission.metrics.dma_buf_source_bytes_read;
                gpu_row_pack_bytes_copied += submission.metrics.row_pack_bytes_copied;
                gpu_upload_bytes += submission.metrics.upload_bytes;
                gpu_readback_bytes += submission.metrics.readback_bytes;
                submission.frame
            } else if let Some(processor) = processor.as_ref() {
                match engine.video().submit_processing(
                    processor,
                    LinuxVulkanVideoProcessRequest {
                        frame: frame.clone(),
                    },
                ) {
                    Ok(submission) => {
                        gpu_processed_frames += submission.metrics.frames_processed;
                        gpu_source_bytes_read += submission.metrics.source_bytes_read;
                        gpu_dmabuf_source_bytes_read +=
                            submission.metrics.dma_buf_source_bytes_read;
                        gpu_row_pack_bytes_copied += submission.metrics.row_pack_bytes_copied;
                        gpu_upload_bytes += submission.metrics.upload_bytes;
                        gpu_readback_bytes += submission.metrics.readback_bytes;
                        submission.frame
                    }
                    Err(error) => {
                        gpu_process_failures += 1;
                        gpu_last_error = Some(error.clone());
                        if require_vulkan {
                            return Err(format!(
                                "required Vulkan processing failed at input frame {}: {error}",
                                input_frames + 1
                            ));
                        }
                        frame
                    }
                }
            } else {
                if require_vulkan {
                    return Err(format!(
                        "Vulkan processing was required but no native importer or upload processor accepted camera frame {}: {}",
                        input_frames + 1,
                        processor_open_error
                            .as_deref()
                            .unwrap_or("no compatible Vulkan adapter")
                    ));
                }
                frame
            };
            if encoder.is_none() {
                let format = &encode_frame.metadata().format;
                if format.width % 2 != 0 || format.height % 2 != 0 {
                    return Err(format!(
                        "camera negotiated an odd frame size {}x{}, unsupported by H.264 I420",
                        format.width, format.height
                    ));
                }
                let config = VideoEncoderConfig::new(
                    VideoCodec::H264,
                    VideoCodecProfile::H264Baseline,
                    format.width,
                    format.height,
                    30,
                    1,
                    2_000_000,
                    30,
                    HardwareAccelerationPolicy::PreferHardware,
                )
                .map_err(|error| error.to_string())?;
                encoder = Some(
                    engine
                        .video()
                        .open_encoder(LinuxVideoEncoderRequest {
                            config,
                            packet_queue_capacity: 8,
                            max_packet_bytes: 16 * 1024 * 1024,
                        })
                        .map_err(|error| error.to_string())?,
                );
            }
            let current_encoder = encoder.as_mut().expect("encoder created above");
            engine
                .video()
                .submit_encoder_frame(current_encoder, &encode_frame)
                .map_err(|error| {
                    format!(
                        "H.264 encode failed at input frame {}: {error}",
                        input_frames + 1
                    )
                })?;
            input_frames += 1;
            consume_linux_camera_packets(
                &engine,
                current_encoder,
                &mut decoder,
                &mut packet_count,
                &mut decoded_count,
            )?;
        }
        if !saw_frame {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    capture
        .stop()
        .map_err(|error| format!("could not stop camera: {error}"))?;
    let camera_metrics = capture.metrics();
    if let Some(format) = capture.negotiated_camera_format() {
        println!(
            "Camera format: {}x{} {:?}, {} bit",
            format.width, format.height, format.pixel_format, format.bit_depth
        );
    }
    let encoder =
        encoder.ok_or_else(|| "camera did not deliver a frame before the deadline".to_owned())?;
    let mut encoder = encoder;
    engine
        .video()
        .finish_encoder(&mut encoder)
        .map_err(|error| error.to_string())?;
    consume_linux_camera_packets(
        &engine,
        &encoder,
        &mut decoder,
        &mut packet_count,
        &mut decoded_count,
    )?;
    let mut decoder =
        decoder.ok_or_else(|| "H.264 encoder emitted no SPS/PPS configuration".to_owned())?;
    engine
        .video()
        .finish_decoder(&mut decoder)
        .map_err(|error| error.to_string())?;
    while engine.video().try_next_decoded_frame(&decoder).is_some() {
        decoded_count += 1;
    }

    println!("Camera: {}", path.display());
    println!(
        "Source frames submitted: {input_frames}; V4L2 received: {}; capture queue drops: {}",
        camera_metrics.frames_received, camera_metrics.queue.dropped_oldest
    );
    println!(
        "V4L2 recovery: attempts={}, successes={}, failures={}, stable-identity path redirects={}, stale frames flushed={}",
        camera_metrics.recovery_attempts,
        camera_metrics.successful_recoveries,
        camera_metrics.recovery_failures,
        camera_metrics.recovery_path_redirects,
        camera_metrics.recovery_stale_frames_flushed
    );
    if cpu_only {
        println!("Native DMA-BUF processing: skipped (--cpu-only)");
    } else {
        println!(
            "Native DMA-BUF compute: {import_succeeded} frames processed directly, {import_failed} refused and sent through the measured upload fallback"
        );
    }
    if cpu_only {
        println!("Video processing path: CPU-only (--cpu-only)");
    } else if gpu_upload_bytes > 0 {
        if let Some(processor) = processor.as_ref() {
            println!(
                "Vulkan upload fallback processor used: {} ({}; {})",
                processor.adapter_name(),
                processor.adapter_driver(),
                processor.adapter_backend()
            );
        }
    } else if import_succeeded > 0 {
        println!("Vulkan processing path used: direct DMA-BUF import and compute");
        if let Some(processor) = processor.as_ref() {
            println!(
                "Vulkan upload fallback processor available but unused: {} ({}; {})",
                processor.adapter_name(),
                processor.adapter_driver(),
                processor.adapter_backend()
            );
        }
    } else if let Some(processor) = processor.as_ref() {
        println!(
            "Vulkan upload fallback processor available: {} ({}; {})",
            processor.adapter_name(),
            processor.adapter_driver(),
            processor.adapter_backend()
        );
    } else {
        println!(
            "Vulkan processor unavailable; CPU codec path selected: {}",
            processor_open_error
                .as_deref()
                .unwrap_or("no compatible adapter")
        );
    }
    println!(
        "Vulkan YUYV→NV12: {gpu_processed_frames} frames processed, {gpu_process_failures} processor fallback(s); CPU source read={gpu_source_bytes_read}, DMA-BUF shader input={gpu_dmabuf_source_bytes_read}, row-pack copies={gpu_row_pack_bytes_copied}, upload={gpu_upload_bytes}, processing readback={gpu_readback_bytes} bytes"
    );
    if let Some((adapter, driver)) = gpu_dmabuf_adapter {
        println!("Direct DMA-BUF Vulkan adapter: {adapter} ({driver})");
    }
    if let Some(error) = gpu_last_error {
        println!("Last Vulkan processing refusal: {error}");
    }
    if let Some(error) = last_import_error {
        println!("Last Vulkan import refusal: {error}");
    }
    println!(
        "H.264 backend: {:?}; packets: {packet_count}; decoded frames: {decoded_count}",
        encoder.backend()
    );
    let metrics = encoder.metrics();
    if let Some(reason) = &metrics.hardware_fallback_reason {
        println!("Hardware codec fallback: {reason}");
    }
    println!(
        "Encoder metrics: submitted={}, output={}, rate-control skips={}, queue drops={}, source bytes read={}, GPU readback bytes={}, conversion bytes written={}, hardware input bytes written={}, encoded payload bytes copied={}",
        metrics.frames_submitted,
        metrics.frames_output,
        metrics.frames_skipped,
        metrics.frames_dropped,
        metrics.source_bytes_read,
        metrics.gpu_readback_bytes,
        metrics.conversion_bytes_written,
        metrics.hardware_input_bytes_written,
        metrics.encoded_packet_bytes_copied
    );
    println!("H.264 decoder backend: {:?}", decoder.backend());
    if let Some(reason) = decoder.hardware_fallback_reason() {
        println!("Hardware decoder fallback: {reason}");
    }
    let decoder_metrics = decoder.metrics();
    println!(
        "Decoder metrics: output={}, dropped={}, input bytes written={}, NV12 output bytes copied={}, queued={}",
        decoder_metrics.frames_output,
        decoder_metrics.frames_dropped,
        decoder_metrics.hardware_input_bytes_written,
        decoder_metrics.hardware_output_bytes_copied,
        decoder_metrics.queued_frames
    );
    if decoded_count == 0 {
        return Err("H.264 roundtrip produced no decoded frames".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn consume_linux_camera_packets(
    engine: &MediaEngine,
    encoder: &superiorteams_media_engine::LinuxVideoEncoder,
    decoder: &mut Option<superiorteams_media_engine::LinuxVideoDecoder>,
    packet_count: &mut u64,
    decoded_count: &mut u64,
) -> Result<(), String> {
    use superiorteams_media_engine::LinuxVideoDecoderRequest;
    while let Some(packet) = engine.video().try_next_encoded_packet(encoder) {
        if decoder.is_none() {
            let stream_config = encoder
                .stream_config()
                .ok_or_else(|| "H.264 output packet arrived before SPS/PPS".to_owned())?;
            *decoder = Some(engine.video().open_decoder(LinuxVideoDecoderRequest {
                stream_config,
                acceleration: superiorteams_media_engine::core::codec::HardwareAccelerationPolicy::PreferHardware,
                frame_queue_capacity: 8,
            }).map_err(|error| error.to_string())?);
        }
        let decoder = decoder.as_mut().expect("decoder initialized above");
        engine
            .video()
            .submit_decoder_packet(decoder, &packet)
            .map_err(|error| format!("H.264 decode failed: {error}"))?;
        *packet_count += 1;
        while engine.video().try_next_decoded_frame(decoder).is_some() {
            *decoded_count += 1;
        }
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn run_linux_camera_roundtrip(
    _device_index: usize,
    _device_id: Option<&str>,
    _frame_limit: u64,
    _seconds: u64,
    _require_vulkan: bool,
    _cpu_only: bool,
) -> Result<(), String> {
    Err("camera-roundtrip is currently implemented for Linux only".into())
}

#[cfg(target_os = "macos")]
fn consume_camera_frames<C: superiorteams_media_engine::CameraCaptureSessionPort>(
    engine: &MediaEngine,
    capture: &superiorteams_media_engine::ManagedCameraCapture<C>,
    importer: Option<&superiorteams_media_engine::host::MacMetalFrameImporter>,
    processor: Option<&superiorteams_media_engine::host::MacMetalVideoProcessor>,
    pending_submissions: &mut Vec<superiorteams_media_engine::host::MacMetalVideoSubmission>,
    pipeline_metrics: &mut MetalPipelineLabMetrics,
) -> Result<
    (
        u64,
        Option<superiorteams_media_engine::core::frame::VideoFormat>,
        u64,
        Option<usize>,
    ),
    String,
> {
    let mut consumed = 0;
    let mut last_format = None;
    let mut imported = 0;
    let mut last_plane_count = None;
    while let Some(frame) = capture.try_next_frame() {
        consumed += 1;
        last_format = Some(frame.metadata().format.clone());
        let conversion =
            superiorteams_media_engine::host::MacMetalYuvConversion::resolve_colorimetry(
                frame.metadata().format.colorimetry,
            );
        if let Some(importer) = importer {
            let metal_frame = engine
                .video()
                .import_native_frame(importer, &frame)
                .map_err(|error| format!("Metal frame import failed: {error}"))?;
            imported += 1;
            last_plane_count = Some(metal_frame.planes().len());
            if let Some(processor) = processor {
                pipeline_metrics.record_color_conversion(conversion);
                match engine
                    .video()
                    .submit_processing(processor, (metal_frame, conversion.conversion))
                {
                    Ok(submission) => {
                        pending_submissions.push(submission);
                        pipeline_metrics.submitted += 1;
                    }
                    Err(superiorteams_media_engine::host::MacMetalVideoProcessError::FrameInFlightLimitReached) => {
                        pipeline_metrics.backpressured += 1;
                    }
                    Err(error) => {
                        return Err(format!("Metal frame processing failed: {error}"));
                    }
                }
            }
        }
    }
    Ok((consumed, last_format, imported, last_plane_count))
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct MetalPipelineLabMetrics {
    submitted: u64,
    retired: u64,
    backpressured: u64,
    last_output_size: Option<(u32, u32)>,
    matrix_fallback_frames: u64,
    range_fallback_frames: u64,
    last_color_conversion:
        Option<superiorteams_media_engine::host::MacMetalYuvConversionResolution>,
}

#[cfg(target_os = "macos")]
impl MetalPipelineLabMetrics {
    fn record_color_conversion(
        &mut self,
        resolution: superiorteams_media_engine::host::MacMetalYuvConversionResolution,
    ) {
        self.matrix_fallback_frames += u64::from(resolution.used_matrix_fallback);
        self.range_fallback_frames += u64::from(resolution.used_range_fallback);
        self.last_color_conversion = Some(resolution);
    }
}

#[cfg(target_os = "macos")]
fn print_color_conversion_resolution(metrics: &MetalPipelineLabMetrics) {
    println!(
        "YUV conversion metadata fallback decisions: matrix={}, range={}",
        metrics.matrix_fallback_frames, metrics.range_fallback_frames
    );
    if let Some(resolution) = metrics.last_color_conversion {
        println!(
            "Last YUV conversion: {:?}/{:?}; inferred matrix={}, inferred range={}",
            resolution.conversion.matrix,
            resolution.conversion.range,
            resolution.used_matrix_fallback,
            resolution.used_range_fallback
        );
    }
}

#[cfg(target_os = "macos")]
fn retire_metal_submissions(
    pending: &mut Vec<superiorteams_media_engine::host::MacMetalVideoSubmission>,
    metrics: &mut MetalPipelineLabMetrics,
    wait_for_all: bool,
) -> Result<(), String> {
    let mut index = 0;
    while index < pending.len() {
        if wait_for_all || pending[index].is_complete() {
            let submission = pending.swap_remove(index);
            let output = submission
                .wait()
                .map_err(|error| format!("Metal frame processing failed: {error}"))?;
            metrics.retired += 1;
            metrics.last_output_size = Some((output.width(), output.height()));
        } else {
            index += 1;
        }
    }
    Ok(())
}
