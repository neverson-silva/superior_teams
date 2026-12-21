//! Call update channel and the latest-frame handoff to the desktop UI.
use super::*;

pub fn meeting_call_update_channel(
    capacity: usize,
) -> (MeetingCallUpdateSender, MeetingCallUpdateReceiver) {
    let (sender, receiver) = mpsc::channel(capacity.max(1));
    let overflow = Arc::new(Mutex::new(HashMap::new()));
    let overflow_ready = Arc::new(Notify::new());
    let (video_sender, video_receiver) = watch::channel(None);
    let (participant_video_sender, participant_video_receiver) = watch::channel(HashMap::new());
    (
        MeetingCallUpdateSender {
            sender,
            overflow: overflow.clone(),
            overflow_ready: overflow_ready.clone(),
            video_frames: video_sender,
            participant_video_frames: participant_video_sender,
        },
        MeetingCallUpdateReceiver {
            receiver,
            overflow,
            overflow_ready,
            ready: VecDeque::new(),
            video_frames: video_receiver,
            participant_video_frames: participant_video_receiver,
        },
    )
}

impl MeetingCallUpdateSender {
    pub fn send(&self, update: MeetingCallUpdate) -> Result<(), MeetingCallUpdate> {
        // Keep all local media snapshots in one place. A snapshot queued
        // after an overflow must not be followed by the older overflow copy.
        if update.kind == "mediaState" {
            return self.store_latest(update);
        }
        match self.sender.try_send(update) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(update)) => self.store_latest(update),
            Err(mpsc::error::TrySendError::Closed(update)) => Err(update),
        }
    }

    fn store_latest(&self, update: MeetingCallUpdate) -> Result<(), MeetingCallUpdate> {
        if self.sender.is_closed() {
            return Err(update);
        }
        if let Ok(mut overflow) = self.overflow.lock() {
            overflow.insert(update.kind.clone(), update);
            self.overflow_ready.notify_one();
            Ok(())
        } else {
            Err(update)
        }
    }

    pub(super) fn publish_video_frame(&self, preview: VideoPreviewFrame, timestamp_ms: u64) {
        self.video_frames
            .send_replace(Some(Arc::new(MeetingVideoFrame {
                preview: video_preview_frame_data(preview),
                timestamp_ms,
                received_at: StdInstant::now(),
            })));
    }

    pub(super) fn publish_participant_video_frame(
        &self,
        participant_id: &str,
        preview: VideoPreviewFrame,
        timestamp_ms: u64,
    ) {
        let frame = Arc::new(MeetingVideoFrame {
            preview: video_preview_frame_data(preview),
            timestamp_ms,
            received_at: StdInstant::now(),
        });
        self.participant_video_frames.send_modify(|frames| {
            frames.insert(participant_id.to_owned(), frame);
        });
    }

    pub(super) fn remove_participant_video_frame(&self, participant_id: &str) {
        self.participant_video_frames
            .send_if_modified(|frames| frames.remove(participant_id).is_some());
    }

    pub(super) fn clear_participant_video_frames(&self) {
        self.participant_video_frames.send_replace(HashMap::new());
    }

    pub(super) fn expire_participant_video_frames(&self, now: StdInstant) {
        let mut expired = Vec::new();
        self.participant_video_frames.send_if_modified(|frames| {
            let previous_len = frames.len();
            frames.retain(|participant_id, frame| {
                let age = now.saturating_duration_since(frame.received_at);
                if age >= REMOTE_VIDEO_FRAME_TIMEOUT {
                    expired.push((participant_id.clone(), age));
                    false
                } else {
                    true
                }
            });
            frames.len() != previous_len
        });
        if crate::startup_trace::meeting_enabled() {
            for (participant_id, age) in expired {
                crate::startup_trace::meeting_event(
                    "meeting_remote_video_frame_expired",
                    crate::startup_trace::generation(),
                    "meeting-video-render-state",
                    &format!(
                        "participant_hash={} frame_age_ms={} timeout_ms={}",
                        crate::startup_trace::short_hash(&participant_id),
                        age.as_millis(),
                        REMOTE_VIDEO_FRAME_TIMEOUT.as_millis(),
                    ),
                );
            }
        }
    }
}

pub(crate) fn video_preview_frame_data(preview: VideoPreviewFrame) -> VideoPreviewFrameData {
    VideoPreviewFrameData {
        format: match preview.format {
            VideoPreviewPixelFormat::Bgra8 => VideoPreviewFormat::Bgra8,
            VideoPreviewPixelFormat::I420 => VideoPreviewFormat::I420,
        },
        width: preview.width,
        height: preview.height,
        chroma_width: preview.chroma_width,
        chroma_height: preview.chroma_height,
        pixels: preview.pixels,
    }
}

impl MeetingCallUpdateReceiver {
    pub fn latest_video_frame(&self) -> Option<Arc<MeetingVideoFrame>> {
        self.video_frames.borrow().clone()
    }

    pub fn subscribe_video_frames(&self) -> watch::Receiver<Option<Arc<MeetingVideoFrame>>> {
        self.video_frames.clone()
    }

    pub fn subscribe_participant_video_frames(
        &self,
    ) -> watch::Receiver<HashMap<String, Arc<MeetingVideoFrame>>> {
        self.participant_video_frames.clone()
    }

    pub async fn video_frame_changed(&mut self) -> Option<Arc<MeetingVideoFrame>> {
        loop {
            if self.video_frames.changed().await.is_err() {
                return None;
            }
            if let Some(frame) = self.latest_video_frame() {
                return Some(frame);
            }
        }
    }

    pub async fn recv(&mut self) -> Option<MeetingCallUpdate> {
        loop {
            if let Some(update) = self.ready.pop_front() {
                return Some(update);
            }

            let mut latest_by_kind = HashMap::new();
            while let Ok(update) = self.receiver.try_recv() {
                latest_by_kind.insert(update.kind.clone(), update);
            }
            if let Ok(mut overflow) = self.overflow.lock() {
                for (kind, update) in overflow.drain() {
                    latest_by_kind.insert(kind, update);
                }
            }
            self.ready.extend(latest_by_kind.into_values());
            if let Some(update) = self.ready.pop_front() {
                return Some(update);
            }

            tokio::select! {
                update = self.receiver.recv() => match update {
                    Some(update) => self.ready.push_back(update),
                    None => return None,
                },
                _ = self.overflow_ready.notified() => {}
            }
        }
    }
}
