use super::projection_chat::ChatProfileCache;
use super::*;
use crate::ui::meeting::{
    ParticipantCameraState, ParticipantIdentityTrust, ParticipantVideoPresentationState,
};
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Cursor,
    sync::{Mutex, OnceLock},
};

static PARTICIPANT_AVATAR_COLORS: OnceLock<Mutex<HashMap<[u8; 32], u32>>> = OnceLock::new();

pub(super) fn project_meeting_participants(
    json: &str,
    profiles: &ChatProfileCache,
) -> Vec<MeetingParticipant> {
    let roster: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let Some(participants) = roster
        .get("participants")
        .or_else(|| roster.pointer("/roster/participants"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let organizer_id = roster
        .get("organizerId")
        .or_else(|| roster.get("organizerUserId"))
        .or_else(|| roster.pointer("/meeting/organizerId"))
        .and_then(Value::as_str)
        .unwrap_or_default();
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
            let photo = participant_avatar_photo(profiles, &user_id, id);
            let avatar_source = photo.map(|photo| photo.to_string());
            let is_organizer = participant_is_organizer(row, details, id, &user_id, organizer_id);
            let microphone =
                crate::infrastructure::remote::meeting_protocol::participant_microphone_muted(row)
                    .map(|muted| {
                        if muted {
                            crate::ui::meeting::ParticipantMicrophoneState::Muted
                        } else {
                            crate::ui::meeting::ParticipantMicrophoneState::Open
                        }
                    })
                    .unwrap_or(crate::ui::meeting::ParticipantMicrophoneState::Unknown);
            let camera = participant_camera_state(row);
            Some(MeetingParticipant {
                id: id.clone(),
                initials: initials(&name),
                name,
                color: photo.map_or_else(
                    || participant_tile_color_fallback(id),
                    |photo| participant_tile_color(id, photo),
                ),
                is_organizer,
                microphone,
                speaking: row
                    .pointer("/audioActivity/speaking")
                    .or_else(|| row.get("speaking"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                camera,
                video: match camera {
                    ParticipantCameraState::Enabled => {
                        ParticipantVideoPresentationState::WaitingForFirstFrame
                    }
                    ParticipantCameraState::Unknown | ParticipantCameraState::Disabled => {
                        ParticipantVideoPresentationState::Unavailable
                    }
                },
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
                identity_trust: participant_identity_trust(row, details),
            })
        })
        .collect()
}

fn participant_is_organizer(
    row: &Value,
    details: &Value,
    participant_id: &str,
    user_id: &str,
    organizer_id: &str,
) -> bool {
    if row
        .get("isOrganizer")
        .or_else(|| details.get("isOrganizer"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    let role = details
        .get("role")
        .or_else(|| details.get("participantRole"))
        .or_else(|| row.get("role"))
        .or_else(|| row.get("participantRole"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if role.eq_ignore_ascii_case("organizer") {
        return true;
    }
    let organizer_id = normalized_meeting_identity(organizer_id);
    !organizer_id.is_empty()
        && [participant_id, user_id]
            .into_iter()
            .any(|candidate| normalized_meeting_identity(candidate) == organizer_id)
}

fn participant_identity_trust(row: &Value, details: &Value) -> ParticipantIdentityTrust {
    let trust_level = details
        .get("trustLevel")
        .or_else(|| row.get("trustLevel"))
        .and_then(Value::as_str)
        .map(|value| {
            value
                .chars()
                .filter(|character| character.is_ascii_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        });
    match trust_level.as_deref() {
        Some("unverified") => ParticipantIdentityTrust::Unverified,
        Some("familiar") => ParticipantIdentityTrust::Familiar,
        Some("unfamiliar") => ParticipantIdentityTrust::Unfamiliar,
        Some("guest") => ParticipantIdentityTrust::Guest,
        Some("emailverified") => ParticipantIdentityTrust::EmailVerified,
        _ => ParticipantIdentityTrust::Unknown,
    }
}

fn participant_avatar_photo<'a>(
    profiles: &'a ChatProfileCache,
    user_id: &str,
    participant_id: &str,
) -> Option<&'a std::sync::Arc<str>> {
    let account_id = normalized_meeting_identity(profiles.account_id());
    let is_current_user = !account_id.is_empty()
        && [user_id, participant_id]
            .into_iter()
            .any(|id| normalized_meeting_identity(id) == account_id);
    if is_current_user && let Some(photo) = profiles.current_photo() {
        return Some(photo);
    }
    profiles
        .photo(user_id)
        .or_else(|| profiles.photo(participant_id))
}

fn normalized_meeting_identity(value: &str) -> String {
    let value = value.trim().to_ascii_lowercase();
    value
        .strip_prefix("8:orgid:")
        .or_else(|| value.strip_prefix("orgid:"))
        .unwrap_or(&value)
        .to_owned()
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
    let Some(bytes) = avatar_image_bytes(photo) else {
        return participant_tile_color_fallback(id);
    };
    let cache_key: [u8; 32] = Sha256::digest(&bytes).into();
    let cache = PARTICIPANT_AVATAR_COLORS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(colors) = cache.lock()
        && let Some(color) = colors.get(&cache_key)
    {
        return *color;
    }
    let Some(color) = avatar_dominant_color_bytes(&bytes) else {
        return participant_tile_color_fallback(id);
    };
    if let Ok(mut colors) = cache.lock() {
        if colors.len() >= 512 {
            colors.clear();
        }
        colors.insert(cache_key, color);
    }
    color
}

fn avatar_dominant_color(source: &str) -> Option<u32> {
    avatar_dominant_color_bytes(&avatar_image_bytes(source)?)
}

fn avatar_image_bytes(source: &str) -> Option<Vec<u8>> {
    if source.starts_with("data:") {
        let encoded = source.split_once(',')?.1;
        return base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok();
    }
    crate::infrastructure::local::avatar_cache::read_cached_avatar_file_url(source)
}

fn avatar_dominant_color_bytes(bytes: &[u8]) -> Option<u32> {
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

fn participant_camera_state(row: &Value) -> ParticipantCameraState {
    if let Some(enabled) = row.get("cameraEnabled").and_then(Value::as_bool) {
        return if enabled {
            ParticipantCameraState::Enabled
        } else {
            ParticipantCameraState::Disabled
        };
    }
    let Some(endpoints) = row.get("endpoints").and_then(Value::as_object) else {
        return ParticipantCameraState::Unknown;
    };
    let mut found_media_streams = false;
    for endpoint in endpoints.values() {
        let Some(streams) = endpoint
            .pointer("/call/mediaStreams")
            .and_then(Value::as_array)
        else {
            continue;
        };
        found_media_streams = true;
        if streams.iter().any(|stream| {
            stream.get("type").and_then(Value::as_str) == Some("video")
                && matches!(
                    stream.get("direction").and_then(Value::as_str),
                    Some("sendonly" | "sendrecv")
                )
        }) {
            return ParticipantCameraState::Enabled;
        }
    }
    if found_media_streams {
        ParticipantCameraState::Disabled
    } else {
        ParticipantCameraState::Unknown
    }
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

#[cfg(test)]
mod participant_projection_tests {
    use super::super::projection_chat::ChatProfileCache;
    use super::{
        ParticipantCameraState, ParticipantIdentityTrust, avatar_dominant_color,
        participant_avatar_photo, participant_camera_state, participant_identity_trust,
        participant_is_organizer, participant_tile_color,
    };
    use base64::Engine as _;
    use std::io::Cursor;

    #[test]
    fn camera_projection_preserves_unknown_off_and_on_states() {
        assert_eq!(
            participant_camera_state(&serde_json::json!({})),
            ParticipantCameraState::Unknown
        );
        assert_eq!(
            participant_camera_state(&serde_json::json!({"cameraEnabled":false})),
            ParticipantCameraState::Disabled
        );
        assert_eq!(
            participant_camera_state(&serde_json::json!({"cameraEnabled":true})),
            ParticipantCameraState::Enabled
        );
        assert_eq!(
            participant_camera_state(&serde_json::json!({
                "endpoints": {"device": {"call": {"mediaStreams": [
                    {"type":"audio","direction":"sendrecv"}
                ]}}}
            })),
            ParticipantCameraState::Disabled
        );
        assert_eq!(
            participant_camera_state(&serde_json::json!({
                "endpoints": {"device": {"call": {"mediaStreams": [
                    {"type":"video","direction":"sendonly"}
                ]}}}
            })),
            ParticipantCameraState::Enabled
        );
    }

    #[test]
    fn identity_badge_requires_an_explicit_unverified_trust_level() {
        assert_eq!(
            participant_identity_trust(
                &serde_json::json!({"external": true}),
                &serde_json::json!({"displayName": "Guest"}),
            ),
            ParticipantIdentityTrust::Unknown
        );
        assert_eq!(
            participant_identity_trust(
                &serde_json::json!({}),
                &serde_json::json!({"trustLevel": "UNVERIFIED"}),
            ),
            ParticipantIdentityTrust::Unverified
        );
        assert_eq!(
            participant_identity_trust(
                &serde_json::json!({"trustLevel": "EMAIL_VERIFIED"}),
                &serde_json::json!({"trustLevel": "GUEST"}),
            ),
            ParticipantIdentityTrust::Guest
        );
    }

    #[test]
    fn organizer_badge_uses_only_explicit_roster_metadata() {
        assert!(participant_is_organizer(
            &serde_json::json!({"isOrganizer": true}),
            &serde_json::json!({}),
            "participant-1",
            "user-1",
            "",
        ));
        assert!(participant_is_organizer(
            &serde_json::json!({}),
            &serde_json::json!({"role": "ORGANIZER"}),
            "participant-1",
            "user-1",
            "",
        ));
        assert!(participant_is_organizer(
            &serde_json::json!({}),
            &serde_json::json!({}),
            "8:orgid:LOCAL-USER",
            "",
            "orgid:local-user",
        ));
        assert!(!participant_is_organizer(
            &serde_json::json!({}),
            &serde_json::json!({"displayName": "Meeting owner"}),
            "participant-1",
            "user-1",
            "different-user",
        ));
    }

    #[test]
    fn avatar_palette_cache_uses_photo_content_and_reuses_identical_photos() {
        fn data_uri(rgb: [u8; 3]) -> String {
            let pixels = image::RgbImage::from_pixel(12, 12, image::Rgb(rgb));
            let mut encoded = Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(pixels)
                .write_to(&mut encoded, image::ImageFormat::Png)
                .expect("encode a tiny avatar");
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(encoded.into_inner())
            )
        }

        let warm_avatar = data_uri([188, 76, 52]);
        let cool_avatar = data_uri([38, 102, 184]);
        let warm = avatar_dominant_color(&warm_avatar).expect("warm avatar color");
        let cool = avatar_dominant_color(&cool_avatar).expect("cool avatar color");

        assert_ne!(warm, cool);
        assert_eq!(participant_tile_color("participant", &warm_avatar), warm);
        assert_eq!(participant_tile_color("participant", &warm_avatar), warm);
        assert_eq!(participant_tile_color("participant", &cool_avatar), cool);
    }

    #[test]
    fn avatar_palette_reads_persisted_photo_from_the_app_cache() {
        let account = format!("participant-palette-{}", uuid::Uuid::new_v4());
        let image = image::RgbImage::from_pixel(12, 12, image::Rgb([188, 76, 52]));
        let mut encoded = Cursor::new(Vec::new());
        image
            .write_to(&mut encoded, image::ImageFormat::Png)
            .expect("encode a tiny avatar");
        let bytes = encoded.into_inner();
        let file_url = crate::infrastructure::local::avatar_cache::save_avatar_bytes_to_disk(
            &account,
            "current-user",
            "image/png",
            &bytes,
        )
        .expect("persist avatar to the app cache");
        let expected = avatar_dominant_color(&format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        ))
        .expect("decode data URL color");

        assert_eq!(participant_tile_color("participant", &file_url), expected);

        crate::infrastructure::local::avatar_cache::clear_account_disk_caches(&account);
    }

    #[test]
    fn local_participant_palette_resolves_authenticated_photo_with_orgid_prefix() {
        let mut profiles = ChatProfileCache::default();
        profiles.set_account("local-user".to_owned());
        let current_photo = "data:image/png;base64,authenticated-photo";
        profiles.set_current_photo(current_photo);
        profiles.merge(
            r#"{"roster-key":{"id":"orgid:local-user","photo":"data:image/png;base64,stale-photo"}}"#,
            false,
        );

        let resolved =
            participant_avatar_photo(&profiles, "", "orgid:LOCAL-USER").map(|photo| photo.as_ref());
        assert_eq!(resolved, Some(current_photo));
        assert!(participant_avatar_photo(&profiles, "remote-user", "remote-user").is_none());
    }
}
