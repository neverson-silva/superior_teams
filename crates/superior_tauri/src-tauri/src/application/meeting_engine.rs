use std::{future::Future, pin::Pin};

use crate::{domain::meeting::InstantMeeting, errors::AppError};

pub type MeetingRemoteFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, AppError>> + Send + 'a>>;

pub trait MeetingRemote: Clone + Send + Sync + 'static {
    fn prepare_standalone_meeting(&self) -> MeetingRemoteFuture<'_, ()>;
    fn create_standalone_meeting(&self, title: String) -> MeetingRemoteFuture<'_, InstantMeeting>;
}

#[derive(Clone)]
pub struct MeetingEngine<R: MeetingRemote> {
    remote: R,
}

impl<R: MeetingRemote> MeetingEngine<R> {
    pub fn new(remote: R) -> Self {
        Self { remote }
    }

    pub async fn create_instant_meeting(&self, title: String) -> Result<InstantMeeting, AppError> {
        self.remote.create_standalone_meeting(title).await
    }

    pub async fn prepare_instant_meeting(&self) -> Result<(), AppError> {
        self.remote.prepare_standalone_meeting().await
    }
}
