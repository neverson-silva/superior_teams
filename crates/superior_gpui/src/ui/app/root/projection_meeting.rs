use super::*;
use base64::Engine as _;
use std::{
    collections::HashMap,
    io::Cursor,
    sync::{Mutex, OnceLock},
};

static PARTICIPANT_AVATAR_COLORS: OnceLock<Mutex<HashMap<usize, u32>>> = OnceLock::new();

pub(super) fn project_meeting_participants(
    json: &str,
    profiles: &super::projection_chat::ChatProfileCache,
) -> Vec<MeetingParticipant> {
    let roster: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let Some(participants) = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    participants
        .iter()
        .filter_map(|(id, row)| {
            if crate::infrastructure::remote::meeting_protocol::participant_has_left(row) {
                return None;
            }
            let details = row
                .get("details")
                .or_else(|| row.get("user"))
                .unwrap_or(row);
            let name = value_string(details, &["displayName", "name", "id"]);
            let user_id = value_string(details, &["userId", "id"]);
            let photo = profiles.photo(&user_id).or_else(|| profiles.photo(id));
            let avatar_source = photo.map(|photo| photo.to_string());
            let microphone = row
                .get("isMuted")
                .and_then(Value::as_bool)
                .or_else(|| row.get("muted").and_then(Value::as_bool))
                .map(|muted| {
                    if muted {
                        crate::ui::meeting::ParticipantMicrophoneState::Muted
                    } else {
                        crate::ui::meeting::ParticipantMicrophoneState::Open
                    }
                })
                .unwrap_or(crate::ui::meeting::ParticipantMicrophoneState::Unknown);
            Some(MeetingParticipant {
                id: id.clone(),
                initials: initials(&name),
                name,
                color: photo.map_or_else(
                    || participant_tile_color_fallback(id),
                    |photo| participant_tile_color(id, photo),
                ),
                microphone,
                speaking: row
                    .pointer("/audioActivity/speaking")
                    .or_else(|| row.get("speaking"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                camera_enabled: participant_camera_enabled(row),
                connection_quality: row
                    .get("connectionQuality")
                    .and_then(Value::as_u64)
                    .map(|level| level.clamp(1, 4) as u8),
                avatar_source,
                in_lobby:
                    crate::infrastructure::remote::meeting_protocol::participant_admission_state(
                        row,
                    )
                    .unwrap_or(false),
            })
        })
        .collect()
}

fn participant_tile_color_fallback(id: &str) -> u32 {
    const PALETTE: [u32; 8] = [
        0x805a3f, 0x315a61, 0x62506d, 0x516242, 0x735249, 0x435d73, 0x6b6143, 0x5d4655,
    ];
    let hash = id.bytes().fold(2_166_136_261_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    PALETTE[hash as usize % PALETTE.len()]
}

fn participant_tile_color(id: &str, photo: &str) -> u32 {
    let cache_key = photo.as_ptr() as usize;
    let cache = PARTICIPANT_AVATAR_COLORS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(colors) = cache.lock()
        && let Some(color) = colors.get(&cache_key)
    {
        return *color;
    }
    let color = avatar_dominant_color(photo).unwrap_or_else(|| participant_tile_color_fallback(id));
    if let Ok(mut colors) = cache.lock() {
        if colors.len() >= 512 {
            colors.clear();
        }
        colors.insert(cache_key, color);
    }
    color
}

fn avatar_dominant_color(source: &str) -> Option<u32> {
    let encoded = source.strip_prefix("data:")?.split_once(',')?.1;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.to_rgb8();
    let mut channels = [0_u64; 3];
    let mut samples = 0_u64;
    let step_x = (image.width() / 12).max(1);
    let step_y = (image.height() / 12).max(1);
    for y in (0..image.height()).step_by(step_y as usize) {
        for x in (0..image.width()).step_by(step_x as usize) {
            let pixel = image.get_pixel(x, y).0;
            let luminance =
                (u32::from(pixel[0]) * 30 + u32::from(pixel[1]) * 59 + u32::from(pixel[2]) * 11)
                    / 100;
            if !(18..=242).contains(&luminance) {
                continue;
            }
            for channel in 0..3 {
                channels[channel] += u64::from(pixel[channel]);
            }
            samples += 1;
        }
    }
    if samples == 0 {
        return None;
    }
    let subdued = channels.map(|total| ((total / samples) as f32 * 0.72 + 16.0).min(180.0) as u32);
    Some((subdued[0] << 16) | (subdued[1] << 8) | subdued[2])
}

fn participant_camera_enabled(row: &Value) -> bool {
    if let Some(enabled) = row.get("cameraEnabled").and_then(Value::as_bool) {
        return enabled;
    }
    let Some(endpoints) = row.get("endpoints").and_then(Value::as_object) else {
        return false;
    };
    endpoints.values().any(|endpoint| {
        endpoint
            .pointer("/call/mediaStreams")
            .and_then(Value::as_array)
            .is_some_and(|streams| {
                streams.iter().any(|stream| {
                    stream.get("type").and_then(Value::as_str) == Some("video")
                        && matches!(
                            stream.get("direction").and_then(Value::as_str),
                            Some("sendonly" | "sendrecv")
                        )
                })
            })
    })
}

pub(super) fn project_meeting_network(
    json: &str,
) -> Option<crate::ui::meeting::MeetingNetworkStats> {
    let value: Value = serde_json::from_str(json).ok()?;
    let state = value_string(&value, &["connectionState"]);
    if state.is_empty() {
        return None;
    }
    Some(crate::ui::meeting::MeetingNetworkStats {
        connection_quality: state,
        round_trip_ms: value
            .get("rttMs")
            .and_then(Value::as_u64)
            .map(|value| value as u32),
        packet_loss_percent: value
            .get("packetLoss")
            .and_then(Value::as_f64)
            .map(|value| value as f32),
        jitter_ms: value
            .get("jitterMs")
            .and_then(Value::as_f64)
            .map(|value| value as f32),
        send_bitrate_kbps: value
            .get("sendBitrateKbps")
            .and_then(Value::as_u64)
            .map(|value| value as u32),
        receive_bitrate_kbps: value
            .get("receiveBitrateKbps")
            .and_then(Value::as_u64)
            .map(|value| value as u32),
    })
}
