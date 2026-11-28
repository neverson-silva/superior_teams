use std::{future::Future, pin::Pin};

use crate::{domain::meeting::InstantMeeting, errors::AppError};

pub type MeetingRemoteFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, AppError>> + Send + 'a>>;

pub trait MeetingRemote: Clone + Send + Sync + 'static {
    fn create_standalone_meeting(
        &self,
        title: String,
        attendee_ids: Vec<String>,
    ) -> MeetingRemoteFuture<'_, InstantMeeting>;
}

pub trait MeetingParticipantSource: Clone + Send + Sync + 'static {
    fn chat_meeting_participant_ids(&self, chat_id: String)
    -> MeetingRemoteFuture<'_, Vec<String>>;
}

#[derive(Clone)]
pub struct MeetingEngine<P: MeetingParticipantSource, R: MeetingRemote> {
    participants: P,
    remote: R,
}

impl<P: MeetingParticipantSource, R: MeetingRemote> MeetingEngine<P, R> {
    pub fn new(participants: P, remote: R) -> Self {
        Self {
            participants,
            remote,
        }
    }

    pub async fn create_instant_meeting(
        &self,
        title: String,
        chat_id: Option<String>,
    ) -> Result<InstantMeeting, AppError> {
        let (attendee_ids, attendee_list_loaded) = match chat_id {
            Some(chat_id) => match self
                .participants
                .chat_meeting_participant_ids(chat_id)
                .await
            {
                Ok(ids) => (ids, true),
                Err(_) => (Vec::new(), false),
            },
            None => (Vec::new(), true),
        };
        let mut meeting = self
            .remote
            .create_standalone_meeting(title, attendee_ids)
            .await?;
        meeting.attendee_list_loaded = attendee_list_loaded;
        Ok(meeting)
    }
}
