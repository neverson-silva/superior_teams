#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("sdp: {0}")]
    Sdp(String),
    #[error("signaling: {0}")]
    Signaling(String),
    #[error("callback: {0}")]
    Callback(String),
    #[error("background: {0}")]
    Background(String),
    #[error(transparent)]
    Session(#[from] session::Error),
    #[error(transparent)]
    Realtime(#[from] chatsvc::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
