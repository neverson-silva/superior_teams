use crate::sdp::{self, Attribute};

pub fn teams_candidate(browser: &str) -> Option<String> {
    let line = browser
        .trim()
        .trim_start_matches("a=")
        .trim_start_matches("candidate:");
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let [
        foundation,
        component,
        transport,
        priority,
        address,
        port,
        "typ",
        kind,
        rest @ ..,
    ] = tokens.as_slice()
    else {
        return None;
    };
    if address.ends_with(".local") {
        return None;
    }
    let mut related = Vec::new();
    let mut tcp_type = None;
    for pair in rest.chunks(2) {
        match pair {
            ["raddr", value] | ["rport", value] => related.push(format!("{} {value}", pair[0])),
            ["tcptype", value] => tcp_type = Some(*value),
            _ => {}
        }
    }
    let transport = match (transport.to_ascii_lowercase().as_str(), tcp_type) {
        ("udp", _) => "UDP",
        ("tcp", Some("active")) => "TCP-ACT",
        ("tcp", Some("passive")) => "TCP-PASS",
        ("tcp", Some("so")) => "TCP-SO",
        _ => return None,
    };
    let mut text =
        format!("{foundation} {component} {transport} {priority} {address} {port} typ {kind}");
    for part in related {
        text.push(' ');
        text.push_str(&part);
    }
    Some(text)
}

fn candidate_ufrag(browser: &str) -> Option<&str> {
    let tokens: Vec<&str> = browser.split_whitespace().collect();
    tokens
        .windows(2)
        .find(|pair| pair[0] == "ufrag")
        .map(|pair| pair[1])
}

pub fn is_udp_relay(browser: &str) -> bool {
    let lower = browser.to_ascii_lowercase();
    lower.contains(" udp ") && lower.contains(" typ relay")
}

struct DefaultAddress {
    address: String,
    port: String,
}

fn default_address(candidates: &[String]) -> Option<DefaultAddress> {
    let rank = |kind: &str| match kind {
        "relay" => 0,
        "srflx" => 1,
        _ => 2,
    };
    candidates
        .iter()
        .filter_map(|candidate| {
            let tokens: Vec<&str> = candidate.split_whitespace().collect();
            (tokens.get(1) == Some(&"1")).then_some(())?;
            let transport_rank = if tokens.get(2) == Some(&"UDP") { 0 } else { 1 };
            Some((
                (transport_rank, rank(tokens.get(7)?)),
                tokens.get(4)?.to_string(),
                tokens.get(5)?.to_string(),
            ))
        })
        .min_by_key(|(rank, _, _)| *rank)
        .map(|(_, address, port)| DefaultAddress { address, port })
}

fn connection_for(address: &str) -> String {
    if address.contains(':') {
        format!("IN IP6 {address}")
    } else {
        format!("IN IP4 {address}")
    }
}

/// Replaces the placeholder transport of a signaled SDP with the gathered candidates, for a peer that is not the mixer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdpKind {
    Offer,
    Answer,
}

fn settled_role(sdp: &str) -> Option<&str> {
    sdp.lines()
        .filter_map(|line| line.trim_end_matches('\r').strip_prefix("a=setup:"))
        .find(|role| matches!(*role, "active" | "passive"))
}

/// The DTLS role this side took in the last negotiation; Teams keeps it in re-offers instead of `actpass`.
pub fn negotiated_setup(local_sdp: Option<&str>, remote_sdp: Option<&str>) -> Option<String> {
    if let Some(role) = local_sdp.and_then(settled_role) {
        return Some(role.to_owned());
    }
    match remote_sdp.and_then(settled_role)? {
        "active" => Some("passive".to_owned()),
        _ => Some("active".to_owned()),
    }
}

pub fn with_candidates(
    teams_sdp: &str,
    browser_candidates: &[String],
    kind: SdpKind,
) -> crate::error::Result<String> {
    let mut description = sdp::parse(teams_sdp)?;
    let ufrag = description
        .media
        .first()
        .and_then(|media| media.value("ice-ufrag"))
        .map(str::to_owned);
    let candidates: Vec<String> = browser_candidates
        .iter()
        .filter(|candidate| {
            ufrag
                .as_deref()
                .is_none_or(|ufrag| candidate_ufrag(candidate).is_none_or(|own| own == ufrag))
        })
        .filter_map(|candidate| teams_candidate(candidate))
        .collect();
    let Some(default) = default_address(&candidates) else {
        return Ok(teams_sdp.to_owned());
    };
    let connection = connection_for(&default.address);
    if description.session.connection.is_some() {
        description.session.connection = Some(connection.clone());
    }
    for media in &mut description.media {
        if media.port == "0" {
            continue;
        }
        media.port = default.port.clone();
        media.connection = Some(connection.clone());
        let carried_candidates = media
            .attributes
            .iter()
            .any(|attribute| attribute.name == "candidate");
        let mut attributes = Vec::with_capacity(media.attributes.len() + candidates.len());
        for attribute in media.attributes.drain(..) {
            match attribute.name.as_str() {
                "candidate" => {}
                "rtcp" if kind == SdpKind::Offer => {
                    attributes.push(Attribute::with_value("rtcp", &default.port))
                }
                "rtcp" => {}
                _ => attributes.push(attribute),
            }
        }
        if carried_candidates {
            let position = attributes
                .iter()
                .position(|attribute| attribute.name == "ssrc" || attribute.name == "label")
                .unwrap_or(attributes.len());
            for (offset, candidate) in candidates.iter().enumerate() {
                attributes.insert(
                    position + offset,
                    Attribute::with_value("candidate", candidate),
                );
            }
        }
        media.attributes = attributes;
    }
    Ok(sdp::write(&description))
}
