use std::{sync::OnceLock, time::Duration};

pub mod graph_presence_write;
pub mod meeting_protocol;
pub mod meeting_realtime;
mod meeting_recorder;
pub mod meeting_rtc;
pub mod meeting_sdp;
pub mod message_content;
pub mod teams;
pub mod teams_presence;
pub mod teams_realtime;

/// Process-wide shared HTTP client reusing a single `rustls` root cert store
/// and connection pool across all Teams/Graph requests.
pub(crate) fn shared_http_client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .tcp_nodelay(true)
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

/// Process-wide shared HTTP client with redirects disabled (media/signed URLs).
pub(crate) fn shared_no_redirect_http_client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .tcp_nodelay(true)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

/// Process-wide shared HTTP client for larger file upload chunks (60s timeout).
pub(crate) fn shared_upload_http_client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

pub mod mailbox_absence;
