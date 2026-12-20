use std::sync::Arc;

use futures_util::future::BoxFuture;
use gpui::http_client::{AsyncBody, HttpClient, Method, Request, Response, Url};

const TEAMS_EMOTICON_HOST: &str = "statics.teams.cdn.office.net";
const TEAMS_EMOTICON_PATH_PREFIX: &str =
    "/evergreen-assets/personal-expressions/v2/assets/emoticons/";
const MAX_REACTION_IMAGE_BYTES: usize = 128 * 1024;

pub(crate) fn gpui_reaction_asset_http_client() -> Arc<dyn HttpClient> {
    Arc::new(TeamsReactionAssetHttpClient)
}

struct TeamsReactionAssetHttpClient;

impl HttpClient for TeamsReactionAssetHttpClient {
    fn send(
        &self,
        request: Request<AsyncBody>,
    ) -> BoxFuture<'static, gpui::Result<Response<AsyncBody>>> {
        if request.method() != Method::GET {
            return Box::pin(async {
                Err(client_error("reaction asset client only permits GET requests").into())
            });
        }

        let url = match validate_reaction_asset_url(&request.uri().to_string()) {
            Ok(url) => url,
            Err(error) => return Box::pin(async move { Err(error) }),
        };
        let Some(runtime) = crate::app_backend::TOKIO_HANDLE.get().cloned() else {
            return Box::pin(async {
                Err(
                    client_error("application runtime is unavailable for reaction image loading")
                        .into(),
                )
            });
        };

        let (sender, receiver) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let result = fetch_reaction_asset(url).await;
            let _ = sender.send(result);
        });

        Box::pin(async move {
            receiver.await.map_err(|error| {
                client_error(format!(
                    "reaction image request task was cancelled: {error}"
                ))
            })?
        })
    }

    fn user_agent(&self) -> Option<&gpui::http_client::http::HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }
}

fn validate_reaction_asset_url(uri: &str) -> gpui::Result<url::Url> {
    let url = url::Url::parse(uri)
        .map_err(|error| client_error(format!("invalid reaction image URL: {error}")))?;
    require(url.scheme() == "https", "reaction image must use HTTPS")?;
    require(
        url.host_str() == Some(TEAMS_EMOTICON_HOST),
        "reaction image host is not allowed",
    )?;
    require(
        url.port_or_known_default() == Some(443),
        "reaction image port is not allowed",
    )?;
    require(
        url.query().is_none() && url.fragment().is_none(),
        "reaction image URL must not contain a query or fragment",
    )?;

    let asset_path = url
        .path()
        .strip_prefix(TEAMS_EMOTICON_PATH_PREFIX)
        .ok_or_else(|| client_error("reaction image path is not allowed"))?;
    let (asset_id, variant) = asset_path
        .split_once('/')
        .ok_or_else(|| client_error("reaction image asset ID is missing"))?;
    require(
        !asset_id.is_empty()
            && asset_id.len() <= 128
            && asset_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
        "reaction image asset ID is invalid",
    )?;
    require(
        variant == "default/100_f.png",
        "reaction image variant is not allowed",
    )?;
    Ok(url)
}

async fn fetch_reaction_asset(url: url::Url) -> gpui::Result<Response<AsyncBody>> {
    let client = crate::infrastructure::remote::shared_no_redirect_http_client();
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| client_error(format!("reaction image request failed: {error}")))?;
    let status = response.status();
    require(
        status.is_success(),
        format!("reaction image server returned HTTP {}", status.as_u16()),
    )?;
    require(
        response
            .content_length()
            .is_none_or(|length| length <= MAX_REACTION_IMAGE_BYTES as u64),
        "reaction image exceeds the size limit",
    )?;
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = response
        .bytes()
        .await
        .map_err(|error| client_error(format!("failed to read reaction image: {error}")))?;
    require(
        bytes.len() <= MAX_REACTION_IMAGE_BYTES,
        "reaction image exceeds the size limit",
    )?;

    let mut builder = Response::builder().status(status.as_u16());
    if let Some(content_type) = content_type {
        builder = builder.header("content-type", content_type);
    }
    Ok(builder
        .body(AsyncBody::from(bytes))
        .map_err(|error| client_error(format!("invalid reaction image response: {error}")))?)
}

fn require(condition: bool, message: impl Into<String>) -> gpui::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(client_error(message).into())
    }
}

fn client_error(message: impl Into<String>) -> std::io::Error {
    std::io::Error::other(message.into())
}
