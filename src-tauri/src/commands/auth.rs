use crate::{
    AppState,
    domain::user::{
        CurrentUserPresence, CurrentUserProfile, CurrentUserWorkLocation, PreferredAvailability,
        PresenceDuration, StatusMessageDuration,
    },
    errors::AppError,
    infrastructure::security::auth_service::AuthStatus,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;
use url::Url;

const AUTH_STATUS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const LOCAL_ACCOUNT_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const LOCAL_ACCOUNT_CLEAR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const SIGN_OUT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

const DISABLE_MICROSOFT_LOGIN_AUTOFILL: &str = r#"
(() => {
  if (!/(^|\.)login\.(microsoftonline|microsoft|live)\.com$/i.test(window.location.hostname)) return;
  const selectors = 'form, input, textarea, select';
  const disable = (root) => {
    if (!(root instanceof Element)) return;
    const fields = [];
    if (root.matches(selectors)) fields.push(root);
    fields.push(...root.querySelectorAll(selectors));
    for (const field of fields) {
      if (field.getAttribute('autocomplete') !== 'off') field.setAttribute('autocomplete', 'off');
    }
  };
  disable(document.documentElement);
  new MutationObserver((records) => {
    for (const record of records) {
      if (record.type === 'attributes') disable(record.target);
      for (const node of record.addedNodes) disable(node);
    }
  }).observe(document, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ['autocomplete'],
  });
})();
"#;

#[tauri::command]
pub async fn open_account_portal(app: AppHandle) -> Result<(), AppError> {
    app.opener()
        .open_url("https://myaccount.microsoft.com/", None::<&str>)
        .map_err(|_| {
            AppError::new(
                "account_portal",
                "Não foi possível abrir a conta Microsoft.",
            )
        })
}

#[tauri::command]
pub async fn auth_status(state: State<'_, AppState>) -> Result<AuthStatus, AppError> {
    let result = tokio::time::timeout(AUTH_STATUS_TIMEOUT, state.auth.status())
        .await
        .map_err(|_| {
            AppError::new(
                "auth_status_timeout",
                "O cofre seguro demorou para responder. Tente entrar novamente.",
            )
        })?;
    if !matches!(&result, Ok(status) if status.authenticated) {
        state.realtime.stop().await;
    }
    result
}

#[tauri::command]
pub async fn validate_chat_session(state: State<'_, AppState>) -> Result<(), AppError> {
    state.auth.validate_chat_session().await
}

#[tauri::command]
pub async fn start_sign_in(app: AppHandle, state: State<'_, AppState>) -> Result<(), AppError> {
    if let Some(window) = app.get_webview_window("microsoft-login") {
        let _ = window.set_focus();
        return Ok(());
    }
    state.realtime.stop().await;
    let login = state.auth.begin_sign_in().await?;
    open_microsoft_login_window(app, login.authorize_url, "Entrar com a Microsoft").await
}

#[tauri::command]
pub async fn start_meeting_calendar_consent(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    if let Some(window) = app.get_webview_window("microsoft-login") {
        let _ = window.set_focus();
        return Ok(());
    }
    let login = state.auth.begin_meeting_calendar_consent().await?;
    open_microsoft_login_window(app, login.authorize_url, "Permissões de reuniões e agenda").await
}

async fn open_microsoft_login_window(
    app: AppHandle,
    authorize_url: String,
    title: &'static str,
) -> Result<(), AppError> {
    let callback_app = app.clone();
    let window = WebviewWindowBuilder::new(
        &app,
        "microsoft-login",
        WebviewUrl::External(Url::parse(&authorize_url).map_err(|_| {
            AppError::new(
                "auth_url_invalid",
                "Não foi possível abrir a entrada Microsoft.",
            )
        })?),
    )
    .title(title)
    .initialization_script_for_all_frames(DISABLE_MICROSOFT_LOGIN_AUTOFILL)
    .inner_size(460.0, 590.0)
    .min_inner_size(460.0, 590.0)
    .max_inner_size(460.0, 590.0)
    .center()
    .decorations(true)
    .resizable(false)
    .on_navigation(move |url| {
        if crate::infrastructure::security::auth_service::is_microsoft_callback(url) {
            let callback = url.as_str().to_owned();
            let callback_app = callback_app.clone();
            tauri::async_runtime::spawn(async move {
                let auth = callback_app.state::<AppState>().auth.clone();
                let result = auth.complete_authorization_callback(&callback).await;
                if let Some(window) = callback_app.get_webview_window("microsoft-login") {
                    let _ = window.close();
                }
                if result.is_ok() {
                    let _ = callback_app.emit("microsoft-auth-complete", ());
                }
            });
            return false;
        }
        url.scheme() == "https"
    })
    .build()
    .map_err(|_| {
        AppError::new(
            "auth_window_unavailable",
            "Não foi possível abrir a janela de entrada Microsoft.",
        )
    });
    let window = match window {
        Ok(window) => window,
        Err(error) => {
            app.state::<AppState>().auth.cancel_sign_in(false).await;
            return Err(error);
        }
    };
    let close_app = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
            let app = close_app.clone();
            tauri::async_runtime::spawn(async move {
                app.state::<AppState>().auth.cancel_sign_in(true).await;
            });
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn validate_meeting_calendar_permissions(
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.auth.validate_meeting_calendar_permissions().await
}

#[tauri::command]
pub async fn show_startup_splash_after_sign_in(app: AppHandle) -> Result<(), String> {
    let main_window = app
        .get_webview_window("main")
        .ok_or_else(|| "A janela principal não está disponível.".to_string())?;
    crate::show_startup_splash(&app)?;
    if let Err(error) = main_window.hide() {
        let _ = crate::complete_startup_splash(app);
        return Err(error.to_string());
    }
    Ok(())
}

#[tauri::command]
pub async fn start_teams_realtime(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.realtime.start(app).await
}

#[tauri::command]
pub async fn stop_teams_realtime(state: State<'_, AppState>) -> Result<(), AppError> {
    state.realtime.stop().await;
    Ok(())
}

#[tauri::command]
pub async fn watch_chat_presence(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    user_ids: Vec<String>,
) -> Result<crate::infrastructure::remote::teams_realtime::PresenceSnapshotSummary, AppError> {
    state.realtime.watch_presence(app, user_ids).await
}

#[tauri::command]
pub async fn get_cached_chat_presence(
    state: State<'_, AppState>,
    user_ids: Vec<String>,
) -> Result<Vec<crate::infrastructure::local::database::CachedPresence>, AppError> {
    state.realtime.cached_presence(user_ids).await
}

#[tauri::command]
pub async fn current_user_profile(
    state: State<'_, AppState>,
) -> Result<CurrentUserProfile, AppError> {
    let mut profile = match state.graph.current_user_profile().await {
        Ok(profile) => profile,
        Err(graph_error) => {
            let user_id = state.engine.current_display_user_id().await?;
            state
                .graph
                .teams_user_profile(&user_id)
                .await
                .map_err(|_| graph_error)?
        }
    };
    let missing_identity_fields = profile.display_name.is_none()
        || (profile.mail.is_none() && profile.user_principal_name.is_none());
    if missing_identity_fields {
        if let Ok(teams_profile) = state.graph.teams_user_profile(&profile.id).await {
            fill_missing_profile_fields(&mut profile, teams_profile);
        }
    }
    state.engine.synchronize_account(profile.id.clone()).await?;
    state
        .engine
        .save_current_user_profile(profile.clone())
        .await?;
    Ok(profile)
}

#[tauri::command]
pub async fn get_cached_current_user_profile(
    state: State<'_, AppState>,
) -> Result<Option<CurrentUserProfile>, AppError> {
    tokio::time::timeout(LOCAL_ACCOUNT_READ_TIMEOUT, state.engine.cached_current_user_profile())
        .await
        .map_err(|_| {
            AppError::new(
                "local_profile_read_timeout",
                "A leitura do perfil salvo demorou demais. Tente novamente.",
            )
        })?
}

fn fill_missing_profile_fields(profile: &mut CurrentUserProfile, fallback: CurrentUserProfile) {
    profile.display_name = profile.display_name.take().or(fallback.display_name);
    profile.mail = profile.mail.take().or(fallback.mail);
    profile.user_principal_name = profile
        .user_principal_name
        .take()
        .or(fallback.user_principal_name);
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn teams_profile_fills_missing_graph_identity_without_replacing_graph_values() {
        let mut graph = CurrentUserProfile {
            id: "graph-id".into(),
            display_name: None,
            mail: Some("graph@example.com".into()),
            user_principal_name: None,
        };
        let teams = CurrentUserProfile {
            id: "teams-id".into(),
            display_name: Some("Neverson Bento da Silva".into()),
            mail: Some("teams@example.com".into()),
            user_principal_name: Some("neverson@example.com".into()),
        };

        fill_missing_profile_fields(&mut graph, teams);

        assert_eq!(graph.id, "graph-id");
        assert_eq!(
            graph.display_name.as_deref(),
            Some("Neverson Bento da Silva")
        );
        assert_eq!(graph.mail.as_deref(), Some("graph@example.com"));
        assert_eq!(
            graph.user_principal_name.as_deref(),
            Some("neverson@example.com")
        );
    }
}

#[tauri::command]
pub async fn current_user_presence(
    state: State<'_, AppState>,
) -> Result<CurrentUserPresence, AppError> {
    match state.graph.current_user_presence().await {
        Ok(presence) if is_known_presence(&presence) => Ok(presence),
        graph_result => {
            let graph_error = graph_result.err();
            let user_id = match state.engine.current_display_user_id().await {
                Ok(user_id) => user_id,
                Err(identity_error) => return Err(graph_error.unwrap_or(identity_error)),
            };
            match state.graph.teams_user_presence(&user_id).await {
                Ok(presence) if is_known_presence(&presence) => Ok(presence),
                Ok(presence) => Ok(presence),
                Err(teams_error) => Err(graph_error.unwrap_or(teams_error)),
            }
        }
    }
}

fn is_known_presence(presence: &CurrentUserPresence) -> bool {
    !presence.availability.eq_ignore_ascii_case("unknown")
        && !presence
            .availability
            .eq_ignore_ascii_case("presenceunknown")
}

#[tauri::command]
pub async fn set_current_user_presence(
    availability: PreferredAvailability,
    duration: PresenceDuration,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let user_id = state.engine.current_display_user_id().await?;
    state
        .graph
        .set_user_preferred_presence(&user_id, availability, duration)
        .await
}

#[tauri::command]
pub async fn set_current_user_status_message(
    message: String,
    duration: StatusMessageDuration,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let user_id = state.engine.current_display_user_id().await?;
    state
        .graph
        .set_user_status_message(&user_id, &message, duration)
        .await
}

#[tauri::command]
pub async fn set_current_user_work_location(
    location: CurrentUserWorkLocation,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.graph.set_current_user_work_location(location).await
}

#[tauri::command]
pub async fn current_user_photo(state: State<'_, AppState>) -> Result<Option<String>, AppError> {
    let account = state.database.current_user_id().await?;
    if let Some(account) = account.as_ref()
        && let Some(photo) = state.database.cached_profile_photos(vec![account.clone()]).await?.remove(account).flatten()
    {
        return Ok(Some(photo));
    }
    let photo = state.graph.current_user_photo().await?;
    if let (Some(account), Some(photo)) = (account, photo.as_ref()) {
        state.database.save_account_profile_photos(account.clone(), [(account, Some(photo.clone()))].into()).await?;
    }
    Ok(photo)
}

#[tauri::command]
pub async fn clear_local_account_data(state: State<'_, AppState>) -> Result<(), AppError> {
    tokio::time::timeout(LOCAL_ACCOUNT_CLEAR_TIMEOUT, async {
        state.realtime.stop().await;
        state.engine.clear_local_account_data().await
    })
    .await
    .map_err(|_| {
        AppError::new(
            "local_account_clear_timeout",
            "A limpeza e proteção do cache local demorou demais. Tente novamente.",
        )
    })?
}

#[tauri::command]
pub async fn sign_out(app: AppHandle, state: State<'_, AppState>) -> Result<(), AppError> {
    tokio::time::timeout(SIGN_OUT_TIMEOUT, async {
        state.realtime.stop().await;

        if let Some(login_window) = app.get_webview_window("microsoft-login") {
            let _ = login_window.close();
        }

        state.engine.clear_local_account_data().await?;
        state.auth.sign_out().await?;
        Ok(())
    })
    .await
    .map_err(|_| {
        AppError::new(
            "sign_out_timeout",
            "A saída e a limpeza local demoraram demais. Tente novamente.",
        )
    })?
}

#[tauri::command]
pub async fn has_local_account_identity(state: State<'_, AppState>) -> Result<bool, AppError> {
    tokio::time::timeout(LOCAL_ACCOUNT_READ_TIMEOUT, state.engine.has_local_account_identity())
        .await
        .map_err(|_| {
            AppError::new(
                "local_account_read_timeout",
                "A leitura da identidade local demorou demais. Tente novamente.",
            )
        })?
}
