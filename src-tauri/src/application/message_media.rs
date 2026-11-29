use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use tauri::{
    AppHandle, Emitter, Manager, State,
    http::{self, Method, Request, Response},
};

use crate::{
    AppState,
    application::{message_remote::MessageRemote, teams_remote::TeamsRemote},
    errors::AppError,
    infrastructure::{
        local::{
            database::Database,
            message_media::{MediaReady, MediaReference, MediaStorageStats},
        },
        remote::graph::detected_image_type,
    },
};

const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Default)]
pub(crate) struct MediaService {
    active: Arc<AtomicBool>,
    counts: Arc<MediaCounters>,
    photo_fetch: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct MediaCounters {
    hits: AtomicU64,
    misses: AtomicU64,
    corrupted: AtomicU64,
    downloads: AtomicU64,
    deduplicated: AtomicU64,
    retries: AtomicU64,
    local_read_micros: AtomicU64,
    persist_micros: AtomicU64,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaStats {
    storage: MediaStorageStats,
    persistent_hits: u64,
    misses: u64,
    corrupted: u64,
    downloads: u64,
    deduplicated: u64,
    retries: u64,
    local_read_micros: u64,
    persist_micros: u64,
}

#[tauri::command]
pub(crate) async fn prepare_chat_media(
    chat_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    if let Some(chat_id) = chat_id {
        state.database.prepare_initial_chat_media(chat_id).await?;
    }
    state.media.active.store(true, Relaxed);
    Ok(())
}

#[tauri::command]
pub(crate) async fn get_message_media_stats(
    state: State<'_, AppState>,
) -> Result<MediaStats, AppError> {
    let counts = &state.media.counts;
    Ok(MediaStats {
        storage: state.database.media_storage_stats().await?,
        persistent_hits: counts.hits.load(Relaxed),
        misses: counts.misses.load(Relaxed),
        corrupted: counts.corrupted.load(Relaxed),
        downloads: counts.downloads.load(Relaxed),
        deduplicated: counts.deduplicated.load(Relaxed),
        retries: counts.retries.load(Relaxed),
        local_read_micros: counts.local_read_micros.load(Relaxed),
        persist_micros: counts.persist_micros.load(Relaxed),
    })
}

async fn read_local(
    database: &Database,
    media: &MediaService,
    reference: MediaReference,
    metadata: bool,
) -> Option<(String, Vec<u8>)> {
    let start = Instant::now();
    let read = database.read_message_media(reference, metadata).await;
    if !metadata {
        media
            .counts
            .local_read_micros
            .fetch_add(start.elapsed().as_micros() as u64, Relaxed);
        if matches!(&read, Ok(Some(_))) {
            media.counts.hits.fetch_add(1, Relaxed);
        } else {
            media.counts.misses.fetch_add(1, Relaxed);
        }
        if matches!(&read, Err(error) if error.code == "local_media_corrupt") {
            media.counts.corrupted.fetch_add(1, Relaxed);
        }
    }
    read.ok().flatten()
}

pub(crate) async fn local_response(app: AppHandle, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let state = app.state::<AppState>();
    let path = request.uri().path().trim_start_matches('/');
    let origin = request
        .headers()
        .get(http::header::ORIGIN)
        .and_then(|header| header.to_str().ok());
    let allowed = origin.is_none_or(|origin| {
        matches!(
            origin,
            "tauri://localhost" | "http://tauri.localhost" | "https://tauri.localhost"
        ) || { cfg!(debug_assertions) && origin == "http://localhost:1420" }
    });
    let mut response = Response::builder()
        .header(http::header::CACHE_CONTROL, "no-store")
        .header("x-content-type-options", "nosniff");
    if allowed && let Some(origin) = origin {
        response = response.header(http::header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    let metadata = request.method() == Method::HEAD;
    if !allowed
        || (!metadata && request.method() != Method::GET)
        || !state.media.active.load(Relaxed)
        || !state.auth.has_saved_session().await.unwrap_or(false)
    {
        return response
            .status(403)
            .body(Vec::new())
            .expect("valid media response");
    }
    if path.len() <= 32_000 {
        let path = percent_decode_path(path);
        if let Ok(reference) = serde_json::from_str::<MediaReference>(&path)
            && reference.valid()
            && let Some((mime, bytes)) =
                read_local(&state.database, &state.media, reference, metadata).await
        {
            return response
                .header(http::header::CONTENT_TYPE, mime)
                .body(bytes)
                .expect("valid media response");
        }
    }
    response
        .status(404)
        .body(Vec::new())
        .expect("valid media response")
}

fn percent_decode_path(path: &str) -> String {
    // convertFileSrc percent-escapes the full reference as a single path.
    let form = format!("p={path}");
    url::form_urlencoded::parse(form.as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

pub(crate) fn start_background_worker(app: AppHandle) {
    let photo_app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(35)).await;
            let state = photo_app.state::<AppState>();
            if state.media.active.load(Relaxed)
                && state.auth.has_saved_session().await.unwrap_or(false)
                && let Ok(ids) = state.database.missing_participant_photos().await
                && !ids.is_empty()
            {
                let _ = participant_photos(&state, ids).await;
            }
        }
    });
    let discovery_app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let state = discovery_app.state::<AppState>();
            if state.media.active.load(Relaxed)
                && let Ok(items) = state.database.index_message_media(None).await
            {
                notify_ready(&discovery_app, items);
            }
            tokio::time::sleep(Duration::from_millis(750)).await;
        }
    });
    tauri::async_runtime::spawn(async move {
        let public_http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() < 5 && is_public_image_url(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .connect_timeout(Duration::from_secs(8))
            .build();
        loop {
            let state = app.state::<AppState>();
            if !state.media.active.load(Relaxed)
                || !state.auth.has_saved_session().await.unwrap_or(false)
            {
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
            let Ok(Some(job)) = state.database.next_media_job().await else {
                tokio::time::sleep(Duration::from_millis(600)).await;
                continue;
            };
            let reference = &job.reference;
            if reference.kind == "discover" {
                let repair = tokio::time::timeout(Duration::from_secs(20), async {
                    let account = state.database.current_user_id().await?.ok_or_else(|| {
                        AppError::new(
                            "media_account_missing",
                            "A identidade local não está disponível.",
                        )
                    })?;
                    if let Ok(Ok(Some(fresh))) = tokio::time::timeout(
                        Duration::from_secs(8),
                        state.graph.chat_service_message_for_media_repair(
                            &reference.chat_id,
                            &reference.message_id,
                            &account,
                        ),
                    )
                    .await
                        && state
                            .database
                            .repair_message_media_sources(job.clone(), fresh)
                            .await?
                    {
                        return Ok(true);
                    }
                    let fresh = state
                        .graph
                        .chat_message_by_id(
                            reference.chat_id.clone(),
                            reference.message_id.clone(),
                            account,
                        )
                        .await?;
                    state
                        .database
                        .repair_message_media_sources(job.clone(), fresh)
                        .await
                })
                .await;
                if matches!(repair, Ok(Ok(true))) {
                    state
                        .engine
                        .invalidate_message_record(&reference.chat_id, &reference.message_id);
                    let _ = app.emit_to(
                        "main",
                        "message-media-reference-repaired",
                        &reference.chat_id,
                    );
                } else {
                    let code = match repair {
                        Ok(Ok(false)) => "media_reference_unavailable".to_owned(),
                        Ok(Err(error)) => error.code,
                        Err(_) => "media_reference_timeout".to_owned(),
                        Ok(Ok(true)) => unreachable!(),
                    };
                    let _ = state.database.retry_media(job, code, 3600).await;
                    state.media.counts.retries.fetch_add(1, Relaxed);
                }
                tokio::time::sleep(Duration::from_millis(350)).await;
                continue;
            }
            let download = tokio::time::timeout(Duration::from_secs(20), async {
                match reference.kind.as_str() {
                    "hosted" => {
                        let thread = reference
                            .chat_id
                            .strip_prefix("channel-reply:")
                            .and_then(|value| serde_json::from_str::<(String, String)>(value).ok());
                        let (scope, parent) = thread
                            .as_ref()
                            .map_or((reference.chat_id.as_str(), None), |(root, parent)| {
                                (root.as_str(), Some(parent.clone()))
                            });
                        if let Some((team, channel)) = scope
                            .strip_prefix("channel:")
                            .and_then(|id| id.split_once(':'))
                        {
                            state
                                .graph
                                .channel_hosted_image(
                                    team.to_owned(),
                                    channel.to_owned(),
                                    parent,
                                    reference.message_id.clone(),
                                    reference.value.clone(),
                                )
                                .await
                        } else {
                            state
                                .graph
                                .hosted_image(
                                    reference.chat_id.clone(),
                                    reference.message_id.clone(),
                                    reference.value.clone(),
                                )
                                .await
                        }
                    }
                    "teams" => state
                        .graph
                        .teams_image(reference.chat_id.clone(), reference.value.clone())
                        .await
                        .map(|(bytes, _)| bytes),
                    "public" => {
                        let client = public_http.as_ref().map_err(|_| {
                            AppError::new(
                                "media_http",
                                "Não foi possível inicializar o cliente de mídia.",
                            )
                        })?;
                        download_public_image(client, &reference.value).await
                    }
                    _ => unreachable!("only supported image kinds enter the queue"),
                }
            })
            .await
            .unwrap_or_else(|_| {
                Err(AppError::new(
                    "media_timeout",
                    "A origem demorou para responder.",
                ))
            });
            let result = match download {
                Ok(bytes) if bytes.len() <= MAX_BYTES => detected_image_type(&bytes)
                    .map(|mime| (bytes, mime))
                    .ok_or_else(|| AppError::new("media_invalid", "Formato de imagem inválido.")),
                Ok(_) => Err(AppError::new(
                    "media_invalid",
                    "A imagem ultrapassa o limite de 8 MB.",
                )),
                Err(error) => Err(error),
            };
            let result = match result {
                Ok((bytes, mime)) => {
                    state.media.counts.downloads.fetch_add(1, Relaxed);
                    let start = Instant::now();
                    state
                        .database
                        .persist_media(job.clone(), bytes, mime)
                        .await
                        .map(|(ready, duplicate)| {
                            state
                                .media
                                .counts
                                .persist_micros
                                .fetch_add(start.elapsed().as_micros() as u64, Relaxed);
                            if duplicate {
                                state.media.counts.deduplicated.fetch_add(1, Relaxed);
                            }
                            notify_ready(&app, ready);
                        })
                }
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                state.media.counts.retries.fetch_add(1, Relaxed);
                let minimum = if error.code.contains("throttl") || error.code.contains("rate_limit")
                {
                    120
                } else {
                    10
                };
                let delay = (minimum << job.attempts.min(10)).min(10_800);
                let _ = state.database.retry_media(job, error.code, delay).await;
                tokio::time::sleep(Duration::from_millis(if minimum == 120 {
                    5000
                } else {
                    300
                }))
                .await;
            } else {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    });
}

pub(crate) async fn participant_photos(
    state: &AppState,
    user_ids: Vec<String>,
) -> Result<std::collections::HashMap<String, Option<String>>, AppError> {
    if user_ids.len() > 16 || user_ids.iter().any(|id| uuid::Uuid::parse_str(id).is_err()) {
        return Err(AppError::new(
            "avatar_users",
            "Os participantes informados são inválidos.",
        ));
    }
    let _fetch = state.media.photo_fetch.lock().await;
    let account = state.database.current_user_id().await?;
    let mut photos = state
        .database
        .cached_profile_photos(user_ids.clone())
        .await?;
    let missing = user_ids
        .into_iter()
        .filter(|id| !photos.contains_key(id))
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        let remote = tokio::time::timeout(
            Duration::from_secs(8),
            state.graph.chat_avatar_photos(missing),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "avatar_timeout",
                "As fotos dos participantes demoraram a carregar.",
            )
        })??;
        if let Some(account) = account {
            state
                .database
                .save_account_profile_photos(account, remote.clone())
                .await?;
        }
        photos.extend(remote);
    }
    Ok(photos)
}

fn notify_ready(app: &AppHandle, items: Vec<MediaReady>) {
    if !items.is_empty() {
        let _ = app.emit_to("main", "message-media-ready", &items);
    }
}

async fn download_public_image(client: &reqwest::Client, value: &str) -> Result<Vec<u8>, AppError> {
    let url = url::Url::parse(value)
        .map_err(|_| AppError::new("media_invalid", "Endereço de imagem inválido."))?;
    if !is_public_image_url(&url) {
        return Err(AppError::new(
            "media_invalid",
            "Origem de imagem não permitida.",
        ));
    }
    let failure = |_| {
        AppError::new(
            "media_public_unavailable",
            "A imagem pública não está disponível.",
        )
    };
    let mut response = client.get(url).send().await.map_err(failure)?;
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(AppError::new(
            "media_rate_limited",
            "A origem limitou o download.",
        ));
    }
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|len| len > MAX_BYTES as u64)
    {
        return Err(AppError::new(
            "media_public_unavailable",
            "A imagem pública não está disponível.",
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failure)? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err(AppError::new(
                "media_invalid",
                "A imagem ultrapassa o limite de 8 MB.",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn is_public_image_url(url: &url::Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.host_str().is_some_and(|host| {
            host == "giphy.com"
                || host.ends_with(".giphy.com")
                || host == "tenor.com"
                || host.ends_with(".tenor.com")
        })
}
