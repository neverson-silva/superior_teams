use super::app_dirs;
use futures_util::{StreamExt, stream};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub const BACKGROUND_CATALOG_URL: &str =
    "https://statics.teams.cdn.office.net/evergreen-assets/backgroundimages/config.json?v=7";
pub const TEAMS_CDN_ROOT: &str = "https://statics.teams.cdn.office.net";
const CATALOG_DIR: &str = "meeting-backgrounds";
const CATALOG_FILE: &str = "config.json";
const THUMBNAIL_DIR: &str = "thumbnails";
const FULL_IMAGE_DIR: &str = "images";
const CATALOG_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const THUMBNAIL_CONCURRENCY: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetingBackgroundOption {
    pub id: String,
    pub name: String,
    pub image_url: String,
    pub thumbnail_url: String,
    pub thumbnail_path: Option<PathBuf>,
}

fn cache_root() -> Option<PathBuf> {
    app_dirs().map(|dirs| dirs.cache_dir().join(CATALOG_DIR))
}

fn absolute_cdn_url(source: &str) -> String {
    if source.starts_with("http://") || source.starts_with("https://") {
        source.to_owned()
    } else if source.starts_with('/') {
        format!("{TEAMS_CDN_ROOT}{source}")
    } else {
        format!("{TEAMS_CDN_ROOT}/{source}")
    }
}

fn safe_file_id(id: &str) -> String {
    id.chars()
        .map(|letter| {
            if letter.is_ascii_alphanumeric() || letter == '-' || letter == '_' {
                letter
            } else {
                '_'
            }
        })
        .collect()
}

fn extension_of(url: &str) -> &str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| (2..=4).contains(&extension.len()))
        .unwrap_or("jpg")
}

fn thumbnail_path_in(root: &Path, id: &str, thumbnail_url: &str) -> PathBuf {
    root.join(THUMBNAIL_DIR).join(format!(
        "{}.{}",
        safe_file_id(id),
        extension_of(thumbnail_url)
    ))
}

fn full_image_path_in(root: &Path, id: &str, image_url: &str) -> PathBuf {
    root.join(FULL_IMAGE_DIR)
        .join(format!("{}.{}", safe_file_id(id), extension_of(image_url)))
}

#[cfg(test)]
pub fn parse_catalog(body: &Value) -> Vec<MeetingBackgroundOption> {
    parse_catalog_with_cache(body, None)
}

fn parse_catalog_with_cache(body: &Value, root: Option<&Path>) -> Vec<MeetingBackgroundOption> {
    body["videoBackgroundImages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let source = entry["src"].as_str().filter(|source| !source.is_empty())?;
            let id = entry["id"].as_str().filter(|id| !id.is_empty())?;
            let image_url = absolute_cdn_url(source);
            let thumbnail_url = absolute_cdn_url(
                entry["thumb_src"]
                    .as_str()
                    .filter(|thumb| !thumb.is_empty())
                    .unwrap_or(source),
            );
            let thumbnail_path = root.and_then(|dir| {
                let candidate = thumbnail_path_in(dir, id, &thumbnail_url);
                candidate.exists().then_some(candidate)
            });
            Some(MeetingBackgroundOption {
                id: id.to_owned(),
                name: entry["name"].as_str().unwrap_or(id).to_owned(),
                image_url,
                thumbnail_url,
                thumbnail_path,
            })
        })
        .collect()
}

pub fn load_cached_catalog() -> Vec<MeetingBackgroundOption> {
    let Some(root) = cache_root() else {
        return Vec::new();
    };
    read_catalog(&root)
}

fn read_catalog(root: &Path) -> Vec<MeetingBackgroundOption> {
    let Ok(bytes) = std::fs::read(root.join(CATALOG_FILE)) else {
        return Vec::new();
    };
    let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    parse_catalog_with_cache(&body, Some(root))
}

async fn download_bytes(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| format!("falha ao consultar catálogo do Teams: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("catálogo retornou HTTP {status}"));
    }
    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|error| format!("falha ao ler resposta do catálogo: {error}"))
}

fn write_cache_file(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = target.with_extension(format!("{}.part", uuid::Uuid::new_v4()));
    let result = std::fs::write(&partial, bytes).and_then(|_| std::fs::rename(&partial, target));
    if result.is_err() {
        let _ = std::fs::remove_file(partial);
    }
    result
}

fn catalog_is_fresh(root: &Path) -> bool {
    std::fs::metadata(root.join(CATALOG_FILE))
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age < CATALOG_TTL)
}

async fn fetch_catalog(
    client: &reqwest::Client,
    root: Option<&Path>,
) -> Result<Vec<MeetingBackgroundOption>, String> {
    let bytes = download_bytes(client, BACKGROUND_CATALOG_URL).await?;
    let root = root.map(Path::to_path_buf);
    tokio::task::spawn_blocking(move || {
        let body: Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("catálogo do Teams inválido: {error}"))?;
        let catalog = parse_catalog_with_cache(&body, root.as_deref());
        if catalog.is_empty() {
            return Err("O catálogo de fundos do Teams está vazio.".into());
        }
        if let Some(dir) = root {
            let _ = write_cache_file(&dir.join(CATALOG_FILE), &bytes);
        }
        Ok(catalog)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub enum CatalogUpdate {
    Catalog(Vec<MeetingBackgroundOption>),
    Thumbnail { id: String, path: PathBuf },
}

pub async fn stream_catalog(updates: mpsc::Sender<CatalogUpdate>) -> Result<(), String> {
    tokio::select! {
        result = load_catalog_updates(&updates) => result,
        _ = updates.closed() => Ok(()),
    }
}

async fn load_catalog_updates(updates: &mpsc::Sender<CatalogUpdate>) -> Result<(), String> {
    let started = Instant::now();
    let root = cache_root();
    let (mut catalog, fresh) = if let Some(root) = root.clone() {
        tokio::task::spawn_blocking(move || (read_catalog(&root), catalog_is_fresh(&root)))
            .await
            .map_err(|error| error.to_string())?
    } else {
        (Vec::new(), false)
    };
    if !catalog.is_empty() {
        trace_catalog(started, "disk", catalog.len());
        if updates
            .send(CatalogUpdate::Catalog(catalog.clone()))
            .await
            .is_err()
        {
            return Ok(());
        }
        if fresh && catalog.iter().all(|item| item.thumbnail_path.is_some()) {
            return Ok(());
        }
    }
    let client = reqwest::Client::builder()
        .gzip(true)
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|error| format!("cliente HTTP indisponível: {error}"))?;
    if catalog.is_empty() || !fresh {
        match fetch_catalog(&client, root.as_deref()).await {
            Ok(refreshed) => {
                trace_catalog(started, "network", refreshed.len());
                catalog = refreshed;
                if updates
                    .send(CatalogUpdate::Catalog(catalog.clone()))
                    .await
                    .is_err()
                {
                    return Ok(());
                }
            }
            Err(error) if catalog.is_empty() => return Err(error),
            Err(_) => trace_catalog(started, "stale_fallback", catalog.len()),
        }
    }
    if let Some(root) = root.as_deref() {
        let client = &client;
        let missing = catalog
            .into_iter()
            .filter(|item| item.thumbnail_path.is_none());
        let downloads = stream::iter(missing.map(|item| async move {
            let path = thumbnail_path_in(root, &item.id, &item.thumbnail_url);
            let bytes = download_bytes(client, &item.thumbnail_url).await.ok()?;
            let path = tokio::task::spawn_blocking(move || {
                write_cache_file(&path, &bytes).ok().map(|()| path)
            })
            .await
            .ok()??;
            Some(CatalogUpdate::Thumbnail { id: item.id, path })
        }))
        .buffer_unordered(THUMBNAIL_CONCURRENCY);
        futures_util::pin_mut!(downloads);
        let mut ready = 0;
        let mut failed = 0;
        while let Some(result) = downloads.next().await {
            if let Some(update) = result {
                ready += 1;
                if ready == 1 {
                    trace_catalog(started, "first_thumbnail", ready);
                }
                if updates.send(update).await.is_err() {
                    return Ok(());
                }
            } else {
                failed += 1;
            }
        }
        trace_catalog(started, "thumbnails_ready", ready);
        if failed > 0 {
            trace_catalog(started, "thumbnails_failed", failed);
        }
    }
    Ok(())
}

fn trace_catalog(started: Instant, phase: &str, count: usize) {
    crate::startup_trace::meeting_event(
        "meeting_background_catalog",
        crate::startup_trace::generation(),
        "background-catalog",
        &format!(
            "phase={phase} elapsed_us={} count={count}",
            started.elapsed().as_micros()
        ),
    );
}

/// Decodes a local image file (PNG/JPEG/WebP) into RGBA8 pixels for virtual
/// background replacement.
pub fn load_custom_background_rgba(path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    let img = image::open(path)
        .map_err(|error| format!("falha ao abrir imagem de fundo {}: {error}", path.display()))?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err("imagem de fundo possui dimensões inválidas".to_owned());
    }
    Ok((width, height, rgba.into_raw()))
}

/// Downloads (if not yet cached) and decodes the full-resolution Teams CDN
/// background image for `background_id`.
pub fn load_full_background_rgba_blocking(
    background_id: &str,
) -> Result<(u32, u32, Vec<u8>), String> {
    let mut catalog = load_cached_catalog();
    if catalog.is_empty() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("runtime HTTP indisponível: {error}"))?;
        catalog = runtime.block_on(async {
            let client = reqwest::Client::builder()
                .gzip(true)
                .timeout(Duration::from_secs(12))
                .build()
                .map_err(|error| error.to_string())?;
            fetch_catalog(&client, cache_root().as_deref()).await
        })?;
    }
    let option = catalog
        .into_iter()
        .find(|item| item.id == background_id)
        .ok_or_else(|| format!("plano de fundo '{background_id}' não encontrado no catálogo"))?;

    let target = cache_root().map(|dir| full_image_path_in(&dir, &option.id, &option.image_url));
    if let Some(path) = target.as_ref().filter(|p| p.exists()) {
        return load_custom_background_rgba(path);
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("runtime HTTP indisponível: {error}"))?;
    let bytes = runtime.block_on(async {
        let client = reqwest::Client::builder()
            .gzip(true)
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|error| format!("cliente HTTP indisponível: {error}"))?;
        download_bytes(&client, &option.image_url).await
    })?;

    if let Some(path) = target.as_ref() {
        let _ = write_cache_file(path, &bytes);
    }

    let img = image::load_from_memory(&bytes)
        .map_err(|error| format!("falha ao decodificar imagem de fundo: {error}"))?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err("imagem de fundo possui dimensões inválidas".to_owned());
    }
    Ok((width, height, rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_teams_background_catalog_entries_with_cdn_resolution() {
        let payload = serde_json::json!({
            "videoBackgroundImages": [
                {
                    "id": "holiday_gold",
                    "name": "Gold shimmer holiday",
                    "src": "/evergreen-assets/backgroundimages/gold.jpg",
                    "thumb_src": "/evergreen-assets/backgroundimages/gold_thumb.jpg"
                },
                {
                    "id": "zone_1",
                    "name": "In the zone 1",
                    "src": "https://statics.teams.cdn.office.net/evergreen-assets/backgroundimages/zone1.png"
                },
                {
                    "id": "",
                    "name": "Invalid missing id",
                    "src": "/broken.jpg"
                }
            ]
        });

        let parsed = parse_catalog(&payload);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, "holiday_gold");
        assert_eq!(parsed[0].name, "Gold shimmer holiday");
        assert_eq!(
            parsed[0].image_url,
            "https://statics.teams.cdn.office.net/evergreen-assets/backgroundimages/gold.jpg"
        );
        assert_eq!(
            parsed[0].thumbnail_url,
            "https://statics.teams.cdn.office.net/evergreen-assets/backgroundimages/gold_thumb.jpg"
        );
        assert_eq!(parsed[1].id, "zone_1");
        assert_eq!(parsed[1].thumbnail_url, parsed[1].image_url);
    }
}
