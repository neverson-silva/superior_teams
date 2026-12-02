mod application;
mod commands;
mod domain;
mod errors;
mod infrastructure;

use std::sync::Arc;
use tauri::{AppHandle, Manager};

const AUTH_WINDOW_SIZE: (f64, f64) = (720.0, 520.0);
const AUTH_WINDOW_MIN_SIZE: (f64, f64) = (720.0, 520.0);
const MAIN_WINDOW_SIZE: (f64, f64) = (1440.0, 900.0);
const MAIN_WINDOW_MIN_SIZE: (f64, f64) = (960.0, 640.0);

pub struct NativeWindowMaterial(pub bool);

#[tauri::command]
fn get_application_locale(
    state: tauri::State<'_, application::locale::LocaleSettings>,
) -> application::locale::LocalePreference {
    state.get()
}

#[tauri::command]
fn set_application_locale(
    state: tauri::State<'_, application::locale::LocaleSettings>,
    mode: String,
    locale: String,
) -> Result<application::locale::LocalePreference, String> {
    state.set(&mode, &locale)
}

#[tauri::command]
fn native_window_material_enabled(state: tauri::State<'_, NativeWindowMaterial>) -> bool {
    state.0
}

#[cfg(target_os = "macos")]
fn apply_native_window_corner_radius(window: &tauri::WebviewWindow) -> Result<(), String> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = window.window_handle().map_err(|error| error.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("A janela principal não expôs uma view AppKit.".into());
    };
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.setWantsLayer(true);
    let layer = view
        .layer()
        .ok_or_else(|| "A view AppKit não criou sua camada.".to_string())?;
    layer.setCornerRadius(12.0);
    layer.setMasksToBounds(true);
    Ok(())
}

use application::{
    activity_engine::ActivityEngine,
    call_history_engine::CallHistoryEngine,
    chat_sections::ChatSections,
    meeting_call::MeetingCallManager,
    meeting_engine::MeetingEngine,
    message_engine::MessageEngine,
    message_media::{self, MediaService},
    teams_engine::TeamsEngine,
};
use commands::{activity, auth, calendar, call_history, chat, chat_sections, meeting, teams};
use infrastructure::{
    local::database::Database,
    remote::{
        activity_feed::ChatServiceActivityClient, call_log::ChatServiceCallLogClient,
        chat_sections::ChatServiceSections, graph::GraphClient, teams_realtime::TeamsRealtime,
    },
    security::auth_service::AuthService,
};

pub struct AppState {
    pub database: Database,
    pub(crate) media: MediaService,
    pub engine: MessageEngine<GraphClient>,
    pub meetings: MeetingEngine<GraphClient>,
    pub meeting_call: MeetingCallManager,
    pub teams: TeamsEngine<GraphClient>,
    pub auth: Arc<AuthService>,
    pub graph: GraphClient,
    pub chat_sections: ChatSections<ChatServiceSections>,
    pub call_history: CallHistoryEngine<ChatServiceCallLogClient>,
    pub activity: ActivityEngine<ChatServiceActivityClient>,
    pub realtime: TeamsRealtime,
}

#[tauri::command]
fn finish_startup(app: AppHandle, authenticated: Option<bool>) -> Result<(), String> {
    #[cfg(debug_assertions)]
    eprintln!(
        "[startup-trace] native-finish-startup-authenticated={} wall_clock_ms={}",
        authenticated.unwrap_or(false),
        chrono::Utc::now().timestamp_millis()
    );
    let main_window = app
        .get_webview_window("main")
        .ok_or_else(|| "A janela principal não está disponível.".to_string())?;
    if authenticated.unwrap_or(false) {
        show_authenticated_main_window(&main_window)?;
    } else {
        show_auth_window(&main_window)?;
        complete_startup_splash(app)?;
    }

    Ok(())
}

#[tauri::command]
fn reload_startup_window(app: AppHandle) -> Result<(), String> {
    let main_window = app
        .get_webview_window("main")
        .ok_or_else(|| "A janela principal não está disponível.".to_string())?;
    main_window.reload().map_err(|error| error.to_string())
}

#[tauri::command]
fn complete_startup_splash(app: AppHandle) -> Result<(), String> {
    if let Some(splash_window) = app.get_webview_window("splash") {
        splash_window.close().map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub(crate) fn show_startup_splash(app: &AppHandle) -> Result<(), String> {
    let splash_window = match app.get_webview_window("splash") {
        Some(window) => window,
        None => {
            let config = app
                .config()
                .app
                .windows
                .iter()
                .find(|config| config.label == "splash")
                .ok_or_else(|| "A configuração da tela de inicialização não existe.".to_string())?;
            tauri::WebviewWindowBuilder::from_config(app, config)
                .map_err(|error| error.to_string())?
                .visible(false)
                .build()
                .map_err(|error| error.to_string())?
        }
    };
    let _ = splash_window.center();
    splash_window.show().map_err(|error| error.to_string())?;
    let _ = splash_window.set_focus();
    Ok(())
}

#[tauri::command]
fn set_authenticated_window(app: AppHandle, authenticated: bool) -> Result<(), String> {
    let main_window = app
        .get_webview_window("main")
        .ok_or_else(|| "A janela principal não está disponível.".to_string())?;
    if authenticated {
        show_authenticated_main_window(&main_window)
    } else {
        show_auth_window(&main_window)?;
        complete_startup_splash(app)
    }
}

fn show_auth_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    window
        .set_max_size(None::<tauri::LogicalSize<f64>>)
        .map_err(|error| error.to_string())?;
    window
        .set_min_size(Some(tauri::LogicalSize::new(
            AUTH_WINDOW_MIN_SIZE.0,
            AUTH_WINDOW_MIN_SIZE.1,
        )))
        .map_err(|error| error.to_string())?;
    window
        .set_resizable(false)
        .map_err(|error| error.to_string())?;
    window
        .set_size(tauri::LogicalSize::new(
            AUTH_WINDOW_SIZE.0,
            AUTH_WINDOW_SIZE.1,
        ))
        .map_err(|error| error.to_string())?;
    window.center().map_err(|error| error.to_string())?;
    window.show().map_err(|error| error.to_string())?;
    let _ = window.set_focus();
    Ok(())
}

fn show_authenticated_main_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    // The same main window hosts the sign-in screen, which disables resizing.
    // Restore the native resize style before the visible-window early return
    // so signing in does not leave the authenticated app borderless and fixed.
    window
        .set_resizable(true)
        .map_err(|error| error.to_string())?;

    // `finish_startup` can be reached more than once during auth recovery. Do
    // not resize or recenter a window the user is already using (especially if
    // it is zoomed/maximized or has been moved to another monitor).
    if window.is_visible().unwrap_or(false) {
        window.show().map_err(|error| error.to_string())?;
        let _ = window.set_focus();
        return Ok(());
    }

    window
        .set_max_size(None::<tauri::LogicalSize<f64>>)
        .map_err(|error| error.to_string())?;
    window
        .set_min_size(Some(tauri::LogicalSize::new(
            MAIN_WINDOW_MIN_SIZE.0,
            MAIN_WINDOW_MIN_SIZE.1,
        )))
        .map_err(|error| error.to_string())?;
    window
        .set_size(tauri::LogicalSize::new(
            MAIN_WINDOW_SIZE.0,
            MAIN_WINDOW_SIZE.1,
        ))
        .map_err(|error| error.to_string())?;
    window.center().map_err(|error| error.to_string())?;
    window.show().map_err(|error| error.to_string())?;
    let _ = window.set_focus();
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .on_permission_request(|webview, kind| {
            use tauri::webview::{PermissionKind, PermissionResponse};

            // The operating system still owns the first camera/microphone
            // authorization. Allow this local meeting WebView so its per-window
            // browser permission does not prompt again for every call.
            if !webview.label().starts_with("meeting-") {
                return PermissionResponse::Default;
            }

            match kind {
                PermissionKind::Camera | PermissionKind::Microphone => PermissionResponse::Allow,
                _ => PermissionResponse::Default,
            }
        })
        .register_asynchronous_uri_scheme_protocol("message-media", |ctx, request, responder| {
            if ctx.webview_label() != "main" {
                responder.respond(
                    tauri::http::Response::builder()
                        .status(403)
                        .body(Vec::new())
                        .unwrap(),
                );
                return;
            }
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn(async move {
                responder.respond(message_media::local_response(app, request).await);
            });
        })
        .register_asynchronous_uri_scheme_protocol("meeting-media", |ctx, request, responder| {
            if !ctx.webview_label().starts_with("meeting-") {
                responder.respond(
                    tauri::http::Response::builder()
                        .status(403)
                        .body(Vec::new())
                        .unwrap(),
                );
                return;
            }
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn(async move {
                let (key, since) = request.uri().query().map_or((None, None), |query| {
                    let mut key = None;
                    let mut since = None;
                    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
                        match name.as_ref() {
                            "key" => key = Some(value.into_owned()),
                            "since" => since = value.parse::<u64>().ok(),
                            _ => {}
                        }
                    }
                    (key, since)
                });
                let frame = key.map(|key| app.state::<AppState>().meeting_call.frame(&key, since));
                let response = match frame {
                    Some(application::meeting_call::FrameRead::UpdatedBgra(
                        revision,
                        width,
                        height,
                        pixels,
                    )) => tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", "application/x-bgra")
                        .header("X-Frame-Revision", revision.to_string())
                        .header("X-Frame-Width", width.to_string())
                        .header("X-Frame-Height", height.to_string())
                        .header("Cache-Control", "no-store")
                        .header("Access-Control-Allow-Origin", "*")
                        // The preview reader is a WebView fetch from a custom
                        // URI scheme. These metadata headers are not CORS
                        // safelisted, so expose them or the renderer sees null
                        // dimensions and silently leaves its canvas black.
                        .header(
                            "Access-Control-Expose-Headers",
                            "X-Frame-Revision, X-Frame-Width, X-Frame-Height",
                        )
                        .body(pixels)
                        .unwrap(),
                    Some(application::meeting_call::FrameRead::UpdatedI420(
                        revision,
                        width,
                        height,
                        chroma_width,
                        chroma_height,
                        pixels,
                    )) => tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", "application/x-i420")
                        .header("X-Frame-Format", "i420")
                        .header("X-Frame-Revision", revision.to_string())
                        .header("X-Frame-Width", width.to_string())
                        .header("X-Frame-Height", height.to_string())
                        .header("X-Frame-Chroma-Width", chroma_width.to_string())
                        .header("X-Frame-Chroma-Height", chroma_height.to_string())
                        .header("Cache-Control", "no-store")
                        .header("Access-Control-Allow-Origin", "*")
                        .header(
                            "Access-Control-Expose-Headers",
                            "X-Frame-Format, X-Frame-Revision, X-Frame-Width, X-Frame-Height, X-Frame-Chroma-Width, X-Frame-Chroma-Height",
                        )
                        .body(pixels)
                        .unwrap(),
                    Some(application::meeting_call::FrameRead::Unchanged(revision)) => {
                        tauri::http::Response::builder()
                            .status(204)
                            .header("X-Frame-Revision", revision.to_string())
                            .header("Cache-Control", "no-store")
                            .header("Access-Control-Allow-Origin", "*")
                            .header("Access-Control-Expose-Headers", "X-Frame-Revision")
                            .body(Vec::new())
                            .unwrap()
                    }
                    Some(application::meeting_call::FrameRead::Missing) | None => {
                        tauri::http::Response::builder()
                            .status(404)
                            .header("Cache-Control", "no-store")
                            .header("Access-Control-Allow-Origin", "*")
                            .body(Vec::new())
                            .unwrap()
                    }
                };
                responder.respond(response);
            });
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .setup(|app| {
            #[cfg(target_os = "macos")]
            let native_window_material_enabled = {
                use window_vibrancy::{
                    NSVisualEffectMaterial, NSVisualEffectState, apply_vibrancy,
                };

                app.get_webview_window("main").is_some_and(|window| {
                    if let Err(error) = apply_native_window_corner_radius(&window) {
                        eprintln!("[window-frame] macOS corner clipping unavailable: {error}");
                    }
                    match apply_vibrancy(
                        &window,
                        NSVisualEffectMaterial::Sidebar,
                        Some(NSVisualEffectState::FollowsWindowActiveState),
                        Some(12.0),
                    ) {
                        Ok(()) => true,
                        Err(error) => {
                            eprintln!("[window-material] macOS vibrancy unavailable: {error}");
                            false
                        }
                    }
                })
            };
            #[cfg(not(target_os = "macos"))]
            let native_window_material_enabled = false;
            app.manage(NativeWindowMaterial(native_window_material_enabled));

            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            app.manage(application::locale::LocaleSettings::open(
                data_dir.join("locale-preference.json"),
            ));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700))?;
            }
            let turso_opened_at = std::time::Instant::now();
            let database = Database::open(data_dir.join("superior-teams.turso"))
                .map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) })?;
            #[cfg(debug_assertions)]
            eprintln!(
                "[startup-trace] turso-ready elapsed_ms={} wall_clock_ms={}",
                turso_opened_at.elapsed().as_millis(),
                chrono::Utc::now().timestamp_millis()
            );
            let auth = Arc::new(AuthService::new());
            let graph = GraphClient::new(auth.clone());
            let call_history = CallHistoryEngine::new(ChatServiceCallLogClient::new(auth.clone()));
            let chat_sections =
                ChatSections::new(ChatServiceSections::new(auth.clone()), database.clone());
            let activity = ActivityEngine::new(ChatServiceActivityClient::new(auth.clone()));
            let realtime = TeamsRealtime::new(auth.clone(), database.clone());
            let engine = MessageEngine::new(database.clone(), graph.clone());
            let meetings = MeetingEngine::new(graph.clone());
            app.manage(AppState {
                database: database.clone(),
                media: MediaService::default(),
                engine,
                meetings,
                meeting_call: MeetingCallManager::new(
                    app.path().app_cache_dir()?.join("meeting-backgrounds"),
                ),
                teams: TeamsEngine::new(database.clone(), graph.clone()),
                auth,
                graph,
                chat_sections,
                call_history,
                activity,
                realtime,
            });
            message_media::start_background_worker(app.handle().clone());
            // The authenticated main window is revealed by the renderer only
            // after its initial chat catalog and recent-message sync completes.
            if let Err(error) = show_startup_splash(app.handle()) {
                eprintln!("[startup] Não foi possível exibir o splash: {error}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_application_locale,
            set_application_locale,
            message_media::prepare_chat_media,
            message_media::get_message_media_stats,
            finish_startup,
            reload_startup_window,
            complete_startup_splash,
            set_authenticated_window,
            native_window_material_enabled,
            auth::auth_status,
            auth::validate_chat_session,
            auth::start_teams_realtime,
            auth::stop_teams_realtime,
            auth::watch_chat_presence,
            auth::get_cached_chat_presence,
            auth::start_sign_in,
            auth::show_startup_splash_after_sign_in,
            auth::current_user_profile,
            auth::get_cached_current_user_profile,
            auth::current_user_presence,
            auth::set_current_user_presence,
            auth::set_current_user_status_message,
            auth::set_current_user_work_location,
            auth::current_user_photo,
            auth::open_account_portal,
            auth::clear_local_account_data,
            auth::sign_out,
            auth::has_local_account_identity,
            call_history::list_call_history,
            activity::list_mentions,
            activity::mark_mention_read,
            activity::mark_all_mentions_read,
            chat::list_cached_chats,
            chat::list_cached_meeting_chats,
            chat::get_cached_chat,
            chat::open_chat_window,
            chat::get_detached_chat_snapshot,
            chat::refresh_chat_details,
            chat::get_last_selected_chat_id,
            chat::set_last_selected_chat_id,
            chat::refresh_chats,
            chat::get_chat_members,
            chat::get_chat_display_user_id,
            chat::get_chat_avatar_members,
            chat::get_chat_avatar_photos,
            chat::get_chat_custom_avatar_photo,
            chat::cache_chat_custom_avatar_thumbnail,
            chat::get_cached_chat_avatar_photos,
            chat::get_chat_unread_states,
            chat::list_saved_messages,
            chat::allow_priority_messages,
            chat::set_saved_message,
            chat_sections::list_chat_sections,
            chat_sections::get_cached_chat_sections,
            chat_sections::change_chat_sections,
            chat_sections::load_section_chats,
            chat::create_chat,
            chat::rename_group_chat,
            chat::remove_group_chat_member,
            chat::add_group_chat_member,
            chat::search_directory_people,
            chat::get_chat_user_profile,
            chat::get_chat_user_org_chart,
            chat::load_more_chats,
            chat::search_chat_messages,
            chat::resolve_search_chat,
            chat::get_global_search_bootstrap,
            chat::record_global_search,
            chat::remove_global_search_history,
            chat::clear_global_search_history,
            chat::search_global_cached_messages,
            chat::search_global_cached_conversations,
            chat::search_global_cached_calendar,
            chat::search_conversation_messages,
            chat::load_chat_message_context,
            chat::get_latest_messages,
            chat::get_latest_message_ids,
            chat::claim_notification_event,
            chat::get_chat_notification_preferences,
            chat::get_chat_notification_delivery_settings,
            chat::get_messages_by_ids,
            chat::get_message_cache_stats,
            chat::get_chat_message_count,
            chat::get_message_sync_stats,
            chat::sync_chat_messages,
            chat::sync_chat_messages_for_startup,
            chat::sync_chat_messages_if_due,
            chat::sync_chat_messages_if_due_for_startup,
            chat::get_cached_chat_ids,
            chat::sync_background_chat_catalog_page,
            chat::restart_background_chat_catalog,
            chat::sync_chat_message_ids,
            chat::load_older_messages,
            chat::load_older_message_ids,
            chat::load_newer_message_ids,
            chat::send_message,
            chat::send_rich_message,
            chat::mark_chat_read,
            chat::mark_chat_unread_local,
            chat::mark_chat_unread,
            chat::mark_chat_unread_from_message,
            chat::leave_chat,
            chat::remove_chat_history,
            chat::set_chat_muted,
            chat::get_chat_muted,
            chat::set_chat_hidden,
            chat::list_pinned_chat_message_ids,
            chat::list_cached_pinned_chat_message_ids,
            chat::get_chat_message_by_id,
            chat::refresh_chat_message_from_server,
            chat::list_chat_tabs,
            chat::add_chat_website_tab,
            chat::delete_chat_tab,
            chat::set_chat_message_pinned,
            chat::set_message_important,
            chat::change_message_reaction,
            chat::edit_message,
            chat::delete_message,
            chat::restore_message,
            calendar::get_account_time_zone,
            calendar::list_calendar_range,
            calendar::get_cached_calendar_range,
            calendar::sync_calendar_range_cache,
            calendar::list_calendar_transcripts,
            calendar::list_calendar_attendance_reports,
            calendar::list_calendar_attendance_records,
            calendar::get_calendar_event_attendees,
            calendar::get_calendar_availability,
            calendar::get_calendar_transcript_content,
            calendar::schedule_calendar_meeting,
            calendar::delete_calendar_event,
            calendar::respond_to_calendar_event,
            calendar::update_calendar_event,
            calendar::list_calendar_categories,
            calendar::update_calendar_personal_fields,
            calendar::forward_calendar_event,
            calendar::duplicate_calendar_event,
            meeting::create_instant_meeting,
            meeting::prepare_instant_meeting,
            meeting::list_meeting_backgrounds,
            meeting::list_meeting_cameras,
            meeting::list_meeting_audio_devices,
            meeting::get_meeting_prejoin_participants,
            meeting::start_meeting_preview,
            meeting::stop_meeting_preview,
            meeting::set_meeting_preview_background,
            meeting::set_meeting_preview_effects,
            meeting::set_meeting_preview_mask_warmup,
            meeting::join_meeting,
            meeting::set_meeting_microphone,
            meeting::set_meeting_camera,
            meeting::select_meeting_audio_device,
            meeting::select_meeting_camera,
            meeting::set_meeting_mic_processing,
            meeting::set_meeting_camera_effects,
            meeting::set_meeting_background,
            meeting::set_meeting_captions,
            meeting::set_meeting_hand,
            meeting::set_meeting_recording,
            meeting::consent_to_meeting_recording,
            meeting::end_meeting_for_everyone,
            meeting::leave_meeting,
            meeting::close_meeting_window,
            meeting::prepare_meeting_share,
            meeting::start_meeting_portal_share,
            meeting::start_meeting_share_source,
            meeting::stop_meeting_share,
            meeting::send_meeting_reaction,
            meeting::invite_meeting_participants,
            meeting::open_meeting_invite_email,
            teams::list_joined_teams,
            teams::load_channel_reaction_image,
            teams::create_team,
            teams::update_team_details,
            teams::set_team_archived,
            teams::set_channel_archived,
            teams::get_team_settings,
            teams::update_team_settings,
            teams::list_team_members,
            teams::list_team_tags,
            teams::list_team_tag_members,
            teams::create_team_tag,
            teams::update_team_tag,
            teams::delete_team_tag,
            teams::remove_team_tag_member,
            teams::add_team_member,
            teams::invite_team_guest,
            teams::promote_team_member,
            teams::remove_team_member,
            teams::list_channel_members,
            teams::list_shared_channel_teams,
            teams::list_shared_channel_allowed_members,
            teams::unshare_channel_from_team,
            teams::add_channel_member,
            teams::promote_channel_member,
            teams::remove_channel_member,
            teams::get_team_avatar_photos,
            teams::list_team_channels,
            teams::list_pinned_channels,
            teams::set_channel_pinned,
            teams::create_team_channel,
            teams::rename_team_channel,
            teams::delete_team_channel,
            teams::list_channel_files,
            teams::list_channel_tabs,
            teams::delete_channel_tab,
            teams::add_channel_website_tab,
            teams::upload_channel_file,
            teams::create_channel_folder,
            teams::rename_channel_file,
            teams::delete_channel_file,
            teams::open_channel_file,
            teams::open_external_url,
            teams::open_channel_tab,
            teams::open_workflows_portal,
            teams::get_cached_channel_messages,
            teams::sync_channel_messages,
            teams::load_older_channel_messages,
            teams::send_channel_message,
            teams::send_channel_file_message,
            teams::delete_channel_message,
            teams::edit_channel_message,
            teams::get_cached_channel_replies,
            teams::sync_channel_replies,
            teams::load_older_channel_replies,
            teams::send_channel_reply,
            teams::delete_channel_reply,
            teams::edit_channel_reply,
            teams::change_channel_message_reaction,
            teams::change_channel_reply_reaction,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
