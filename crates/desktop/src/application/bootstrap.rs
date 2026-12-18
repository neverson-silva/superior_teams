use tokio::sync::watch;

/// Coordinates local startup publication with background reconciliation.
///
/// Remote work can be scheduled as soon as local data is ready, but it must
/// not compete with the first GPUI projection of that snapshot.
#[derive(Clone)]
pub struct StartupUiReadinessBarrier {
    applied_generation: watch::Sender<u64>,
}

impl Default for StartupUiReadinessBarrier {
    fn default() -> Self {
        let (applied_generation, _) = watch::channel(0);
        Self { applied_generation }
    }
}

impl StartupUiReadinessBarrier {
    pub fn mark_applied(&self, generation: u64) {
        self.applied_generation.send_if_modified(|current| {
            if generation <= *current {
                false
            } else {
                *current = generation;
                true
            }
        });
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn wait_for(&self, generation: u64) {
        let mut applied = self.applied_generation.subscribe();
        loop {
            if *applied.borrow_and_update() >= generation {
                return;
            }
            if applied.changed().await.is_err() {
                return;
            }
        }
    }
}
