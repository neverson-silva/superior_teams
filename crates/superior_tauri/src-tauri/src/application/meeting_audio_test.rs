use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use superiorteams_media_engine::{AudioCheckError, MediaEngine};
use tauri::ipc::Channel;

use crate::errors::AppError;

#[derive(Clone, Default)]
pub struct MeetingAudioTest {
    active: Arc<Mutex<Option<AudioTestRun>>>,
}

struct AudioTestRun {
    window: String,
    id: String,
    cancelled: AtomicBool,
}

impl MeetingAudioTest {
    pub async fn run(
        &self,
        window: &str,
        id: String,
        microphone_id: Option<String>,
        speaker_id: Option<String>,
        levels: Channel<f32>,
    ) -> Result<(), AppError> {
        let run = AudioTestRun {
            window: window.to_owned(),
            id,
            cancelled: AtomicBool::new(false),
        };
        {
            let mut active = self.active.lock().expect("audio test state poisoned");
            if active.is_some() {
                return Err(AppError::new(
                    "meeting_audio_test_busy",
                    "An audio test is already running.",
                ));
            }
            *active = Some(run);
        }

        let service = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _cleanup = ClearAudioTest(&service);
            MediaEngine::for_host()
                .audio()
                .check_devices(
                    microphone_id.as_deref(),
                    speaker_id.as_deref(),
                    || service.cancelled(),
                    |rms| levels.send((rms * 4.0).min(1.0)).is_ok(),
                )
                .map_err(|error| {
                    let code = match error {
                        AudioCheckError::Unavailable => "meeting_audio_test_unavailable",
                        AudioCheckError::PermissionDenied => "meeting_microphone_permission",
                        AudioCheckError::Backend(_) => "meeting_audio_test_failed",
                    };
                    AppError::new(code, error.to_string())
                })
        })
        .await
        .map_err(|error| AppError::new("meeting_audio_test_failed", error.to_string()))?
    }

    pub fn cancel(&self, window: &str, id: Option<&str>) {
        if let Some(run) = self
            .active
            .lock()
            .expect("audio test state poisoned")
            .as_ref()
            && run.window == window
            && id.is_none_or(|id| run.id == id)
        {
            run.cancelled.store(true, Ordering::Release);
        }
    }

    fn cancelled(&self) -> bool {
        self.active
            .lock()
            .expect("audio test state poisoned")
            .as_ref()
            .is_none_or(|run| run.cancelled.load(Ordering::Acquire))
    }
}

struct ClearAudioTest<'a>(&'a MeetingAudioTest);

impl Drop for ClearAudioTest<'_> {
    fn drop(&mut self) {
        self.0
            .active
            .lock()
            .expect("audio test state poisoned")
            .take();
    }
}
