use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};

use bytes::{Bytes, BytesMut};
use superiorteams_media_engine::core::codec::{
    EncodedVideoPacket, EncodedVideoPacketMetadata, EncodedVideoStreamConfig, VideoCodec,
};
use tauri_app_lib::meeting_rtc::{
    Codec, ConnectionState, Event, H264Track, MediaPacket, RtcPeer, TurnGrant,
};

const LOOPBACK: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0));

#[tokio::test]
async fn rust_rtc_negotiates_and_exchanges_audio_video_and_control() -> io::Result<()> {
    tokio::time::timeout(Duration::from_secs(12), async {
        let caller = RtcPeer::bind(LOOPBACK).await?;
        let callee = RtcPeer::bind(LOOPBACK).await?;
        exchange(caller, callee, "host").await
    })
    .await?
}

#[tokio::test]
#[ignore = "requires an authenticated local UDP TURN server, see tests/fixtures/turn"]
async fn rust_rtc_relays_audio_video_and_control_through_turn() -> io::Result<()> {
    let address = std::env::var("SUPERIORTEAMS_TEST_TURN_ADDRESS")
        .map_err(io::Error::other)?
        .parse::<SocketAddr>()
        .map_err(io::Error::other)?;
    if !address.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "TURN integration test requires a loopback server",
        ));
    }
    let grant = || TurnGrant {
        server: address,
        username: "rtc-test".into(),
        password: "local-fixture".into(),
        realm: "superiorteams.test".into(),
    };
    tokio::time::timeout(Duration::from_secs(15), async {
        let rejected = RtcPeer::bind_relay(
            LOOPBACK,
            TurnGrant {
                password: "wrong-fixture-password".into(),
                ..grant()
            },
        )
        .await;
        match rejected {
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::Other, "{error}"),
            Ok(_) => panic!("the TURN server accepted invalid credentials"),
        }
        let (caller, callee) = tokio::try_join!(
            RtcPeer::bind_relay(LOOPBACK, grant()),
            RtcPeer::bind_relay(LOOPBACK, grant()),
        )?;
        exchange(caller, callee, "relay").await
    })
    .await?
}

async fn exchange(
    mut caller: RtcPeer,
    mut callee: RtcPeer,
    candidate_type: &str,
) -> io::Result<()> {
    let microphone = caller.add_track("caller", "microphone", Codec::Opus)?;
    let mut remote_video = H264Track::attach(&mut callee, "callee", "camera")?;
    caller.add_track("caller", "camera", Codec::H264)?;
    callee.add_track("callee", "microphone", Codec::Opus)?;
    caller.create_channel("control")?;

    let offer = caller.create_offer()?;
    assert!(offer.contains("a=fingerprint:"));
    assert!(offer.contains("a=ice-ufrag:"));
    assert_only_candidate_type(&offer, candidate_type);
    callee.set_remote_offer(offer)?;
    let answer = callee.create_answer()?;
    assert_only_candidate_type(&answer, candidate_type);
    caller.set_remote_answer(answer)?;

    let (control, remote_control) =
        tokio::try_join!(connected(&mut caller), connected(&mut callee))?;

    // Synthetic codec bytes verify the transport and length-prefixed bridge.
    let audio = Bytes::from_static(&[0xf8, 0xff, 0xfe]);
    let sps = vec![0x67, 0x42, 0xe0, 0x1f];
    let pps = vec![0x68, 0xce, 0x06];
    let config = EncodedVideoStreamConfig::new(
        VideoCodec::H264,
        640,
        360,
        4,
        vec![sps.clone(), pps.clone()],
    )
    .map_err(io::Error::other)?;
    let mut video_nal = vec![0x55; 1500];
    video_nal[0] = 0x65;
    let mut video_sample = (video_nal.len() as u32).to_be_bytes().to_vec();
    video_sample.extend_from_slice(&video_nal);
    let video = EncodedVideoPacket::new(
        EncodedVideoPacketMetadata {
            sequence: 2,
            timestamp_ns: 33_333_333,
            duration_ns: 33_333_333,
            keyframe: Some(true),
        },
        video_sample,
    )
    .map_err(io::Error::other)?;
    caller
        .send_media(microphone, packet(123, 960, audio.clone()))
        .await?;
    remote_video
        .send_access_unit(&mut callee, &config, &video)
        .await?;
    caller
        .send_channel_data(control, BytesMut::from(&b"meeting-control"[..]))
        .await?;

    let (received_video, received_audio) = tokio::try_join!(
        receive_access_unit(&mut caller),
        receive_media_and_control(&mut callee, remote_control)
    )?;
    assert_eq!(
        received_audio,
        ("microphone".to_owned(), packet(123, 960, audio))
    );
    assert_eq!(received_video.len(), 3);
    let mut parameter_payload = vec![0x78, 0, sps.len() as u8];
    parameter_payload.extend(sps);
    parameter_payload.extend([0, pps.len() as u8]);
    parameter_payload.extend(pps);
    assert_eq!(received_video[0].payload, parameter_payload);
    assert_eq!(received_video[1].payload[..2], [0x7c, 0x85]);
    assert_eq!(received_video[2].payload[..2], [0x7c, 0x45]);
    assert_eq!(
        [
            &received_video[1].payload[2..],
            &received_video[2].payload[2..]
        ]
        .concat(),
        video_nal[1..]
    );
    assert!(
        received_video
            .windows(2)
            .all(|pair| pair[0].timestamp == pair[1].timestamp
                && pair[0].sequence.wrapping_add(1) == pair[1].sequence)
    );

    tokio::try_join!(caller.close(), callee.close())?;
    Ok(())
}

fn assert_only_candidate_type(sdp: &str, expected: &str) {
    let candidates: Vec<_> = sdp
        .lines()
        .filter(|line| line.starts_with("a=candidate:"))
        .collect();
    assert!(!candidates.is_empty());
    assert!(candidates.iter().all(|line| {
        line.split_ascii_whitespace()
            .skip_while(|field| *field != "typ")
            .nth(1)
            == Some(expected)
    }));
}

fn packet(sequence: u16, timestamp: u32, payload: Bytes) -> MediaPacket {
    MediaPacket {
        sequence,
        timestamp,
        marker: true,
        payload,
    }
}

async fn connected(peer: &mut RtcPeer) -> io::Result<usize> {
    let mut connected = false;
    let mut channel = None;
    loop {
        match peer.next_event().await? {
            Event::Connection(ConnectionState::Connected) => connected = true,
            Event::Connection(ConnectionState::Failed) => {
                return Err(io::Error::other("peer negotiation failed"));
            }
            Event::ChannelOpen(id) => channel = Some(id),
            _ => {}
        }
        if connected && let Some(id) = channel {
            return Ok(id);
        }
    }
}

async fn receive_access_unit(peer: &mut RtcPeer) -> io::Result<Vec<MediaPacket>> {
    let mut packets = Vec::new();
    loop {
        if let Event::Media { track_id, packet } = peer.next_event().await? {
            assert_eq!(track_id, "camera");
            let complete = packet.marker;
            packets.push(packet);
            if complete {
                return Ok(packets);
            }
        }
    }
}

async fn receive_media_and_control(
    peer: &mut RtcPeer,
    control: usize,
) -> io::Result<(String, MediaPacket)> {
    let mut received_media = None;
    let mut received_control = false;
    loop {
        match peer.next_event().await? {
            Event::Media { track_id, packet } => received_media = Some((track_id, packet)),
            Event::ChannelData { id, payload } if id == control => {
                assert_eq!(payload, &b"meeting-control"[..]);
                received_control = true;
            }
            _ => {}
        }
        if received_control && let Some(media) = received_media.take() {
            return Ok(media);
        }
    }
}
