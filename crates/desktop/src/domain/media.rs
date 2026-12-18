#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoPreviewFormat {
    Bgra8,
    I420,
}

/// Platform neutral image data used by meeting projections and UI adapters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VideoPreviewFrameData {
    pub format: VideoPreviewFormat,
    pub width: u32,
    pub height: u32,
    pub chroma_width: u32,
    pub chroma_height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScreenShareSourceKind {
    Display,
    Window,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScreenShareSourceInfo {
    pub id: String,
    pub name: String,
    pub kind: ScreenShareSourceKind,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub available: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScreenShareSelection {
    pub id: String,
    pub kind: ScreenShareSourceKind,
}
