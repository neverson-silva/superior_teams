use crate::{AppState, domain::meeting::InstantMeeting, errors::AppError};
use serde::Deserialize;
use serde_json::Value;
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn create_instant_meeting(
    title: String,
    state: State<'_, AppState>,
) -> Result<InstantMeeting, AppError> {
    state.meetings.create_instant_meeting(title).await
}

#[tauri::command]
pub async fn prepare_instant_meeting(state: State<'_, AppState>) -> Result<(), AppError> {
    state.meetings.prepare_instant_meeting().await
}

#[tauri::command]
pub async fn list_meeting_backgrounds(
    state: State<'_, AppState>,
) -> Result<Vec<crate::application::meeting_call::MeetingBackgroundOption>, AppError> {
    let session = state.auth.session().await?;
    state.meeting_call.backgrounds(&session).await
}

#[tauri::command]
pub fn list_meeting_cameras(
    state: State<'_, AppState>,
) -> Result<Vec<crate::application::meeting_call::MeetingCameraOption>, AppError> {
    state.meeting_call.cameras()
}

#[tauri::command]
pub fn list_meeting_audio_devices(
    state: State<'_, AppState>,
) -> Result<Vec<crate::application::meeting_call::MeetingAudioDeviceOption>, AppError> {
    state.meeting_call.prejoin_audio_devices()
}

#[tauri::command]
pub async fn test_meeting_audio(
    test_id: String,
    microphone_id: Option<String>,
    speaker_id: Option<String>,
    levels: tauri::ipc::Channel<f32>,
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    if !window.label().starts_with("meeting-") {
        return Err(AppError::new(
            "meeting_audio_test_unavailable",
            "The audio test is available in a meeting window.",
        ));
    }
    state
        .meeting_audio_test
        .run(window.label(), test_id, microphone_id, speaker_id, levels)
        .await
}

#[tauri::command]
pub fn stop_meeting_audio_test(test_id: String, window: WebviewWindow, state: State<'_, AppState>) {
    state
        .meeting_audio_test
        .cancel(window.label(), Some(&test_id));
}

#[tauri::command]
pub async fn get_meeting_prejoin_participants(
    join_url: String,
    meeting_data: Option<Value>,
    state: State<'_, AppState>,
) -> Result<Vec<crate::application::meeting_call::MeetingPrejoinParticipant>, AppError> {
    if join_url.trim().is_empty() {
        return Ok(Vec::new());
    }
    let session = state.auth.session().await?;
    state
        .meeting_call
        .prejoin_participants(session, join_url, meeting_data)
        .await
}

#[tauri::command]
pub async fn start_meeting_preview(
    camera_id: Option<String>,
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<u64, AppError> {
    state.meeting_call.start_preview(window, camera_id).await
}

#[tauri::command]
pub async fn stop_meeting_preview(
    preview_id: Option<u64>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    if let Some(preview_id) = preview_id {
        state.meeting_call.stop_preview_generation(preview_id).await;
    } else {
        state.meeting_call.stop_preview().await;
    }
    Ok(())
}

#[tauri::command]
pub async fn set_meeting_preview_background(
    background_choice: Option<String>,
    background_image_path: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let needs_session = background_choice
        .as_deref()
        .is_some_and(|choice| !matches!(choice, "none" | "blur" | "custom"));
    let session = if needs_session {
        Some(state.auth.session().await?)
    } else {
        None
    };
    state
        .meeting_call
        .set_preview_background(
            session.as_ref(),
            background_choice.as_deref(),
            background_image_path.as_deref(),
        )
        .await
}

#[tauri::command]
pub async fn set_meeting_preview_effects(
    camera_effects: crate::application::meeting_call::MeetingCameraEffects,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.meeting_call.set_preview_effects(camera_effects).await;
    Ok(())
}

#[tauri::command]
pub async fn set_meeting_preview_mask_warmup(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.meeting_call.set_preview_mask_warmup(enabled).await;
    Ok(())
}

#[tauri::command]
pub async fn join_meeting(
    join_url: String,
    meeting_data: Option<Value>,
    camera_on: bool,
    microphone_on: bool,
    audio_mode: Option<String>,
    camera_id: Option<String>,
    camera_label: Option<String>,
    microphone_id: Option<String>,
    microphone_label: Option<String>,
    speaker_id: Option<String>,
    speaker_label: Option<String>,
    background_choice: Option<String>,
    background_image_path: Option<String>,
    camera_effects: Option<crate::application::meeting_call::MeetingCameraEffects>,
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let session = state.auth.session().await?;
    state
        .meeting_call
        .join(
            window,
            session,
            join_url,
            meeting_data,
            camera_on,
            microphone_on,
            audio_mode,
            camera_id,
            camera_label,
            microphone_id,
            microphone_label,
            speaker_id,
            speaker_label,
            background_choice,
            background_image_path,
            camera_effects,
        )
        .await
}

#[tauri::command]
pub async fn set_meeting_microphone(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.meeting_call.set_microphone(enabled).await
}

#[tauri::command]
pub async fn set_meeting_camera(enabled: bool, state: State<'_, AppState>) -> Result<(), AppError> {
    state.meeting_call.set_camera(enabled).await
}

#[tauri::command]
pub async fn select_meeting_audio_device(
    kind: String,
    id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.meeting_call.select_audio_device(&kind, &id).await
}

#[tauri::command]
pub async fn select_meeting_camera(id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    state.meeting_call.select_camera(&id).await
}

#[tauri::command]
pub async fn set_meeting_mic_processing(
    noise_suppression: String,
    music_mode: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .meeting_call
        .set_mic_processing(&noise_suppression, music_mode)
        .await
}

#[tauri::command]
pub async fn set_meeting_camera_effects(
    effects: crate::application::meeting_call::MeetingCameraEffects,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.meeting_call.set_camera_effects(effects).await
}

#[tauri::command]
pub async fn set_meeting_background(
    background_choice: Option<String>,
    background_image_path: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let needs_session = background_choice
        .as_deref()
        .is_some_and(|choice| !matches!(choice, "none" | "blur" | "custom"));
    let session = if needs_session {
        Some(state.auth.session().await?)
    } else {
        None
    };
    state
        .meeting_call
        .set_background(
            session.as_ref(),
            background_choice.as_deref(),
            background_image_path.as_deref(),
        )
        .await
}

#[tauri::command]
pub async fn set_meeting_captions(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.meeting_call.set_captions(enabled).await
}

#[tauri::command]
pub async fn set_meeting_hand(raised: bool, state: State<'_, AppState>) -> Result<(), AppError> {
    state.meeting_call.set_hand(raised).await
}

#[tauri::command]
pub async fn set_meeting_recording(
    enabled: bool,
    title: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.meeting_call.set_recording(enabled, title).await
}

#[tauri::command]
pub async fn consent_to_meeting_recording(state: State<'_, AppState>) -> Result<(), AppError> {
    state.meeting_call.consent_to_recording().await
}

#[tauri::command]
pub async fn end_meeting_for_everyone(state: State<'_, AppState>) -> Result<(), AppError> {
    state.meeting_call.end_meeting().await
}

#[tauri::command]
pub async fn leave_meeting(state: State<'_, AppState>) -> Result<(), AppError> {
    state.meeting_call.leave().await
}

#[tauri::command]
pub async fn close_meeting_window(
    joined: bool,
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.meeting_audio_test.cancel(window.label(), None);
    if joined {
        let _ = state.meeting_call.leave().await;
    }
    state.meeting_call.stop_preview().await;
    window
        .destroy()
        .map_err(|error| AppError::new("meeting_window_close", error.to_string()))
}

#[tauri::command]
pub async fn prepare_meeting_share(state: State<'_, AppState>) -> Result<(), AppError> {
    state.meeting_call.prepare_screen_share().await
}

#[tauri::command]
pub async fn start_meeting_share_source(
    id: String,
    kind: String,
    title: String,
    share_sound: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .meeting_call
        .start_share_source(&id, &kind, title, share_sound)
        .await
}

#[tauri::command]
pub async fn stop_meeting_share(state: State<'_, AppState>) -> Result<(), AppError> {
    state.meeting_call.stop_screen_share().await
}

#[tauri::command]
pub async fn send_meeting_reaction(
    name: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.meeting_call.send_reaction(&name).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingInvitePerson {
    pub id: String,
    pub display_name: Option<String>,
    pub mail: Option<String>,
    pub user_principal_name: Option<String>,
}

#[tauri::command]
pub async fn invite_meeting_participants(
    people: Vec<MeetingInvitePerson>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let people = people
        .into_iter()
        .map(|person| crate::domain::user::DirectoryPerson {
            id: person.id,
            display_name: person.display_name,
            mail: person.mail,
            user_principal_name: person.user_principal_name,
        })
        .collect();
    state.meeting_call.invite_participants(people).await
}

#[tauri::command]
pub fn open_meeting_invite_email(
    join_url: String,
    meeting_title: String,
    subject: String,
    body: String,
    app: AppHandle,
) -> Result<(), AppError> {
    let parsed = url::Url::parse(join_url.trim())
        .map_err(|_| AppError::new("meeting_invite_url", "O link da reunião é inválido."))?;
    let trusted_host = parsed.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("teams.microsoft.com")
            || host.eq_ignore_ascii_case("teams.live.com")
            || host.ends_with(".teams.microsoft.com")
    });
    if parsed.scheme() != "https" || !trusted_host {
        return Err(AppError::new(
            "meeting_invite_url",
            "O link da reunião não é seguro.",
        ));
    }
    let meeting_title = meeting_title.trim();
    if meeting_title.is_empty() || meeting_title.chars().count() > 200 {
        return Err(AppError::new(
            "meeting_invite_title",
            "O nome da reunião é inválido.",
        ));
    }
    if subject.trim().is_empty()
        || subject.chars().count() > 300
        || body.chars().count() > 3000
        || !body.contains(&join_url)
    {
        return Err(AppError::new(
            "meeting_invite_email",
            "Os detalhes do convite são inválidos.",
        ));
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("subject", subject.trim())
        .append_pair("body", &body)
        .finish();
    app.opener()
        .open_url(format!("mailto:?{query}"), None::<&str>)
        .map_err(|error| AppError::new("meeting_invite_email", error.to_string()))
}
