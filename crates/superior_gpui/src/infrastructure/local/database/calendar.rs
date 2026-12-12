use super::*;
use crate::domain::calendar::CalendarEvent;

fn canonical_utc_rfc3339(raw: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(raw).ok().map(|dt| {
        dt.with_timezone(&chrono::Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    })
}

impl Database {
    pub async fn cached_calendar_range(
        &self,
        starts_at: String,
        ends_at: String,
    ) -> Result<Option<CachedCalendarRange>, AppError> {
        self.run(move |connection| {
            let requested_start = chrono::DateTime::parse_from_rfc3339(&starts_at)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            let requested_end = chrono::DateTime::parse_from_rfc3339(&ends_at)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            if requested_start >= requested_end {
                return Ok(None);
            }
            let account_id = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else { return Ok(None) };
            let mut statement = connection.prepare(
                "SELECT starts_at, ends_at, data_json, saved_at FROM calendar_range_cache
                 WHERE account_id=?1 AND starts_at < ?3 AND ends_at > ?2
                 ORDER BY saved_at DESC LIMIT 8",
            )?;
            let snapshots = statement.query_map(params![account_id, starts_at, ends_at], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, i64>(3)?))
            })?.collect::<Result<Vec<_>, _>>()?;
            if snapshots.is_empty() { return Ok(None); }

            let mut intervals = Vec::with_capacity(snapshots.len());
            let mut events = std::collections::HashMap::new();
            let mut truncated = false;
            let mut newest_saved_at = 0_i64;
            for (snapshot_start, snapshot_end, json, saved_at) in snapshots {
                newest_saved_at = newest_saved_at.max(saved_at);
                let interval_start = chrono::DateTime::parse_from_rfc3339(&snapshot_start).ok();
                let interval_end = chrono::DateTime::parse_from_rfc3339(&snapshot_end).ok();
                if let (Some(start), Some(end)) = (interval_start, interval_end) {
                    intervals.push((start, end));
                }
                let range: CalendarRange = serde_json::from_str(&json).map_err(|error| {
                    AppError::new("calendar_cache", format!("O cache local da agenda está inválido: {error}"))
                })?;
                truncated |= range.truncated;
                for event in range.events {
                    let event_start = chrono::DateTime::parse_from_rfc3339(&event.starts_at).ok();
                    let event_end = chrono::DateTime::parse_from_rfc3339(&event.ends_at).ok();
                    let overlaps = matches!((event_start, event_end), (Some(start), Some(end)) if start < requested_end && end > requested_start);
                    if overlaps {
                        events.entry(event.id.clone()).or_insert(event);
                    }
                }
            }

            intervals.sort_by_key(|(start, _)| *start);
            let mut covered_until = requested_start;
            let mut covered = false;
            for (start, end) in intervals {
                if end <= covered_until { continue; }
                if start > covered_until { break; }
                covered_until = end;
                if covered_until >= requested_end {
                    covered = true;
                    break;
                }
            }
            let mut events = events.into_values().collect::<Vec<_>>();
            events.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then_with(|| a.id.cmp(&b.id)));
            let fresh = covered && newest_saved_at >= chrono::Utc::now().timestamp_millis().saturating_sub(5 * 60 * 1000);
            Ok(Some(CachedCalendarRange {
                range: CalendarRange { events, truncated },
                complete: covered && !truncated,
                fresh,
            }))
        }).await
    }

    pub async fn calendar_range_cache_is_fresh(
        &self,
        starts_at: String,
        ends_at: String,
    ) -> Result<bool, AppError> {
        self.run(move |connection| {
            let requested_start = chrono::DateTime::parse_from_rfc3339(&starts_at)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            let requested_end = chrono::DateTime::parse_from_rfc3339(&ends_at)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            if requested_start >= requested_end {
                return Ok(false);
            }
            let account_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Ok(false);
            };
            let mut statement = connection.prepare(
                "SELECT starts_at,ends_at,saved_at FROM calendar_range_cache
                 WHERE account_id=?1 AND starts_at < ?3 AND ends_at > ?2
                 ORDER BY saved_at DESC LIMIT 8",
            )?;
            let rows = statement
                .query_map(params![account_id, starts_at, ends_at], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut intervals = Vec::with_capacity(rows.len());
            let mut newest_saved_at = 0_i64;
            for (start, end, saved_at) in rows {
                newest_saved_at = newest_saved_at.max(saved_at);
                if let (Ok(start), Ok(end)) = (
                    chrono::DateTime::parse_from_rfc3339(&start),
                    chrono::DateTime::parse_from_rfc3339(&end),
                ) {
                    intervals.push((start, end));
                }
            }
            intervals.sort_by_key(|(start, _)| *start);
            let mut covered_until = requested_start;
            for (start, end) in intervals {
                if end <= covered_until {
                    continue;
                }
                if start > covered_until {
                    break;
                }
                covered_until = end;
                if covered_until >= requested_end {
                    break;
                }
            }
            let covered = covered_until >= requested_end;
            Ok(covered
                && newest_saved_at
                    >= chrono::Utc::now()
                        .timestamp_millis()
                        .saturating_sub(5 * 60 * 1000))
        })
        .await
    }

    pub async fn save_calendar_range(
        &self,
        starts_at: String,
        ends_at: String,
        range: CalendarRange,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let account_id = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Err(AppError::new(
                    "calendar_account_identity_missing",
                    "A conta Microsoft ainda não foi confirmada para salvar o cache da agenda.",
                ));
            };
            let json = serde_json::to_string(&range)
                .map_err(|error| AppError::new("calendar_cache", error.to_string()))?;
            let transaction = connection.transaction()?;
            transaction.execute(
                "DELETE FROM calendar_search_entries WHERE account_id=?1 AND range_start=?2 AND range_end=?3",
                params![account_id, starts_at, ends_at],
            )?;
            transaction.execute(
                "INSERT INTO calendar_range_cache(account_id,starts_at,ends_at,data_json,saved_at)
                 VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(account_id,starts_at,ends_at) DO UPDATE SET data_json=excluded.data_json,saved_at=excluded.saved_at",
                params![account_id, starts_at, ends_at, json, chrono::Utc::now().timestamp_millis()],
            )?;
            for event in range.events {
                let searchable = normalize_search_text(&format!(
                    "{} {} {}",
                    event.title,
                    event.location.as_deref().unwrap_or_default(),
                    event.description.as_deref().unwrap_or_default(),
                ));
                transaction.execute(
                    "INSERT INTO calendar_search_entries(account_id,range_start,range_end,event_id,title,starts_at,ends_at,location,search_text)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![account_id, starts_at, ends_at, event.id, event.title, event.starts_at,
                        event.ends_at, event.location, searchable],
                )?;
            }
            transaction.execute(
                "DELETE FROM calendar_range_cache WHERE account_id=?1 AND (starts_at,ends_at) IN (
                    SELECT starts_at,ends_at FROM calendar_range_cache WHERE account_id=?1
                    ORDER BY saved_at DESC LIMIT -1 OFFSET 16
                 )",
                [account_id.as_str()],
            )?;
            transaction.execute(
                "DELETE FROM calendar_search_entries WHERE account_id=?1 AND NOT EXISTS(
                    SELECT 1 FROM calendar_range_cache cache
                    WHERE cache.account_id=calendar_search_entries.account_id
                      AND cache.starts_at=calendar_search_entries.range_start
                      AND cache.ends_at=calendar_search_entries.range_end
                 )",
                [account_id.as_str()],
            )?;
            transaction.commit()?;
            Ok(())
        }).await
    }

    /// Reads events directly from `calendar_delta_events` whenever the persisted
    /// Graph delta window covers `[starts_at, ends_at]`. Does not expire after
    /// 5 minutes because push invalidations + reconnect deltas keep it current.
    pub async fn delta_calendar_range(
        &self,
        starts_at: String,
        ends_at: String,
    ) -> Result<Option<CalendarRange>, AppError> {
        self.run(move |connection| {
            let requested_start = chrono::DateTime::parse_from_rfc3339(&starts_at)
                .map_err(|error| AppError::new("calendar_delta", error.to_string()))?;
            let requested_end = chrono::DateTime::parse_from_rfc3339(&ends_at)
                .map_err(|error| AppError::new("calendar_delta", error.to_string()))?;
            if requested_start >= requested_end {
                return Ok(None);
            }
            let account_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Ok(None);
            };
            let state = connection
                .query_row(
                    "SELECT window_start, window_end FROM calendar_delta_state WHERE account_id=?1",
                    [account_id.as_str()],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?;
            let Some((win_start, win_end)) = state else {
                return Ok(None);
            };
            let (Ok(win_start_dt), Ok(win_end_dt)) = (
                chrono::DateTime::parse_from_rfc3339(&win_start),
                chrono::DateTime::parse_from_rfc3339(&win_end),
            ) else {
                return Ok(None);
            };
            if win_start_dt > requested_start || win_end_dt < requested_end {
                return Ok(None);
            }
            let req_start_utc = requested_start
                .with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let req_end_utc = requested_end
                .with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let mut stmt = connection.prepare(
                "SELECT event.data_json,
                        (SELECT json_extract(cached_event.value,'$.title')
                         FROM calendar_search_entries AS entries
                         JOIN calendar_range_cache AS cache
                           ON cache.account_id=entries.account_id
                          AND cache.starts_at=entries.range_start
                          AND cache.ends_at=entries.range_end,
                              json_each(CASE WHEN json_valid(cache.data_json) THEN cache.data_json ELSE '{}' END,'$.events') AS cached_event
                         WHERE entries.account_id=event.account_id
                           AND entries.event_id=event.event_id
                           AND trim(entries.title)<>''
                           AND entries.title<>?4
                           AND json_extract(cached_event.value,'$.id')=event.event_id
                           AND trim(COALESCE(json_extract(cached_event.value,'$.title'),''))<>''
                           AND json_extract(cached_event.value,'$.title')<>?4
                           AND lower(COALESCE(json_extract(cached_event.value,'$.sensitivity'),'normal')) NOT IN ('private','confidential')
                         ORDER BY cache.saved_at DESC
                         LIMIT 1)
                 FROM calendar_delta_events AS event
                 WHERE event.account_id=?1 AND event.starts_at < ?3 AND event.ends_at > ?2
                 ORDER BY event.starts_at ASC, event.event_id ASC",
            )?;
            let rows = stmt.query_map(
                params![
                    account_id,
                    req_start_utc,
                    req_end_utc,
                    crate::domain::calendar::UNTITLED_CALENDAR_EVENT_TITLE_MARKER,
                ],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )?;
            let mut events = Vec::new();
            for row in rows {
                let (json, cached_title) = row?;
                let Ok(mut event) = serde_json::from_str::<CalendarEvent>(&json) else {
                    continue;
                };
                if crate::domain::calendar::calendar_event_title_needs_fallback(&event.title)
                    && !matches!(
                        event.sensitivity.to_ascii_lowercase().as_str(),
                        "private" | "confidential"
                    )
                {
                    if let Some(title) = cached_title.filter(|title| {
                        !crate::domain::calendar::calendar_event_title_needs_fallback(title)
                    }) {
                        event.title = title;
                    }
                }
                events.push(event);
            }
            Ok(Some(CalendarRange {
                events,
                truncated: false,
            }))
        })
        .await
    }

    pub async fn calendar_delta_state(&self) -> Result<Option<(String, String, String)>, AppError> {
        self.run(move |connection| {
            let account_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Ok(None);
            };
            connection
                .query_row(
                    "SELECT window_start, window_end, delta_link FROM calendar_delta_state WHERE account_id=?1",
                    [account_id.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(Into::into)
        })
        .await
    }

    pub async fn clear_calendar_delta_state(&self) -> Result<(), AppError> {
        self.run(move |connection| {
            let account_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            if let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) {
                connection.execute(
                    "DELETE FROM calendar_delta_state WHERE account_id=?1",
                    [account_id.as_str()],
                )?;
            }
            Ok(())
        })
        .await
    }

    /// Atomically merges Graph Calendar Delta upserts and `@removed` tombstones
    /// into Turso, updates `delta_link`, refreshes `calendar_range_cache`, and
    /// returns the merged [`CalendarRange`] for the active window.
    pub async fn apply_calendar_delta(
        &self,
        window_start: String,
        window_end: String,
        upserts: Vec<CalendarEvent>,
        removed_ids: Vec<String>,
        delta_link: Option<String>,
    ) -> Result<CalendarRange, AppError> {
        let range_start = window_start.clone();
        let range_end = window_end.clone();
        let range = self
            .run(move |connection| {
                let account_id = connection
                    .query_row(
                        "SELECT value FROM app_metadata WHERE key='current_user_id'",
                        (),
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?;
                let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                    return Err(AppError::new(
                        "calendar_account_identity_missing",
                        "A conta Microsoft ainda não foi confirmada para aplicar delta da agenda.",
                    ));
                };
                let now_ms = chrono::Utc::now().timestamp_millis();
                let transaction = connection.transaction()?;
                for removed_id in &removed_ids {
                    transaction.execute(
                        "DELETE FROM calendar_delta_events WHERE account_id=?1 AND event_id=?2",
                        params![account_id, removed_id],
                    )?;
                }
                let window_start_utc =
                    canonical_utc_rfc3339(&window_start).unwrap_or_else(|| window_start.clone());
                let window_end_utc =
                    canonical_utc_rfc3339(&window_end).unwrap_or_else(|| window_end.clone());
                for mut event in upserts {
                    if crate::domain::calendar::calendar_event_title_needs_fallback(&event.title)
                        && !matches!(
                            event.sensitivity.to_ascii_lowercase().as_str(),
                            "private" | "confidential"
                        )
                    {
                        let previous_delta_json = transaction
                            .query_row(
                                "SELECT data_json FROM calendar_delta_events WHERE account_id=?1 AND event_id=?2",
                                params![account_id, event.id],
                                |row| row.get::<_, String>(0),
                            )
                            .optional()?;
                        let previous_delta_event = previous_delta_json
                            .and_then(|json| serde_json::from_str::<CalendarEvent>(&json).ok())
                            .filter(|previous| {
                                !matches!(
                                    previous.sensitivity.to_ascii_lowercase().as_str(),
                                    "private" | "confidential"
                                ) && !crate::domain::calendar::calendar_event_title_needs_fallback(
                                    &previous.title,
                                )
                            });
                        let previous_cached_title = if let Some(previous) = previous_delta_event {
                            Some(previous.title)
                        } else {
                            transaction
                                .query_row(
                                    "SELECT cache.data_json
                                     FROM calendar_search_entries AS entries
                                     JOIN calendar_range_cache AS cache
                                       ON cache.account_id=entries.account_id
                                      AND cache.starts_at=entries.range_start
                                      AND cache.ends_at=entries.range_end
                                     WHERE entries.account_id=?1 AND entries.event_id=?2
                                     ORDER BY cache.saved_at DESC
                                     LIMIT 1",
                                    params![account_id, event.id],
                                    |row| row.get::<_, String>(0),
                                )
                                .optional()?
                                .and_then(|json| {
                                    serde_json::from_str::<crate::domain::calendar::CalendarRange>(
                                        &json,
                                    )
                                    .ok()
                                })
                                .and_then(|range| {
                                    range.events.into_iter().find(|cached| cached.id == event.id)
                                })
                                .filter(|cached| {
                                    !matches!(
                                        cached.sensitivity.to_ascii_lowercase().as_str(),
                                        "private" | "confidential"
                                    ) && !crate::domain::calendar::calendar_event_title_needs_fallback(
                                        &cached.title,
                                    )
                                })
                                .map(|cached| cached.title)
                        };
                        if let Some(title) = previous_cached_title {
                            event.title = title;
                        }
                    }
                    let data_json = serde_json::to_string(&event)
                        .map_err(|error| AppError::new("calendar_delta", error.to_string()))?;
                    let ev_start_utc = canonical_utc_rfc3339(&event.starts_at)
                        .unwrap_or_else(|| event.starts_at.clone());
                    let ev_end_utc = canonical_utc_rfc3339(&event.ends_at)
                        .unwrap_or_else(|| event.ends_at.clone());
                    transaction.execute(
                        "INSERT INTO calendar_delta_events(account_id,event_id,starts_at,ends_at,cancelled,data_json,updated_at)
                         VALUES(?1,?2,?3,?4,?5,?6,?7)
                         ON CONFLICT(account_id,event_id) DO UPDATE SET
                           starts_at=excluded.starts_at,
                           ends_at=excluded.ends_at,
                           cancelled=excluded.cancelled,
                           data_json=excluded.data_json,
                           updated_at=excluded.updated_at",
                        params![
                            account_id,
                            event.id,
                            ev_start_utc,
                            ev_end_utc,
                            i64::from(event.cancelled),
                            data_json,
                            now_ms
                        ],
                    )?;
                }
                let prune_before_utc = (chrono::Utc::now() - chrono::Duration::days(30))
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                let prune_before = if prune_before_utc < window_start_utc {
                    prune_before_utc.as_str()
                } else {
                    window_start_utc.as_str()
                };
                transaction.execute(
                    "DELETE FROM calendar_delta_events WHERE account_id=?1 AND ends_at < ?2",
                    params![account_id, prune_before],
                )?;
                if let Some(link) = delta_link.as_deref().filter(|l| !l.trim().is_empty()) {
                    transaction.execute(
                        "INSERT INTO calendar_delta_state(account_id,window_start,window_end,delta_link,last_synced_at)
                         VALUES(?1,?2,?3,?4,?5)
                         ON CONFLICT(account_id) DO UPDATE SET
                           window_start=excluded.window_start,
                           window_end=excluded.window_end,
                           delta_link=excluded.delta_link,
                           last_synced_at=excluded.last_synced_at",
                        params![account_id, window_start_utc, window_end_utc, link, now_ms],
                    )?;
                }
                let mut stmt = transaction.prepare(
                    "SELECT data_json FROM calendar_delta_events
                     WHERE account_id=?1 AND starts_at < ?3 AND ends_at > ?2
                     ORDER BY starts_at ASC, event_id ASC",
                )?;
                let events = stmt
                    .query_map(params![account_id, window_start_utc, window_end_utc], |row| {
                        row.get::<_, String>(0)
                    })?
                    .filter_map(|row| row.ok())
                    .filter_map(|json| serde_json::from_str::<CalendarEvent>(&json).ok())
                    .collect::<Vec<_>>();
                drop(stmt);
                transaction.commit()?;
                Ok(CalendarRange {
                    events,
                    truncated: false,
                })
            })
            .await?;

        self.save_calendar_range(range_start, range_end, range.clone())
            .await?;
        Ok(range)
    }

    /// Computes the earliest upcoming reminder timestamp (in UTC millis) across
    /// cached calendar delta events so a zero-polling `sleep_until` scheduler
    /// can wake exactly once when needed.
    pub async fn next_upcoming_reminder_ms(
        &self,
        now_ms: i64,
    ) -> Result<Option<(CalendarEvent, i64)>, AppError> {
        self.run(move |connection| {
            let account_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) else {
                return Ok(None);
            };
            // Keep a 24h margin when SQL-filtering RFC3339 strings so non-UTC offsets
            // never miss an upcoming reminder while skipping historical months.
            let min_start_utc = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(
                now_ms.saturating_sub(86_400_000),
            )
            .unwrap_or_else(chrono::Utc::now)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let mut stmt = connection.prepare(
                "SELECT data_json FROM calendar_delta_events
                 WHERE account_id=?1 AND cancelled=0 AND starts_at >= ?2
                 ORDER BY starts_at ASC",
            )?;
            let mut best: Option<(CalendarEvent, i64)> = None;
            for json in stmt
                .query_map(params![account_id.as_str(), min_start_utc], |row| {
                    row.get::<_, String>(0)
                })?
                .flatten()
            {
                let Ok(event) = serde_json::from_str::<CalendarEvent>(&json) else {
                    continue;
                };
                let Some(minutes) = event.reminder_minutes_before_start.filter(|&m| m >= 0) else {
                    continue;
                };
                let Ok(start_dt) = chrono::DateTime::parse_from_rfc3339(&event.starts_at) else {
                    continue;
                };
                let remind_before_ms = i64::from(minutes) * 60_000;
                let trigger_ms = start_dt.timestamp_millis().saturating_sub(remind_before_ms);
                if trigger_ms >= now_ms && best.as_ref().is_none_or(|(_, t)| trigger_ms < *t) {
                    best = Some((event, trigger_ms));
                }
            }
            Ok(best)
        })
        .await
    }
}

#[cfg(test)]
mod delta_tests {
    use super::*;

    fn sample_event(id: &str, title: &str, starts_at: &str, ends_at: &str) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            title: title.into(),
            starts_at: starts_at.into(),
            ends_at: ends_at.into(),
            all_day: false,
            cancelled: false,
            is_organizer: false,
            organizer_name: None,
            is_recurring: false,
            show_as: "busy".into(),
            categories: vec![],
            sensitivity: "normal".into(),
            series_master_id: None,
            description: None,
            thread_id: None,
            location: None,
            join_url: Some("https://teams.microsoft.com/l/meetup-join/test".into()),
            reminder_minutes_before_start: Some(10),
            response: None,
        }
    }

    #[tokio::test]
    async fn calendar_delta_applies_upserts_tombstones_and_computes_next_reminder() {
        let db_path =
            std::env::temp_dir().join(format!("superior-cal-delta-{}.db", uuid::Uuid::new_v4()));
        let db = Database::open(&db_path).await.unwrap();
        db.save_current_user_id("acc-1".into()).await.unwrap();

        let w0 = "2026-12-01T00:00:00Z".to_owned();
        let w1 = "2026-12-31T23:59:59Z".to_owned();
        let ev1 = sample_event(
            "e1",
            "Standup",
            "2026-12-11T15:00:00Z",
            "2026-12-11T15:30:00Z",
        );
        let ev2 = sample_event("e2", "1:1", "2026-12-11T16:00:00Z", "2026-12-11T16:30:00Z");

        let seeded = db
            .apply_calendar_delta(
                w0.clone(),
                w1.clone(),
                vec![ev1, ev2],
                vec![],
                Some(
                    "https://graph.microsoft.com/v1.0/me/calendarView/delta?$deltatoken=d1".into(),
                ),
            )
            .await
            .unwrap();
        assert_eq!(seeded.events.len(), 2);

        // Incremental delta: update e1, remove e2, add e3
        let ev1_upd = sample_event(
            "e1",
            "Standup (Moved)",
            "2026-12-11T15:15:00Z",
            "2026-12-11T15:45:00Z",
        );
        let ev3 = sample_event("e3", "Demo", "2026-12-11T17:00:00Z", "2026-12-11T18:00:00Z");
        let merged = db
            .apply_calendar_delta(
                w0.clone(),
                w1.clone(),
                vec![ev1_upd, ev3],
                vec!["e2".into()],
                Some(
                    "https://graph.microsoft.com/v1.0/me/calendarView/delta?$deltatoken=d2".into(),
                ),
            )
            .await
            .unwrap();
        assert_eq!(merged.events.len(), 2);
        assert_eq!(merged.events[0].id, "e1");
        assert_eq!(merged.events[0].title, "Standup (Moved)");
        assert_eq!(merged.events[1].id, "e3");

        let state = db
            .calendar_delta_state()
            .await
            .unwrap()
            .expect("delta state");
        assert!(state.2.ends_with("d2"));

        // Delta-backed range read serves directly from `calendar_delta_events`
        // without 5-minute TTL expiration when within the synced window, even
        // when queried with non-UTC account offsets (e.g. -03:00 / +02:00).
        let in_window = db
            .delta_calendar_range(
                "2026-12-11T00:00:00-03:00".into(),
                "2026-12-12T00:00:00+02:00".into(),
            )
            .await
            .unwrap()
            .expect("covered by delta window");
        assert_eq!(in_window.events.len(), 2);
        assert_eq!(in_window.events[0].title, "Standup (Moved)");

        let out_of_window = db
            .delta_calendar_range("2027-02-01T00:00:00Z".into(), "2027-02-08T00:00:00Z".into())
            .await
            .unwrap();
        assert!(out_of_window.is_none());

        let now_ms = chrono::DateTime::parse_from_rfc3339("2026-12-11T14:00:00Z")
            .unwrap()
            .timestamp_millis();
        let (next_ev, trigger_ms) = db
            .next_upcoming_reminder_ms(now_ms)
            .await
            .unwrap()
            .expect("upcoming reminder");
        assert_eq!(next_ev.id, "e1");
        let expected_ms = chrono::DateTime::parse_from_rfc3339("2026-12-11T15:05:00Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(trigger_ms, expected_ms);

        drop(db);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(db_path.with_extension("db-wal"));
        let _ = std::fs::remove_file(db_path.with_extension("db-shm"));
    }
}
