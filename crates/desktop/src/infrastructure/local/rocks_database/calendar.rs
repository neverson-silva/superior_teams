use super::*;

use std::collections::{HashMap, HashSet};

use crate::domain::calendar::{
    CachedCalendarRange, CalendarEvent, CalendarRange, calendar_event_title_needs_fallback,
};
use crate::domain::search::GlobalSearchCalendarResult;
use chrono::{DateTime, SecondsFormat, Utc};
use unicode_normalization::UnicodeNormalization;

const CALENDAR_RANGE_CACHE_LIMIT: usize = 16;
const CALENDAR_RANGE_READ_LIMIT: usize = 8;
const CALENDAR_SCAN_PAGE_SIZE: usize = 256;
const CALENDAR_IMPORT_VALIDATION_PAGE_SIZE: usize = 4;
const CALENDAR_IMPORT_METADATA_VALIDATION_PAGE_SIZE: usize = 256;
const CALENDAR_WRITE_EVENT_CHUNK: usize = 32;
const CALENDAR_DELETE_EVENT_CHUNK: usize = 64;
const CALENDAR_SEARCH_INDEX_GRAM_LIMIT: usize = 64;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CalendarRangeCacheRecord {
    starts_at: String,
    ends_at: String,
    range: CalendarRange,
    saved_at: i64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CalendarDeltaEventRecord {
    event_id: String,
    starts_at: String,
    ends_at: String,
    cancelled: bool,
    event: CalendarEvent,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct CalendarDeltaStateRecord {
    window_start: String,
    window_end: String,
    delta_link: String,
    last_synced_at: i64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CalendarSearchEntryRecord {
    event: CalendarEvent,
    normalized_text: String,
    grams: Vec<String>,
    saved_at: i64,
    range_key: Vec<u8>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct CalendarRangeCacheManifestRecord {
    generation: String,
    event_count: usize,
    saved_at: i64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CalendarRangeCacheItemRecord {
    event: CalendarEvent,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct CalendarDeltaSyncMarkerRecord {
    window_start: String,
    window_end: String,
    replace_existing: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct CalendarRangeStageMarkerRecord {
    primary_key: Vec<u8>,
    generation: String,
    phase: String,
    cleanup_refs: Vec<Vec<u8>>,
}

impl RocksDatabase {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_calendar_range(
        &self,
        starts_at: String,
        ends_at: String,
    ) -> Result<Option<CachedCalendarRange>, AppError> {
        let requested_start = parse_calendar_time(&starts_at, "calendar_cache")?;
        let requested_end = parse_calendar_time(&ends_at, "calendar_cache")?;
        if requested_start >= requested_end {
            return Ok(None);
        }
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?
                .filter(|id| !id.trim().is_empty())
            else {
                return Ok(None);
            };
            let Some(account_key) =
                identity_key_in_read(txn, store, "calendar_account", account_id.as_bytes())?
            else {
                return Ok(None);
            };
            let end = prefix_successor(&account_key).unwrap_or_else(|| vec![u8::MAX; 480]);
            let snapshots = store.range(
                txn,
                "calendar_range_cache_by_account_saved",
                &account_key,
                &end,
                CALENDAR_RANGE_CACHE_LIMIT,
            )?;
            if snapshots.is_empty() {
                return Ok(None);
            }

            // The secondary index is by recency. Fetch the bounded cache set,
            // filter overlaps, then apply SQL's `ORDER BY saved_at DESC LIMIT 8`.
            let mut matching = Vec::new();
            for (_, range_key) in snapshots {
                let Some(encoded) = store.get(txn, "calendar_range_cache", &range_key)? else {
                    continue;
                };
                let snapshot: CalendarRangeCacheRecord = decode_record(encoded)?;
                let overlaps = matches!(
                    (
                        DateTime::parse_from_rfc3339(&snapshot.starts_at),
                        DateTime::parse_from_rfc3339(&snapshot.ends_at)
                    ),
                    (Ok(start), Ok(end)) if start < requested_end && end > requested_start
                );
                if overlaps {
                    matching.push((range_key, snapshot));
                }
            }
            matching.sort_by_key(|(_, snapshot)| std::cmp::Reverse(snapshot.saved_at));
            matching.truncate(CALENDAR_RANGE_READ_LIMIT);
            if matching.is_empty() {
                return Ok(None);
            }

            let mut intervals = Vec::with_capacity(matching.len());
            let mut events = HashMap::new();
            let mut truncated = false;
            let mut newest_saved_at = 0_i64;
            for (range_key, snapshot) in matching {
                newest_saved_at = newest_saved_at.max(snapshot.saved_at);
                if let (Ok(start), Ok(end)) = (
                    DateTime::parse_from_rfc3339(&snapshot.starts_at),
                    DateTime::parse_from_rfc3339(&snapshot.ends_at),
                ) {
                    intervals.push((start, end));
                }
                truncated |= snapshot.range.truncated;
                for event in calendar_range_events_read(txn, store, &range_key, &snapshot)? {
                    let overlaps = matches!(
                        (
                            DateTime::parse_from_rfc3339(&event.starts_at),
                            DateTime::parse_from_rfc3339(&event.ends_at)
                        ),
                        (Ok(start), Ok(end)) if start < requested_end && end > requested_start
                    );
                    if overlaps {
                        events.entry(event.id.clone()).or_insert(event);
                    }
                }
            }

            let covered = interval_coverage(&mut intervals, requested_start, requested_end);
            let mut events = events.into_values().collect::<Vec<_>>();
            events.sort_by(|left, right| {
                left.starts_at
                    .cmp(&right.starts_at)
                    .then_with(|| left.id.cmp(&right.id))
            });
            let sync_pending = calendar_delta_sync_marker_read(txn, store, &account_key)?.is_some()
                || calendar_range_stage_marker_read(txn, store, &account_key)?.is_some();
            let fresh = covered
                && !sync_pending
                && newest_saved_at >= Utc::now().timestamp_millis().saturating_sub(5 * 60 * 1000);
            Ok(Some(CachedCalendarRange {
                range: CalendarRange { events, truncated },
                complete: covered && !truncated,
                fresh,
            }))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn calendar_range_cache_is_fresh(
        &self,
        starts_at: String,
        ends_at: String,
    ) -> Result<bool, AppError> {
        let requested_start = parse_calendar_time(&starts_at, "calendar_cache")?;
        let requested_end = parse_calendar_time(&ends_at, "calendar_cache")?;
        if requested_start >= requested_end {
            return Ok(false);
        }
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?
                .filter(|id| !id.trim().is_empty())
            else {
                return Ok(false);
            };
            let Some(account_key) =
                identity_key_in_read(txn, store, "calendar_account", account_id.as_bytes())?
            else {
                return Ok(false);
            };
            if calendar_delta_sync_marker_read(txn, store, &account_key)?.is_some() {
                return Ok(false);
            }
            let end = prefix_successor(&account_key).unwrap_or_else(|| vec![u8::MAX; 480]);
            let snapshots = store.range(
                txn,
                "calendar_range_cache_by_account_saved",
                &account_key,
                &end,
                CALENDAR_RANGE_CACHE_LIMIT,
            )?;
            let mut matching = Vec::new();
            for (_, range_key) in snapshots {
                let Some(encoded) = store.get(txn, "calendar_range_cache", &range_key)? else {
                    continue;
                };
                let snapshot: CalendarRangeCacheRecord = decode_record(encoded)?;
                let overlaps = matches!(
                    (
                        DateTime::parse_from_rfc3339(&snapshot.starts_at),
                        DateTime::parse_from_rfc3339(&snapshot.ends_at)
                    ),
                    (Ok(start), Ok(end)) if start < requested_end && end > requested_start
                );
                if overlaps {
                    matching.push(snapshot);
                }
            }
            matching.sort_by_key(|snapshot| std::cmp::Reverse(snapshot.saved_at));
            matching.truncate(CALENDAR_RANGE_READ_LIMIT);
            let mut intervals = Vec::with_capacity(matching.len());
            let mut newest_saved_at = 0_i64;
            for snapshot in matching {
                newest_saved_at = newest_saved_at.max(snapshot.saved_at);
                if let (Ok(start), Ok(end)) = (
                    DateTime::parse_from_rfc3339(&snapshot.starts_at),
                    DateTime::parse_from_rfc3339(&snapshot.ends_at),
                ) {
                    intervals.push((start, end));
                }
            }
            let covered = interval_coverage(&mut intervals, requested_start, requested_end);
            let pending = calendar_delta_sync_marker_read(txn, store, &account_key)?.is_some()
                || calendar_range_stage_marker_read(txn, store, &account_key)?.is_some();
            Ok(!pending
                && covered
                && newest_saved_at >= Utc::now().timestamp_millis().saturating_sub(5 * 60 * 1000))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_calendar_range(
        &self,
        starts_at: String,
        ends_at: String,
        range: CalendarRange,
    ) -> Result<(), AppError> {
        let _change_batch = self.begin_change_batch();
        let (_, account_key) = self.current_calendar_account().await?;
        let primary_key = calendar_range_key(&account_key, &starts_at, &ends_at);

        if let Some(marker) = self.calendar_range_stage_marker(&account_key).await? {
            match marker.phase.as_str() {
                "cleanup" => {
                    self.cleanup_calendar_range_refs(
                        account_key.clone(),
                        marker.cleanup_refs.clone(),
                    )
                    .await?;
                }
                _ => {
                    let staged_ref =
                        calendar_range_generation_ref(&marker.primary_key, &marker.generation);
                    self.cleanup_calendar_range_refs(account_key.clone(), vec![staged_ref])
                        .await?;
                }
            }
            let marker_key = calendar_range_stage_marker_key(&account_key);
            self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                store.delete(txn, "calendar_delta_state", &marker_key)?;
                Ok(((), true))
            })
            .await?;
        }

        let generation = uuid::Uuid::new_v4().to_string();
        let stage_marker = CalendarRangeStageMarkerRecord {
            primary_key: primary_key.clone(),
            generation: generation.clone(),
            phase: "building".to_owned(),
            cleanup_refs: Vec::new(),
        };
        let marker_key = calendar_range_stage_marker_key(&account_key);
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            store.put(
                txn,
                "calendar_delta_state",
                &marker_key,
                &encode_record(&stage_marker)?,
            )?;
            Ok(((), true))
        })
        .await?;

        let stage_ref = calendar_range_generation_ref(&primary_key, &generation);
        let saved_at = Utc::now().timestamp_millis();
        let mut unique_events = std::collections::BTreeMap::new();
        for event in range.events {
            unique_events.insert(event.id.clone(), event);
        }
        let events = unique_events.into_values().collect::<Vec<_>>();
        self.write_calendar_range_items_bounded(
            account_key.clone(),
            stage_ref.clone(),
            events.clone(),
            saved_at,
        )
        .await?;

        let starts_for_write = starts_at.clone();
        let ends_for_write = ends_at.clone();
        let truncated = range.truncated;
        let event_count = events.len();
        let marker_key = calendar_range_stage_marker_key(&account_key);
        let generation_for_publish = generation.clone();
        let generation_for_marker = generation.clone();
        let account_key_for_publish = account_key.clone();
        let cleanup_refs = self
            .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let mut cleanup_refs = Vec::new();
                if let Some(previous) = store
                    .get_for_update(txn, "calendar_range_cache", &primary_key)?
                    .map(decode_record::<CalendarRangeCacheRecord>)
                    .transpose()?
                {
                    let old_order = calendar_range_order_key(
                        &account_key_for_publish,
                        previous.saved_at,
                        &primary_key,
                    );
                    store.delete(txn, "calendar_range_cache_by_account_saved", &old_order)?;
                    let previous_ref =
                        calendar_range_manifest_read_write(txn, store, &primary_key)?
                            .map(|manifest| {
                                calendar_range_generation_ref(&primary_key, &manifest.generation)
                            })
                            .unwrap_or_else(|| primary_key.clone());
                    cleanup_refs.push(previous_ref);
                }

                let header = CalendarRangeCacheRecord {
                    starts_at: starts_for_write.clone(),
                    ends_at: ends_for_write.clone(),
                    range: CalendarRange {
                        events: Vec::new(),
                        truncated,
                    },
                    saved_at,
                };
                store.put(
                    txn,
                    "calendar_range_cache",
                    &primary_key,
                    &encode_record(&header)?,
                )?;
                let manifest = CalendarRangeCacheManifestRecord {
                    generation: generation_for_publish.clone(),
                    event_count,
                    saved_at,
                };
                store.put(
                    txn,
                    "calendar_range_cache",
                    &calendar_range_manifest_key(&primary_key),
                    &encode_record(&manifest)?,
                )?;
                let order_key =
                    calendar_range_order_key(&account_key_for_publish, saved_at, &primary_key);
                store.put(
                    txn,
                    "calendar_range_cache_by_account_saved",
                    &order_key,
                    &primary_key,
                )?;

                let Some(end) = prefix_successor(&account_key_for_publish) else {
                    return Ok((cleanup_refs, true));
                };
                let caches = store.range_for_update(
                    txn,
                    "calendar_range_cache_by_account_saved",
                    &account_key_for_publish,
                    &end,
                    CALENDAR_RANGE_CACHE_LIMIT + 1,
                )?;
                if let Some((old_index, old_primary)) = caches.get(CALENDAR_RANGE_CACHE_LIMIT) {
                    let old_primary = old_primary.clone();
                    let old_snapshot = store
                        .get_for_update(txn, "calendar_range_cache", &old_primary)?
                        .map(decode_record::<CalendarRangeCacheRecord>)
                        .transpose()?;
                    store.delete(txn, "calendar_range_cache_by_account_saved", old_index)?;
                    store.delete(txn, "calendar_range_cache", &old_primary)?;
                    let old_manifest =
                        calendar_range_manifest_read_write(txn, store, &old_primary)?;
                    store.delete(
                        txn,
                        "calendar_range_cache",
                        &calendar_range_manifest_key(&old_primary),
                    )?;
                    if let Some(manifest) = old_manifest {
                        cleanup_refs.push(calendar_range_generation_ref(
                            &old_primary,
                            &manifest.generation,
                        ));
                    } else if old_snapshot.is_some() {
                        cleanup_refs.push(old_primary);
                    }
                }

                store.put(
                    txn,
                    "calendar_delta_state",
                    &marker_key,
                    &encode_record(&CalendarRangeStageMarkerRecord {
                        primary_key: primary_key.clone(),
                        generation: generation_for_marker.clone(),
                        phase: "cleanup".to_owned(),
                        cleanup_refs: cleanup_refs.clone(),
                    })?,
                )?;
                Ok((cleanup_refs, true))
            })
            .await?;

        self.cleanup_calendar_range_refs(account_key.clone(), cleanup_refs)
            .await?;
        let marker_key = calendar_range_stage_marker_key(&account_key);
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            store.delete(txn, "calendar_delta_state", &marker_key)?;
            Ok(((), true))
        })
        .await?;
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn delta_calendar_range(
        &self,
        starts_at: String,
        ends_at: String,
    ) -> Result<Option<CalendarRange>, AppError> {
        let requested_start = parse_calendar_time(&starts_at, "calendar_delta")?;
        let requested_end = parse_calendar_time(&ends_at, "calendar_delta")?;
        if requested_start >= requested_end {
            return Ok(None);
        }
        let end_text = canonical_utc(&ends_at).unwrap_or(ends_at);
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?
                .filter(|id| !id.trim().is_empty())
            else {
                return Ok(None);
            };
            let Some(account_key) =
                identity_key_in_read(txn, store, "calendar_account", account_id.as_bytes())?
            else {
                return Ok(None);
            };
            if calendar_delta_sync_marker_read(txn, store, &account_key)?.is_some() {
                return Ok(None);
            }
            let Some(encoded_state) = store.get(txn, "calendar_delta_state", &account_key)? else {
                return Ok(None);
            };
            let state: CalendarDeltaStateRecord = decode_record(encoded_state)?;
            let (Ok(window_start), Ok(window_end)) = (
                DateTime::parse_from_rfc3339(&state.window_start),
                DateTime::parse_from_rfc3339(&state.window_end),
            ) else {
                return Ok(None);
            };
            if window_start > requested_start || window_end < requested_end {
                return Ok(None);
            }

            let mut upper = account_key.clone();
            push_string_component(&mut upper, &end_text);
            let mut events = Vec::new();
            let mut after: Option<Vec<u8>> = None;
            loop {
                let rows = match after.as_deref() {
                    Some(cursor) => store.range_after(
                        txn,
                        "calendar_delta_events_by_account_start",
                        cursor,
                        &upper,
                        CALENDAR_SCAN_PAGE_SIZE,
                    )?,
                    None => store.range(
                        txn,
                        "calendar_delta_events_by_account_start",
                        &account_key,
                        &upper,
                        CALENDAR_SCAN_PAGE_SIZE,
                    )?,
                };
                if rows.is_empty() {
                    break;
                }
                let count = rows.len();
                for (index_key, primary_key) in rows {
                    after = Some(index_key);
                    let Some(encoded) = store.get(txn, "calendar_delta_events", &primary_key)?
                    else {
                        continue;
                    };
                    let record: CalendarDeltaEventRecord = decode_record(encoded)?;
                    let overlaps = matches!(
                        DateTime::parse_from_rfc3339(&record.ends_at),
                        Ok(end) if end > requested_start
                    );
                    if !overlaps {
                        continue;
                    }
                    let mut event = record.event;
                    if calendar_event_title_needs_fallback(&event.title)
                        && !is_private_event(&event)
                        && let Some(title) =
                            cached_calendar_title(txn, store, &account_key, &event.id)?
                    {
                        event.title = title;
                    }
                    events.push(event);
                }
                if count < CALENDAR_SCAN_PAGE_SIZE {
                    break;
                }
            }
            events.sort_by(|left, right| {
                left.starts_at
                    .cmp(&right.starts_at)
                    .then_with(|| left.id.cmp(&right.id))
            });
            Ok(Some(CalendarRange {
                events,
                truncated: false,
            }))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn calendar_delta_state(
        &self,
    ) -> Result<Option<(String, String, String)>, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?
                .filter(|id| !id.trim().is_empty())
            else {
                return Ok(None);
            };
            let Some(account_key) =
                identity_key_in_read(txn, store, "calendar_account", account_id.as_bytes())?
            else {
                return Ok(None);
            };
            let marker = calendar_delta_sync_marker_read(txn, store, &account_key)?;
            if let Some(marker) = marker.filter(|marker| marker.replace_existing) {
                let previous = store
                    .get(txn, "calendar_delta_state", &account_key)?
                    .map(decode_record::<CalendarDeltaStateRecord>)
                    .transpose()?;
                let window_start = if marker.window_start.is_empty() {
                    previous
                        .as_ref()
                        .map(|state| state.window_start.clone())
                        .unwrap_or_default()
                } else {
                    marker.window_start
                };
                let window_end = if marker.window_end.is_empty() {
                    previous
                        .as_ref()
                        .map(|state| state.window_end.clone())
                        .unwrap_or_default()
                } else {
                    marker.window_end
                };
                if window_start.is_empty() || window_end.is_empty() {
                    return Ok(None);
                }
                return Ok(Some((window_start, window_end, String::new())));
            }
            let Some(encoded) = store.get(txn, "calendar_delta_state", &account_key)? else {
                return Ok(None);
            };
            let state: CalendarDeltaStateRecord = decode_record(encoded)?;
            Ok(Some((
                state.window_start,
                state.window_end,
                state.delta_link,
            )))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn reset_calendar_delta_store(&self) -> Result<(), AppError> {
        self.write_named(|txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?
                .filter(|id| !id.trim().is_empty())
            else {
                return Ok(((), false));
            };
            let Some(account_key) = identity_key_in_write(
                txn,
                store,
                "calendar_account",
                account_id.as_bytes(),
                false,
            )?
            else {
                return Ok(((), false));
            };
            let previous = store
                .get_for_update(txn, "calendar_delta_state", &account_key)?
                .map(decode_record::<CalendarDeltaStateRecord>)
                .transpose()?;
            let marker = CalendarDeltaSyncMarkerRecord {
                window_start: previous
                    .as_ref()
                    .map(|state| state.window_start.clone())
                    .unwrap_or_default(),
                window_end: previous
                    .as_ref()
                    .map(|state| state.window_end.clone())
                    .unwrap_or_default(),
                replace_existing: true,
            };
            store.put(
                txn,
                "calendar_delta_state",
                &calendar_delta_sync_marker_key(&account_key),
                &encode_record(&marker)?,
            )?;
            // The old snapshot remains intact until a replacement seed has
            // been fetched and applied in bounded chunks.
            Ok(((), true))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn apply_calendar_delta(
        &self,
        window_start: String,
        window_end: String,
        upserts: Vec<CalendarEvent>,
        removed_ids: Vec<String>,
        delta_link: Option<String>,
        replace_existing: bool,
    ) -> Result<CalendarRange, AppError> {
        let window_start_utc = canonical_utc(&window_start).unwrap_or(window_start.clone());
        let window_end_utc = canonical_utc(&window_end).unwrap_or(window_end.clone());
        let now_ms = Utc::now().timestamp_millis();
        let link = delta_link
            .filter(|link| !link.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "calendar_delta_cursor_missing",
                    "O Microsoft Graph não retornou o cursor final da agenda.",
                )
            })?;
        let _change_batch = self.begin_change_batch();
        let (account_id, account_key) = self.current_calendar_account().await?;
        let marker = CalendarDeltaSyncMarkerRecord {
            window_start: window_start_utc.clone(),
            window_end: window_end_utc.clone(),
            replace_existing,
        };
        let marker_key = calendar_delta_sync_marker_key(&account_key);
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            store.put(
                txn,
                "calendar_delta_state",
                &marker_key,
                &encode_record(&marker)?,
            )?;
            Ok(((), true))
        })
        .await?;

        if replace_existing {
            self.clear_calendar_delta_events_bounded(account_key.clone())
                .await?;
        } else {
            self.remove_calendar_delta_ids_bounded(
                account_id.clone(),
                account_key.clone(),
                removed_ids,
            )
            .await?;
        }
        self.upsert_calendar_delta_events_bounded(account_id.clone(), account_key.clone(), upserts)
            .await?;
        self.prune_calendar_delta_events_bounded(account_key.clone(), window_start_utc.clone())
            .await?;

        let final_window_start = window_start_utc.clone();
        let final_window_end = window_end_utc.clone();
        let account_key_for_range = account_key.clone();
        let range = self
            .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                collect_calendar_delta_range(
                    txn,
                    store,
                    &account_key_for_range,
                    &window_start_utc,
                    &window_end_utc,
                )
            })
            .await?;

        self.save_calendar_range(window_start, window_end, range.clone())
            .await?;

        let final_delta_link = link;
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            store.put(
                txn,
                "calendar_delta_state",
                &account_key,
                &encode_record(&CalendarDeltaStateRecord {
                    window_start: final_window_start.clone(),
                    window_end: final_window_end.clone(),
                    delta_link: final_delta_link.clone(),
                    last_synced_at: now_ms,
                })?,
            )?;
            store.delete(
                txn,
                "calendar_delta_state",
                &calendar_delta_sync_marker_key(&account_key),
            )?;
            Ok(((), true))
        })
        .await?;
        Ok(range)
    }

    async fn current_calendar_account(&self) -> Result<(String, Vec<u8>), AppError> {
        let (account_id, existing_key) = self
            .read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
                let account_id = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?
                    .filter(|id| !id.trim().is_empty())
                    .ok_or_else(|| {
                        calendar_rejected(
                            "calendar_account_identity_missing",
                            "A conta Microsoft ainda não foi confirmada para sincronizar a agenda.",
                        )
                    })?;
                let account_key =
                    identity_key_in_read(txn, store, "calendar_account", account_id.as_bytes())?;
                Ok((account_id, account_key))
            })
            .await?;
        if let Some(account_key) = existing_key {
            return Ok((account_id, account_key));
        }
        let account_id_for_write = account_id.clone();
        let account_key = self
            .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let key = identity_key_in_write(
                    txn,
                    store,
                    "calendar_account",
                    account_id_for_write.as_bytes(),
                    true,
                )?
                .ok_or_else(|| {
                    calendar_rejected(
                        "calendar_account_identity_missing",
                        "Não foi possível criar a identidade local da conta de agenda.",
                    )
                })?;
                Ok((key, true))
            })
            .await?;
        Ok((account_id, account_key))
    }

    async fn clear_calendar_delta_events_bounded(
        &self,
        account_key: Vec<u8>,
    ) -> Result<(), AppError> {
        loop {
            let key = account_key.clone();
            let removed = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    let rows = store.range_for_update(
                        txn,
                        "calendar_delta_events_by_account_start",
                        &key,
                        &prefix_successor(&key).unwrap_or_else(|| vec![u8::MAX; 480]),
                        CALENDAR_DELETE_EVENT_CHUNK,
                    )?;
                    let mut removed = 0;
                    for (_, primary_key) in rows {
                        if delete_calendar_delta_event(txn, store, &key, &primary_key)? {
                            removed += 1;
                        }
                    }
                    Ok((removed, removed > 0))
                })
                .await?;
            if removed == 0 {
                return Ok(());
            }
        }
    }

    async fn remove_calendar_delta_ids_bounded(
        &self,
        account_id: String,
        account_key: Vec<u8>,
        removed_ids: Vec<String>,
    ) -> Result<(), AppError> {
        for ids in removed_ids.chunks(CALENDAR_DELETE_EVENT_CHUNK) {
            let ids = ids.to_vec();
            let account_id = account_id.clone();
            let account_key = account_key.clone();
            self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let mut changed = false;
                for event_id in &ids {
                    let identity = calendar_event_identity(&account_id, event_id);
                    if let Some(primary_key) =
                        identity_key_in_write(txn, store, "calendar_delta_event", &identity, false)?
                    {
                        changed |=
                            delete_calendar_delta_event(txn, store, &account_key, &primary_key)?;
                    }
                }
                Ok(((), changed))
            })
            .await?;
        }
        Ok(())
    }

    async fn upsert_calendar_delta_events_bounded(
        &self,
        account_id: String,
        account_key: Vec<u8>,
        events: Vec<CalendarEvent>,
    ) -> Result<(), AppError> {
        let mut pending = events
            .chunks(CALENDAR_WRITE_EVENT_CHUNK)
            .map(|chunk| chunk.to_vec())
            .collect::<std::collections::VecDeque<_>>();
        while let Some(batch) = pending.pop_front() {
            let write_account_id = account_id.clone();
            let write_account_key = account_key.clone();
            let batch_len = batch.len();
            let batch_for_write = batch.clone();
            let result = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    for mut event in batch_for_write.iter().cloned() {
                        if calendar_event_title_needs_fallback(&event.title)
                            && !is_private_event(&event)
                            && let Some(title) = previous_public_title(
                                txn,
                                store,
                                &write_account_id,
                                &write_account_key,
                                &event.id,
                            )?
                        {
                            event.title = title;
                        }
                        let starts_at =
                            canonical_utc(&event.starts_at).unwrap_or(event.starts_at.clone());
                        let ends_at =
                            canonical_utc(&event.ends_at).unwrap_or(event.ends_at.clone());
                        let identity = calendar_event_identity(&write_account_id, &event.id);
                        let primary_key = identity_key_in_write(
                            txn,
                            store,
                            "calendar_delta_event",
                            &identity,
                            true,
                        )?
                        .ok_or_else(|| {
                            calendar_rejected(
                                "calendar_event_identity_missing",
                                "Não foi possível criar a identidade local do evento de agenda.",
                            )
                        })?;
                        if let Some(old) = store
                            .get_for_update(txn, "calendar_delta_events", &primary_key)?
                            .map(decode_record::<CalendarDeltaEventRecord>)
                            .transpose()?
                        {
                            remove_delta_indexes(
                                txn,
                                store,
                                &write_account_key,
                                &primary_key,
                                &old,
                            )?;
                        }
                        let record = CalendarDeltaEventRecord {
                            event_id: event.id.clone(),
                            starts_at,
                            ends_at,
                            cancelled: event.cancelled,
                            event,
                        };
                        store.put(
                            txn,
                            "calendar_delta_events",
                            &primary_key,
                            &encode_record(&record)?,
                        )?;
                        put_delta_indexes(txn, store, &write_account_key, &primary_key, &record)?;
                    }
                    Ok(((), !batch_for_write.is_empty()))
                })
                .await;
            match result {
                Ok(()) => {}
                Err(error) if error.code == "local_store_write_too_large" && batch_len > 1 => {
                    let right = batch[batch.len() / 2..].to_vec();
                    let left = batch[..batch.len() / 2].to_vec();
                    pending.push_front(right);
                    pending.push_front(left);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    async fn prune_calendar_delta_events_bounded(
        &self,
        account_key: Vec<u8>,
        window_start: String,
    ) -> Result<(), AppError> {
        let prune_before_utc =
            (Utc::now() - chrono::Duration::days(30)).to_rfc3339_opts(SecondsFormat::Millis, true);
        let prune_before = if prune_before_utc < window_start {
            prune_before_utc
        } else {
            window_start
        };
        let mut end = account_key.clone();
        push_string_component(&mut end, &prune_before);
        loop {
            let key = account_key.clone();
            let upper = end.clone();
            let removed = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    let rows = store.range_for_update(
                        txn,
                        "calendar_delta_events_by_account_end",
                        &key,
                        &upper,
                        CALENDAR_DELETE_EVENT_CHUNK,
                    )?;
                    let mut removed = 0;
                    for (_, primary_key) in rows {
                        if delete_calendar_delta_event(txn, store, &key, &primary_key)? {
                            removed += 1;
                        }
                    }
                    Ok((removed, removed > 0))
                })
                .await?;
            if removed == 0 {
                break;
            }
        }
        Ok(())
    }

    async fn calendar_range_stage_marker(
        &self,
        account_key: &[u8],
    ) -> Result<Option<CalendarRangeStageMarkerRecord>, AppError> {
        let marker_key = calendar_range_stage_marker_key(account_key);
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            store
                .get(txn, "calendar_delta_state", &marker_key)?
                .map(decode_record::<CalendarRangeStageMarkerRecord>)
                .transpose()
        })
        .await
    }

    async fn write_calendar_range_items_bounded(
        &self,
        account_key: Vec<u8>,
        range_ref: Vec<u8>,
        events: Vec<CalendarEvent>,
        saved_at: i64,
    ) -> Result<(), AppError> {
        let mut pending = events
            .chunks(CALENDAR_WRITE_EVENT_CHUNK)
            .map(|chunk| chunk.to_vec())
            .collect::<std::collections::VecDeque<_>>();
        while let Some(batch) = pending.pop_front() {
            let account_key = account_key.clone();
            let range_ref = range_ref.clone();
            let batch_len = batch.len();
            let batch_for_write = batch.clone();
            let result = self
                .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                    for event in batch_for_write.iter().cloned() {
                        let event_key = identity_key_in_write(
                            txn,
                            store,
                            "calendar_search_event",
                            event.id.as_bytes(),
                            true,
                        )?
                        .ok_or_else(|| {
                            calendar_rejected(
                                "calendar_event_identity_missing",
                                "Não foi possível criar a identidade local do evento de agenda.",
                            )
                        })?;
                        let item_key = calendar_range_item_key(&range_ref, &event_key);
                        store.put(
                            txn,
                            "calendar_range_cache",
                            &item_key,
                            &encode_record(&CalendarRangeCacheItemRecord {
                                event: event.clone(),
                            })?,
                        )?;

                        let entry_key = calendar_search_entry_key(&range_ref, &event_key);
                        if let Some(previous) = store
                            .get_for_update(txn, "calendar_search_entries", &entry_key)?
                            .map(decode_record::<CalendarSearchEntryRecord>)
                            .transpose()?
                        {
                            search_entry_indexes(
                                txn,
                                store,
                                &account_key,
                                &entry_key,
                                &previous,
                                false,
                            )?;
                        }
                        let normalized_text = normalized_calendar_text(&event);
                        let entry = CalendarSearchEntryRecord {
                            grams: calendar_index_grams(&normalized_text),
                            normalized_text,
                            event,
                            saved_at,
                            range_key: range_ref.clone(),
                        };
                        store.put(
                            txn,
                            "calendar_search_entries",
                            &entry_key,
                            &encode_record(&entry)?,
                        )?;
                        search_entry_indexes(txn, store, &account_key, &entry_key, &entry, true)?;
                    }
                    Ok(((), !batch_for_write.is_empty()))
                })
                .await;
            match result {
                Ok(()) => {}
                Err(error) if error.code == "local_store_write_too_large" && batch_len > 1 => {
                    let right = batch[batch.len() / 2..].to_vec();
                    let left = batch[..batch.len() / 2].to_vec();
                    pending.push_front(right);
                    pending.push_front(left);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    async fn cleanup_calendar_range_refs(
        &self,
        account_key: Vec<u8>,
        refs: Vec<Vec<u8>>,
    ) -> Result<(), AppError> {
        let mut seen = HashSet::new();
        for range_ref in refs
            .into_iter()
            .filter(|range_ref| seen.insert(range_ref.clone()))
        {
            let Some(end) = prefix_successor(&range_ref) else {
                continue;
            };
            let mut after: Option<Vec<u8>> = None;
            loop {
                let account_key = account_key.clone();
                let prefix = range_ref.clone();
                let upper = end.clone();
                let cursor = after.clone();
                let (removed, last_key) = self
                    .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                        let rows = match cursor.as_deref() {
                            Some(cursor) => store.range_after_for_update(
                                txn,
                                "calendar_search_entries",
                                cursor,
                                &upper,
                                CALENDAR_DELETE_EVENT_CHUNK,
                            )?,
                            None => store.range_for_update(
                                txn,
                                "calendar_search_entries",
                                &prefix,
                                &upper,
                                CALENDAR_DELETE_EVENT_CHUNK,
                            )?,
                        };
                        let mut removed = 0;
                        let last_key = rows.last().map(|(key, _)| key.clone());
                        for (entry_key, encoded) in rows {
                            let entry: CalendarSearchEntryRecord = decode_record(&encoded)?;
                            if entry.range_key == prefix {
                                search_entry_indexes(
                                    txn,
                                    store,
                                    &account_key,
                                    &entry_key,
                                    &entry,
                                    false,
                                )?;
                                store.delete(txn, "calendar_search_entries", &entry_key)?;
                                removed += 1;
                            }
                        }
                        Ok(((removed, last_key), removed > 0))
                    })
                    .await?;
                let Some(last_key) = last_key else {
                    break;
                };
                after = Some(last_key);
                let _ = removed;
            }

            if calendar_range_ref_generation(&range_ref).is_some() {
                loop {
                    let prefix = range_ref.clone();
                    let removed = self
                        .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                            let Some(end) = prefix_successor(&prefix) else {
                                return Ok((0, false));
                            };
                            let rows = store.range_for_update(
                                txn,
                                "calendar_range_cache",
                                &prefix,
                                &end,
                                CALENDAR_DELETE_EVENT_CHUNK,
                            )?;
                            let mut removed = 0;
                            for (key, _) in rows {
                                store.delete(txn, "calendar_range_cache", &key)?;
                                removed += 1;
                            }
                            Ok((removed, removed > 0))
                        })
                        .await?;
                    if removed == 0 {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn search_global_cached_calendar(
        &self,
        query: String,
        limit: usize,
    ) -> Result<Vec<GlobalSearchCalendarResult>, AppError> {
        let query = query.trim().to_owned();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            return Err(AppError::new(
                "search_query_invalid",
                "A pesquisa está vazia ou contém caracteres inválidos.",
            ));
        }
        let normalized_query = normalize_calendar_search(&query);
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)? else {
                return Ok(Vec::new());
            };
            let Some(account_key) =
                identity_key_in_read(txn, store, "calendar_account", account_id.as_bytes())?
            else {
                return Ok(Vec::new());
            };
            if calendar_range_stage_marker_read(txn, store, &account_key)?.is_some() {
                return Ok(Vec::new());
            }
            let grams = search_grams(&normalized_query);
            let mut best_gram: Option<(String, u64)> = None;
            for gram in grams {
                let key = calendar_gram_count_key(&account_key, &gram);
                let count = store
                    .get(txn, "metadata", &key)?
                    .map(decode_record::<u64>)
                    .transpose()?
                    .unwrap_or_default();
                if count > 0
                    && best_gram
                        .as_ref()
                        .is_none_or(|(_, current)| count < *current)
                {
                    best_gram = Some((gram, count));
                }
            }
            let mut seen_entries = HashSet::new();
            let mut seen_results = HashSet::new();
            let mut results = Vec::new();
            if let Some((gram, _)) = best_gram {
                let prefix = calendar_posting_prefix(&account_key, &gram);
                if let Some(end) = prefix_successor(&prefix) {
                    let mut after: Option<Vec<u8>> = None;
                    loop {
                        let rows = match after.as_deref() {
                            Some(cursor) => store.range_after(
                                txn,
                                "calendar_search_postings",
                                cursor,
                                &end,
                                CALENDAR_SCAN_PAGE_SIZE,
                            )?,
                            None => store.range(
                                txn,
                                "calendar_search_postings",
                                &prefix,
                                &end,
                                CALENDAR_SCAN_PAGE_SIZE,
                            )?,
                        };
                        if rows.is_empty() {
                            break;
                        }
                        let count = rows.len();
                        for (posting_key, entry_key) in rows {
                            after = Some(posting_key);
                            if !seen_entries.insert(entry_key.clone()) {
                                continue;
                            }
                            let Some(encoded) =
                                store.get(txn, "calendar_search_entries", &entry_key)?
                            else {
                                continue;
                            };
                            let entry: CalendarSearchEntryRecord = decode_record(encoded)?;
                            if !calendar_search_entry_is_active_read(txn, store, &entry)?
                                || !entry.normalized_text.contains(&normalized_query)
                            {
                                continue;
                            }
                            append_calendar_search_result(
                                &mut results,
                                &mut seen_results,
                                entry.event,
                            );
                        }
                        if count < CALENDAR_SCAN_PAGE_SIZE {
                            break;
                        }
                    }
                }
            }

            // Entries with a capped trigram set are scanned directly so
            // long descriptions remain searchable without an unbounded write.
            let mut after: Option<Vec<u8>> = None;
            loop {
                let rows = match after.as_deref() {
                    Some(cursor) => store.range_after(
                        txn,
                        "calendar_search_entries",
                        cursor,
                        &[u8::MAX; 480],
                        CALENDAR_SCAN_PAGE_SIZE,
                    )?,
                    None => store.range(
                        txn,
                        "calendar_search_entries",
                        &[],
                        &[u8::MAX; 480],
                        CALENDAR_SCAN_PAGE_SIZE,
                    )?,
                };
                if rows.is_empty() {
                    break;
                }
                let count = rows.len();
                for (entry_key, encoded) in rows {
                    after = Some(entry_key.clone());
                    if !seen_entries.insert(entry_key) {
                        continue;
                    }
                    let entry: CalendarSearchEntryRecord = decode_record(&encoded)?;
                    if !entry.range_key.starts_with(&account_key)
                        || !entry
                            .grams
                            .iter()
                            .any(|gram| gram == CALENDAR_SEARCH_GRAMS_TRUNCATED)
                        || !calendar_search_entry_is_active_read(txn, store, &entry)?
                        || !entry.normalized_text.contains(&normalized_query)
                    {
                        continue;
                    }
                    append_calendar_search_result(&mut results, &mut seen_results, entry.event);
                }
                if count < CALENDAR_SCAN_PAGE_SIZE {
                    break;
                }
            }
            results.sort_by(|left, right| {
                right
                    .starts_at
                    .cmp(&left.starts_at)
                    .then_with(|| left.id.cmp(&right.id))
            });
            results.truncate(limit.clamp(1, 50));
            Ok(results)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn next_upcoming_reminder_ms(
        &self,
        now_ms: i64,
    ) -> Result<Option<(CalendarEvent, i64)>, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(account_id) = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?
                .filter(|id| !id.trim().is_empty())
            else {
                return Ok(None);
            };
            let Some(account_key) =
                identity_key_in_read(txn, store, "calendar_account", account_id.as_bytes())?
            else {
                return Ok(None);
            };
            if calendar_delta_sync_marker_read(txn, store, &account_key)?.is_some() {
                return Ok(None);
            }
            let min_start =
                DateTime::<Utc>::from_timestamp_millis(now_ms.saturating_sub(86_400_000))
                    .unwrap_or_else(Utc::now)
                    .to_rfc3339_opts(SecondsFormat::Millis, true);
            let mut start = account_key.clone();
            push_string_component(&mut start, &min_start);
            let Some(end) = prefix_successor(&account_key) else {
                return Ok(None);
            };
            let mut best: Option<(CalendarEvent, i64)> = None;
            let mut after: Option<Vec<u8>> = None;
            loop {
                let rows = match after.as_deref() {
                    Some(cursor) => store.range_after(
                        txn,
                        "calendar_delta_events_by_account_start",
                        cursor,
                        &end,
                        CALENDAR_SCAN_PAGE_SIZE,
                    )?,
                    None => store.range(
                        txn,
                        "calendar_delta_events_by_account_start",
                        &start,
                        &end,
                        CALENDAR_SCAN_PAGE_SIZE,
                    )?,
                };
                if rows.is_empty() {
                    break;
                }
                let count = rows.len();
                for (index_key, primary_key) in rows {
                    after = Some(index_key);
                    let Some(encoded) = store.get(txn, "calendar_delta_events", &primary_key)?
                    else {
                        continue;
                    };
                    let record: CalendarDeltaEventRecord = decode_record(encoded)?;
                    if record.cancelled {
                        continue;
                    }
                    let event = record.event;
                    let Some(minutes) = event
                        .reminder_minutes_before_start
                        .filter(|minutes| *minutes >= 0)
                    else {
                        continue;
                    };
                    let Ok(starts_at) = DateTime::parse_from_rfc3339(&event.starts_at) else {
                        continue;
                    };
                    let trigger = starts_at
                        .timestamp_millis()
                        .saturating_sub(i64::from(minutes).saturating_mul(60_000));
                    if trigger >= now_ms
                        && best
                            .as_ref()
                            .is_none_or(|(_, previous)| trigger < *previous)
                    {
                        best = Some((event, trigger));
                    }
                }
                if count < CALENDAR_SCAN_PAGE_SIZE {
                    break;
                }
            }
            Ok(best)
        })
        .await
    }
}

fn calendar_database_has_rows(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
) -> Result<bool, StoreError> {
    for database in [
        "calendar_range_cache",
        "calendar_delta_events",
        "calendar_delta_state",
        "calendar_search_entries",
    ] {
        if !store
            .range(txn, database, &[], &[u8::MAX; 480], 1)?
            .is_empty()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn visit_calendar_rows(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    database: &'static str,
    start: &[u8],
    end: &[u8],
    mut visit: impl FnMut(&[u8], &[u8]) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let page_size = if database == "metadata" {
        CALENDAR_IMPORT_METADATA_VALIDATION_PAGE_SIZE
    } else {
        CALENDAR_IMPORT_VALIDATION_PAGE_SIZE
    };
    let mut after: Option<Vec<u8>> = None;
    loop {
        let page = if let Some(after) = after.as_deref() {
            store.range_after(txn, database, after, end, page_size)?
        } else {
            store.range(txn, database, start, end, page_size)?
        };
        if page.is_empty() {
            return Ok(());
        }
        for (key, value) in &page {
            visit(key, value)?;
        }
        after = page.last().map(|(key, _)| key.clone());
    }
}

fn parse_calendar_time(raw: &str, code: &str) -> Result<DateTime<chrono::FixedOffset>, AppError> {
    DateTime::parse_from_rfc3339(raw).map_err(|error| AppError::new(code, error.to_string()))
}

fn calendar_rejected(code: &str, message: impl Into<String>) -> StoreError {
    StoreError::Rejected {
        code: code.to_owned(),
        message: message.into(),
    }
}

fn canonical_utc(raw: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(raw).ok().map(|datetime| {
        datetime
            .with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Millis, true)
    })
}

fn interval_coverage(
    intervals: &mut [(DateTime<chrono::FixedOffset>, DateTime<chrono::FixedOffset>)],
    requested_start: DateTime<chrono::FixedOffset>,
    requested_end: DateTime<chrono::FixedOffset>,
) -> bool {
    intervals.sort_by_key(|(start, _)| *start);
    let mut covered_until = requested_start;
    for (start, end) in intervals.iter() {
        if *end <= covered_until {
            continue;
        }
        if *start > covered_until {
            break;
        }
        covered_until = *end;
        if covered_until >= requested_end {
            return true;
        }
    }
    false
}

fn calendar_account_event_identity(account_id: &str, event_id: &str) -> Vec<u8> {
    let mut identity = Vec::with_capacity(account_id.len() + event_id.len() + 4);
    push_string_component(&mut identity, account_id);
    push_string_component(&mut identity, event_id);
    identity
}

fn calendar_event_identity(account_id: &str, event_id: &str) -> Vec<u8> {
    calendar_account_event_identity(account_id, event_id)
}

fn calendar_range_key(account_key: &[u8], starts_at: &str, ends_at: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(account_key.len() + starts_at.len() + ends_at.len() + 4);
    key.extend_from_slice(account_key);
    push_string_component(&mut key, starts_at);
    push_string_component(&mut key, ends_at);
    key
}

const CALENDAR_RANGE_GENERATION_MARKER: &[u8] = b"\0calendar-range-generation-v1\0";

fn calendar_delta_sync_marker_key(account_key: &[u8]) -> Vec<u8> {
    let mut key = account_key.to_vec();
    key.extend_from_slice(b"\0calendar-delta-sync-v1");
    key
}

fn calendar_range_stage_marker_key(account_key: &[u8]) -> Vec<u8> {
    let mut key = account_key.to_vec();
    key.extend_from_slice(b"\0calendar-range-stage-v1");
    key
}

fn calendar_range_manifest_key(primary_key: &[u8]) -> Vec<u8> {
    let mut key = primary_key.to_vec();
    key.extend_from_slice(b"\0calendar-range-manifest-v1");
    key
}

fn calendar_range_generation_ref(primary_key: &[u8], generation: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(
        primary_key.len() + CALENDAR_RANGE_GENERATION_MARKER.len() + generation.len(),
    );
    key.extend_from_slice(primary_key);
    key.extend_from_slice(CALENDAR_RANGE_GENERATION_MARKER);
    key.extend_from_slice(generation.as_bytes());
    key
}

fn calendar_range_ref_generation(range_ref: &[u8]) -> Option<String> {
    let index = range_ref
        .windows(CALENDAR_RANGE_GENERATION_MARKER.len())
        .rposition(|window| window == CALENDAR_RANGE_GENERATION_MARKER)?;
    let generation =
        std::str::from_utf8(range_ref.get(index + CALENDAR_RANGE_GENERATION_MARKER.len()..)?)
            .ok()?;
    uuid::Uuid::parse_str(generation).ok()?;
    Some(generation.to_owned())
}

fn calendar_range_ref_primary(range_ref: &[u8]) -> Option<&[u8]> {
    let index = range_ref
        .windows(CALENDAR_RANGE_GENERATION_MARKER.len())
        .rposition(|window| window == CALENDAR_RANGE_GENERATION_MARKER)?;
    calendar_range_ref_generation(range_ref).map(|_| &range_ref[..index])
}

fn calendar_range_item_key(range_ref: &[u8], event_key: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(range_ref.len() + event_key.len());
    key.extend_from_slice(range_ref);
    key.extend_from_slice(event_key);
    key
}

fn calendar_delta_sync_marker_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
) -> Result<Option<CalendarDeltaSyncMarkerRecord>, StoreError> {
    store
        .get(
            txn,
            "calendar_delta_state",
            &calendar_delta_sync_marker_key(account_key),
        )?
        .map(decode_record::<CalendarDeltaSyncMarkerRecord>)
        .transpose()
}

fn calendar_range_stage_marker_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
) -> Result<Option<CalendarRangeStageMarkerRecord>, StoreError> {
    store
        .get(
            txn,
            "calendar_delta_state",
            &calendar_range_stage_marker_key(account_key),
        )?
        .map(decode_record::<CalendarRangeStageMarkerRecord>)
        .transpose()
}

fn calendar_range_stage_marker_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
) -> Result<Option<CalendarRangeStageMarkerRecord>, StoreError> {
    store
        .get_for_update(
            txn,
            "calendar_delta_state",
            &calendar_range_stage_marker_key(account_key),
        )?
        .map(decode_record::<CalendarRangeStageMarkerRecord>)
        .transpose()
}

fn calendar_range_manifest_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    primary_key: &[u8],
) -> Result<Option<CalendarRangeCacheManifestRecord>, StoreError> {
    store
        .get(
            txn,
            "calendar_range_cache",
            &calendar_range_manifest_key(primary_key),
        )?
        .map(decode_record::<CalendarRangeCacheManifestRecord>)
        .transpose()
}

fn calendar_range_manifest_read_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    primary_key: &[u8],
) -> Result<Option<CalendarRangeCacheManifestRecord>, StoreError> {
    store
        .get_for_update(
            txn,
            "calendar_range_cache",
            &calendar_range_manifest_key(primary_key),
        )?
        .map(decode_record::<CalendarRangeCacheManifestRecord>)
        .transpose()
}

fn calendar_range_events_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    primary_key: &[u8],
    snapshot: &CalendarRangeCacheRecord,
) -> Result<Vec<CalendarEvent>, StoreError> {
    let Some(manifest) = calendar_range_manifest_read(txn, store, primary_key)? else {
        return Ok(snapshot.range.events.clone());
    };
    let prefix = calendar_range_generation_ref(primary_key, &manifest.generation);
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(Vec::new());
    };
    let mut events = Vec::with_capacity(manifest.event_count);
    let mut after: Option<Vec<u8>> = None;
    loop {
        let page = match after.as_deref() {
            Some(cursor) => store.range_after(
                txn,
                "calendar_range_cache",
                cursor,
                &end,
                CALENDAR_SCAN_PAGE_SIZE,
            )?,
            None => store.range(
                txn,
                "calendar_range_cache",
                &prefix,
                &end,
                CALENDAR_SCAN_PAGE_SIZE,
            )?,
        };
        if page.is_empty() {
            break;
        }
        let count = page.len();
        for (key, encoded) in page {
            after = Some(key);
            events.push(decode_record::<CalendarRangeCacheItemRecord>(&encoded)?.event);
        }
        if count < CALENDAR_SCAN_PAGE_SIZE {
            break;
        }
    }
    Ok(events)
}

fn collect_calendar_delta_range(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
    starts_at: &str,
    ends_at: &str,
) -> Result<CalendarRange, StoreError> {
    let requested_start = DateTime::parse_from_rfc3339(starts_at).map_err(|error| {
        calendar_rejected("calendar_delta", format!("Invalid range start: {error}"))
    })?;
    let requested_end = DateTime::parse_from_rfc3339(ends_at).map_err(|error| {
        calendar_rejected("calendar_delta", format!("Invalid range end: {error}"))
    })?;
    if requested_start >= requested_end {
        return Err(calendar_rejected(
            "calendar_delta",
            "The calendar range must start before it ends.",
        ));
    }
    let mut upper = account_key.to_vec();
    push_string_component(&mut upper, ends_at);
    let mut events = Vec::new();
    let mut after: Option<Vec<u8>> = None;
    loop {
        let rows = match after.as_deref() {
            Some(cursor) => store.range_after(
                txn,
                "calendar_delta_events_by_account_start",
                cursor,
                &upper,
                CALENDAR_SCAN_PAGE_SIZE,
            )?,
            None => store.range(
                txn,
                "calendar_delta_events_by_account_start",
                account_key,
                &upper,
                CALENDAR_SCAN_PAGE_SIZE,
            )?,
        };
        if rows.is_empty() {
            break;
        }
        let count = rows.len();
        for (index_key, primary_key) in rows {
            after = Some(index_key);
            let Some(encoded) = store.get(txn, "calendar_delta_events", &primary_key)? else {
                continue;
            };
            let record: CalendarDeltaEventRecord = decode_record(encoded)?;
            let overlaps = matches!(
                DateTime::parse_from_rfc3339(&record.ends_at),
                Ok(end) if end > requested_start
            );
            if !overlaps {
                continue;
            }
            let mut event = record.event;
            if calendar_event_title_needs_fallback(&event.title)
                && !is_private_event(&event)
                && let Some(title) = cached_calendar_title(txn, store, account_key, &event.id)?
            {
                event.title = title;
            }
            events.push(event);
        }
        if count < CALENDAR_SCAN_PAGE_SIZE {
            break;
        }
    }
    events.sort_by(|left, right| {
        left.starts_at
            .cmp(&right.starts_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(CalendarRange {
        events,
        truncated: false,
    })
}

fn calendar_search_entry_is_active_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    entry: &CalendarSearchEntryRecord,
) -> Result<bool, StoreError> {
    if let (Some(primary_key), Some(generation)) = (
        calendar_range_ref_primary(&entry.range_key),
        calendar_range_ref_generation(&entry.range_key),
    ) {
        let Some(header) = store.get(txn, "calendar_range_cache", primary_key)? else {
            return Ok(false);
        };
        let _header: CalendarRangeCacheRecord = decode_record(header)?;
        return Ok(calendar_range_manifest_read(txn, store, primary_key)?
            .is_some_and(|manifest| manifest.generation == generation));
    }
    let Some(header) = store.get(txn, "calendar_range_cache", &entry.range_key)? else {
        return Ok(false);
    };
    let _header: CalendarRangeCacheRecord = decode_record(header)?;
    Ok(calendar_range_manifest_read(txn, store, &entry.range_key)?.is_none())
}

fn calendar_search_entry_is_active_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    entry: &CalendarSearchEntryRecord,
) -> Result<bool, StoreError> {
    if let (Some(primary_key), Some(generation)) = (
        calendar_range_ref_primary(&entry.range_key),
        calendar_range_ref_generation(&entry.range_key),
    ) {
        let Some(header) = store.get_for_update(txn, "calendar_range_cache", primary_key)? else {
            return Ok(false);
        };
        let _header: CalendarRangeCacheRecord = decode_record(header)?;
        return Ok(calendar_range_manifest_read_write(txn, store, primary_key)?
            .is_some_and(|manifest| manifest.generation == generation));
    }
    let Some(header) = store.get_for_update(txn, "calendar_range_cache", &entry.range_key)? else {
        return Ok(false);
    };
    let _header: CalendarRangeCacheRecord = decode_record(header)?;
    Ok(calendar_range_manifest_read_write(txn, store, &entry.range_key)?.is_none())
}

fn append_calendar_search_result(
    results: &mut Vec<GlobalSearchCalendarResult>,
    seen: &mut HashSet<(String, String, String, String, Option<String>)>,
    event: CalendarEvent,
) {
    let identity = (
        event.id.clone(),
        event.title.clone(),
        event.starts_at.clone(),
        event.ends_at.clone(),
        event.location.clone(),
    );
    if seen.insert(identity) {
        results.push(GlobalSearchCalendarResult {
            id: event.id,
            title: event.title,
            starts_at: event.starts_at,
            ends_at: event.ends_at,
            location: event.location,
            all_day: event.all_day,
        });
    }
}

fn calendar_range_order_key(account_key: &[u8], saved_at: i64, range_key: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(account_key.len() + 8 + range_key.len());
    key.extend_from_slice(account_key);
    key.extend_from_slice(&descending_i64(saved_at));
    key.extend_from_slice(range_key);
    key
}

fn calendar_search_entry_key(range_key: &[u8], event_key: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(range_key.len() + event_key.len());
    key.extend_from_slice(range_key);
    key.extend_from_slice(event_key);
    key
}

fn calendar_search_event_order_key(
    account_key: &[u8],
    event_key: &[u8],
    saved_at: i64,
    entry_key: &[u8],
) -> Vec<u8> {
    let mut key = Vec::with_capacity(account_key.len() + event_key.len() + 8 + entry_key.len());
    key.extend_from_slice(account_key);
    key.extend_from_slice(event_key);
    key.extend_from_slice(&descending_i64(saved_at));
    key.extend_from_slice(entry_key);
    key
}

fn calendar_search_start_order_key(
    account_key: &[u8],
    event: &CalendarEvent,
    entry_key: &[u8],
) -> Vec<u8> {
    let timestamp = DateTime::parse_from_rfc3339(&event.starts_at)
        .map(|time| time.timestamp_millis())
        .unwrap_or_default();
    let mut key = Vec::with_capacity(account_key.len() + 8 + entry_key.len());
    key.extend_from_slice(account_key);
    key.extend_from_slice(&descending_i64(timestamp));
    key.extend_from_slice(entry_key);
    key
}

fn calendar_posting_prefix(account_key: &[u8], gram: &str) -> Vec<u8> {
    let mut prefix = account_key.to_vec();
    push_string_component(&mut prefix, gram);
    prefix
}

fn normalized_calendar_text(event: &CalendarEvent) -> String {
    format!(
        "{} {} {}",
        event.title,
        event.location.as_deref().unwrap_or_default(),
        event.description.as_deref().unwrap_or_default(),
    )
    .nfd()
    .filter(|character| !unicode_normalization::char::is_combining_mark(*character))
    .flat_map(char::to_lowercase)
    .collect()
}

fn normalize_calendar_search(value: &str) -> String {
    value
        .nfd()
        .filter(|character| !unicode_normalization::char::is_combining_mark(*character))
        .flat_map(char::to_lowercase)
        .collect()
}

fn search_grams(value: &str) -> Vec<String> {
    let characters = value.chars().collect::<Vec<_>>();
    let mut grams = HashSet::new();
    for width in 1..=3.min(characters.len()) {
        for start in 0..=characters.len() - width {
            grams.insert(characters[start..start + width].iter().collect());
        }
    }
    let mut grams = grams.into_iter().collect::<Vec<_>>();
    grams.sort_unstable();
    grams
}

const CALENDAR_SEARCH_GRAMS_TRUNCATED: &str = "\0calendar-index-truncated";

fn calendar_index_grams(value: &str) -> Vec<String> {
    let mut grams = search_grams(&value.chars().take(96).collect::<String>());
    let truncated = value.chars().count() > 96 || grams.len() > CALENDAR_SEARCH_INDEX_GRAM_LIMIT;
    grams.truncate(CALENDAR_SEARCH_INDEX_GRAM_LIMIT);
    if truncated {
        grams.push(CALENDAR_SEARCH_GRAMS_TRUNCATED.to_owned());
    }
    grams
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: impl Into<String>, description: Option<String>) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            title: "Migration calendar event".to_owned(),
            starts_at: "2026-12-11T10:00:00Z".to_owned(),
            ends_at: "2026-12-11T10:30:00Z".to_owned(),
            all_day: false,
            cancelled: false,
            is_organizer: false,
            organizer_name: None,
            is_recurring: false,
            show_as: "busy".to_owned(),
            categories: Vec::new(),
            sensitivity: "normal".to_owned(),
            series_master_id: None,
            description,
            thread_id: None,
            location: None,
            is_online_meeting: false,
            join_url: None,
            reminder_minutes_before_start: None,
            response: None,
        }
    }

    #[tokio::test]
    async fn replacement_seed_chunks_large_writes_and_hides_partial_state_until_published() {
        let path = std::env::temp_dir().join(format!(
            "superior-rocks-calendar-chunks-{}.rocksdb",
            uuid::Uuid::new_v4()
        ));
        let database = RocksDatabase::open(&path).await.expect("open test store");
        let account_id = "calendar-large-seed-test".to_owned();
        let account_for_write = account_id.clone();
        database
            .write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                store.put(
                    txn,
                    "metadata",
                    CURRENT_USER_METADATA_KEY.as_bytes(),
                    &encode_record(&account_for_write)?,
                )?;
                identity_key_in_write(
                    txn,
                    store,
                    "calendar_account",
                    account_for_write.as_bytes(),
                    true,
                )?;
                Ok(((), true))
            })
            .await
            .expect("seed calendar account identity");

        let window_start = "2026-12-01T00:00:00Z".to_owned();
        let window_end = "2026-12-31T23:59:59Z".to_owned();
        database
            .apply_calendar_delta(
                window_start.clone(),
                window_end.clone(),
                vec![event("stale-event", None)],
                Vec::new(),
                Some("delta-initial".to_owned()),
                true,
            )
            .await
            .expect("publish initial baseline");

        // 33 MiB of event bodies forces the store's byte bound to split the
        // initial delta transaction. Range staging stores the event and search
        // record separately, so those writes must split again.
        let description = "x".repeat(1024 * 1024);
        let replacement = (0..33)
            .map(|index| event(format!("fresh-{index:02}"), Some(description.clone())))
            .collect::<Vec<_>>();
        let published = database
            .apply_calendar_delta(
                window_start.clone(),
                window_end.clone(),
                replacement,
                Vec::new(),
                Some("delta-after-reset".to_owned()),
                true,
            )
            .await
            .expect("publish chunked replacement seed");
        assert_eq!(published.events.len(), 33);
        assert!(
            published
                .events
                .iter()
                .all(|event| event.id != "stale-event")
        );

        let cursor = database
            .calendar_delta_state()
            .await
            .expect("read delta state")
            .expect("published delta state");
        assert_eq!(cursor.2, "delta-after-reset");
        let cached = database
            .cached_calendar_range(window_start, window_end)
            .await
            .expect("read staged range")
            .expect("published range cache");
        assert!(cached.complete);
        assert_eq!(cached.range.events.len(), 33);

        drop(database);
        let _ = std::fs::remove_dir_all(path);
    }
}

fn search_entry_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
    entry_key: &[u8],
    entry: &CalendarSearchEntryRecord,
    add: bool,
) -> Result<(), StoreError> {
    let event_key = identity_key_in_write(
        txn,
        store,
        "calendar_search_event",
        entry.event.id.as_bytes(),
        add,
    )?;
    if let Some(event_key) = event_key {
        let by_event =
            calendar_search_event_order_key(account_key, &event_key, entry.saved_at, entry_key);
        let by_start = calendar_search_start_order_key(account_key, &entry.event, entry_key);
        if add {
            store.put(txn, "calendar_search_by_event", &by_event, entry_key)?;
            store.put(
                txn,
                "calendar_search_by_account_start",
                &by_start,
                entry_key,
            )?;
        } else {
            store.delete(txn, "calendar_search_by_event", &by_event)?;
            store.delete(txn, "calendar_search_by_account_start", &by_start)?;
        }
        if !add {
            let mut prefix = account_key.to_vec();
            prefix.extend_from_slice(&event_key);
            if let Some(end) = prefix_successor(&prefix)
                && store
                    .range_for_update(txn, "calendar_search_by_event", &prefix, &end, 1)?
                    .is_empty()
            {
                store.delete(txn, "identity_keys", &event_key)?;
            }
        }
    }
    for gram in &entry.grams {
        if gram == CALENDAR_SEARCH_GRAMS_TRUNCATED {
            continue;
        }
        let mut key = calendar_posting_prefix(account_key, gram);
        key.extend_from_slice(entry_key);
        if add {
            if store
                .get_for_update(txn, "calendar_search_postings", &key)?
                .is_none()
            {
                store.put(txn, "calendar_search_postings", &key, entry_key)?;
                adjust_calendar_gram_count(txn, store, account_key, gram, true)?;
            }
        } else if store.delete(txn, "calendar_search_postings", &key)? {
            adjust_calendar_gram_count(txn, store, account_key, gram, false)?;
        }
    }
    Ok(())
}

fn calendar_gram_count_key(account_key: &[u8], gram: &str) -> Vec<u8> {
    let mut key = b"calendar_gram_count".to_vec();
    key.push(0);
    key.extend_from_slice(account_key);
    push_string_component(&mut key, gram);
    key
}

fn adjust_calendar_gram_count(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
    gram: &str,
    increment: bool,
) -> Result<(), StoreError> {
    let key = calendar_gram_count_key(account_key, gram);
    let count = store
        .get_for_update(txn, "metadata", &key)?
        .map(decode_record::<u64>)
        .transpose()?
        .unwrap_or_default();
    let next = if increment {
        count.saturating_add(1)
    } else {
        count.saturating_sub(1)
    };
    if next == 0 {
        store.delete(txn, "metadata", &key)?;
    } else {
        store.put(txn, "metadata", &key, &encode_record(&next)?)?;
    }
    Ok(())
}

fn put_delta_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
    primary_key: &[u8],
    record: &CalendarDeltaEventRecord,
) -> Result<(), StoreError> {
    let mut start_key = account_key.to_vec();
    push_string_component(&mut start_key, &record.starts_at);
    start_key.extend_from_slice(primary_key);
    let mut end_key = account_key.to_vec();
    push_string_component(&mut end_key, &record.ends_at);
    end_key.extend_from_slice(primary_key);
    store.put(
        txn,
        "calendar_delta_events_by_account_start",
        &start_key,
        primary_key,
    )?;
    store.put(
        txn,
        "calendar_delta_events_by_account_end",
        &end_key,
        primary_key,
    )?;
    Ok(())
}

fn remove_delta_indexes(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
    primary_key: &[u8],
    record: &CalendarDeltaEventRecord,
) -> Result<(), StoreError> {
    let mut start_key = account_key.to_vec();
    push_string_component(&mut start_key, &record.starts_at);
    start_key.extend_from_slice(primary_key);
    let mut end_key = account_key.to_vec();
    push_string_component(&mut end_key, &record.ends_at);
    end_key.extend_from_slice(primary_key);
    store.delete(txn, "calendar_delta_events_by_account_start", &start_key)?;
    store.delete(txn, "calendar_delta_events_by_account_end", &end_key)?;
    Ok(())
}

fn delete_calendar_delta_event(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
    primary_key: &[u8],
) -> Result<bool, StoreError> {
    let Some(encoded) = store.get_for_update(txn, "calendar_delta_events", primary_key)? else {
        return Ok(false);
    };
    let record: CalendarDeltaEventRecord = decode_record(encoded)?;
    remove_delta_indexes(txn, store, account_key, primary_key, &record)?;
    let deleted = store.delete(txn, "calendar_delta_events", primary_key)?;
    if deleted {
        // `primary_key` is also the collision-safe identity key allocated for
        // this account/event pair.
        store.delete(txn, "identity_keys", primary_key)?;
    }
    Ok(deleted)
}

fn is_private_event(event: &CalendarEvent) -> bool {
    matches!(
        event.sensitivity.to_ascii_lowercase().as_str(),
        "private" | "confidential"
    )
}

fn cached_calendar_title(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
    event_id: &str,
) -> Result<Option<String>, StoreError> {
    let Some(event_key) =
        identity_key_in_read(txn, store, "calendar_search_event", event_id.as_bytes())?
    else {
        return Ok(None);
    };
    let mut prefix = account_key.to_vec();
    prefix.extend_from_slice(&event_key);
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(None);
    };
    for (_, entry_key) in store.range(txn, "calendar_search_by_event", &prefix, &end, 16)? {
        let Some(encoded) = store.get(txn, "calendar_search_entries", &entry_key)? else {
            continue;
        };
        let entry: CalendarSearchEntryRecord = decode_record(encoded)?;
        if calendar_search_entry_is_active_read(txn, store, &entry)?
            && entry.event.id == event_id
            && !is_private_event(&entry.event)
            && !calendar_event_title_needs_fallback(&entry.event.title)
        {
            return Ok(Some(entry.event.title));
        }
    }
    Ok(None)
}

fn previous_public_title(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_id: &str,
    account_key: &[u8],
    event_id: &str,
) -> Result<Option<String>, StoreError> {
    let identity = calendar_event_identity(account_id, event_id);
    if let Some(primary_key) =
        identity_key_in_write(txn, store, "calendar_delta_event", &identity, false)?
    {
        if let Some(encoded) = store.get_for_update(txn, "calendar_delta_events", &primary_key)? {
            let record: CalendarDeltaEventRecord = decode_record(encoded)?;
            if !is_private_event(&record.event)
                && !calendar_event_title_needs_fallback(&record.event.title)
            {
                return Ok(Some(record.event.title));
            }
        }
    }
    // At most sixteen range snapshots are retained for the account.
    cached_calendar_title_write(txn, store, account_key, event_id)
}

fn cached_calendar_title_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    account_key: &[u8],
    event_id: &str,
) -> Result<Option<String>, StoreError> {
    if calendar_range_stage_marker_write(txn, store, account_key)?.is_some() {
        return Ok(None);
    }
    let Some(event_key) = identity_key_in_write(
        txn,
        store,
        "calendar_search_event",
        event_id.as_bytes(),
        false,
    )?
    else {
        return Ok(None);
    };
    let mut prefix = account_key.to_vec();
    prefix.extend_from_slice(&event_key);
    let Some(end) = prefix_successor(&prefix) else {
        return Ok(None);
    };
    for (_, entry_key) in
        store.range_for_update(txn, "calendar_search_by_event", &prefix, &end, 16)?
    {
        let Some(encoded) = store.get_for_update(txn, "calendar_search_entries", &entry_key)?
        else {
            continue;
        };
        let entry: CalendarSearchEntryRecord = decode_record(encoded)?;
        if calendar_search_entry_is_active_write(txn, store, &entry)?
            && entry.event.id == event_id
            && !is_private_event(&entry.event)
            && !calendar_event_title_needs_fallback(&entry.event.title)
        {
            return Ok(Some(entry.event.title));
        }
    }
    Ok(None)
}
