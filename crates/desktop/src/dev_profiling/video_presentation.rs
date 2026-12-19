//! Correlate image conversion, view updates and scene selection. Scene selection
//! is not a GPU fence or physical presentation timestamp. No pixels are stored.
use crate::application::meeting_call::VideoLatencySamples;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

struct Window {
    generation: u64,
    started: Instant,
    updated: Instant,
    images: VecDeque<(usize, Instant)>,
    converted: u64,
    applied: u64,
    selected: u64,
    selected_old: u64,
    selected_unknown: u64,
    last_applied: Option<usize>,
    last_selected: Option<usize>,
    selection_age: VideoLatencySamples,
}

fn windows() -> &'static Mutex<HashMap<String, Window>> {
    static WINDOWS: OnceLock<Mutex<HashMap<String, Window>>> = OnceLock::new();
    WINDOWS.get_or_init(Default::default)
}

pub fn video_image_converted(generation: u64, participant: &str, image: usize, published: Instant) {
    if !crate::startup_trace::meeting_enabled() {
        return;
    }
    let key = crate::startup_trace::short_hash(participant);
    let Ok(mut windows) = windows().try_lock() else {
        return;
    };
    let now = Instant::now();
    windows.retain(|_, w| now.duration_since(w.updated) < Duration::from_secs(30));
    if windows.len() >= 64 && !windows.contains_key(&key) {
        return;
    }
    let w = windows.entry(key.clone()).or_insert_with(|| Window {
        generation,
        started: now,
        updated: now,
        images: VecDeque::new(),
        converted: 0,
        applied: 0,
        selected: 0,
        selected_old: 0,
        selected_unknown: 0,
        last_applied: None,
        last_selected: None,
        selection_age: VideoLatencySamples::default(),
    });
    w.updated = now;
    if w.images.back().is_none_or(|(id, _)| *id != image) {
        w.images.push_back((image, published));
        if w.images.len() > 16 {
            w.images.pop_front();
        }
        w.converted += 1;
    }
    if now.duration_since(w.started) < Duration::from_secs(5) {
        return;
    }
    let generation = w.generation;
    let details = format!(
        "participant_hash={key} converted_images={} view_applied_images={} scene_selected_images={} older_than_latest_selections={} unknown_image_selections={} publication_to_scene_selection=[{}] stage=scene_selection_not_gpu_present",
        w.converted,
        w.applied,
        w.selected,
        w.selected_old,
        w.selected_unknown,
        w.selection_age.summary(),
    );
    w.started = now;
    w.converted = 0;
    w.applied = 0;
    w.selected = 0;
    w.selected_old = 0;
    w.selected_unknown = 0;
    drop(windows);
    crate::startup_trace::meeting_event(
        "meeting_video_presentation_window",
        generation,
        "video-ui",
        &details,
    );
}

pub fn video_image_view_applied(participant: &str, image: usize) {
    observe(participant, image, false);
}

pub fn video_image_selected(participant: &str, image: usize) {
    observe(participant, image, true);
}

fn observe(participant: &str, image: usize, selected: bool) {
    if !crate::startup_trace::meeting_enabled() {
        return;
    }
    let key = crate::startup_trace::short_hash(participant);
    // Diagnostic contention must never block the UI thread. Counts can omit
    // samples under contention and therefore are not exact presentation FPS.
    let Ok(mut windows) = windows().try_lock() else {
        return;
    };
    let Some(w) = windows.get_mut(&key) else {
        return;
    };
    if !selected {
        if w.last_applied != Some(image) {
            w.applied += 1;
            w.last_applied = Some(image);
        }
        return;
    }
    if w.last_selected == Some(image) {
        return;
    }
    w.last_selected = Some(image);
    w.selected += 1;
    if w.images.back().is_some_and(|(latest, _)| *latest != image) {
        w.selected_old += 1;
    }
    if let Some((_, published)) = w.images.iter().find(|(id, _)| *id == image) {
        w.selection_age.record(published.elapsed());
    } else {
        w.selected_unknown += 1;
    }
}
