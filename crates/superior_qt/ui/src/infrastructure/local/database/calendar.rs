use super::*;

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
}
