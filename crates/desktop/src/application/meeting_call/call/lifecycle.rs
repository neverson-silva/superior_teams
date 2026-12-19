//! Lifecycle operations for a live meeting.
use super::*;

impl MeetingCall {
    pub(super) async fn close(
        self,
        keep_available_on_failure: bool,
    ) -> Result<MeetingLeaveOutcome, Self> {
        let mut this = self;
        let client = TeamsSignalingClient::new(this.auth.clone());
        let remote_ended = this.ended;
        let mut leave_accepted = remote_ended;
        if !remote_ended
            && this.end_for_all_requested
            && !this.conversation.controller.trim().is_empty()
        {
            let end_body = json!({
                "participants": { "from": this.participant.wire() },
                "conversationTransactionEnd": {
                    "reason": "noError",
                    "code": 0,
                    "phrase": "ConversationEndForAllInitiated",
                },
                "callTransactionEnd": {
                    "code": 0,
                    "phrase": "CallEndReasonLocalUserInitiated",
                },
            });
            if let Ok(Ok(_)) = timeout(
                END_CALL_TIMEOUT,
                client.delete_json(&this.conversation.controller, end_body),
            )
            .await
            {
                leave_accepted = true;
                crate::startup_trace::meeting_event(
                    "meeting_end_for_all_request",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    "outcome=accepted",
                );
            }
        }
        if !remote_ended && !leave_accepted {
            let body = json!({
                "participants":{"from":this.participant.wire()},
                "conversationTransactionEnd":{"reason":"noError","code":0,"phrase":"ConversationEndNoModalityConnected"},
                "callTransactionEnd":{"code":0,"subCode":0,"phrase":"CallEndReasonLocalUserInitiated","resultCategories":["Success"]},
            });
            if let Ok(url) = this.conversation.link("leave") {
                let url = url.to_owned();
                for attempt in 1..=2 {
                    let result =
                        timeout(END_CALL_TIMEOUT, client.post_json(&url, body.clone())).await;
                    match result {
                        Ok(Ok(_)) => {
                            leave_accepted = true;
                            crate::startup_trace::meeting_event(
                                "meeting_leave_request",
                                crate::startup_trace::generation(),
                                "meeting-call",
                                &format!("outcome=accepted attempt={attempt}"),
                            );
                            break;
                        }
                        Ok(Err(error)) => {
                            crate::startup_trace::meeting_event(
                                "meeting_leave_request",
                                crate::startup_trace::generation(),
                                "meeting-call",
                                &format!(
                                    "outcome=error attempt={attempt} error_code={} detail_hash={}",
                                    error.code,
                                    crate::startup_trace::short_hash(&error.message)
                                ),
                            );
                        }
                        Err(_) => {
                            crate::startup_trace::meeting_event(
                                "meeting_leave_request",
                                crate::startup_trace::generation(),
                                "meeting-call",
                                &format!("outcome=timeout attempt={attempt}"),
                            );
                        }
                    }
                    if attempt < 2 {
                        sleep(Duration::from_millis(300)).await;
                    }
                }
            } else {
                crate::startup_trace::meeting_event(
                    "meeting_leave_request",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    "outcome=missing_leave_link",
                );
            }
        }
        if let Some(call_leg) = this.call_leg.clone() {
            let body = json!({
                "callEnd": {
                    "code": 0,
                    "subCode": 0,
                    "phrase": "CallEndReasonLocalUserInitiated",
                    "resultCategories": ["Success"],
                }
            });
            match timeout(END_CALL_TIMEOUT, client.delete_json(&call_leg, body)).await {
                Ok(Ok(_)) => {
                    this.call_leg = None;
                    crate::startup_trace::meeting_event(
                        "meeting_leave_request",
                        crate::startup_trace::generation(),
                        "meeting-call",
                        "outcome=call_leg_deleted",
                    );
                }
                Ok(Err(error)) => crate::startup_trace::meeting_event(
                    "meeting_leave_request",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    &format!(
                        "outcome=call_leg_delete_error error_code={} detail_hash={}",
                        error.code,
                        crate::startup_trace::short_hash(&error.message),
                    ),
                ),
                Err(_) => crate::startup_trace::meeting_event(
                    "meeting_leave_request",
                    crate::startup_trace::generation(),
                    "meeting-call",
                    "outcome=call_leg_delete_timeout",
                ),
            }
        }

        let outcome = if remote_ended {
            MeetingLeaveOutcome::RemoteEnded
        } else if leave_accepted {
            MeetingLeaveOutcome::Confirmed
        } else {
            MeetingLeaveOutcome::Unconfirmed
        };
        if outcome == MeetingLeaveOutcome::Unconfirmed && keep_available_on_failure {
            this.close_peer().await;
            Err(this)
        } else {
            this.close_peer().await;
            this.realtime.close().await;
            Ok(outcome)
        }
    }

    pub(super) async fn close_peer(&mut self) {
        if let Some(peer) = self.peer.take() {
            let _ = timeout(END_CALL_TIMEOUT, peer.close()).await;
        }
    }

    pub(super) async fn wait_for_leave_confirmation(
        mut self,
        commands: &mut mpsc::UnboundedReceiver<MeetingCallCommand>,
        updates: &MeetingCallUpdateSender,
    ) -> MeetingLeaveOutcome {
        #[derive(Clone, Copy)]
        enum RetryEvent {
            Leave,
            RemoteEnd,
            CommandChannelClosed,
            CallbackChannelClosed,
            Ignore,
        }

        let mut callbacks_open = true;
        loop {
            let event = tokio::select! {
                command = commands.recv() => match command {
                    Some(MeetingCallCommand::Leave) => RetryEvent::Leave,
                    Some(_) => RetryEvent::Ignore,
                    None => RetryEvent::CommandChannelClosed,
                },
                callback = self.realtime.callbacks.recv(), if callbacks_open => match callback {
                    Some(callback) => {
                        let is_remote_end = callback_kind(&callback.path).is_some_and(|(scope, event)| {
                            (scope == "call" && event == "end")
                                || (scope == "conversation" && event == "conversationEnd")
                        });
                        if is_remote_end {
                            RetryEvent::RemoteEnd
                        } else {
                            RetryEvent::Ignore
                        }
                    }
                    None => RetryEvent::CallbackChannelClosed,
                },
            };

            match event {
                RetryEvent::Leave => {
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "state".into(),
                        data: json!({"value":"leaving"}),
                    });
                    match self.close(true).await {
                        Ok(outcome) => return outcome,
                        Err(call) => self = call,
                    }
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "issue".into(),
                        data: json!({"code":"meeting_signaling"}),
                    });
                    let _ = updates.send(MeetingCallUpdate {
                        kind: "state".into(),
                        data: json!({"value":"failed"}),
                    });
                }
                RetryEvent::RemoteEnd => {
                    self.ended = true;
                    return match self.close(true).await {
                        Ok(outcome) => outcome,
                        Err(_) => MeetingLeaveOutcome::Unconfirmed,
                    };
                }
                RetryEvent::CommandChannelClosed => {
                    return match self.close(false).await {
                        Ok(outcome) => outcome,
                        Err(_) => MeetingLeaveOutcome::Unconfirmed,
                    };
                }
                RetryEvent::CallbackChannelClosed => callbacks_open = false,
                RetryEvent::Ignore => {}
            }
        }
    }
}
