//! Resolve the Teams relay before handing it off to the WebRTC driver.

use std::{io, net::SocketAddr, time::Duration};

use rtc_stun::{
    addr::AlternateServer,
    attributes::{ATTR_ALTERNATE_SERVER, ATTR_FINGERPRINT, ATTR_NONCE, ATTR_REALM},
    error_code::ErrorCodeAttribute,
    fingerprint::FINGERPRINT,
    message::{CLASS_ERROR_RESPONSE, Getter, Message as StunMessage, TransactionId},
};
use rtc_turn::proto::{PROTO_UDP, allocate_request, reqtrans::RequestedTransport};

/// Resolve the commercial TURN front door's RFC 8656 `300 Try Alternate`
/// before giving the server to the webrtc-rs driver. The driver's TURN client
/// handles allocation/authentication/refresh; this probe sends no credentials.
pub async fn resolve_relay_server(
    mut server: SocketAddr,
    generation: u64,
    operation: &str,
) -> io::Result<SocketAddr> {
    let mut visited = std::collections::HashSet::new();
    for hop in 0..4 {
        if !visited.insert(server) {
            return Err(io::Error::other("Teams TURN redirect loop"));
        }
        let socket = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
        socket.connect(server).await?;
        let mut request = StunMessage::new();
        request
            .build(&[
                Box::new(TransactionId::new()),
                Box::new(allocate_request()),
                Box::new(RequestedTransport {
                    protocol: PROTO_UDP,
                }),
                Box::new(FINGERPRINT),
            ])
            .map_err(io::Error::other)?;
        let mut buffer = [0_u8; 4096];
        let mut answer = None;
        for attempt in 0..3 {
            socket.send(&request.raw).await?;
            let received = tokio::time::timeout(
                Duration::from_millis(500_u64 << attempt),
                socket.recv(&mut buffer),
            )
            .await;
            let size = match received {
                Ok(result) => result?,
                Err(_) => continue,
            };
            let mut response = StunMessage::new();
            response.raw = buffer[..size].to_vec();
            response.decode().map_err(io::Error::other)?;
            if response.transaction_id != request.transaction_id {
                continue;
            }
            if response.typ.method != request.typ.method
                || response.typ.class != CLASS_ERROR_RESPONSE
            {
                return Err(io::Error::other("Unexpected Teams TURN discovery response"));
            }
            if response.get(ATTR_FINGERPRINT).is_ok() {
                FINGERPRINT.check(&response).map_err(io::Error::other)?;
            }
            answer = Some(response);
            break;
        }
        let response = answer.ok_or_else(|| {
            io::Error::new(io::ErrorKind::TimedOut, "Teams TURN discovery timed out")
        })?;
        let mut error = ErrorCodeAttribute::default();
        error.get_from(&response).map_err(io::Error::other)?;
        crate::startup_trace::meeting_event(
            "meeting_turn_discovery",
            generation,
            operation,
            &format!("hop={hop} status={}", error.code.0),
        );
        let realm = response.get(ATTR_REALM).map_err(io::Error::other)?;
        if std::str::from_utf8(&realm)
            .ok()
            .map(|realm| realm.trim_matches('"'))
            != Some("rtcmedia")
        {
            return Err(io::Error::other("Unexpected Teams TURN realm"));
        }
        match error.code.0 {
            401 => {
                response.get(ATTR_NONCE).map_err(io::Error::other)?;
                return Ok(server);
            }
            300 => {
                let mut alternate = AlternateServer::default();
                alternate
                    .get_from_as(&response, ATTR_ALTERNATE_SERVER)
                    .map_err(io::Error::other)?;
                let std::net::IpAddr::V4(ip) = alternate.ip else {
                    return Err(io::Error::other(
                        "Teams TURN redirect has an unsupported address family",
                    ));
                };
                if alternate.port == 0
                    || ip.is_unspecified()
                    || ip.is_loopback()
                    || ip.is_private()
                    || ip.is_link_local()
                    || ip.is_multicast()
                    || ip.is_broadcast()
                {
                    return Err(io::Error::other(
                        "Teams TURN redirect has an invalid relay address",
                    ));
                }
                server = SocketAddr::new(alternate.ip, alternate.port);
            }
            _ => {
                return Err(io::Error::other(format!(
                    "Teams TURN discovery failed with code {}",
                    error.code.0
                )));
            }
        }
    }
    Err(io::Error::other("Teams TURN redirect limit exceeded"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtc_stun::{
        error_code::{CODE_TRY_ALTERNATE, CODE_UNAUTHORIZED, ErrorCode},
        message::{CLASS_REQUEST, METHOD_ALLOCATE, MessageType, Setter},
        textattrs::TextAttribute,
    };
    use tokio::net::UdpSocket;

    async fn reply(socket: UdpSocket, code: ErrorCode, alternate: Option<SocketAddr>) {
        let mut bytes = [0; 256];
        let (size, source) = socket.recv_from(&mut bytes).await.unwrap();
        let mut request = StunMessage::new();
        request.unmarshal_binary(&bytes[..size]).unwrap();
        assert_eq!(
            request.typ,
            MessageType::new(METHOD_ALLOCATE, CLASS_REQUEST)
        );

        let response_type = MessageType::new(METHOD_ALLOCATE, CLASS_ERROR_RESPONSE);
        let error = ErrorCodeAttribute {
            code,
            reason: Vec::new(),
        };
        let realm = TextAttribute::new(ATTR_REALM, "rtcmedia".to_owned());
        let nonce = TextAttribute::new(ATTR_NONCE, "fixture-nonce".to_owned());
        let setters: Vec<Box<dyn Setter>> = vec![
            Box::new(request.transaction_id),
            Box::new(response_type),
            Box::new(error),
            Box::new(realm),
            Box::new(nonce),
        ];
        let mut response = StunMessage::new();
        response.build(&setters).unwrap();
        if let Some(alternate) = alternate {
            AlternateServer {
                ip: alternate.ip(),
                port: alternate.port(),
            }
            .add_to_as(&mut response, ATTR_ALTERNATE_SERVER)
            .unwrap();
        }
        FINGERPRINT.add_to(&mut response).unwrap();
        socket.send_to(&response.raw, source).await.unwrap();
    }

    #[tokio::test]
    async fn accepts_teams_turn_challenge() {
        let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = relay.local_addr().unwrap();
        let ((), resolved) = tokio::join!(
            reply(relay, CODE_UNAUTHORIZED, None),
            resolve_relay_server(address, 0, "test"),
        );
        assert_eq!(resolved.unwrap(), address);
    }

    #[tokio::test]
    async fn refuses_turn_redirect_to_loopback() {
        let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = relay.local_addr().unwrap();
        let redirect = "127.0.0.1:3478".parse().unwrap();
        let ((), resolved) = tokio::join!(
            reply(relay, CODE_TRY_ALTERNATE, Some(redirect)),
            resolve_relay_server(address, 0, "test"),
        );
        assert_eq!(
            resolved.unwrap_err().to_string(),
            "Teams TURN redirect has an invalid relay address"
        );
    }
}
