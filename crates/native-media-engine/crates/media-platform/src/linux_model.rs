//! Linux runtime evidence model and deterministic capability derivation.
//!
//! This module accepts results from native probes, not raw environment guesses.
//! The Linux adapter supplies these facts from active session, DBus, PipeWire,
//! V4L2 and GPU API connections. Tests cover the decision model on any host.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use superiorteams_media_core::capability::{
    CapabilityRecord, CapabilityReport, EvidenceLevel, ResourceKind,
};
use superiorteams_media_core::codec::HardwareAccelerationPolicy;

/// Permit an H.264 backend switch only while no output packet, queued packet,
/// or stream configuration has become visible to the caller.
pub const fn should_fallback_h264_before_output(
    policy: HardwareAccelerationPolicy,
    packets_emitted: u64,
    queued_packets: usize,
    stream_config_published: bool,
) -> bool {
    matches!(policy, HardwareAccelerationPolicy::PreferHardware)
        && packets_emitted == 0
        && queued_packets == 0
        && !stream_config_published
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum Probe<T> {
    #[default]
    NotAttempted,
    Unavailable(String),
    Advertised(T),
    Connected(T),
    Denied(String),
    Cancelled,
    Failed(String),
}

impl<T> Probe<T> {
    fn connected(&self) -> Option<&T> {
        match self {
            Self::Connected(value) => Some(value),
            _ => None,
        }
    }

    fn advertised(&self) -> Option<&T> {
        match self {
            Self::Advertised(value) | Self::Connected(value) => Some(value),
            _ => None,
        }
    }

    fn failure_reason(&self) -> Option<String> {
        match self {
            Self::Unavailable(reason) | Self::Denied(reason) | Self::Failed(reason) => {
                Some(reason.clone())
            }
            Self::Cancelled => Some("operation cancelled by the user".to_owned()),
            Self::NotAttempted => Some("probe not attempted".to_owned()),
            Self::Advertised(_) | Self::Connected(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinuxSession {
    Wayland,
    X11,
    XWayland,
    Mixed,
    Headless,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Desktop {
    Gnome,
    Kde,
    Wlroots,
    Other,
    Unknown,
}

/// The composed Linux desktop and audio-server profile selected from live
/// compositor and server probes. `PipeWirePulse` is classified as PipeWire
/// because it is a PulseAudio-protocol compatibility server backed by the
/// PipeWire graph, not a native PulseAudio daemon.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinuxMediaProfile {
    KdePipeWire,
    KdePulseAudio,
    GnomePipeWire,
    GnomePulseAudio,
}

impl LinuxMediaProfile {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KdePipeWire => "kde_pipewire",
            Self::KdePulseAudio => "kde_pulseaudio",
            Self::GnomePipeWire => "gnome_pipewire",
            Self::GnomePulseAudio => "gnome_pulseaudio",
        }
    }
}

/// Runtime compositor-family evidence. This is kept separate from desktop
/// environment hints because a name in an environment variable is not proof
/// that the corresponding compositor is active.
pub type CompositorProbe = Probe<Desktop>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalCaptureFailureStage {
    CreateSession,
    SelectSources,
    Start,
    OpenPipeWireRemote,
    ConnectPipeWire,
    CreateStream,
    ReceiveFrame,
    Timeout,
}

/// Outcome of an explicit XDG ScreenCast flow. Service/interface discovery is
/// tracked separately so merely finding the portal never implies consent.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum PortalCaptureOutcome {
    #[default]
    NotAttempted,
    AwaitingUserConsent,
    Cancelled,
    PermissionDenied(String),
    SessionCreated,
    RemoteFdUnavailable(String),
    InvalidStream(String),
    StreamStarted {
        pipewire_node_id: u32,
        first_frame_received: bool,
    },
    PermissionRevoked,
    Failed {
        stage: PortalCaptureFailureStage,
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireStreamState {
    Unconnected,
    Connecting,
    Paused,
    Streaming,
    Failed,
}

/// Tracks interruptions only after a stream was active. Initial negotiation
/// errors remain separate from a server/device interruption that can recover.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PipeWireStreamLifecycle {
    has_streamed: bool,
    interrupted: bool,
    failed_before_first_frame: bool,
}

impl PipeWireStreamLifecycle {
    pub fn observe(&mut self, state: PipeWireStreamState) {
        match state {
            PipeWireStreamState::Streaming if !self.interrupted => self.has_streamed = true,
            PipeWireStreamState::Failed if self.has_streamed => self.interrupted = true,
            PipeWireStreamState::Failed => self.failed_before_first_frame = true,
            PipeWireStreamState::Unconnected
            | PipeWireStreamState::Connecting
            | PipeWireStreamState::Paused
                if self.has_streamed =>
            {
                self.interrupted = true;
            }
            PipeWireStreamState::Unconnected
            | PipeWireStreamState::Connecting
            | PipeWireStreamState::Paused
            | PipeWireStreamState::Streaming => {}
        }
    }

    pub fn was_interrupted(self) -> bool {
        self.interrupted
    }

    pub fn failed_before_first_frame(self) -> bool {
        self.failed_before_first_frame
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireFailureKind {
    StreamInterrupted,
    FailedBeforeFirstFrame,
    NoFrames,
    UserCancelled,
    PermissionDenied,
    SetupFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireRecoveryAction {
    RecreatePortalSession,
    Stop,
}

pub const MAX_PIPEWIRE_PORTAL_RECOVERIES: u8 = 1;

/// Recovery is deliberately bounded and only repeats a system-mediated
/// Portal session after an already-active PipeWire stream is interrupted.
pub fn choose_pipewire_recovery(
    failure: PipeWireFailureKind,
    recoveries_attempted: u8,
) -> PipeWireRecoveryAction {
    if failure == PipeWireFailureKind::StreamInterrupted
        && recoveries_attempted < MAX_PIPEWIRE_PORTAL_RECOVERIES
    {
        PipeWireRecoveryAction::RecreatePortalSession
    } else {
        PipeWireRecoveryAction::Stop
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireVideoRecoveryAction {
    RecreateStream,
    Stop,
}

pub const MAX_PIPEWIRE_VIDEO_RECOVERIES: u8 = 1;

/// Retry a selected PipeWire video source once only after an active stream
/// is interrupted. The caller must permit recovery only when it can preserve
/// the source identity and reuse does not bypass a permission grant.
pub fn choose_pipewire_video_recovery(
    failure: PipeWireFailureKind,
    recoveries_attempted: u8,
    recovery_permitted: bool,
) -> PipeWireVideoRecoveryAction {
    if failure == PipeWireFailureKind::StreamInterrupted
        && recoveries_attempted < MAX_PIPEWIRE_VIDEO_RECOVERIES
        && recovery_permitted
    {
        PipeWireVideoRecoveryAction::RecreateStream
    } else {
        PipeWireVideoRecoveryAction::Stop
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireAudioRecoveryAction {
    ReconnectStream,
    Stop,
}

pub const MAX_PIPEWIRE_AUDIO_RECOVERIES: u8 = 1;

/// Stable PipeWire target returned by XDG ScreenCast v6, or the node-ID
/// fallback required for older portal implementations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeWireStreamTarget {
    NodeId(u32),
    ObjectSerial(u64),
}

pub fn choose_pipewire_stream_target(
    node_id: u32,
    object_serial: Option<u64>,
) -> Result<PipeWireStreamTarget, &'static str> {
    if node_id == 0 {
        return Err("Portal returned an invalid PipeWire node id (0)");
    }

    Ok(object_serial
        .map(PipeWireStreamTarget::ObjectSerial)
        .unwrap_or(PipeWireStreamTarget::NodeId(node_id)))
}

/// Audio may reconnect once only after the stream reached Streaming. Setup and
/// initial negotiation failures are not retried as if they were interruptions.
pub fn choose_pipewire_audio_recovery(
    stream_was_active: bool,
    recoveries_attempted: u8,
) -> PipeWireAudioRecoveryAction {
    if stream_was_active && recoveries_attempted < MAX_PIPEWIRE_AUDIO_RECOVERIES {
        PipeWireAudioRecoveryAction::ReconnectStream
    } else {
        PipeWireAudioRecoveryAction::Stop
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinuxScreenCaptureBackend {
    PortalPipeWire,
    X11CompositeSharedMemory,
    X11CompositeCpuReadback,
    X11RootCpuReadback,
}

impl LinuxScreenCaptureBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PortalPipeWire => "xdg-desktop-portal/pipewire",
            Self::X11CompositeSharedMemory => "x11-composite-mitshm",
            Self::X11CompositeCpuReadback => "x11-composite-cpu-readback",
            Self::X11RootCpuReadback => "x11-root-cpu-readback",
        }
    }
}

/// A route candidate selected from live runtime evidence. `evidence` records
/// how far the capture path progressed; an X11 extension query alone remains
/// advertised and never claims that a frame was captured.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinuxScreenCaptureRoute {
    pub backend: Option<LinuxScreenCaptureBackend>,
    pub evidence: EvidenceLevel,
    pub requires_user_consent: bool,
    /// `Some(true)` means the candidate necessarily reads pixels back to CPU.
    /// Portal buffer memory remains unknown until PipeWire negotiates it.
    pub cpu_readback: Option<bool>,
    pub damage_tracking: bool,
    pub cursor_tracking: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PipeWireNode {
    pub id: u32,
    pub media_class: String,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PipeWireServerIdentity {
    pub name: String,
    pub version: String,
}

/// Identity of an installed backend selected for a specific XDG Portal
/// interface. `Probe::Connected` additionally means its D-Bus name currently
/// has an owner; this does not imply that a capture stream is active.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PortalBackend {
    pub id: String,
    pub service_name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PortalBackendCandidate {
    pub backend: PortalBackend,
    pub supports_screencast: bool,
}

/// Resolve the configured ScreenCast provider from portals.conf and installed
/// backend metadata. A live D-Bus owner upgrades the result from Advertised to
/// Connected without starting a backend as a side effect.
pub fn select_screencast_portal_backend(
    config: Option<&str>,
    candidates: &[PortalBackendCandidate],
    active_services: &[String],
) -> Probe<PortalBackend> {
    let Some(config) = config else {
        return Probe::NotAttempted;
    };
    let Some(preferences) =
        portal_preferred_value(config, "org.freedesktop.impl.portal.ScreenCast")
            .or_else(|| portal_preferred_value(config, "default"))
    else {
        return Probe::NotAttempted;
    };

    let preferences = preferences
        .split(';')
        .map(str::trim)
        .filter(|value| !value.is_empty());
    for preference in preferences {
        if preference == "none" {
            return Probe::Unavailable("portals.conf disables the ScreenCast backend".to_owned());
        }

        let candidate = if preference == "*" {
            let mut matching: Vec<_> = candidates
                .iter()
                .filter(|candidate| candidate.supports_screencast)
                .collect();
            matching.sort_by(|left, right| left.backend.id.cmp(&right.backend.id));
            matching.into_iter().next()
        } else {
            candidates.iter().find(|candidate| {
                candidate.backend.id == preference && candidate.supports_screencast
            })
        };

        if let Some(candidate) = candidate {
            return if active_services
                .iter()
                .any(|service| service == &candidate.backend.service_name)
            {
                Probe::Connected(candidate.backend.clone())
            } else {
                Probe::Advertised(candidate.backend.clone())
            };
        }
    }

    Probe::Unavailable(
        "no configured Portal backend advertises the ScreenCast interface".to_owned(),
    )
}

fn portal_preferred_value(config: &str, key: &str) -> Option<String> {
    let mut in_preferred_section = false;
    for line in config.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_preferred_section = line[1..line.len() - 1].trim() == "preferred";
            continue;
        }
        if !in_preferred_section {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() == key {
            return Some(value.trim().to_owned());
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioServer {
    PipeWireNative,
    PipeWirePulse,
    PulseAudio,
    /// A working PulseAudio-protocol endpoint whose implementation did not
    /// identify itself as PulseAudio or PipeWire.
    PulseCompatible,
    Alsa,
    Jack,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AudioProbe {
    /// Connected only after querying the actual server identity.
    pub server: Probe<AudioServer>,
    pub input_stream: Probe<String>,
    pub output_stream: Probe<String>,
    /// Explicitly started PipeWire sink-monitor capture. Runtime inventory
    /// leaves this unattempted and reports sink monitors as advertised.
    #[serde(default)]
    pub system_audio_stream: Probe<String>,
    pub pulse_server_name: Option<String>,
    pub pulse_server_version: Option<String>,
    pub default_input_name: Option<String>,
    pub default_output_name: Option<String>,
    pub alsa_hardware_cards: Probe<Vec<String>>,
    pub jack_server: Probe<()>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CameraProbe {
    pub path: String,
    pub label: Option<String>,
    pub device_open: Probe<()>,
    pub stream_started: bool,
    pub single_planar_capture: bool,
    pub multi_planar_capture: bool,
    pub streaming_io: bool,
    pub formats: Vec<String>,
    pub formats_error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CodecProbe {
    pub name: String,
    pub advertised: bool,
    pub session_created: bool,
    pub active_in_pipeline: bool,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct GpuProbe {
    pub vendor: String,
    pub device: String,
    pub device_type: String,
    /// Vulkan driverVersion is vendor-specific; keep its raw integer instead
    /// of interpreting it as a common semantic version.
    pub driver_version_raw: Option<u32>,
    /// Vulkan's standard API version, formatted as major.minor.patch.
    pub api_version: Option<String>,
    pub vulkan_loader: Probe<()>,
    pub physical_device: Probe<()>,
    /// Device extensions enumerated from this Vulkan physical device.
    #[serde(default)]
    pub vulkan_device_extensions: Probe<Vec<String>>,
    /// Retained for compatibility with serialized runtime snapshots. True means
    /// a temporary logical device was created, not that it is active.
    #[serde(default)]
    pub logical_device_created: bool,
    /// Result of a bounded Vulkan logical-device/queue creation probe. A
    /// successful probe does not mean the device is active in a media path.
    #[serde(default)]
    pub logical_device_creation: Probe<()>,
    pub vaapi: Vec<CodecProbe>,
    pub nvenc: Vec<CodecProbe>,
    pub nvdec: Vec<CodecProbe>,
    pub active_in_pipeline: bool,
}

pub const VK_KHR_EXTERNAL_MEMORY_FD: &str = "VK_KHR_external_memory_fd";
pub const VK_EXT_EXTERNAL_MEMORY_DMA_BUF: &str = "VK_EXT_external_memory_dma_buf";
pub const VK_EXT_IMAGE_DRM_FORMAT_MODIFIER: &str = "VK_EXT_image_drm_format_modifier";
pub const VK_KHR_VIDEO_QUEUE: &str = "VK_KHR_video_queue";
pub const VK_KHR_VIDEO_ENCODE_QUEUE: &str = "VK_KHR_video_encode_queue";
pub const VK_KHR_VIDEO_DECODE_QUEUE: &str = "VK_KHR_video_decode_queue";
pub const VK_KHR_VIDEO_ENCODE_H264: &str = "VK_KHR_video_encode_h264";
pub const VK_KHR_VIDEO_DECODE_H264: &str = "VK_KHR_video_decode_h264";

/// This reports only that the extension set needed for a DMA-BUF image import
/// is advertised. Format/modifier support, handles, device compatibility,
/// fences, and a successful import still need runtime probes.
pub fn vulkan_dmabuf_image_import_extensions_advertised(extensions: &[String]) -> bool {
    [
        VK_KHR_EXTERNAL_MEMORY_FD,
        VK_EXT_EXTERNAL_MEMORY_DMA_BUF,
        VK_EXT_IMAGE_DRM_FORMAT_MODIFIER,
    ]
    .into_iter()
    .all(|required| extensions.iter().any(|extension| extension == required))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DmaBufProbe {
    pub format: String,
    pub modifier: u64,
    pub producer_exported: bool,
    pub consumer_imported: bool,
    pub synchronization_verified: bool,
    pub active_in_pipeline: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LinuxRuntimeSnapshot {
    pub wayland_connection: Probe<()>,
    pub x11_connection: Probe<()>,
    /// Must come from an X server probe, not only environment variables.
    pub xwayland_server_marker: Probe<bool>,
    /// Session metadata is a hint and is reported as Advertised.
    pub desktop_hint: Desktop,
    /// Raw session values retained for diagnostics only.
    pub environment_hints: BTreeMap<String, String>,
    /// X11 extension availability; this is an inventory, not proof that a
    /// capture path or shared-memory transfer can actually run.
    pub x11_extensions: BTreeMap<String, Probe<bool>>,
    /// A connection or advertised protocol/service that identifies a
    /// compositor family. Wlroots-compatible protocols are not proof that a
    /// specific wlroots compositor is running.
    pub compositor_probe: CompositorProbe,
    /// Protocol globals observed on an established Wayland connection.
    pub wayland_protocols: Vec<String>,
    pub portal_service: Probe<()>,
    pub portal_screencast_interface: Probe<u32>,
    #[serde(default)]
    pub portal_screencast_backend: Probe<PortalBackend>,
    pub portal_capture: PortalCaptureOutcome,
    pub pipewire_server: Probe<()>,
    pub pipewire_server_identity: Probe<PipeWireServerIdentity>,
    pub pipewire_nodes: Vec<PipeWireNode>,
    pub pipewire_stream: Probe<()>,
    pub audio: AudioProbe,
    /// Outcome of scanning the host's V4L2 device directory, separate from
    /// per-device open/format results in `cameras`.
    pub camera_inventory: Probe<()>,
    pub cameras: Vec<CameraProbe>,
    pub gpus: Vec<GpuProbe>,
    pub dmabuf: Vec<DmaBufProbe>,
}

impl Default for LinuxRuntimeSnapshot {
    fn default() -> Self {
        Self {
            wayland_connection: Probe::NotAttempted,
            x11_connection: Probe::NotAttempted,
            xwayland_server_marker: Probe::NotAttempted,
            desktop_hint: Desktop::Unknown,
            environment_hints: BTreeMap::new(),
            x11_extensions: BTreeMap::new(),
            compositor_probe: Probe::NotAttempted,
            wayland_protocols: Vec::new(),
            portal_service: Probe::NotAttempted,
            portal_screencast_interface: Probe::NotAttempted,
            portal_screencast_backend: Probe::NotAttempted,
            portal_capture: PortalCaptureOutcome::NotAttempted,
            pipewire_server: Probe::NotAttempted,
            pipewire_server_identity: Probe::NotAttempted,
            pipewire_nodes: Vec::new(),
            pipewire_stream: Probe::NotAttempted,
            audio: AudioProbe {
                server: Probe::NotAttempted,
                input_stream: Probe::NotAttempted,
                output_stream: Probe::NotAttempted,
                system_audio_stream: Probe::NotAttempted,
                pulse_server_name: None,
                pulse_server_version: None,
                default_input_name: None,
                default_output_name: None,
                alsa_hardware_cards: Probe::NotAttempted,
                jack_server: Probe::NotAttempted,
            },
            camera_inventory: Probe::NotAttempted,
            cameras: Vec::new(),
            gpus: Vec::new(),
            dmabuf: Vec::new(),
        }
    }
}

pub fn classify_session(snapshot: &LinuxRuntimeSnapshot) -> LinuxSession {
    let wayland = matches!(&snapshot.wayland_connection, Probe::Connected(()));
    let x11 = matches!(&snapshot.x11_connection, Probe::Connected(()));
    let xwayland = snapshot.xwayland_server_marker.connected() == Some(&true);
    let native_x11 = snapshot.xwayland_server_marker.connected() == Some(&false);

    match (wayland, x11, xwayland) {
        (true, true, true) => LinuxSession::XWayland,
        (true, true, false) if native_x11 => LinuxSession::Mixed,
        (true, false, _) => LinuxSession::Wayland,
        (false, true, false) if native_x11 => LinuxSession::X11,
        (false, false, false)
            if matches!(&snapshot.wayland_connection, Probe::Unavailable(_))
                && matches!(&snapshot.x11_connection, Probe::Unavailable(_)) =>
        {
            LinuxSession::Headless
        }
        _ => LinuxSession::Unknown,
    }
}

/// Select one of the supported KDE/GNOME × PipeWire/PulseAudio profiles only
/// when both desktop and audio-server identities come from live probes.
/// Environment hints can reject contradictory evidence, but cannot select a
/// profile on their own.
pub fn select_linux_media_profile(snapshot: &LinuxRuntimeSnapshot) -> Probe<LinuxMediaProfile> {
    let session = classify_session(snapshot);
    if matches!(session, LinuxSession::Unknown | LinuxSession::Headless) {
        return Probe::Unavailable(format!(
            "a connected graphical session is required; observed {session:?}"
        ));
    }

    let desktop = match &snapshot.compositor_probe {
        Probe::Connected(desktop) => *desktop,
        Probe::Advertised(_) => {
            return Probe::Unavailable(
                "compositor family is only advertised, not confirmed by a live probe".into(),
            );
        }
        Probe::NotAttempted => return Probe::NotAttempted,
        Probe::Unavailable(reason) => return Probe::Unavailable(reason.clone()),
        Probe::Denied(reason) => return Probe::Denied(reason.clone()),
        Probe::Cancelled => return Probe::Cancelled,
        Probe::Failed(reason) => return Probe::Failed(reason.clone()),
    };
    if !matches!(desktop, Desktop::Kde | Desktop::Gnome) {
        return Probe::Unavailable(format!(
            "the live compositor {desktop:?} is outside the KDE/GNOME media profiles"
        ));
    }

    let diagnostics = session_environment_diagnostics(snapshot);
    let contradictions = diagnostics
        .iter()
        .filter(|(_, status)| status.starts_with("mismatch"))
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    if !contradictions.is_empty() {
        return Probe::Failed(format!(
            "environment hints contradict live session probes: {}",
            contradictions.join(", ")
        ));
    }

    let audio_server = match &snapshot.audio.server {
        Probe::Connected(server) => *server,
        Probe::Advertised(_) => {
            return Probe::Unavailable(
                "audio server is only advertised, not confirmed by a live identity query".into(),
            );
        }
        Probe::NotAttempted => return Probe::NotAttempted,
        Probe::Unavailable(reason) => return Probe::Unavailable(reason.clone()),
        Probe::Denied(reason) => return Probe::Denied(reason.clone()),
        Probe::Cancelled => return Probe::Cancelled,
        Probe::Failed(reason) => return Probe::Failed(reason.clone()),
    };
    let pipewire = match audio_server {
        AudioServer::PipeWireNative | AudioServer::PipeWirePulse => true,
        AudioServer::PulseAudio => false,
        AudioServer::PulseCompatible | AudioServer::Alsa | AudioServer::Jack => {
            return Probe::Unavailable(format!(
                "audio backend {audio_server:?} does not identify a KDE/GNOME PipeWire or PulseAudio profile"
            ));
        }
    };

    let profile = match (desktop, pipewire) {
        (Desktop::Kde, true) => LinuxMediaProfile::KdePipeWire,
        (Desktop::Kde, false) => LinuxMediaProfile::KdePulseAudio,
        (Desktop::Gnome, true) => LinuxMediaProfile::GnomePipeWire,
        (Desktop::Gnome, false) => LinuxMediaProfile::GnomePulseAudio,
        (Desktop::Wlroots | Desktop::Other | Desktop::Unknown, _) => unreachable!(),
    };
    Probe::Connected(profile)
}

/// Compare session environment hints with live connection and compositor probes.
/// Environment variables remain advisory: they cannot turn an unavailable or
/// ambiguous native probe into proof of a session.
pub fn session_environment_diagnostics(
    snapshot: &LinuxRuntimeSnapshot,
) -> BTreeMap<String, String> {
    let mut diagnostics = BTreeMap::new();
    let wayland_connected = matches!(&snapshot.wayland_connection, Probe::Connected(()));
    let x11_connected = matches!(&snapshot.x11_connection, Probe::Connected(()));
    let xwayland = snapshot.xwayland_server_marker.connected().copied();

    let session_type = snapshot
        .environment_hints
        .get("XDG_SESSION_TYPE")
        .map(|value| value.trim().to_ascii_lowercase());
    let session_type_status = match session_type.as_deref() {
        Some("wayland") if wayland_connected => "matches_live_probe",
        Some("wayland")
            if matches!(
                &snapshot.wayland_connection,
                Probe::Unavailable(_) | Probe::Failed(_)
            ) =>
        {
            "mismatch_unreachable"
        }
        Some("x11" | "xorg") if wayland_connected && x11_connected => "mixed_or_nested",
        Some("x11" | "xorg") if !wayland_connected && x11_connected && xwayland == Some(false) => {
            "matches_live_probe"
        }
        Some("x11" | "xorg")
            if wayland_connected
                || matches!(
                    snapshot.x11_connection,
                    Probe::Unavailable(_) | Probe::Failed(_)
                ) =>
        {
            "mismatch_live_probe"
        }
        Some("wayland" | "x11" | "xorg") => "probe_incomplete",
        Some(_) => "unrecognized",
        None => "not_set",
    };
    diagnostics.insert("XDG_SESSION_TYPE".into(), session_type_status.into());

    let wayland_hint = snapshot.environment_hints.contains_key("WAYLAND_DISPLAY");
    let wayland_socket_hint = snapshot.environment_hints.contains_key("WAYLAND_SOCKET");
    let wayland_status = match (wayland_hint, wayland_socket_hint, wayland_connected) {
        (true, _, true) => "matches_live_probe",
        (false, true, true) => "connected_via_wayland_socket",
        (false, false, true) => "connected_without_explicit_hint",
        (true, _, false)
            if matches!(
                &snapshot.wayland_connection,
                Probe::Unavailable(_) | Probe::Failed(_)
            ) =>
        {
            "mismatch_unreachable"
        }
        (true, _, false) => "probe_incomplete",
        (false, true, false)
            if matches!(
                snapshot.wayland_connection,
                Probe::Unavailable(_) | Probe::Failed(_)
            ) =>
        {
            "mismatch_unreachable"
        }
        (false, true, false) => "probe_incomplete",
        (false, false, false) => "not_set",
    };
    diagnostics.insert("WAYLAND_DISPLAY_OR_SOCKET".into(), wayland_status.into());

    let display_hint = snapshot.environment_hints.contains_key("DISPLAY");
    let display_status = match (display_hint, x11_connected) {
        (true, true) => "matches_live_probe",
        (true, false)
            if matches!(
                &snapshot.x11_connection,
                Probe::Unavailable(_) | Probe::Failed(_)
            ) =>
        {
            "mismatch_unreachable"
        }
        (true, false) => "probe_incomplete",
        (false, true) => "connected_without_explicit_hint",
        (false, false) => "not_set",
    };
    diagnostics.insert("DISPLAY".into(), display_status.into());

    let desktop_status = match snapshot.environment_hints.get("XDG_CURRENT_DESKTOP") {
        Some(_) => match &snapshot.compositor_probe {
            Probe::Connected(desktop) if *desktop == snapshot.desktop_hint => "matches_live_probe",
            Probe::Connected(_) if snapshot.desktop_hint != Desktop::Unknown => {
                "mismatch_live_probe"
            }
            Probe::Advertised(_) => "probe_incomplete",
            _ => "unverified",
        },
        None => "not_set",
    };
    diagnostics.insert("XDG_CURRENT_DESKTOP".into(), desktop_status.into());
    diagnostics
}

/// Resolve the Linux compositor family from live D-Bus owner checks and
/// compositor-specific Wayland protocols. Environment variables remain hints
/// and are intentionally not inputs to this function.
pub fn classify_linux_compositor(
    mutter_owner: bool,
    gnome_shell_owner: bool,
    kwin_owner: bool,
    wayland_protocols: &[String],
) -> CompositorProbe {
    if mutter_owner || gnome_shell_owner {
        Probe::Connected(Desktop::Gnome)
    } else if kwin_owner {
        Probe::Connected(Desktop::Kde)
    } else if wayland_protocols.iter().any(|protocol| {
        protocol == "zwlr_screencopy_manager_v1" || protocol == "zwlr_output_manager_v1"
    }) {
        Probe::Advertised(Desktop::Wlroots)
    } else {
        Probe::NotAttempted
    }
}

/// Choose the safest currently supportable Linux screen-capture route.
/// Wayland and XWayland require the user's Portal picker; they never silently
/// fall back to direct X11 after a cancel, denial, or Portal failure. Native
/// X11 may use direct X11 only when the Portal is unavailable before consent.
pub fn select_linux_screen_capture_route(
    snapshot: &LinuxRuntimeSnapshot,
) -> LinuxScreenCaptureRoute {
    let session = classify_session(snapshot);
    let portal_available = portal_available(snapshot);

    match session {
        LinuxSession::Wayland | LinuxSession::XWayland | LinuxSession::Mixed => {
            if portal_available {
                portal_route(&snapshot.portal_capture)
            } else {
                unavailable_portal_route(snapshot)
            }
        }
        LinuxSession::X11 => match &snapshot.portal_capture {
            PortalCaptureOutcome::Cancelled => no_route(
                EvidenceLevel::Unknown,
                "user cancelled the ScreenCast picker; direct X11 fallback was suppressed".into(),
            ),
            PortalCaptureOutcome::PermissionDenied(reason) => no_route(
                EvidenceLevel::Failed,
                format!("ScreenCast permission denied; direct X11 fallback was suppressed: {reason}"),
            ),
            PortalCaptureOutcome::PermissionRevoked => no_route(
                EvidenceLevel::Failed,
                "ScreenCast permission was revoked; direct X11 fallback was suppressed".into(),
            ),
            outcome if !matches!(outcome, PortalCaptureOutcome::NotAttempted)
                && !portal_available => no_route(
                    EvidenceLevel::Failed,
                    "Portal capture was attempted but its service/interface is unavailable; direct X11 fallback was suppressed".into(),
                ),
            _ if portal_available => portal_route(&snapshot.portal_capture),
            PortalCaptureOutcome::NotAttempted if portal_is_known_unavailable(snapshot) => {
                x11_capture_route(snapshot)
            }
            PortalCaptureOutcome::NotAttempted => no_route(
                EvidenceLevel::Unknown,
                "Portal availability has not been probed; no capture route selected".into(),
            ),
            _ => portal_route(&snapshot.portal_capture),
        },
        LinuxSession::Headless | LinuxSession::Unknown => no_route(
            EvidenceLevel::Unknown,
            format!("no screen-capture route for {session:?} session"),
        ),
    }
}

fn portal_is_known_unavailable(snapshot: &LinuxRuntimeSnapshot) -> bool {
    matches!(
        &snapshot.portal_service,
        Probe::Unavailable(_) | Probe::Failed(_) | Probe::Denied(_)
    ) || matches!(
        &snapshot.portal_screencast_interface,
        Probe::Unavailable(_) | Probe::Failed(_) | Probe::Denied(_)
    ) || matches!(
        &snapshot.portal_screencast_interface,
        Probe::Connected(0) | Probe::Advertised(0)
    )
}

fn portal_available(snapshot: &LinuxRuntimeSnapshot) -> bool {
    snapshot.portal_service.advertised().is_some()
        && snapshot
            .portal_screencast_interface
            .advertised()
            .is_some_and(|version| *version > 0)
}

fn portal_route(outcome: &PortalCaptureOutcome) -> LinuxScreenCaptureRoute {
    let (evidence, requires_user_consent, reason) = match outcome {
        PortalCaptureOutcome::NotAttempted => (
            EvidenceLevel::Advertised,
            true,
            Some(
                "Portal Screencast is available; user consent and a stream probe are required"
                    .into(),
            ),
        ),
        PortalCaptureOutcome::AwaitingUserConsent => (
            EvidenceLevel::Advertised,
            true,
            Some("waiting for user consent in the system ScreenCast picker".into()),
        ),
        PortalCaptureOutcome::Cancelled => {
            return no_route(
                EvidenceLevel::Unknown,
                "user cancelled the ScreenCast picker".into(),
            );
        }
        PortalCaptureOutcome::PermissionDenied(reason) => {
            return no_route(
                EvidenceLevel::Failed,
                format!("ScreenCast permission denied: {reason}"),
            );
        }
        PortalCaptureOutcome::SessionCreated => (
            EvidenceLevel::Probed,
            false,
            Some("Portal session created; waiting for a PipeWire stream and frame".into()),
        ),
        PortalCaptureOutcome::RemoteFdUnavailable(reason) => {
            return no_route(
                EvidenceLevel::Failed,
                format!("Portal PipeWire remote FD unavailable: {reason}"),
            );
        }
        PortalCaptureOutcome::InvalidStream(reason) => {
            return no_route(
                EvidenceLevel::Failed,
                format!("Portal returned an invalid stream: {reason}"),
            );
        }
        PortalCaptureOutcome::StreamStarted {
            pipewire_node_id: 0,
            ..
        } => {
            return no_route(
                EvidenceLevel::Failed,
                "Portal returned an invalid PipeWire node id (0)".into(),
            );
        }
        PortalCaptureOutcome::StreamStarted {
            first_frame_received: true,
            ..
        } => (EvidenceLevel::Active, false, None),
        PortalCaptureOutcome::StreamStarted {
            first_frame_received: false,
            ..
        } => (
            EvidenceLevel::Probed,
            false,
            Some("PipeWire stream started; waiting for its first frame".into()),
        ),
        PortalCaptureOutcome::PermissionRevoked => {
            return no_route(
                EvidenceLevel::Failed,
                "ScreenCast permission was revoked".into(),
            );
        }
        PortalCaptureOutcome::Failed { stage, reason } => {
            return no_route(
                EvidenceLevel::Failed,
                format!("Portal {stage:?} failed: {reason}"),
            );
        }
    };

    LinuxScreenCaptureRoute {
        backend: Some(LinuxScreenCaptureBackend::PortalPipeWire),
        evidence,
        requires_user_consent,
        cpu_readback: None,
        damage_tracking: false,
        cursor_tracking: false,
        reason,
    }
}

fn unavailable_portal_route(snapshot: &LinuxRuntimeSnapshot) -> LinuxScreenCaptureRoute {
    let version_zero = matches!(
        &snapshot.portal_screencast_interface,
        Probe::Connected(0) | Probe::Advertised(0)
    );
    let reason = if version_zero {
        "ScreenCast interface reported unsupported version 0".into()
    } else {
        snapshot
            .portal_screencast_interface
            .failure_reason()
            .or_else(|| snapshot.portal_service.failure_reason())
            .unwrap_or_else(|| "Portal ScreenCast availability was not probed".into())
    };
    let evidence = match (
        &snapshot.portal_service,
        &snapshot.portal_screencast_interface,
    ) {
        (_, Probe::Connected(0) | Probe::Advertised(0)) => EvidenceLevel::Failed,
        (_, Probe::Unavailable(_) | Probe::Failed(_) | Probe::Denied(_))
        | (Probe::Unavailable(_) | Probe::Failed(_) | Probe::Denied(_), _) => EvidenceLevel::Failed,
        _ => EvidenceLevel::Unknown,
    };
    no_route(
        evidence,
        format!("Portal is required for this session: {reason}"),
    )
}

fn x11_capture_route(snapshot: &LinuxRuntimeSnapshot) -> LinuxScreenCaptureRoute {
    let extension_present = |name: &str| {
        matches!(
            snapshot.x11_extensions.get(name),
            Some(Probe::Connected(true) | Probe::Advertised(true))
        )
    };
    let composite = extension_present("Composite");
    let shm = extension_present("MIT-SHM");
    let damage = extension_present("DAMAGE");
    let xfixes = extension_present("XFIXES");
    let backend = if composite && shm {
        LinuxScreenCaptureBackend::X11CompositeSharedMemory
    } else if composite {
        LinuxScreenCaptureBackend::X11CompositeCpuReadback
    } else {
        LinuxScreenCaptureBackend::X11RootCpuReadback
    };
    LinuxScreenCaptureRoute {
        backend: Some(backend),
        evidence: EvidenceLevel::Advertised,
        requires_user_consent: false,
        cpu_readback: Some(true),
        damage_tracking: damage,
        cursor_tracking: xfixes,
        reason: Some(match backend {
            LinuxScreenCaptureBackend::X11CompositeSharedMemory => {
                "X11 Composite + MIT-SHM are available; actual capture has not been started".into()
            }
            LinuxScreenCaptureBackend::X11CompositeCpuReadback => {
                "X11 Composite is available without MIT-SHM; CPU readback is required and no stream has been started".into()
            }
            LinuxScreenCaptureBackend::X11RootCpuReadback => {
                "using the X11 root-image CPU-readback candidate; no stream has been started".into()
            }
            LinuxScreenCaptureBackend::PortalPipeWire => unreachable!("X11 route is not Portal"),
        }),
    }
}

fn no_route(evidence: EvidenceLevel, reason: String) -> LinuxScreenCaptureRoute {
    LinuxScreenCaptureRoute {
        backend: None,
        evidence,
        requires_user_consent: false,
        cpu_readback: None,
        damage_tracking: false,
        cursor_tracking: false,
        reason: Some(reason),
    }
}

pub fn build_report(snapshot: &LinuxRuntimeSnapshot, architecture: &str) -> CapabilityReport {
    let mut report = CapabilityReport::new("linux", architecture);
    let session = classify_session(snapshot);
    let session_evidence = match session {
        LinuxSession::Wayland
        | LinuxSession::X11
        | LinuxSession::XWayland
        | LinuxSession::Mixed => EvidenceLevel::Probed,
        LinuxSession::Headless => EvidenceLevel::Failed,
        LinuxSession::Unknown => EvidenceLevel::Unknown,
    };
    let mut session_record = CapabilityRecord::new(
        ResourceKind::Session,
        "linux-session-probe",
        session_evidence,
        (session == LinuxSession::Headless).then_some("no active graphical session"),
    )
    .with_fact("session", format!("{session:?}"))
    .with_fact("desktop_hint", format!("{:?}", snapshot.desktop_hint))
    .with_fact("wayland_protocols", snapshot.wayland_protocols.join(","))
    .with_fact(
        "xwayland_extension",
        probe_description(&snapshot.xwayland_server_marker),
    );
    let profile_selection = select_linux_media_profile(snapshot);
    let profile_name = match &profile_selection {
        Probe::Connected(profile) => profile.as_str().to_owned(),
        Probe::Advertised(profile) => format!("advertised:{}", profile.as_str()),
        Probe::NotAttempted => "unselected:not_attempted".to_owned(),
        Probe::Unavailable(_) => "unselected:unavailable".to_owned(),
        Probe::Denied(_) => "unselected:denied".to_owned(),
        Probe::Cancelled => "unselected:cancelled".to_owned(),
        Probe::Failed(_) => "unselected:failed".to_owned(),
    };
    let profile_selection_status = match &profile_selection {
        Probe::Connected(_) => "selected",
        Probe::Advertised(_) => "advertised",
        Probe::NotAttempted => "not_attempted",
        Probe::Unavailable(_) => "unavailable",
        Probe::Denied(_) => "denied",
        Probe::Cancelled => "cancelled",
        Probe::Failed(_) => "failed",
    };
    session_record = session_record
        .with_fact("media_profile", profile_name)
        .with_fact("media_profile_selection", profile_selection_status);
    if let Some(reason) = profile_selection.failure_reason() {
        session_record = session_record.with_fact("media_profile_reason", reason);
    }
    let environment_diagnostics = session_environment_diagnostics(snapshot);
    let inconsistent_hints = environment_diagnostics
        .iter()
        .filter(|(_, status)| status.starts_with("mismatch"))
        .map(|(key, _)| key.as_str())
        .collect::<Vec<_>>();
    let mixed_hints = environment_diagnostics
        .values()
        .any(|status| *status == "mixed_or_nested");
    let has_unverified_hints = environment_diagnostics
        .values()
        .any(|status| matches!(status.as_str(), "probe_incomplete" | "unverified"));
    let environment_consistency = if !inconsistent_hints.is_empty() {
        format!("inconsistent:{}", inconsistent_hints.join(","))
    } else if mixed_hints {
        "mixed_or_nested".to_owned()
    } else if has_unverified_hints {
        "incomplete".to_owned()
    } else if environment_diagnostics
        .values()
        .all(|status| *status == "not_set")
    {
        "not_reported".to_owned()
    } else {
        "consistent".to_owned()
    };
    session_record = session_record.with_fact("environment_consistency", environment_consistency);
    for (key, status) in environment_diagnostics {
        session_record = session_record.with_fact(format!("env_status_{key}"), status);
    }
    for (key, value) in &snapshot.environment_hints {
        session_record = session_record.with_fact(format!("env_{key}"), value.clone());
    }
    for (name, probe) in &snapshot.x11_extensions {
        session_record = session_record.with_fact(
            format!("x11_extension_{name}"),
            match probe {
                Probe::Connected(true) | Probe::Advertised(true) => "present".to_owned(),
                Probe::Connected(false) | Probe::Advertised(false) => "absent".to_owned(),
                _ => probe_description(probe),
            },
        );
    }
    report.push(session_record);

    let compositor_evidence = match &snapshot.compositor_probe {
        Probe::Connected(_) => EvidenceLevel::Probed,
        Probe::Advertised(_) => EvidenceLevel::Advertised,
        Probe::Unavailable(_) | Probe::Denied(_) | Probe::Failed(_) => EvidenceLevel::Failed,
        Probe::Cancelled | Probe::NotAttempted => EvidenceLevel::Unknown,
    };
    report.push(
        CapabilityRecord::new(
            ResourceKind::Compositor,
            "linux-runtime-identification",
            compositor_evidence,
            snapshot.compositor_probe.failure_reason(),
        )
        .with_fact(
            "family",
            match snapshot.compositor_probe.advertised() {
                Some(family) => format!("{family:?}"),
                None => "unknown".to_owned(),
            },
        )
        .with_fact("desktop_hint", format!("{:?}", snapshot.desktop_hint)),
    );

    report.push(portal_record(snapshot));
    report.push(screen_capture_route_record(snapshot));
    report.push(pipewire_record(snapshot));
    report.push(audio_record(snapshot, false));
    report.push(audio_record(snapshot, true));
    report.push(system_audio_record(snapshot));

    if snapshot.cameras.is_empty() {
        let (evidence, reason) = match &snapshot.camera_inventory {
            Probe::Connected(()) => (
                EvidenceLevel::Probed,
                Some("V4L2 inventory completed without finding a capture camera".to_owned()),
            ),
            Probe::Advertised(()) => (
                EvidenceLevel::Advertised,
                Some("V4L2 inventory is advertised but was not completed".to_owned()),
            ),
            Probe::Unavailable(reason) | Probe::Denied(reason) | Probe::Failed(reason) => {
                (EvidenceLevel::Failed, Some(reason.clone()))
            }
            Probe::Cancelled => (
                EvidenceLevel::Unknown,
                Some("V4L2 inventory was cancelled".to_owned()),
            ),
            Probe::NotAttempted => (
                EvidenceLevel::Unknown,
                Some("V4L2 camera inventory was not attempted".to_owned()),
            ),
        };
        report.push(CapabilityRecord::new(
            ResourceKind::Camera,
            "v4l2/pipewire",
            evidence,
            reason,
        ));
    } else {
        for camera in &snapshot.cameras {
            let evidence = if camera.stream_started {
                EvidenceLevel::Active
            } else if camera.device_open.connected().is_some() {
                EvidenceLevel::Probed
            } else if camera.device_open.advertised().is_some() {
                EvidenceLevel::Advertised
            } else {
                EvidenceLevel::Failed
            };
            let mut record = CapabilityRecord::new(
                ResourceKind::Camera,
                "v4l2/pipewire",
                evidence,
                camera.device_open.failure_reason(),
            )
            .with_fact("path", camera.path.clone())
            .with_fact("formats", camera.formats.join(","))
            .with_fact(
                "single_planar_capture",
                camera.single_planar_capture.to_string(),
            )
            .with_fact(
                "multi_planar_capture",
                camera.multi_planar_capture.to_string(),
            )
            .with_fact("streaming_io", camera.streaming_io.to_string());
            if let Some(label) = &camera.label {
                record = record.with_fact("label", label.clone());
            }
            if let Some(error) = &camera.formats_error {
                record = record.with_fact("formats_error", error.clone());
            }
            report.push(record);
        }
    }
    for node in snapshot
        .pipewire_nodes
        .iter()
        .filter(|node| node.media_class == "Video/Source")
    {
        report.push(
            CapabilityRecord::new(
                ResourceKind::Camera,
                "pipewire-video-source",
                EvidenceLevel::Advertised,
                Some("PipeWire video source is enumerated; capture has not been started"),
            )
            .with_fact("node_id", node.id.to_string())
            .with_fact("node_name", node.name.clone())
            .with_fact("stream_active", "false"),
        );
    }

    if snapshot.gpus.is_empty() {
        report.push(CapabilityRecord::new(
            ResourceKind::Gpu,
            "vulkan",
            EvidenceLevel::Unknown,
            Some("no physical device was returned by the adapter"),
        ));
    }
    for gpu in &snapshot.gpus {
        let gpu_evidence = if gpu.active_in_pipeline {
            EvidenceLevel::Active
        } else if matches!(&gpu.physical_device, Probe::Denied(_) | Probe::Failed(_))
            || matches!(
                &gpu.logical_device_creation,
                Probe::Denied(_) | Probe::Failed(_)
            )
        {
            EvidenceLevel::Failed
        } else if gpu.logical_device_created
            || gpu.logical_device_creation.connected().is_some()
            || gpu.physical_device.connected().is_some()
        {
            EvidenceLevel::Probed
        } else if gpu.vulkan_loader.advertised().is_some() {
            EvidenceLevel::Advertised
        } else if gpu.vulkan_loader.failure_reason().is_some() {
            EvidenceLevel::Failed
        } else {
            EvidenceLevel::Unknown
        };
        let reason = match &gpu.logical_device_creation {
            Probe::Denied(detail) | Probe::Failed(detail) | Probe::Unavailable(detail) => {
                Some(detail.clone())
            }
            _ => match &gpu.physical_device {
                Probe::NotAttempted => gpu.vulkan_loader.failure_reason(),
                _ => gpu.physical_device.failure_reason(),
            },
        };
        let mut gpu_record =
            CapabilityRecord::new(ResourceKind::Gpu, "vulkan", gpu_evidence, reason)
                .with_fact("vendor", gpu.vendor.clone())
                .with_fact("device", gpu.device.clone())
                .with_fact("device_type", gpu.device_type.clone());
        if let Some(version) = gpu.driver_version_raw {
            gpu_record = gpu_record.with_fact("driver_version_raw", format!("0x{version:08x}"));
        }
        if let Some(version) = &gpu.api_version {
            gpu_record = gpu_record.with_fact("api_version", version.clone());
        }
        gpu_record = gpu_record.with_fact(
            "device_extensions_probe",
            probe_description(&gpu.vulkan_device_extensions),
        );
        gpu_record = gpu_record.with_fact(
            "logical_device_probe",
            probe_description(&gpu.logical_device_creation),
        );
        if let Probe::Connected(extensions) | Probe::Advertised(extensions) =
            &gpu.vulkan_device_extensions
        {
            let extension_is_advertised = |name: &str| {
                extensions
                    .iter()
                    .any(|extension| extension.as_str() == name)
                    .to_string()
            };
            gpu_record = gpu_record
                .with_fact("device_extension_count", extensions.len().to_string())
                .with_fact(
                    "dmabuf_image_import_extensions_advertised",
                    vulkan_dmabuf_image_import_extensions_advertised(extensions).to_string(),
                )
                .with_fact(
                    "external_semaphore_fd_advertised",
                    extensions
                        .iter()
                        .any(|extension| extension == "VK_KHR_external_semaphore_fd")
                        .to_string(),
                )
                .with_fact(
                    "external_fence_fd_advertised",
                    extensions
                        .iter()
                        .any(|extension| extension == "VK_KHR_external_fence_fd")
                        .to_string(),
                )
                .with_fact(
                    "vulkan_video_queue_advertised",
                    extension_is_advertised(VK_KHR_VIDEO_QUEUE),
                )
                .with_fact(
                    "vulkan_video_encode_queue_advertised",
                    extension_is_advertised(VK_KHR_VIDEO_ENCODE_QUEUE),
                )
                .with_fact(
                    "vulkan_video_decode_queue_advertised",
                    extension_is_advertised(VK_KHR_VIDEO_DECODE_QUEUE),
                )
                .with_fact(
                    "vulkan_video_h264_encode_advertised",
                    extension_is_advertised(VK_KHR_VIDEO_ENCODE_H264),
                )
                .with_fact(
                    "vulkan_video_h264_decode_advertised",
                    extension_is_advertised(VK_KHR_VIDEO_DECODE_H264),
                );
        }
        report.push(gpu_record);

        for codec in &gpu.vaapi {
            push_codec(&mut report, codec, ResourceKind::VideoEncoder, "vaapi");
        }
        for codec in &gpu.nvenc {
            push_codec(&mut report, codec, ResourceKind::VideoEncoder, "nvenc");
        }
        for codec in &gpu.nvdec {
            push_codec(&mut report, codec, ResourceKind::VideoDecoder, "nvdec");
        }
    }

    if snapshot.dmabuf.is_empty() {
        report.push(CapabilityRecord::new(
            ResourceKind::SharedFrame,
            "dma-buf",
            EvidenceLevel::Unknown,
            Some("no DMA-BUF import probe was supplied"),
        ));
    }
    for buffer in &snapshot.dmabuf {
        let fully_imported =
            buffer.producer_exported && buffer.consumer_imported && buffer.synchronization_verified;
        let evidence = if buffer.active_in_pipeline && fully_imported {
            EvidenceLevel::Active
        } else if fully_imported {
            EvidenceLevel::Probed
        } else if buffer.producer_exported {
            EvidenceLevel::Advertised
        } else {
            EvidenceLevel::Failed
        };
        let reason =
            (!fully_imported).then_some("export/import/synchronization was not all verified");
        report.push(
            CapabilityRecord::new(ResourceKind::SharedFrame, "dma-buf", evidence, reason)
                .with_fact("format", buffer.format.clone())
                .with_fact("modifier", format!("0x{:x}", buffer.modifier))
                .with_fact("producer_exported", buffer.producer_exported.to_string())
                .with_fact("consumer_imported", buffer.consumer_imported.to_string())
                .with_fact(
                    "synchronization_verified",
                    buffer.synchronization_verified.to_string(),
                ),
        );
    }
    report
}

fn probe_description<T>(probe: &Probe<T>) -> String {
    match probe {
        Probe::NotAttempted => "not_attempted".to_owned(),
        Probe::Unavailable(detail) => format!("unavailable:{detail}"),
        Probe::Advertised(_) => "advertised".to_owned(),
        Probe::Connected(_) => "present".to_owned(),
        Probe::Denied(detail) => format!("denied:{detail}"),
        Probe::Cancelled => "cancelled".to_owned(),
        Probe::Failed(detail) => format!("failed:{detail}"),
    }
}

fn portal_record(snapshot: &LinuxRuntimeSnapshot) -> CapabilityRecord {
    let unsupported_version = snapshot
        .portal_screencast_interface
        .advertised()
        .is_some_and(|version| *version == 0);
    let (outcome_evidence, outcome_reason) = match &snapshot.portal_capture {
        PortalCaptureOutcome::NotAttempted => (None, None),
        PortalCaptureOutcome::AwaitingUserConsent => (
            Some(EvidenceLevel::Advertised),
            Some("waiting for user consent in the system ScreenCast picker".to_owned()),
        ),
        PortalCaptureOutcome::Cancelled => (
            Some(EvidenceLevel::Unknown),
            Some("operation cancelled by the user".to_owned()),
        ),
        PortalCaptureOutcome::PermissionDenied(reason) => {
            (Some(EvidenceLevel::Failed), Some(reason.clone()))
        }
        PortalCaptureOutcome::SessionCreated => (
            Some(EvidenceLevel::Probed),
            Some("Portal session started; no PipeWire frame received yet".to_owned()),
        ),
        PortalCaptureOutcome::RemoteFdUnavailable(reason)
        | PortalCaptureOutcome::InvalidStream(reason) => {
            (Some(EvidenceLevel::Failed), Some(reason.clone()))
        }
        PortalCaptureOutcome::StreamStarted {
            pipewire_node_id: 0,
            ..
        } => (
            Some(EvidenceLevel::Failed),
            Some("Portal returned an invalid PipeWire node id (0)".to_owned()),
        ),
        PortalCaptureOutcome::StreamStarted {
            first_frame_received: true,
            ..
        } => (Some(EvidenceLevel::Active), None),
        PortalCaptureOutcome::StreamStarted {
            first_frame_received: false,
            ..
        } => (
            Some(EvidenceLevel::Probed),
            Some("PipeWire stream started but has not delivered a frame".to_owned()),
        ),
        PortalCaptureOutcome::PermissionRevoked => (
            Some(EvidenceLevel::Failed),
            Some("ScreenCast permission was revoked".to_owned()),
        ),
        PortalCaptureOutcome::Failed { stage, reason } => (
            Some(EvidenceLevel::Failed),
            Some(format!("Portal {stage:?} failed: {reason}")),
        ),
    };
    let evidence = outcome_evidence.unwrap_or_else(|| {
        if unsupported_version
            || matches!(
                &snapshot.portal_screencast_backend,
                Probe::Unavailable(_) | Probe::Denied(_) | Probe::Failed(_)
            )
        {
            EvidenceLevel::Failed
        } else if snapshot.portal_screencast_interface.advertised().is_some() {
            EvidenceLevel::Advertised
        } else if snapshot
            .portal_screencast_interface
            .failure_reason()
            .is_some()
            || snapshot.portal_service.failure_reason().is_some()
        {
            EvidenceLevel::Failed
        } else {
            EvidenceLevel::Unknown
        }
    });

    let mut record = CapabilityRecord::new(
        ResourceKind::ScreenCapture,
        "xdg-desktop-portal/pipewire",
        evidence,
        outcome_reason
            .or_else(|| {
                unsupported_version
                    .then(|| "ScreenCast interface reported unsupported version 0".to_owned())
            })
            .or_else(|| snapshot.portal_screencast_interface.failure_reason())
            .or_else(|| snapshot.portal_service.failure_reason()),
    )
    .with_fact(
        "capture_outcome",
        portal_outcome_name(&snapshot.portal_capture),
    );
    if let Some(version) = snapshot.portal_screencast_interface.advertised() {
        record = record.with_fact("screencast_interface_version", version.to_string());
    }
    match &snapshot.portal_screencast_backend {
        Probe::Connected(backend) => {
            record = record
                .with_fact("configured_screencast_backend", backend.id.clone())
                .with_fact("screencast_backend_service", backend.service_name.clone())
                .with_fact("screencast_backend_service_state", "present");
        }
        Probe::Advertised(backend) => {
            record = record
                .with_fact("configured_screencast_backend", backend.id.clone())
                .with_fact("screencast_backend_service", backend.service_name.clone())
                .with_fact("screencast_backend_service_state", "not_running");
        }
        Probe::Unavailable(reason) => {
            record = record.with_fact("screencast_backend_probe", format!("unavailable:{reason}"));
        }
        Probe::Denied(reason) => {
            record = record.with_fact("screencast_backend_probe", format!("denied:{reason}"));
        }
        Probe::Failed(reason) => {
            record = record.with_fact("screencast_backend_probe", format!("failed:{reason}"));
        }
        Probe::Cancelled => {
            record = record.with_fact("screencast_backend_probe", "cancelled");
        }
        Probe::NotAttempted => {
            record = record.with_fact("screencast_backend_probe", "not_attempted");
        }
    }
    if let PortalCaptureOutcome::StreamStarted {
        pipewire_node_id, ..
    } = &snapshot.portal_capture
    {
        record = record.with_fact("pipewire_node_id", pipewire_node_id.to_string());
    }
    record
}

fn portal_outcome_name(outcome: &PortalCaptureOutcome) -> &'static str {
    match outcome {
        PortalCaptureOutcome::NotAttempted => "not_attempted",
        PortalCaptureOutcome::AwaitingUserConsent => "awaiting_user_consent",
        PortalCaptureOutcome::Cancelled => "cancelled",
        PortalCaptureOutcome::PermissionDenied(_) => "permission_denied",
        PortalCaptureOutcome::SessionCreated => "session_created",
        PortalCaptureOutcome::RemoteFdUnavailable(_) => "remote_fd_unavailable",
        PortalCaptureOutcome::InvalidStream(_) => "invalid_stream",
        PortalCaptureOutcome::StreamStarted {
            first_frame_received: false,
            ..
        } => "stream_waiting_for_frame",
        PortalCaptureOutcome::StreamStarted {
            first_frame_received: true,
            ..
        } => "frame_received",
        PortalCaptureOutcome::PermissionRevoked => "permission_revoked",
        PortalCaptureOutcome::Failed { .. } => "failed",
    }
}

fn screen_capture_route_record(snapshot: &LinuxRuntimeSnapshot) -> CapabilityRecord {
    let route = select_linux_screen_capture_route(snapshot);
    let selected_backend = route
        .backend
        .map(LinuxScreenCaptureBackend::as_str)
        .unwrap_or("none");
    CapabilityRecord::new(
        ResourceKind::ScreenCapture,
        "linux-capture-route",
        route.evidence,
        route.reason.clone(),
    )
    .with_fact("selected_backend", selected_backend)
    .with_fact("session", format!("{:?}", classify_session(snapshot)))
    .with_fact(
        "requires_user_consent",
        route.requires_user_consent.to_string(),
    )
    .with_fact(
        "cpu_readback",
        route
            .cpu_readback
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_owned()),
    )
    .with_fact("damage_tracking", route.damage_tracking.to_string())
    .with_fact("cursor_tracking", route.cursor_tracking.to_string())
    .with_fact(
        "route_is_active",
        (route.evidence == EvidenceLevel::Active).to_string(),
    )
}

fn pipewire_record(snapshot: &LinuxRuntimeSnapshot) -> CapabilityRecord {
    let evidence = if matches!(&snapshot.pipewire_stream, Probe::Connected(()))
        || matches!(&snapshot.pipewire_server, Probe::Connected(()))
    {
        EvidenceLevel::Probed
    } else if snapshot.pipewire_server.advertised().is_some() {
        EvidenceLevel::Advertised
    } else if snapshot.pipewire_server.failure_reason().is_some() {
        EvidenceLevel::Failed
    } else {
        EvidenceLevel::Unknown
    };
    let mut record = CapabilityRecord::new(
        ResourceKind::MediaServer,
        "pipewire",
        evidence,
        actionable_failure(&snapshot.pipewire_stream)
            .or_else(|| actionable_failure(&snapshot.pipewire_server)),
    );
    for node in &snapshot.pipewire_nodes {
        record = record.with_fact(
            format!("node_{}", node.id),
            format!("{}:{}:{}", node.media_class, node.name, node.active),
        );
    }
    if let Some(identity) = snapshot.pipewire_server_identity.connected() {
        record = record
            .with_fact("server_name", identity.name.clone())
            .with_fact("server_version", identity.version.clone());
    } else if let Some(reason) = snapshot.pipewire_server_identity.failure_reason() {
        record = record.with_fact("server_identity", format!("unavailable:{reason}"));
    }
    record
}

fn audio_record(snapshot: &LinuxRuntimeSnapshot, output: bool) -> CapabilityRecord {
    let stream = if output {
        &snapshot.audio.output_stream
    } else {
        &snapshot.audio.input_stream
    };
    let server = snapshot.audio.server.connected();
    let evidence = if stream.connected().is_some() {
        EvidenceLevel::Probed
    } else if server.is_some() || snapshot.audio.server.advertised().is_some() {
        EvidenceLevel::Advertised
    } else if snapshot.audio.server.failure_reason().is_some() {
        EvidenceLevel::Failed
    } else {
        EvidenceLevel::Unknown
    };
    let backend = server
        .map(|server| format!("{server:?}").to_lowercase())
        .unwrap_or_else(|| "linux-audio-unresolved".to_owned());
    let mut record = CapabilityRecord::new(
        if output {
            ResourceKind::AudioPlayback
        } else {
            ResourceKind::Microphone
        },
        backend,
        evidence,
        actionable_failure(stream).or_else(|| actionable_failure(&snapshot.audio.server)),
    )
    .with_fact(
        "jack_server",
        probe_description(&snapshot.audio.jack_server),
    );
    if let Some(cards) = snapshot.audio.alsa_hardware_cards.connected() {
        record = record.with_fact("alsa_hardware_cards", cards.join(","));
    } else {
        record = record.with_fact(
            "alsa_hardware_cards",
            probe_description(&snapshot.audio.alsa_hardware_cards),
        );
    }
    if let Some(name) = &snapshot.audio.pulse_server_name {
        record = record.with_fact("pulse_server_name", name.clone());
    }
    if let Some(version) = &snapshot.audio.pulse_server_version {
        record = record.with_fact("pulse_server_version", version.clone());
    }
    if let Some(name) = if output {
        &snapshot.audio.default_output_name
    } else {
        &snapshot.audio.default_input_name
    } {
        record = record.with_fact("default_device", name.clone());
    }
    record
}

fn system_audio_record(snapshot: &LinuxRuntimeSnapshot) -> CapabilityRecord {
    let sinks: Vec<_> = snapshot
        .pipewire_nodes
        .iter()
        .filter(|node| node.media_class == "Audio/Sink")
        .collect();
    let (evidence, reason) = match &snapshot.audio.system_audio_stream {
        Probe::Connected(_) => (EvidenceLevel::Probed, None),
        Probe::Unavailable(reason) | Probe::Denied(reason) | Probe::Failed(reason) => {
            (EvidenceLevel::Failed, Some(reason.clone()))
        }
        Probe::Cancelled => (
            EvidenceLevel::Unknown,
            Some("system-audio capture probe was cancelled".to_owned()),
        ),
        Probe::Advertised(_) => (
            EvidenceLevel::Advertised,
            Some("PipeWire sink-monitor capture has not been started".to_owned()),
        ),
        Probe::NotAttempted if !sinks.is_empty() => (
            EvidenceLevel::Advertised,
            Some("PipeWire sink-monitor capture has not been started".to_owned()),
        ),
        Probe::NotAttempted => match &snapshot.pipewire_server {
            Probe::Connected(()) => (
                EvidenceLevel::Failed,
                Some("PipeWire registry has no Audio/Sink node".to_owned()),
            ),
            Probe::Unavailable(reason) | Probe::Denied(reason) | Probe::Failed(reason) => {
                (EvidenceLevel::Failed, Some(reason.clone()))
            }
            Probe::Cancelled => (
                EvidenceLevel::Unknown,
                Some("PipeWire discovery was cancelled".to_owned()),
            ),
            Probe::Advertised(()) => (
                EvidenceLevel::Advertised,
                Some("PipeWire sink-monitor capture has not been started".to_owned()),
            ),
            Probe::NotAttempted => (
                EvidenceLevel::Unknown,
                Some("PipeWire sink-monitor availability was not probed".to_owned()),
            ),
        },
    };
    let mut record = CapabilityRecord::new(
        ResourceKind::SystemAudio,
        "pipewire-sink-monitor",
        evidence,
        reason,
    )
    .with_fact(
        "pipewire_server",
        probe_description(&snapshot.pipewire_server),
    )
    .with_fact(
        "stream_probe",
        probe_description(&snapshot.audio.system_audio_stream),
    )
    .with_fact("monitor_capture", "stream.capture.sink=true")
    .with_fact("explicit_sink_target_required", "true")
    .with_fact("sink_count", sinks.len().to_string());
    if !sinks.is_empty() {
        record = record.with_fact(
            "sinks",
            sinks
                .iter()
                .map(|node| format!("{}:{}", node.id, node.name))
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    if let Probe::Connected(target) = &snapshot.audio.system_audio_stream {
        record = record.with_fact("active_target", target.clone());
    }
    record
}

fn actionable_failure<T>(probe: &Probe<T>) -> Option<String> {
    match probe {
        Probe::Unavailable(reason) | Probe::Denied(reason) | Probe::Failed(reason) => {
            Some(reason.clone())
        }
        Probe::Cancelled => Some("operation cancelled by the user".to_owned()),
        Probe::NotAttempted | Probe::Advertised(_) | Probe::Connected(_) => None,
    }
}

fn push_codec(
    report: &mut CapabilityReport,
    codec: &CodecProbe,
    resource: ResourceKind,
    backend: &str,
) {
    let evidence = if codec.active_in_pipeline {
        EvidenceLevel::Active
    } else if codec.session_created {
        EvidenceLevel::Probed
    } else if codec.advertised {
        EvidenceLevel::Advertised
    } else {
        EvidenceLevel::Failed
    };
    report.push(CapabilityRecord::new(
        resource,
        format!("{backend}:{}", codec.name),
        evidence,
        codec.detail.clone(),
    ));
}
