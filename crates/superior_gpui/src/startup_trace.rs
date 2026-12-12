//! Opt-in startup tracing used to diagnose cache hydration and first render.
//!
//! Set `SUPERIOR_TEAMS_STARTUP_TRACE=1` to emit monotonic, content-free events.
//! Meeting phases also emit with `SUPERIOR_MEETING_TRACE=1` or the existing
//! `SUPERIOR_TROUTER_TRACE=1` flag.

use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

struct TraceRun {
    run_id: String,
    started_at: Instant,
    enabled: bool,
    meeting_enabled: bool,
    next_operation: AtomicU64,
}

static TRACE_RUN: OnceLock<TraceRun> = OnceLock::new();
static CURRENT_GENERATION: AtomicU64 = AtomicU64::new(0);

fn run() -> &'static TraceRun {
    TRACE_RUN.get_or_init(|| TraceRun {
        run_id: uuid::Uuid::new_v4().to_string(),
        started_at: Instant::now(),
        enabled: std::env::var("SUPERIOR_TEAMS_STARTUP_TRACE").is_ok_and(|value| value == "1"),
        meeting_enabled: [
            "SUPERIOR_MEETING_TRACE",
            "SUPERIOR_TROUTER_TRACE",
            "SUPERIOR_TEAMS_STARTUP_TRACE",
        ]
        .iter()
        .any(|name| std::env::var(*name).is_ok_and(|value| value == "1")),
        next_operation: AtomicU64::new(1),
    })
}

pub fn start() {
    event("application_started", 0, "process", "");
}

pub fn set_generation(generation: u64) {
    CURRENT_GENERATION.store(generation, Ordering::Release);
}

pub fn generation() -> u64 {
    CURRENT_GENERATION.load(Ordering::Acquire)
}

pub fn enabled() -> bool {
    run().enabled
}

pub fn meeting_enabled() -> bool {
    run().meeting_enabled
}

pub fn next_operation(prefix: &str) -> String {
    let run = run();
    format!(
        "{prefix}-{}",
        run.next_operation.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn event(name: &str, generation: u64, operation: &str, fields: &str) {
    let run = run();
    if !run.enabled {
        return;
    }
    let elapsed_us = run.started_at.elapsed().as_micros();
    eprintln!(
        "[STARTUP_TRACE] run={} elapsed_us={} event={} generation={} op={} {}",
        run.run_id, elapsed_us, name, generation, operation, fields
    );
}

/// Emits meeting-specific phases without enabling the larger startup trace.
/// `SUPERIOR_TROUTER_TRACE=1` also enables this stream so Meet Now diagnosis
/// works with the existing launch command. Fields must not contain titles,
/// join URLs, tokens, or user supplied content.
pub fn meeting_event(name: &str, generation: u64, operation: &str, fields: &str) {
    let run = run();
    if !run.meeting_enabled {
        return;
    }
    let elapsed_us = run.started_at.elapsed().as_micros();
    eprintln!(
        "[MEETING_TRACE] run={} elapsed_us={} event={} generation={} op={} {}",
        run.run_id, elapsed_us, name, generation, operation, fields
    );
}

pub fn row_count(json: &str) -> usize {
    serde_json::from_str::<Value>(json)
        .ok()
        .and_then(|value| value.as_array().map(Vec::len))
        .unwrap_or(0)
}

/// Conteúdo-livre e anonimizado para identificar um recurso em eventos de
/// performance: hash curto e não reversível, sem expor ids, nomes ou texto.
pub fn short_hash(value: &str) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())[..8].to_owned()
}

pub fn section_counts(json: &str) -> (usize, usize, usize, usize) {
    let Ok(Value::Array(sections)) = serde_json::from_str::<Value>(json) else {
        return (0, 0, 0, 0);
    };
    let section_count = sections.len();
    let mut favorites = 0;
    let mut conversations = 0;
    let mut custom = 0;
    let mut memberships = 0;
    for section in &sections {
        let kind = section
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let count = section
            .get("chatIds")
            .or_else(|| section.get("chat_ids"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        memberships += count;
        match kind {
            "favorites" => favorites += count,
            "conversations" => conversations += count,
            _ => custom += count,
        }
    }
    (
        section_count,
        favorites,
        conversations,
        custom + memberships.saturating_sub(favorites + conversations + custom),
    )
}

/// Emit row cardinalities and change counts without writing conversation IDs or
/// user supplied content to the log.
pub fn row_update(
    name: &str,
    generation: u64,
    operation: &str,
    source: &str,
    previous_json: &str,
    next_json: &str,
) {
    if !enabled() {
        return;
    }
    let previous = rows_by_id(previous_json);
    let next = rows_by_id(next_json);
    let added = next.keys().filter(|id| !previous.contains_key(*id)).count();
    let removed = previous.keys().filter(|id| !next.contains_key(*id)).count();
    let updated = next
        .iter()
        .filter(|(id, value)| previous.get(*id).is_some_and(|old| *old != **value))
        .count();
    event(
        name,
        generation,
        operation,
        &format!(
            "source={source} previous_count={} new_count={} added={} removed={} updated={}",
            previous.len(),
            next.len(),
            added,
            removed,
            updated
        ),
    );
}

fn rows_by_id(json: &str) -> HashMap<String, Value> {
    let Ok(Value::Array(rows)) = serde_json::from_str::<Value>(json) else {
        return HashMap::new();
    };
    rows.into_iter()
        .filter_map(|row| {
            let id = row
                .get("chatId")
                .or_else(|| row.get("id"))
                .and_then(Value::as_str)?;
            Some((id.to_owned(), row))
        })
        .collect()
}
