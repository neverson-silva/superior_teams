//! Rich media returned by the providers already connected to the composer.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RichMediaKind {
    Gif,
    Sticker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RichMediaProvider {
    TeamsGiphyExtension,
    TeamsStickerCdn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaDimensions {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimatedGif {
    pub provider: RichMediaProvider,
    pub provider_id: Option<String>,
    pub title: String,
    pub media_url: String,
    pub preview_url: String,
    pub dimensions: Option<MediaDimensions>,
}

/// A sticker result is kept distinct from a GIF result even though the
/// currently connected Teams command returns both as remote animated media.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sticker {
    pub provider: RichMediaProvider,
    pub provider_id: Option<String>,
    pub title: String,
    pub media_url: String,
    pub preview_url: String,
    pub dimensions: Option<MediaDimensions>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RichMediaSearchResults {
    Gifs(Vec<AnimatedGif>),
    Stickers(Vec<Sticker>),
}

/// Organization-scoped custom emoji returned by Microsoft Graph beta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrganizationCustomEmoji {
    pub id: String,
    pub display_name: String,
    pub content_type: String,
    pub content_bytes: Vec<u8>,
}
