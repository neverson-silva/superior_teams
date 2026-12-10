use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Debug, Clone)]
pub struct Timeline {
    started: Instant,
    entries: Arc<Mutex<VecDeque<TimelineEntry>>>,
}

#[derive(Debug, Clone)]
pub struct TimelineEntry {
    pub elapsed_ms: u128,
    pub label: String,
    pub detail: String,
}

impl Timeline {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            entries: Arc::default(),
        }
    }

    pub fn record(&self, label: impl Into<String>, detail: impl Into<String>) {
        let mut entries = self.entries.lock().expect("signaling timeline");
        if entries.len() >= 128 {
            entries.pop_front();
        }
        entries.push_back(TimelineEntry {
            elapsed_ms: self.started.elapsed().as_millis(),
            label: label.into(),
            detail: detail.into(),
        });
    }

    pub fn entries(&self) -> Vec<TimelineEntry> {
        self.entries
            .lock()
            .expect("signaling timeline")
            .iter()
            .cloned()
            .collect()
    }
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new()
    }
}
