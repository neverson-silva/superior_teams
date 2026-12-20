//! Connects two real WebRTC peers over loopback without a Teams account or media devices.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use bytes::Bytes;
use rtc::rtp_transceiver::rtp_sender::{
    RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters,
    RtpCodecKind,
};
use rtc_media::Sample;
use rtc_rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use tokio::{
    sync::mpsc,
    time::{interval, timeout},
};
use webrtc::{
    media_stream::{
        MediaStreamTrack,
        track_local::static_sample::TrackLocalStaticSample,
        track_remote::{TrackRemote, TrackRemoteEvent},
    },
    peer_connection::{
        MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler,
        RTCIceGatheringState, RTCPeerConnectionState, Registry, StatsSelector,
        register_default_interceptors,
    },
};

const DEADLINE: Duration = Duration::from_secs(10);
const AUDIO_SSRC: u32 = 42;
const VIDEO_SSRC: u32 = 43;
const AUDIO_PT: u8 = 111;
const VIDEO_PT: u8 = 102;
const OPUS_SILENCE: &[u8] = &[0xf8, 0xff, 0xfe];
// Synthetic Annex-B NAL. This checks transport and packetization, not H.264 decoding.
const H264_NAL: &[u8] = &[0x65, 0x88, 0x84, 0x21];
const H264_ANNEX_B: &[u8] = &[0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21];

struct Handler {
    gathered: mpsc::Sender<()>,
    connected: mpsc::Sender<()>,
    tracks: mpsc::Sender<Arc<dyn TrackRemote>>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            let _ = self.gathered.try_send(());
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        if state == RTCPeerConnectionState::Connected {
            let _ = self.connected.try_send(());
        }
    }

    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        self.tracks
            .try_send(track)
            .expect("the loopback negotiated exactly two remote tracks");
    }
}

struct Events {
    gathered: mpsc::Receiver<()>,
    connected: mpsc::Receiver<()>,
    tracks: mpsc::Receiver<Arc<dyn TrackRemote>>,
}

async fn build_peer() -> (impl PeerConnection, Events) {
    let (gathered_tx, gathered) = mpsc::channel(1);
    let (connected_tx, connected) = mpsc::channel(1);
    let (tracks_tx, tracks) = mpsc::channel(2);
    let mut media = MediaEngine::default();
    media
        .register_codec(
            RTCRtpCodecParameters {
                rtp_codec: audio_codec(),
                payload_type: AUDIO_PT,
                ..Default::default()
            },
            RtpCodecKind::Audio,
        )
        .unwrap();
    media
        .register_codec(
            RTCRtpCodecParameters {
                rtp_codec: video_codec(),
                payload_type: VIDEO_PT,
                ..Default::default()
            },
            RtpCodecKind::Video,
        )
        .unwrap();
    let registry = register_default_interceptors(Registry::new(), &mut media).unwrap();
    let peer = PeerConnectionBuilder::new()
        .with_media_engine(media)
        .with_interceptor_registry(registry)
        .with_handler(Arc::new(Handler {
            gathered: gathered_tx,
            connected: connected_tx,
            tracks: tracks_tx,
        }))
        .with_udp_addrs(vec!["127.0.0.1:0"])
        .build()
        .await
        .unwrap();
    (
        peer,
        Events {
            gathered,
            connected,
            tracks,
        },
    )
}

fn audio_codec() -> RTCRtpCodec {
    RTCRtpCodec {
        mime_type: "audio/opus".into(),
        clock_rate: 48_000,
        channels: 2,
        ..Default::default()
    }
}

fn video_codec() -> RTCRtpCodec {
    RTCRtpCodec {
        mime_type: "video/H264".into(),
        clock_rate: 90_000,
        sdp_fmtp_line: "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f"
            .into(),
        ..Default::default()
    }
}

fn local_track(
    id: &str,
    kind: RtpCodecKind,
    ssrc: u32,
    codec: RTCRtpCodec,
) -> Arc<TrackLocalStaticSample> {
    let track = MediaStreamTrack::new(
        "loopback".to_owned(),
        id.to_owned(),
        id.to_owned(),
        kind,
        vec![RTCRtpEncodingParameters {
            rtp_coding_parameters: RTCRtpCodingParameters {
                ssrc: Some(ssrc),
                ..Default::default()
            },
            codec,
            ..Default::default()
        }],
    );
    Arc::new(TrackLocalStaticSample::new(Instant::now(), track).unwrap())
}

#[tokio::test]
async fn encoded_samples_and_pli_cross_real_webrtc_connections() {
    // Repeat negotiation and close with fresh peers in the same Tokio runtime.
    for _ in 0..2 {
        let (sender, mut sender_events) = build_peer().await;
        let (receiver, mut receiver_events) = build_peer().await;
        let result = timeout(
            DEADLINE,
            exercise_connection(&sender, &mut sender_events, &receiver, &mut receiver_events),
        )
        .await;

        timeout(DEADLINE, async {
            tokio::try_join!(sender.close(), receiver.close())
        })
        .await
        .expect("peer drivers close within the deadline")
        .unwrap();
        result.expect("ICE, RTP and RTCP complete within the deadline");
        assert!(sender.create_offer(None).await.is_err());
        assert!(receiver.create_offer(None).await.is_err());
    }
}

async fn exercise_connection(
    sender: &impl PeerConnection,
    sender_events: &mut Events,
    receiver: &impl PeerConnection,
    receiver_events: &mut Events,
) {
    let audio = local_track("audio", RtpCodecKind::Audio, AUDIO_SSRC, audio_codec());
    let video = local_track("video", RtpCodecKind::Video, VIDEO_SSRC, video_codec());
    sender.add_track(audio.clone()).await.unwrap();
    sender.add_track(video.clone()).await.unwrap();

    let offer = sender.create_offer(None).await.unwrap();
    sender.set_local_description(offer).await.unwrap();
    sender_events.gathered.recv().await.unwrap();
    receiver
        .set_remote_description(sender.local_description().await.unwrap())
        .await
        .unwrap();
    let answer = receiver.create_answer(None).await.unwrap();
    receiver.set_local_description(answer).await.unwrap();
    receiver_events.gathered.recv().await.unwrap();
    sender
        .set_remote_description(receiver.local_description().await.unwrap())
        .await
        .unwrap();
    sender_events.connected.recv().await.unwrap();
    receiver_events.connected.recv().await.unwrap();

    audio
        .sample_writer(AUDIO_SSRC, AUDIO_PT)
        .write_sample(&Sample {
            data: Bytes::from_static(OPUS_SILENCE),
            duration: Duration::from_millis(20),
            ..Sample::new(Instant::now())
        })
        .await
        .unwrap();
    video
        .sample_writer(VIDEO_SSRC, VIDEO_PT)
        .write_sample(&Sample {
            data: Bytes::from_static(H264_ANNEX_B),
            duration: Duration::from_millis(33),
            ..Sample::new(Instant::now())
        })
        .await
        .unwrap();

    let mut audio_seen = false;
    let mut video_track = None;
    for _ in 0..2 {
        let track = receiver_events.tracks.recv().await.unwrap();
        while let Some(event) = track.poll().await {
            if let TrackRemoteEvent::OnRtpPacket(packet) = event {
                match packet.header.ssrc {
                    AUDIO_SSRC => {
                        assert!(!audio_seen);
                        assert_eq!(packet.header.payload_type, AUDIO_PT);
                        assert_eq!(packet.payload.as_ref(), OPUS_SILENCE);
                        audio_seen = true;
                    }
                    VIDEO_SSRC => {
                        assert!(video_track.is_none());
                        assert_eq!(packet.header.payload_type, VIDEO_PT);
                        assert!(packet.header.marker);
                        assert_eq!(packet.payload.as_ref(), H264_NAL);
                        video_track = Some(track.clone());
                    }
                    ssrc => panic!("unexpected remote SSRC {ssrc}"),
                }
                break;
            }
        }
    }
    assert!(audio_seen);
    video_track
        .expect("H.264 RTP reaches the remote video track")
        .write_rtcp(vec![Box::new(PictureLossIndication {
            sender_ssrc: 0,
            media_ssrc: VIDEO_SSRC,
        })])
        .await
        .unwrap();

    // RTCP delivery is asynchronous. The sender's counter proves the feedback
    // crossed the connection instead of merely being accepted by write_rtcp.
    let mut stats_poll = interval(Duration::from_millis(10));
    loop {
        stats_poll.tick().await;
        let stats = sender.get_stats(Instant::now(), StatsSelector::None).await;
        if stats.outbound_rtp_streams().any(|entry| {
            entry.sent_rtp_stream_stats.rtp_stream_stats.ssrc == VIDEO_SSRC && entry.pli_count > 0
        }) {
            break;
        }
    }
}
