use std::{sync::Arc, time::Duration};

use chatsvc::{InstanceNames, Realtime, RealtimeConfig, RealtimeEvent};
use serde_json::Value;
use session::Session;
use superiorteams_teams_signaling::{
    breakout::target_from_join_url,
    error::{Error, Result},
    relay::{DEFAULT_RELAY_HOST, fetch_relay_grant},
    roster::{Roster, RosterEntry},
    sdp::{OfferPlan, SignaledOffer, to_browser_answer, to_teams_offer},
    signaling::{
        Conversation, Invitation, InviteTarget, LeaveReason, MeetingTarget, Participant, Signaling,
        TenantRouting, fetch_self,
    },
    timeline::Timeline,
    trouter_events::{
        CallEvent, CallbackLinks, acceptance_acknowledgement, callback_call_id, classify,
        decode_body, is_acceptance_callback,
    },
};
use tokio::{
    net::{UdpSocket, lookup_host},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};

use crate::infrastructure::meeting_rtc::{RtcPeer, TurnGrant};

const SIGNALING_TIMEOUT: Duration = Duration::from_secs(30);

/// One Teams endpoint and callback route, independent of the media transport.
pub struct MeetingSignaling {
    session: Session,
    pub api: Arc<Signaling>,
    pub participant: Participant,
    pub links: CallbackLinks,
    pub events: mpsc::Receiver<CallEvent>,
    stop: Option<oneshot::Sender<()>>,
    pump: Option<JoinHandle<()>>,
}

pub struct TeamsRtcOffer {
    local_sdp: String,
    wire: SignaledOffer,
}

impl TeamsRtcOffer {
    pub fn create(
        peer: &mut RtcPeer,
        plan: &OfferPlan,
    ) -> std::result::Result<Self, crate::errors::AppError> {
        let local_sdp = peer
            .create_offer()
            .map_err(|error| crate::errors::AppError::new("meeting_offer", error.to_string()))?;
        let wire = to_teams_offer(&local_sdp, plan, &mut || {
            (uuid::Uuid::new_v4().as_u128() >> 96) as u32
        })
        .map_err(|error| crate::errors::AppError::new("meeting_offer", error.to_string()))?;
        Ok(Self { local_sdp, wire })
    }

    pub fn apply_answer(
        &self,
        peer: &mut RtcPeer,
        teams_sdp: &str,
    ) -> std::result::Result<(), crate::errors::AppError> {
        let answer = to_browser_answer(teams_sdp, &self.wire, &self.local_sdp)
            .map_err(|error| crate::errors::AppError::new("meeting_answer", error.to_string()))?;
        peer.set_remote_answer(answer)
            .map_err(|error| crate::errors::AppError::new("meeting_answer", error.to_string()))
    }
}

impl MeetingSignaling {
    pub async fn open(session: Session, roster_only: bool) -> Result<Self> {
        let instance = if roster_only {
            InstanceNames {
                global: "__superiorTeamsMeetingRosterTrouter".into(),
                binding: "__superiorTeamsMeetingRosterRealtime".into(),
                endpoint_storage_key: "__superiorTeamsMeetingRosterEndpoint".into(),
            }
        } else {
            InstanceNames {
                global: "__superiorTeamsMeetingTrouter".into(),
                binding: "__superiorTeamsMeetingRealtime".into(),
                endpoint_storage_key: "__superiorTeamsMeetingEndpoint".into(),
            }
        };
        let mut realtime = Realtime::start_with(
            &session,
            RealtimeConfig {
                instance,
                forward_callbacks: true,
                ringable: false,
                ..RealtimeConfig::default()
            },
        )
        .await?;

        let endpoint = timeout(SIGNALING_TIMEOUT, async {
            while let Some(event) = realtime.recv().await {
                if let RealtimeEvent::Endpoint(endpoint) = event {
                    return Some(endpoint);
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        let Some(endpoint) = endpoint else {
            realtime.stop().await;
            return Err(Error::Callback(
                "Trouter did not announce a meeting endpoint".into(),
            ));
        };

        let identity = match fetch_self(&session).await {
            Ok(identity) => identity,
            Err(error) => {
                realtime.stop().await;
                return Err(error);
            }
        };
        let Some(mut incoming) = realtime.take_callbacks() else {
            realtime.stop().await;
            return Err(Error::Callback(
                "Trouter callback stream is unavailable".into(),
            ));
        };

        let participant = Participant {
            mri: format!("8:orgid:{}", identity.object_id),
            display_name: identity.display_name,
            endpoint_id: endpoint.endpoint_id,
            participant_id: uuid::Uuid::new_v4().to_string(),
            language_id: "en-gb".into(),
        };
        let base = endpoint
            .trouter_uri
            .strip_suffix("unifiedPresenceService")
            .unwrap_or(&endpoint.trouter_uri)
            .trim_end_matches('/');
        let call_id = uuid::Uuid::new_v4().to_string();
        let links = CallbackLinks::new(&format!("{base}/"), &call_id);
        let acknowledgement = acceptance_acknowledgement(&links).to_string();
        let replier = realtime.callback_replier();
        let (tx, events) = mpsc::channel(64);
        let (stop, mut stop_rx) = oneshot::channel();
        let pump = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    event = realtime.recv() => {
                        if event.is_none() { break; }
                    }
                    callback = incoming.recv() => {
                        let Some(callback) = callback else { break };
                        let ours = callback_call_id(&callback.path).as_deref() == Some(&call_id);
                        let reply_body = if ours && is_acceptance_callback(&callback.path) {
                            acknowledgement.as_str()
                        } else {
                            ""
                        };
                        replier.reply(callback.request_id, 200, reply_body);
                        if ours && !roster_only
                            && let Ok(body) = decode_body(&callback)
                            && let Ok((_, event)) = classify(&callback.path, body)
                            && tx.try_send(event).is_err()
                        {
                            break;
                        }
                    }
                }
            }
            realtime.stop().await;
        });

        Ok(Self {
            api: Arc::new(Signaling::new(
                session.clone(),
                session.clone(),
                TenantRouting::default(),
                Timeline::new(),
            )),
            session,
            participant,
            links,
            events,
            stop: Some(stop),
            pump: Some(pump),
        })
    }

    pub async fn resolve_target(
        &self,
        meeting_data: Option<&Value>,
        join_url: &str,
    ) -> Result<MeetingTarget> {
        if let Some(data) = meeting_data.filter(|data| data.get("meetingCode").is_some()) {
            let (target, conversation) = self
                .api
                .resolve_meeting(&self.participant, &self.links, data)
                .await?;
            let _ = self
                .api
                .leave(&conversation, &self.participant, LeaveReason::Cancel)
                .await;
            return Ok(target);
        }

        target_from_join_url(join_url)
            .ok_or_else(|| Error::Signaling("meeting link has no meeting coordinates".into()))
    }

    pub async fn join_with_offer(
        &self,
        target: MeetingTarget,
        offer: &TeamsRtcOffer,
        media_leg_id: &str,
        modalities: &[String],
    ) -> Result<Conversation> {
        let subscribed = self
            .api
            .subscribe_meeting(&self.participant, &self.links, &target)
            .await?;
        let invitation = Invitation {
            from: &self.participant,
            offer_sdp: &offer.wire.sdp,
            media_leg_id,
            callbacks: &self.links,
            target: &InviteTarget::Meeting(target),
            modalities,
            direct: true,
        };
        match self.api.join_meeting(&subscribed, &invitation).await {
            Ok(joined) => Ok(joined),
            Err(error) => {
                let _ = self
                    .api
                    .leave(&subscribed, &self.participant, LeaveReason::Cancel)
                    .await;
                Err(error)
            }
        }
    }

    pub async fn preview_roster(
        &self,
        meeting_data: Option<&Value>,
        join_url: &str,
    ) -> Result<Vec<RosterEntry>> {
        let conversation = self.roster_conversation(meeting_data, join_url).await?;
        let mut roster = Roster::default();
        if let Some(snapshot) = conversation.roster.as_ref() {
            roster.apply_snapshot(snapshot);
        }
        let people = roster
            .entries()
            .into_iter()
            .filter(|person| person.mri != self.participant.mri && !person.in_lobby)
            .collect();
        let _ = self
            .api
            .leave(&conversation, &self.participant, LeaveReason::Cancel)
            .await;
        Ok(people)
    }

    async fn roster_conversation(
        &self,
        meeting_data: Option<&Value>,
        join_url: &str,
    ) -> Result<Conversation> {
        if let Some(data) = meeting_data.filter(|data| data.get("meetingCode").is_some()) {
            match self
                .api
                .resolve_meeting(&self.participant, &self.links, data)
                .await
            {
                Ok((_, conversation)) => return Ok(conversation),
                Err(error) if target_from_join_url(join_url).is_none() => return Err(error),
                Err(_) => {}
            }
        }
        let target = target_from_join_url(join_url)
            .ok_or_else(|| Error::Signaling("meeting link has no meeting coordinates".into()))?;
        self.api
            .subscribe_meeting(&self.participant, &self.links, &target)
            .await
    }

    /// Uses the same TRAP grant, scoped session, region and UDP port as the
    /// existing Teams signaling contract. DNS selects an IPv4 relay for now.
    pub async fn open_rtc_peer(&self) -> std::result::Result<RtcPeer, crate::errors::AppError> {
        async fn connect(session: &Session) -> std::io::Result<RtcPeer> {
            let relay = fetch_relay_grant(session)
                .await
                .map_err(std::io::Error::other)?;
            let server = lookup_host((DEFAULT_RELAY_HOST, 3478))
                .await?
                .find(std::net::SocketAddr::is_ipv4)
                .ok_or_else(|| std::io::Error::other("Teams TURN has no IPv4 address"))?;
            // A connected UDP socket determines the local interface without
            // sending a packet. Keep it owned until the peer has its socket.
            let route = UdpSocket::bind("0.0.0.0:0").await?;
            route.connect(server).await?;
            let mut local = route.local_addr()?;
            local.set_port(0);
            RtcPeer::bind_relay(
                local,
                TurnGrant {
                    server,
                    username: relay.credentials.username,
                    password: relay.credentials.password,
                    realm: relay.credentials.realm,
                },
            )
            .await
        }

        timeout(SIGNALING_TIMEOUT, connect(&self.session))
            .await
            .map_err(|_| crate::errors::AppError::new("meeting_relay", "Teams TURN timed out"))?
            .map_err(|error| crate::errors::AppError::new("meeting_relay", error.to_string()))
    }

    pub async fn close(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(pump) = self.pump.take() {
            let _ = pump.await;
        }
    }
}

impl Drop for MeetingSignaling {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}
