// Copyright (c) 2026 Daniel Däschle
// SPDX-License-Identifier: MIT
// Adapted from the meeting transport in Superior Teams. See
// crates/app-desktop/src-tauri/teams-signaling/LICENSE for the MIT terms.

use std::{
    io,
    net::SocketAddr,
    time::{Duration, Instant},
};

use rtc::{
    crypto,
    peer_connection::transport::{
        CandidateConfig, CandidateRelayConfig, RTCIceCandidate, RTCIceCandidateInit,
    },
    sansio::Protocol,
    shared::{TaggedBytesMut, TransportContext, TransportProtocol, error::Error},
    turn::client::{Client, ClientConfig, Event},
};
use tokio::net::UdpSocket;

/// A grant obtained by the signaling layer. Credentials stay in the backend.
pub struct TurnGrant {
    pub server: SocketAddr,
    pub username: String,
    pub password: String,
    pub realm: String,
}

pub(super) struct TurnRelay {
    client: Client,
    server: SocketAddr,
    address: SocketAddr,
}

impl TurnRelay {
    pub(super) async fn allocate(socket: &UdpSocket, grant: TurnGrant) -> io::Result<Self> {
        const ALLOCATION_TIMEOUT: Duration = Duration::from_secs(8);
        let local = socket.local_addr()?;
        let mut client = Client::new(
            ClientConfig {
                turn_serv_addr: grant.server.to_string(),
                local_addr: local,
                transport_protocol: TransportProtocol::UDP,
                username: grant.username,
                password: grant.password,
                realm: grant.realm,
                allocation_refresh_interval_cap: Some(Duration::from_secs(30)),
                ..Default::default()
            },
            crypto::default_provider().map_err(io::Error::other)?,
        )
        .map_err(io::Error::other)?;
        let allocation = client.allocate(Instant::now()).map_err(io::Error::other)?;

        let address = tokio::time::timeout(ALLOCATION_TIMEOUT, async {
            let mut buffer = [0_u8; 2048];
            loop {
                while let Some(message) = client.poll_write() {
                    socket.send_to(&message.message, message.transport.peer_addr).await?;
                }
                while let Some(event) = client.poll_event() {
                    match event {
                        Event::AllocateResponse(transaction, address) if transaction == allocation => return Ok(address),
                        Event::AllocateError(transaction, error) if transaction == allocation => {
                            return Err(io::Error::other(error));
                        }
                        Event::TransactionTimeout(transaction) if transaction == allocation => {
                            return Err(io::Error::new(io::ErrorKind::TimedOut, "TURN allocation expired"));
                        }
                        _ => {}
                    }
                }
                tokio::select! {
                    result = socket.recv_from(&mut buffer) => {
                        let (len, from) = result?;
                        if from == grant.server {
                            client.handle_read(super::datagram(local, from, &buffer[..len])).map_err(io::Error::other)?;
                        }
                    }
                    _ = super::protocol_timeout(client.poll_timeout()) => {
                        client.handle_timeout(Instant::now()).map_err(io::Error::other)?;
                    }
                }
            }
        }).await??;
        Ok(Self {
            client,
            server: grant.server,
            address,
        })
    }

    pub(super) fn candidate(&self, local: SocketAddr) -> io::Result<RTCIceCandidateInit> {
        let url = format!("turn:{}?transport=udp", self.server);
        let candidate = CandidateRelayConfig {
            base_config: CandidateConfig {
                address: self.address.ip().to_string(),
                port: self.address.port(),
                component: 1,
                network: "udp".into(),
                ..Default::default()
            },
            rel_addr: local.ip().to_string(),
            rel_port: local.port(),
            url: Some(url.clone()),
        }
        .new_candidate_relay()
        .map_err(io::Error::other)?;
        let mut candidate = RTCIceCandidate::from(&candidate)
            .to_json()
            .map_err(io::Error::other)?;
        candidate.url = Some(url);
        Ok(candidate)
    }

    pub(super) fn enqueue(&mut self, packet: TaggedBytesMut) -> io::Result<()> {
        if packet.transport.local_addr != self.address {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ICE selected an address outside the TURN allocation",
            ));
        }
        let peer = packet.transport.peer_addr;
        let now = Instant::now();
        let mut relay = self.client.relay(self.address).map_err(io::Error::other)?;
        match relay.send_to(now, &packet.message, peer) {
            Ok(()) => Ok(()),
            Err(Error::ErrNoPermission) => {
                // ICE retransmits the first connectivity check after permission.
                // Holding those checks would duplicate them and require another queue.
                relay
                    .create_permission(now, peer)
                    .map_err(io::Error::other)?;
                Ok(())
            }
            Err(error) => Err(io::Error::other(error)),
        }
    }

    pub(super) fn receive(&mut self, packet: TaggedBytesMut) {
        if packet.transport.peer_addr == self.server {
            let _ = self.client.handle_read(packet);
        }
    }

    pub(super) fn poll_read(&mut self) -> io::Result<Option<TaggedBytesMut>> {
        while let Some(event) = self.client.poll_event() {
            match event {
                Event::DataIndicationOrChannelData(_, peer_addr, message) => {
                    return Ok(Some(TaggedBytesMut {
                        now: Instant::now(),
                        transport: TransportContext {
                            local_addr: self.address,
                            peer_addr,
                            ecn: None,
                            transport_protocol: TransportProtocol::UDP,
                        },
                        message,
                    }));
                }
                Event::CreatePermissionError(_, error) => return Err(io::Error::other(error)),
                _ => {}
            }
        }
        Ok(None)
    }

    pub(super) fn poll_write(&mut self) -> Option<TaggedBytesMut> {
        self.client.poll_write()
    }

    pub(super) fn poll_timeout(&mut self) -> Option<Instant> {
        self.client.poll_timeout()
    }

    pub(super) fn handle_timeout(&mut self, now: Instant) -> io::Result<()> {
        self.client.handle_timeout(now).map_err(io::Error::other)
    }

    pub(super) fn close(&mut self) -> io::Result<()> {
        self.client
            .relay(self.address)
            .map_err(io::Error::other)?
            .close(Instant::now())
            .map_err(io::Error::other)
    }
}
