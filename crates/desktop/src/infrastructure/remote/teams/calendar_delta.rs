//! Incremental Microsoft Graph Calendar Delta sync (`/me/calendarView/delta`)
//! and pluggable `CalendarPushSource` abstraction (zero polling).

use std::collections::HashSet;

use crate::startup_trace::TraceHttpRequest as _;
use serde_json::Value;

use super::*;

#[derive(Clone)]
pub struct CalendarDeltaBatch {
    pub upserts: Vec<CalendarEvent>,
    pub removed_ids: Vec<String>,
    pub delta_link: Option<String>,
    pub reset_required: bool,
}

/// Pluggable push-trigger contract for calendar changes (implemented today via
/// Trouter `48:notifications` + `19:meeting_*`, and ready to accept an
/// Exchange/OWA notification channel without touching the delta engine).
pub trait CalendarPushSource: Send + Sync {
    fn name(&self) -> &'static str;
}

pub struct TrouterCalendarPushSource;

impl CalendarPushSource for TrouterCalendarPushSource {
    fn name(&self) -> &'static str {
        "trouter-calendar-invalidations"
    }
}

fn validate_calendar_delta_url(raw_url: &str, graph_root: &str) -> Result<String, AppError> {
    let root = Url::parse(graph_root)
        .map_err(|_| AppError::new("calendar_delta_url", "URL do Microsoft Graph inválida."))?;
    let url = Url::parse(raw_url).map_err(|_| {
        AppError::new(
            "calendar_delta_cursor_invalid",
            "Cursor do calendário inválido.",
        )
    })?;
    let root_path = root.path().trim_end_matches('/');
    let expected_path = format!("{root_path}/me/calendarView/delta");
    if !matches!(root.scheme(), "https" | "http")
        || !root.username().is_empty()
        || root.password().is_some()
        || root.query().is_some()
        || root.fragment().is_some()
        || url.origin() != root.origin()
        || url.path() != expected_path
        || !url.query().is_some_and(|query| !query.trim().is_empty())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::new(
            "calendar_delta_cursor_invalid",
            "O cursor não pertence ao endpoint de delta do Microsoft Graph configurado.",
        ));
    }
    Ok(url.to_string())
}

fn optional_delta_page_url(
    body: &Value,
    field: &str,
    graph_root: &str,
) -> Result<Option<String>, AppError> {
    let Some(value) = body.get(field) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(raw_url) = value.as_str() else {
        return Err(AppError::new(
            "calendar_delta_pagination_invalid",
            "A resposta do Microsoft Graph contém um link de paginação inválido.",
        ));
    };
    if raw_url.trim().is_empty() {
        return Ok(None);
    }
    validate_calendar_delta_url(raw_url, graph_root).map(Some)
}

/// Fetches a Graph `/me/calendarView/delta` page chain starting from either
/// `saved_delta_link` or a fresh `[starts_at, ends_at]` window.
pub async fn fetch_calendar_delta_with_token(
    http: &reqwest::Client,
    graph_token: &str,
    graph_root: &str,
    starts_at: &str,
    ends_at: &str,
    saved_delta_link: Option<&str>,
) -> Result<CalendarDeltaBatch, AppError> {
    let initial_url = match saved_delta_link.filter(|s| !s.trim().is_empty()) {
        Some(link) => validate_calendar_delta_url(link, graph_root)?,
        None => {
            let mut url = Url::parse(&format!(
                "{}/me/calendarView/delta",
                graph_root.trim_end_matches('/')
            ))
            .map_err(|_| {
                AppError::new("calendar_delta_url", "URL de delta do calendário inválida.")
            })?;
            url.query_pairs_mut()
                .append_pair("startDateTime", starts_at)
                .append_pair("endDateTime", ends_at);
            validate_calendar_delta_url(url.as_str(), graph_root)?
        }
    };

    let mut next = Some(initial_url);
    let mut visited_urls = HashSet::new();
    let mut upserts = Vec::new();
    let mut removed_ids = Vec::new();
    let mut terminal_delta_link = None;

    while let Some(url) = next.take() {
        if !visited_urls.insert(url.clone()) {
            return Err(AppError::new(
                "calendar_delta_pagination_loop",
                "O Microsoft Graph repetiu um link durante a paginação da agenda.",
            ));
        }
        let response = http
            .get(&url)
            .timeout(Duration::from_secs(45))
            .bearer_auth(graph_token)
            .header("Accept", "application/json")
            .header("Prefer", "odata.maxpagesize=100, outlook.timezone=\"UTC\"")
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "microsoft_unavailable",
                    "Não foi possível conectar ao delta de calendário.",
                )
            })?;
        let status = response.status().as_u16();
        if status == 410 {
            return Ok(CalendarDeltaBatch {
                upserts: Vec::new(),
                removed_ids: Vec::new(),
                delta_link: None,
                reset_required: true,
            });
        }
        if status == 401 {
            return Err(AppError::new(
                "auth_required",
                "A sessão Microsoft expirou.",
            ));
        }
        if !response.status().is_success() {
            return Err(AppError::new(
                "calendar_delta_http",
                format!("Delta de calendário retornou HTTP {status}."),
            ));
        }
        let body: Value = response.json().await.map_err(|_| {
            AppError::new(
                "calendar_delta_json",
                "Resposta inválida do delta de calendário.",
            )
        })?;

        if let Some(items) = body.get("value").and_then(Value::as_array) {
            for item in items {
                if item.get("@removed").is_some() {
                    if let Some(id) = item.get("id").and_then(Value::as_str) {
                        removed_ids.push(id.to_owned());
                    }
                } else if let Some(event) = graph_calendar_event(item.clone()) {
                    upserts.push(event);
                }
            }
        }
        let next_link = optional_delta_page_url(&body, "@odata.nextLink", graph_root)?;
        let delta_link = optional_delta_page_url(&body, "@odata.deltaLink", graph_root)?;
        if let Some(next_link) = next_link {
            if visited_urls.contains(&next_link) {
                return Err(AppError::new(
                    "calendar_delta_pagination_loop",
                    "O Microsoft Graph repetiu um link durante a paginação da agenda.",
                ));
            }
            next = Some(next_link);
        } else if let Some(delta_link) = delta_link {
            terminal_delta_link = Some(delta_link);
        } else {
            return Err(AppError::new(
                "calendar_delta_pagination_incomplete",
                "O Microsoft Graph encerrou a paginação sem retornar o cursor final da agenda.",
            ));
        }
    }

    Ok(CalendarDeltaBatch {
        upserts,
        removed_ids,
        delta_link: terminal_delta_link,
        reset_required: false,
    })
}

async fn fetch_calendar_delta_with_reset(
    http: &reqwest::Client,
    graph_token: &str,
    graph_root: &str,
    starts_at: &str,
    ends_at: &str,
    saved_delta_link: Option<&str>,
) -> Result<CalendarDeltaBatch, AppError> {
    let mut batch = fetch_calendar_delta_with_token(
        http,
        graph_token,
        graph_root,
        starts_at,
        ends_at,
        saved_delta_link,
    )
    .await?;
    if batch.reset_required {
        batch = fetch_calendar_delta_with_token(
            http,
            graph_token,
            graph_root,
            starts_at,
            ends_at,
            None,
        )
        .await?;
        // The fresh seed replaces the expired delta baseline in local storage.
        batch.reset_required = true;
    }
    Ok(batch)
}

impl StartupData {
    /// Runs an incremental Graph calendar delta sync (falling back cleanly to
    /// seed reset on HTTP `410 Gone`). Never invoked on a polling timer.
    pub async fn sync_calendar_delta(
        &self,
        starts_at: &str,
        ends_at: &str,
        saved_delta_link: Option<&str>,
    ) -> Result<CalendarDeltaBatch, AppError> {
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "Calendars.ReadBasic")
            .await
            .map_err(auth_app_error)?;
        let mut batch = fetch_calendar_delta_with_reset(
            &self.http,
            &token,
            GRAPH_ROOT,
            starts_at,
            ends_at,
            saved_delta_link,
        )
        .await?;
        if super::calendar::has_missing_recurring_titles(&batch.upserts)
            && let Ok(Ok(range)) = tokio::time::timeout(
                Duration::from_secs(65),
                self.graph_calendar_range(starts_at, ends_at),
            )
            .await
        {
            super::calendar::merge_missing_calendar_titles(&mut batch.upserts, &range.events);
        }
        Ok(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn fetches_calendar_delta_seed_incremental_updates_tombstones_and_410_reset() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            // 1: seed page -> returns 1 event + deltaLink
            // 2: delta page -> updates event1, adds event2, removes event0
            // 3: expired deltaLink -> returns 410 Gone
            for step in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let (status, body) = match step {
                    0 => (
                        "200 OK",
                        format!(
                            r#"{{"value":[{{"id":"ev-1","subject":"Daily","start":{{"dateTime":"2026-12-11T10:00:00","timeZone":"UTC"}},"end":{{"dateTime":"2026-12-11T10:30:00","timeZone":"UTC"}}}}],"@odata.deltaLink":"http://{addr}/me/calendarView/delta?$deltatoken=tok1"}}"#
                        ),
                    ),
                    1 => (
                        "200 OK",
                        format!(
                            r#"{{"value":[{{"id":"ev-1","subject":"Daily (Updated)","start":{{"dateTime":"2026-12-11T11:00:00","timeZone":"UTC"}},"end":{{"dateTime":"2026-12-11T11:30:00","timeZone":"UTC"}}}},{{"id":"ev-2","subject":"New Sync","start":{{"dateTime":"2026-12-11T14:00:00","timeZone":"UTC"}},"end":{{"dateTime":"2026-12-11T14:30:00","timeZone":"UTC"}}}},{{"id":"ev-0","@removed":{{"reason":"deleted"}}}}],"@odata.deltaLink":"http://{addr}/me/calendarView/delta?$deltatoken=tok2"}}"#
                        ),
                    ),
                    _ => ("410 Gone", "{}".to_owned()),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let http = reqwest::Client::new();
        let root = format!("http://{addr}");
        let seed = fetch_calendar_delta_with_token(
            &http,
            "tok",
            &root,
            "2026-12-01T00:00:00Z",
            "2026-12-31T23:59:59Z",
            None,
        )
        .await
        .unwrap();
        assert!(!seed.reset_required);
        assert_eq!(seed.upserts.len(), 1);
        assert_eq!(seed.upserts[0].title, "Daily");
        let dl1 = seed.delta_link.as_deref().expect("deltaLink returned");

        let inc = fetch_calendar_delta_with_token(
            &http,
            "tok",
            &root,
            "2026-12-01T00:00:00Z",
            "2026-12-31T23:59:59Z",
            Some(dl1),
        )
        .await
        .unwrap();
        assert_eq!(inc.upserts.len(), 2);
        assert_eq!(inc.upserts[0].title, "Daily (Updated)");
        assert_eq!(inc.upserts[1].title, "New Sync");
        assert_eq!(inc.removed_ids, vec!["ev-0".to_owned()]);

        let gone = fetch_calendar_delta_with_token(
            &http,
            "tok",
            &root,
            "2026-12-01T00:00:00Z",
            "2026-12-31T23:59:59Z",
            inc.delta_link.as_deref(),
        )
        .await
        .unwrap();
        assert!(gone.reset_required);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn expired_delta_cursor_returns_replacement_seed_with_reset_flag() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for (status, body) in [
                ("410 Gone", "{}".to_owned()),
                (
                    "200 OK",
                    format!(
                        r#"{{"value":[{{"id":"fresh-1","subject":"Fresh seed","start":{{"dateTime":"2026-12-11T10:00:00","timeZone":"UTC"}},"end":{{"dateTime":"2026-12-11T10:30:00","timeZone":"UTC"}}}}],"@odata.deltaLink":"http://{addr}/me/calendarView/delta?$deltatoken=fresh"}}"#
                    ),
                ),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let http = reqwest::Client::new();
        let root = format!("http://{addr}");
        let expired_link = format!("http://{addr}/me/calendarView/delta?$deltatoken=expired");
        let batch = fetch_calendar_delta_with_reset(
            &http,
            "token",
            &root,
            "2026-12-01T00:00:00Z",
            "2026-12-31T23:59:59Z",
            Some(&expired_link),
        )
        .await
        .unwrap();

        assert!(batch.reset_required);
        assert_eq!(batch.upserts.len(), 1);
        assert_eq!(batch.upserts[0].id, "fresh-1");
        assert!(batch.removed_ids.is_empty());
        assert!(batch.delta_link.is_some());
        server.await.unwrap();
    }

    #[test]
    fn graph_calendar_event_extracts_meeting_thread_id_from_join_url() {
        let ev = graph_calendar_event(serde_json::json!({
            "id": "ev-live",
            "subject": "Architecture Review",
            "start": {"dateTime": "2026-12-11T15:00:00", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-11T16:00:00", "timeZone": "UTC"},
            "onlineMeeting": {
                "joinUrl": "https://teams.microsoft.com/l/meetup-join/19%3ameeting_ABC123%40thread.v2/0?context=%7b%7d"
            }
        }))
        .expect("mapped graph calendar event");
        assert_eq!(ev.thread_id.as_deref(), Some("19:meeting_ABC123@thread.v2"));
    }
}
