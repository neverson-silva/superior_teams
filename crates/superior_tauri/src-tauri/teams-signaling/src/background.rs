use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::Value;
use session::{Request, Scope, Session};

use crate::error::{Error, Result};

pub const CATALOG_URL: &str = chatsvc::teams_cdn::BACKGROUND_CATALOG_URL;
pub const CDN_ROOT: &str = chatsvc::teams_cdn::ROOT;
const FETCH_SCOPE: &str = "User.ReadBasic.All";
const MAX_SIDE: u32 = 1920;
const CATALOG_FILE: &str = "config.json";
const THUMBNAIL_DIR: &str = "thumbnails";
const IMAGE_DIR: &str = "images";
const CHANNELS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundChoice {
    None,
    Blur,
    Image(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultBackground {
    pub id: String,
    pub name: String,
    pub image_url: String,
    pub thumbnail_url: String,
}

fn absolute(source: &str) -> String {
    if source.starts_with("http") {
        source.to_owned()
    } else {
        format!("{CDN_ROOT}{source}")
    }
}

fn file_id(id: &str) -> String {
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

pub fn parse_catalog(body: &Value) -> Vec<DefaultBackground> {
    body["videoBackgroundImages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let source = entry["src"].as_str().filter(|source| !source.is_empty())?;
            let id = entry["id"].as_str().filter(|id| !id.is_empty())?;
            Some(DefaultBackground {
                id: id.to_owned(),
                name: entry["name"].as_str().unwrap_or(id).to_owned(),
                image_url: absolute(source),
                thumbnail_url: absolute(
                    entry["thumb_src"]
                        .as_str()
                        .filter(|thumb| !thumb.is_empty())
                        .unwrap_or(source),
                ),
            })
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct BackgroundCache {
    directory: PathBuf,
}

impl BackgroundCache {
    pub fn new(directory: PathBuf) -> Self {
        BackgroundCache { directory }
    }

    pub fn thumbnail_path(&self, background: &DefaultBackground) -> PathBuf {
        self.directory.join(THUMBNAIL_DIR).join(format!(
            "{}.{}",
            file_id(&background.id),
            extension_of(&background.thumbnail_url)
        ))
    }

    pub fn image_path(&self, background: &DefaultBackground) -> PathBuf {
        self.directory.join(IMAGE_DIR).join(format!(
            "{}.{}",
            file_id(&background.id),
            extension_of(&background.image_url)
        ))
    }

    pub fn cached_catalog(&self) -> Vec<DefaultBackground> {
        std::fs::read(self.directory.join(CATALOG_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map(|body| parse_catalog(&body))
            .unwrap_or_default()
    }

    pub async fn refresh_catalog(&self, session: &Session) -> Result<Vec<DefaultBackground>> {
        let bytes = download(session, CATALOG_URL).await?;
        let body: Value = serde_json::from_slice(&bytes)
            .map_err(|error| Error::Signaling(format!("background list is not JSON: {error}")))?;
        let catalog = parse_catalog(&body);
        if !catalog.is_empty() {
            std::fs::create_dir_all(&self.directory)
                .map_err(|error| Error::Background(format!("background cache: {error}")))?;
            let _ = std::fs::write(self.directory.join(CATALOG_FILE), &bytes);
        }
        Ok(catalog)
    }

    pub async fn ensure_thumbnail(
        &self,
        session: &Session,
        background: &DefaultBackground,
    ) -> Result<PathBuf> {
        fetch_once(
            session,
            &background.thumbnail_url,
            self.thumbnail_path(background),
        )
        .await
    }

    pub async fn ensure_image(
        &self,
        session: &Session,
        background: &DefaultBackground,
    ) -> Result<PathBuf> {
        fetch_once(session, &background.image_url, self.image_path(background)).await
    }
}

async fn fetch_once(session: &Session, url: &str, path: PathBuf) -> Result<PathBuf> {
    if path.exists() {
        return Ok(path);
    }
    let bytes = download(session, url).await?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| Error::Background(format!("background cache: {error}")))?;
    }
    let partial = path.with_extension("part");
    std::fs::write(&partial, bytes)
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(|error| Error::Background(format!("background cache: {error}")))?;
    Ok(path)
}

async fn download(session: &Session, url: &str) -> Result<Vec<u8>> {
    let answer = session
        .send(
            Request::anonymous_binary_get(url, Vec::new()),
            &Scope::graph(FETCH_SCOPE),
        )
        .await?;
    let encoded = answer.body["base64"]
        .as_str()
        .ok_or_else(|| Error::Signaling("download without a body".into()))?;
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| Error::Signaling(format!("download is not base64: {error}")))
}

#[derive(Debug, Clone)]
pub struct BackgroundPicture {
    rgb: Vec<u8>,
    width: usize,
    height: usize,
}

impl BackgroundPicture {
    pub fn from_rgb(rgb: Vec<u8>, width: usize, height: usize) -> Option<Self> {
        (width > 0 && height > 0 && rgb.len() == width * height * CHANNELS)
            .then_some(BackgroundPicture { rgb, width, height })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let mut picture = image::open(path)
            .map_err(|error| Error::Background(format!("background image: {error}")))?;
        if picture.width().max(picture.height()) > MAX_SIDE {
            picture = picture.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle);
        }
        let rgb = picture.to_rgb8();
        let (width, height) = (rgb.width() as usize, rgb.height() as usize);
        BackgroundPicture::from_rgb(rgb.into_raw(), width, height)
            .ok_or_else(|| Error::Background("background image is empty".into()))
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    fn sample(&self, x: f32, y: f32, channel: usize) -> f32 {
        let (x, y) = (
            x.clamp(0., (self.width - 1) as f32),
            y.clamp(0., (self.height - 1) as f32),
        );
        let (left, top) = (x.floor() as usize, y.floor() as usize);
        let (right, bottom) = (
            (left + 1).min(self.width - 1),
            (top + 1).min(self.height - 1),
        );
        let (across, down) = (x - left as f32, y - top as f32);
        let at = |column: usize, row: usize| {
            f32::from(self.rgb[(row * self.width + column) * CHANNELS + channel])
        };
        let upper = at(left, top) * (1. - across) + at(right, top) * across;
        let lower = at(left, bottom) * (1. - across) + at(right, bottom) * across;
        upper * (1. - down) + lower * down
    }

    pub fn covering(&self, width: usize, height: usize) -> Vec<u8> {
        let scale = (width as f32 / self.width as f32).max(height as f32 / self.height as f32);
        let offset_x = (self.width as f32 * scale - width as f32) / 2.;
        let offset_y = (self.height as f32 * scale - height as f32) / 2.;
        let mut covered = vec![0u8; width * height * CHANNELS];
        for row in 0..height {
            let source_y = (row as f32 + 0.5 + offset_y) / scale - 0.5;
            for column in 0..width {
                let source_x = (column as f32 + 0.5 + offset_x) / scale - 0.5;
                for channel in 0..CHANNELS {
                    covered[(row * width + column) * CHANNELS + channel] =
                        (self.sample(source_x, source_y, channel) + 0.5) as u8;
                }
            }
        }
        covered
    }
}
