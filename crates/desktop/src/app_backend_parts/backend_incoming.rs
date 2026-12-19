//! The backend coordinates ringing on its existing realtime endpoint and hands
//! the exact callback stream to MeetingCall on acceptance.
use super::*;
use crate::{
    application::incoming_calls::{IncomingCallRegistry, IncomingCommand},
    domain::incoming_call::{IncomingCallKind, IncomingCallPhase, IncomingCallSnapshot},
    infrastructure::remote::{
        meeting_protocol::{CallbackLinks, MeetingParticipant},
        meeting_realtime::MeetingRealtime,
        teams::incoming_call::{self, IncomingCallNotification, IncomingMediaSession},
        teams_realtime::RealtimeHubHandle,
    },
};
type Registry = Arc<tokio::sync::Mutex<IncomingCallRegistry>>;

pub(super) async fn publish(
    registry: &Registry,
    dispatcher: &backend_model::UiDispatcher,
    generation: &Arc<AtomicU64>,
    expected: u64,
) {
    let value = registry
        .lock()
        .await
        .snapshot()
        .and_then(|snapshot| serde_json::to_string(&snapshot).ok())
        .unwrap_or_default();
    let generation = generation.clone();
    let _ = dispatcher.queue(move |mut object| {
        if generation.load(Ordering::Acquire) == expected {
            object.as_mut().set_incoming_call_json(value);
        }
    });
}
#[allow(clippy::too_many_arguments)]
pub(super) async fn receive(
    notification: IncomingCallNotification,
    _surl: String,
    hub: RealtimeHubHandle,
    auth: AuthService,
    registry: Registry,
    dispatcher: backend_model::UiDispatcher,
    generation: Arc<AtomicU64>,
    expected: u64,
) {
    let (commands, mut receiver) = tokio::sync::mpsc::channel(1);
    let kind = if notification
        .thread_id
        .as_deref()
        .is_some_and(|id| id.starts_with("19:meeting_"))
    {
        IncomingCallKind::MeetingInvitation
    } else if notification.is_group_or_meeting {
        IncomingCallKind::GroupInvitation
    } else {
        IncomingCallKind::Direct
    };
    let snapshot = IncomingCallSnapshot {
        call_id: notification.call_id.clone(),
        generation: expected,
        caller_name: notification.caller_name.clone(),
        caller_id: notification
            .caller_mri
            .strip_prefix("8:orgid:")
            .unwrap_or(&notification.caller_mri)
            .to_owned(),
        subject: notification.subject.clone(),
        kind,
        has_video_offer: notification.has_video_offer(),
        thread_id: notification.thread_id.clone(),
        phase: IncomingCallPhase::Ringing,
        received_at_ms: notification.received_at_ms,
        error_code: None,
    };
    if !registry
        .lock()
        .await
        .register(snapshot, commands, std::time::Instant::now())
    {
        return;
    }
    publish(&registry, &dispatcher, &generation, expected).await;
    tokio::spawn(async move {
        let call_id = notification.call_id.clone();
        let operation = format!("incoming-{}", crate::startup_trace::short_hash(&call_id));
        crate::startup_trace::meeting_event("incoming_call_received", expected, &operation, "");
        let prefix = format!("callAgent/{call_id}/");
        let (callback_tx, callback_rx) = tokio::sync::mpsc::channel(64);
        let Some((endpoint_id, surl)) = hub.open_call_route(prefix.clone(), callback_tx).await
        else {
            registry.lock().await.finish(&call_id);
            publish(&registry, &dispatcher, &generation, expected).await;
            return;
        };
        let mut realtime = MeetingRealtime::from_multiplexed_hub(
            hub,
            endpoint_id.clone(),
            surl.clone(),
            prefix,
            callback_rx,
        );
        let callbacks = CallbackLinks::new(&surl, &call_id);
        let prepared = {
            let prepare = async {
                let cached_identity = {
                    let (id_tx, id_rx) = tokio::sync::oneshot::channel();
                    let _ = dispatcher.queue(move |object| {
                        let _ = id_tx.send(
                            crate::application::meeting_call::identity_from_profile_json(
                                object.profile_json(),
                            ),
                        );
                    });
                    id_rx.await.ok().flatten()
                };
                let identity = match cached_identity {
                    Some(identity) => identity,
                    None => {
                        crate::application::meeting_call::load_identity(
                            &auth,
                            &crate::infrastructure::remote::shared_http_client(),
                        )
                        .await?
                    }
                };
                let participant = MeetingParticipant {
                    mri: format!("8:orgid:{}", identity.id),
                    display_name: identity.display_name,
                    endpoint_id,
                    participant_id: if notification.participant_id.is_empty() {
                        uuid::Uuid::new_v4().to_string()
                    } else {
                        notification.participant_id.clone()
                    },
                    language_id: "en-gb".into(),
                };
                let attachment = incoming_call::attach_invitation(
                    &auth,
                    &notification,
                    &participant,
                    &callbacks,
                )
                .await?;
                Ok::<_, AppError>((participant, attachment))
            };
            tokio::pin!(prepare);
            loop {
                tokio::select! {biased;
                    callback=realtime.callbacks.recv()=>{
                        match callback {Some(callback) if !callback.path.trim_end_matches('/').ends_with("/call/end")=>continue,_=>break Err(AppError::new("incoming_ended","A chamada foi encerrada."))}
                    }
                    result=&mut prepare=>break result,
                }
            }
        };
        let Ok((participant, attachment)) = prepared else {
            registry.lock().await.finish(&call_id);
            publish(&registry, &dispatcher, &generation, expected).await;
            realtime.close().await;
            return;
        };
        if generation.load(Ordering::Acquire) != expected {
            realtime.close().await;
            return;
        }
        loop {
            tokio::select! {biased;
                callback=realtime.callbacks.recv()=>{
                    let Some(callback)=callback else {break};
                    if callback.path.trim_end_matches('/').ends_with("/call/end") || callback.path.trim_end_matches('/').ends_with("/conversation/conversationEnd") {
                        let reason=incoming_call::parse_call_end_reason(&callback.body);
                        crate::startup_trace::meeting_event("incoming_call_remote_end",expected,&operation,&format!("reason={}",match reason {incoming_call::RingEndReason::AcceptedElsewhere{..}=>"answered_elsewhere",incoming_call::RingEndReason::Rejected=>"declined",incoming_call::RingEndReason::TimedOut=>"expired",_=>"cancelled"}));
                        break;
                    }
                }
                command=receiver.recv()=>match command {
                    Some(IncomingCommand::Accept(reply))=>{
                        if generation.load(Ordering::Acquire)!=expected || reply.is_closed(){break;}
                        registry.lock().await.finish(&call_id);
                        publish(&registry,&dispatcher,&generation,expected).await;
                        crate::startup_trace::meeting_event("incoming_call_accept_requested",expected,&operation,"");
                        let _=reply.send(Ok(IncomingMediaSession {generation:generation.clone(),expected_generation:expected,notification:notification.clone(),participant,callbacks:callbacks.clone(),realtime,attachment}));
                        return;
                    }
                    Some(IncomingCommand::Decline)=>{
                        let result=incoming_call::decline(&auth,&attachment.links).await;
                        if let Err(error)=result {eprintln!("[incoming-call] decline failed code={}",error.code);}
                        break;
                    }
                    None=>break,
                }
            }
        }
        registry.lock().await.finish(&call_id);
        publish(&registry, &dispatcher, &generation, expected).await;
        realtime.close().await;
        crate::startup_trace::meeting_event("incoming_call_cleanup", expected, &operation, "");
    });
}

pub(super) async fn claim_for_answer(
    registry: &Registry,
    call_id: &str,
    dispatcher: &backend_model::UiDispatcher,
    generation: &Arc<AtomicU64>,
    expected: u64,
) -> Result<IncomingMediaSession, AppError> {
    let sender = registry
        .lock()
        .await
        .claim(call_id, IncomingCallPhase::Accepting)?;
    publish(registry, dispatcher, generation, expected).await;
    let (reply, response) = tokio::sync::oneshot::channel();
    sender
        .send(IncomingCommand::Accept(reply))
        .await
        .map_err(|_| AppError::new("incoming_ended", "A chamada foi encerrada."))?;
    response.await.map_err(|_| {
        AppError::new(
            "incoming_ended",
            "A chamada foi encerrada antes do atendimento.",
        )
    })?
}

pub(super) fn decline(this: Pin<&mut backend_model::AppBackend>, call_id: String) {
    let registry = this.rust().active_incoming_ring.clone();
    let generation = this.rust().startup_generation.clone();
    let expected = generation.load(Ordering::Acquire);
    let dispatcher = this.ui_dispatcher();
    if let Some(runtime) = TOKIO_HANDLE.get() {
        runtime.spawn(async move {
            let sender = registry
                .lock()
                .await
                .claim(&call_id, IncomingCallPhase::Declining);
            if let Ok(sender) = sender {
                publish(&registry, &dispatcher, &generation, expected).await;
                let _ = sender.send(IncomingCommand::Decline).await;
            }
        });
    }
}
