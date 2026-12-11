//! Incremental Microsoft Graph Calendar Delta sync (`/me/calendarView/delta`)
//! and pluggable `CalendarPushSource` abstraction (zero polling).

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
        Some(link) => link.to_owned(),
        None => {
            let mut url = Url::parse(&format!(
                "{}/me/calendarView/delta",
                graph_root.trim_end_matches('/')
            ))
            .map_err(|_| AppError::new("calendar_delta_url", "URL de delta do calendário inválida."))?;
            url.query_pairs_mut()
                .append_pair("startDateTime", starts_at)
                .append_pair("endDateTime", ends_at);
            url.to_string()
        }
    };

    let mut next = Some(initial_url);
    let mut upserts = Vec::new();
    let mut removed_ids = Vec::new();
    let mut delta_link = None;

    for _ in 0..12 {
        let Some(url) = next.take() else { break };
        let response = http
            .get(&url)
            .timeout(Duration::from_secs(45))
            .bearer_auth(graph_token)
            .header("Accept", "application/json")
            .header("Prefer", "odata.maxpagesize=100, outlook.timezone=\"UTC\"")
            .send()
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
        next = body
            .get("@odata.nextLink")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(dl) = body.get("@odata.deltaLink").and_then(Value::as_str) {
            delta_link = Some(dl.to_owned());
        }
    }

    Ok(CalendarDeltaBatch {
        upserts,
        removed_ids,
        delta_link,
        reset_required: false,
    })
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
        let batch = fetch_calendar_delta_with_token(
            &self.http,
            &token,
            GRAPH_ROOT,
            starts_at,
            ends_at,
            saved_delta_link,
        )
        .await?;
        if batch.reset_required {
            return fetch_calendar_delta_with_token(
                &self.http,
                &token,
                GRAPH_ROOT,
                starts_at,
                ends_at,
                None,
            )
            .await;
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
