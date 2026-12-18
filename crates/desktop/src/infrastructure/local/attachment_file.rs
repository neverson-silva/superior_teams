use std::path::PathBuf;

pub(crate) fn resolve_media_path(source: &str) -> Result<PathBuf, String> {
    if let Ok(url) = url::Url::parse(source) {
        if url.scheme() == "file" {
            return url
                .to_file_path()
                .map_err(|_| "Invalid local media file URL".to_owned());
        }
        if url.scheme() == "qrc" {
            let path = url.path();
            let relative_path = path
                .find("assets/")
                .map(|index| &path[index..])
                .ok_or_else(|| "The resource path does not map to a local asset".to_owned())?;
            return Ok(PathBuf::from(relative_path));
        }
        if !url.scheme().is_empty() {
            return Err("Media playback requires a locally cached file".to_owned());
        }
    }
    Ok(PathBuf::from(source))
}
