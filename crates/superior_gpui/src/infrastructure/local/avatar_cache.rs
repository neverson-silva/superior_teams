use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use image::{
    GenericImageView, ImageFormat, ImageReader, codecs::jpeg::JpegEncoder, imageops::FilterType,
};
use sha2::{Digest, Sha256};
use url::Url;

use crate::errors::AppError;

pub const MAX_AVATAR_DIMENSION: u32 = 128;
const MAX_AVATAR_DISK_CACHE_BYTES: u64 = 32 * 1024 * 1024;
const AVATAR_PRUNE_INTERVAL: u64 = 64;
static AVATAR_WRITE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredAvatarStatus {
    Valid(String),
    Migrated(String),
    MissingOnDisk,
}

fn cache_root_dir() -> Result<PathBuf, AppError> {
    #[cfg(test)]
    {
        return Ok(std::env::temp_dir().join("superior-teams-test-cache"));
    }
    #[cfg(not(test))]
    {
        super::app_dirs()
            .map(|dirs| dirs.cache_dir().to_path_buf())
            .ok_or_else(|| {
                AppError::new(
                    "avatar_cache_unavailable",
                    "O cache local de avatares não está disponível.",
                )
            })
    }
}

pub(crate) fn account_cache_hash(account_id: &str) -> String {
    sha256_hex(account_id.trim().as_bytes())
}

pub(crate) fn avatar_cache_dir(account_id: &str) -> Result<PathBuf, AppError> {
    if account_id.trim().is_empty() || account_id.len() > 512 {
        return Err(AppError::new(
            "avatar_cache_invalid_account",
            "A conta do avatar não é válida.",
        ));
    }
    Ok(cache_root_dir()?
        .join("avatars")
        .join(account_cache_hash(account_id)))
}

pub(crate) fn clear_account_disk_caches(account_id: &str) {
    if account_id.trim().is_empty() || account_id.len() > 512 {
        return;
    }
    let Ok(root) = cache_root_dir() else {
        return;
    };
    let hash = account_cache_hash(account_id);
    for folder in ["avatars", "message-media"] {
        let dir = root.join(folder).join(&hash);
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn extension_for_mime(mime: &str) -> Option<&'static str> {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        _ => None,
    }
}

fn format_for_mime(mime: &str) -> Option<ImageFormat> {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" | "image/jpg" => Some(ImageFormat::Jpeg),
        "image/webp" => Some(ImageFormat::WebP),
        _ => None,
    }
}

/// Downscales oversized static avatars to `MAX_AVATAR_DIMENSION` so decoded GPUI
/// textures stay ~64 KB RGBA instead of megabytes per avatar.
pub(crate) fn prepare_avatar_disk_bytes(
    mime: &str,
    bytes: &[u8],
) -> Option<(Vec<u8>, &'static str)> {
    if bytes.is_empty() {
        return None;
    }
    let default_ext = extension_for_mime(mime)?;
    if default_ext == "gif" {
        return Some((bytes.to_vec(), "gif"));
    }

    let guessed = image::guess_format(bytes).ok();
    let format = format_for_mime(mime).or(guessed)?;
    if let Ok(reader) = ImageReader::with_format(Cursor::new(bytes), format).into_dimensions()
        && reader.0 <= MAX_AVATAR_DIMENSION
        && reader.1 <= MAX_AVATAR_DIMENSION
    {
        return Some((bytes.to_vec(), default_ext));
    }

    let decoded = ImageReader::with_format(Cursor::new(bytes), format)
        .decode()
        .ok()
        .or_else(|| image::load_from_memory(bytes).ok())?;
    let (width, height) = decoded.dimensions();
    if width <= MAX_AVATAR_DIMENSION && height <= MAX_AVATAR_DIMENSION {
        return Some((bytes.to_vec(), default_ext));
    }

    let resized = decoded.resize(
        MAX_AVATAR_DIMENSION,
        MAX_AVATAR_DIMENSION,
        FilterType::Triangle,
    );
    let mut out = Vec::new();
    if resized.color().has_alpha() {
        resized
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .ok()?;
        Some((out, "png"))
    } else {
        let rgb = resized.to_rgb8();
        let mut encoder = JpegEncoder::new_with_quality(&mut out, 85);
        encoder.encode_image(&rgb).ok()?;
        Some((out, "jpg"))
    }
}

pub(crate) fn save_avatar_bytes_to_disk(
    account_id: &str,
    key: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<String, AppError> {
    let dir = avatar_cache_dir(account_id)?;
    std::fs::create_dir_all(&dir).map_err(|_| {
        AppError::new(
            "avatar_cache_write",
            "Não foi possível preparar a pasta local de avatares.",
        )
    })?;
    let (prepared, ext) = prepare_avatar_disk_bytes(mime, bytes).ok_or_else(|| {
        AppError::new(
            "avatar_cache_invalid_image",
            "O avatar recebido não é uma imagem válida.",
        )
    })?;
    let key_hash = sha256_hex(key.trim().to_ascii_lowercase().as_bytes());
    let target = dir.join(format!("{key_hash}.{ext}"));
    let temporary = dir.join(format!("{key_hash}.{ext}.tmp"));
    std::fs::write(&temporary, &prepared).map_err(|_| {
        AppError::new(
            "avatar_cache_write",
            "Não foi possível salvar o avatar no disco.",
        )
    })?;
    std::fs::rename(&temporary, &target).map_err(|_| {
        let _ = std::fs::remove_file(&temporary);
        AppError::new(
            "avatar_cache_write",
            "Não foi possível concluir o salvamento do avatar.",
        )
    })?;
    for other_ext in ["png", "jpg", "webp", "gif"] {
        if other_ext != ext {
            let stale = dir.join(format!("{key_hash}.{other_ext}"));
            if stale.exists() {
                let _ = std::fs::remove_file(stale);
            }
        }
    }
    if AVATAR_WRITE_COUNTER.fetch_add(1, Ordering::Relaxed) % AVATAR_PRUNE_INTERVAL == 0 {
        prune_avatar_cache(&dir, &target);
    }
    Url::from_file_path(target)
        .map(|url| url.to_string())
        .map_err(|_| AppError::new("avatar_cache_path", "O caminho do avatar salvo é inválido."))
}

/// Reads a bounded image file only when it belongs to this app's avatar cache.
/// Avatar sources can also be remote profile data, so a `file://` source must
/// never be treated as permission to read an arbitrary local path.
pub(crate) fn read_cached_avatar_file_url(source: &str) -> Option<Vec<u8>> {
    const MAX_CACHED_AVATAR_BYTES: u64 = 4 * 1024 * 1024;

    let url = Url::parse(source).ok()?;
    if url.scheme() != "file"
        || url
            .host_str()
            .is_some_and(|host| !host.is_empty() && host != "localhost")
    {
        return None;
    }
    let source_path = url.to_file_path().ok()?.canonicalize().ok()?;
    let avatars_root = cache_root_dir().ok()?.join("avatars").canonicalize().ok()?;
    if !source_path.starts_with(avatars_root) {
        return None;
    }
    let metadata = std::fs::metadata(&source_path).ok()?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_CACHED_AVATAR_BYTES {
        return None;
    }
    std::fs::read(source_path).ok()
}

pub(crate) fn persist_avatar_data_url_to_disk(
    account_id: &str,
    key: &str,
    data_url: &str,
) -> Option<String> {
    let (header, payload) = data_url.trim().strip_prefix("data:")?.split_once(',')?;
    let mut parts = header.split(';');
    let mime = parts.next()?.trim().to_ascii_lowercase();
    if !parts.any(|part| part.trim().eq_ignore_ascii_case("base64")) {
        return None;
    }
    let bytes = BASE64.decode(payload.trim()).ok()?;
    save_avatar_bytes_to_disk(account_id, key, &mime, &bytes).ok()
}

pub(crate) fn resolve_stored_avatar(
    account_id: Option<&str>,
    key: &str,
    stored: &str,
) -> StoredAvatarStatus {
    let trimmed = stored.trim();
    if trimmed.starts_with("data:") {
        if let Some(account) = account_id.filter(|id| !id.trim().is_empty())
            && let Some(file_url) = persist_avatar_data_url_to_disk(account, key, trimmed)
        {
            return StoredAvatarStatus::Migrated(file_url);
        }
        return StoredAvatarStatus::Valid(trimmed.to_owned());
    }
    if let Ok(url) = Url::parse(trimmed)
        && url.scheme() == "file"
    {
        return match url.to_file_path() {
            Ok(path) if path.is_file() => StoredAvatarStatus::Valid(trimmed.to_owned()),
            _ => StoredAvatarStatus::MissingOnDisk,
        };
    }
    StoredAvatarStatus::Valid(trimmed.to_owned())
}

fn prune_avatar_cache(directory: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut files = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() {
                return None;
            }
            let modified = metadata
                .modified()
                .ok()
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            Some((path, metadata.len(), modified))
        })
        .collect::<Vec<_>>();
    let mut total: u64 = files.iter().map(|(_, size, _)| *size).sum();
    if total <= MAX_AVATAR_DISK_CACHE_BYTES {
        return;
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, size, _) in files {
        if total <= MAX_AVATAR_DISK_CACHE_BYTES {
            break;
        }
        if path != keep && std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb, Rgba};

    #[test]
    fn downscales_large_avatar_and_preserves_small_avatar() {
        let large_opaque: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(512, 512, Rgb([20, 120, 220]));
        let mut rgb_png = Vec::new();
        large_opaque
            .write_to(&mut Cursor::new(&mut rgb_png), ImageFormat::Png)
            .unwrap();

        let (prepared, ext) = prepare_avatar_disk_bytes("image/png", &rgb_png).unwrap();
        assert_eq!(ext, "jpg");
        let dims = ImageReader::with_format(Cursor::new(&prepared), ImageFormat::Jpeg)
            .into_dimensions()
            .unwrap();
        assert!(dims.0 <= MAX_AVATAR_DIMENSION && dims.1 <= MAX_AVATAR_DIMENSION);

        let large_alpha: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(512, 512, Rgba([20, 120, 220, 128]));
        let mut rgba_png = Vec::new();
        large_alpha
            .write_to(&mut Cursor::new(&mut rgba_png), ImageFormat::Png)
            .unwrap();
        let (prepared_alpha, alpha_ext) =
            prepare_avatar_disk_bytes("image/png", &rgba_png).unwrap();
        assert_eq!(alpha_ext, "png");
        let alpha_dims = ImageReader::with_format(Cursor::new(&prepared_alpha), ImageFormat::Png)
            .into_dimensions()
            .unwrap();
        assert!(alpha_dims.0 <= MAX_AVATAR_DIMENSION && alpha_dims.1 <= MAX_AVATAR_DIMENSION);

        let small: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(64, 64, Rgba([20, 120, 220, 255]));
        let mut small_bytes = Vec::new();
        small
            .write_to(&mut Cursor::new(&mut small_bytes), ImageFormat::Png)
            .unwrap();
        let (kept, kept_ext) = prepare_avatar_disk_bytes("image/png", &small_bytes).unwrap();
        assert_eq!(kept_ext, "png");
        assert_eq!(kept, small_bytes);
    }

    #[test]
    fn migrates_data_url_to_disk_file_and_cleans_up_account_dir() {
        let account = format!("acct-{}", uuid::Uuid::new_v4());
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(256, 256, Rgba([40, 160, 80, 180]));
        let mut raw = Vec::new();
        img.write_to(&mut Cursor::new(&mut raw), ImageFormat::Png)
            .unwrap();
        let data_url = format!("data:image/png;base64,{}", BASE64.encode(&raw));

        let file_url =
            persist_avatar_data_url_to_disk(&account, "user-1", &data_url).expect("disk file url");
        assert!(file_url.starts_with("file://"));
        assert_eq!(
            resolve_stored_avatar(Some(&account), "user-1", &file_url),
            StoredAvatarStatus::Valid(file_url.clone())
        );

        let path = Url::parse(&file_url).unwrap().to_file_path().unwrap();
        assert!(path.is_file());
        clear_account_disk_caches(&account);
        assert!(!path.exists());
    }
}
