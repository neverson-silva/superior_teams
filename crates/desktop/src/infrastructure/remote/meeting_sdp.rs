// Copyright (c) 2026 Daniel Däschle
//
// SPDX-License-Identifier: MIT
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingSdpError(String);

impl MeetingSdpError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for MeetingSdpError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "sdp: {}", self.0)
    }
}

impl std::error::Error for MeetingSdpError {}

pub type Result<T> = std::result::Result<T, MeetingSdpError>;

const SIGNALED_PORT: &str = "1234";
const SIGNALED_PROTO: &str = "RTP/SAVP";
const SESSION_BANDWIDTH: &str = "CT:4000";
const PLACEHOLDER_CANDIDATE: &str = "1755259772 1 UDP 2122197247 10.10.10.10 1234 typ host";
const PLACEHOLDER_CONNECTION: &str = "IN IP4 10.10.10.10";
const SSRC_RANGE_SIZE: u32 = 100;
// MS-SDPEXT defines the largest valid value for an x-ssrc-range endpoint.
const MAX_MS_SDP_SSRC: u32 = 4_294_967_040;
const BACKSLASHED_EXTENSIONS: [&str; 2] = [
    "http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time",
    "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01",
];
const DROPPED_EXTENSIONS: [&str; 1] =
    ["http://www.webrtc.org/experiments/rtp-hdrext/playout-delay"];
const LAYERS_ALLOCATION: &str =
    "http://www.webrtc.org/experiments/rtp-hdrext/video-layers-allocation00";
const NOT_ADVERTISED_SUFFIX: &str = "-non-advertised";
const DIRECTIONS: [&str; 4] = ["sendrecv", "sendonly", "recvonly", "inactive"];

/// Returns the negotiated SDP extension id for the RFC 6464 audio level, if
/// the answer advertises it on the audio media section (or at session scope).
pub fn audio_level_extension_id(sdp: &str) -> Option<u8> {
    const URI: &str = "urn:ietf:params:rtp-hdrext:ssrc-audio-level";
    let mut in_audio = false;
    let mut seen_media = false;
    let mut session_id = None;
    for line in sdp.lines().map(str::trim) {
        if let Some(media) = line.strip_prefix("m=") {
            seen_media = true;
            in_audio = media.split_whitespace().next() == Some("audio");
            continue;
        }
        let Some(value) = line.strip_prefix("a=extmap:") else {
            continue;
        };
        let mut fields = value.split_whitespace();
        let Some(id) = fields
            .next()
            .and_then(|field| field.split('/').next())
            .and_then(|field| field.parse::<u8>().ok())
        else {
            continue;
        };
        if fields.next() == Some(URI) {
            if in_audio {
                return Some(id);
            }
            if !seen_media {
                session_id = Some(id);
            }
        }
    }
    session_id
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: Option<String>,
}

impl Attribute {
    pub fn with_value(name: &str, value: impl Into<String>) -> Self {
        Attribute::new(name, value)
    }

    fn new(name: &str, value: impl Into<String>) -> Self {
        Attribute {
            name: name.to_owned(),
            value: Some(value.into()),
        }
    }

    fn flag(name: &str) -> Self {
        Attribute {
            name: name.to_owned(),
            value: None,
        }
    }

    fn render(&self) -> String {
        match &self.value {
            Some(value) => format!("a={}:{value}", self.name),
            None => format!("a={}", self.name),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Session {
    pub version: String,
    pub origin: String,
    pub name: String,
    pub connection: Option<String>,
    pub bandwidths: Vec<String>,
    pub timing: String,
    pub attributes: Vec<Attribute>,
}

#[derive(Debug, Clone)]
pub struct Media {
    pub kind: String,
    pub port: String,
    pub proto: String,
    pub formats: Vec<String>,
    pub connection: Option<String>,
    pub bandwidths: Vec<String>,
    pub attributes: Vec<Attribute>,
}

#[derive(Debug, Clone)]
pub struct SessionDescription {
    pub session: Session,
    pub media: Vec<Media>,
}

impl Media {
    pub fn values<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> + 'a {
        let name = name.to_owned();
        self.attributes
            .iter()
            .filter(move |attribute| attribute.name == name)
            .filter_map(|attribute| attribute.value.as_deref())
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.values(name).next()
    }

    pub fn has(&self, name: &str) -> bool {
        self.attributes
            .iter()
            .any(|attribute| attribute.name == name)
    }

    pub fn mid(&self) -> Option<&str> {
        self.value("mid")
    }

    pub fn direction(&self) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| DIRECTIONS.contains(&attribute.name.as_str()))
            .map(|attribute| attribute.name.as_str())
    }

    fn rtpmap(&self) -> HashMap<String, String> {
        self.values("rtpmap")
            .filter_map(|value| value.split_once(' '))
            .map(|(payload, encoding)| (payload.to_owned(), encoding.to_owned()))
            .collect()
    }
}

pub fn parse(text: &str) -> Result<SessionDescription> {
    let mut session = Session::default();
    let mut media: Vec<Media> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (kind, value) = line
            .split_once('=')
            .ok_or_else(|| MeetingSdpError::new(format!("line without '=': {line}")))?;
        if kind == "m" {
            let mut parts = value.split(' ');
            let (Some(media_kind), Some(port), Some(proto)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return Err(MeetingSdpError::new(format!("short m-line: {line}")));
            };
            media.push(Media {
                kind: media_kind.to_owned(),
                port: port.to_owned(),
                proto: proto.to_owned(),
                formats: parts.map(str::to_owned).collect(),
                connection: None,
                bandwidths: Vec::new(),
                attributes: Vec::new(),
            });
            continue;
        }
        let attribute = || {
            let (name, value) = match value.split_once(':') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (value, None),
            };
            Attribute {
                name: name.to_owned(),
                value,
            }
        };
        match (media.last_mut(), kind) {
            (None, "v") => session.version = value.to_owned(),
            (None, "o") => session.origin = value.to_owned(),
            (None, "s") => session.name = value.to_owned(),
            (None, "c") => session.connection = Some(value.to_owned()),
            (None, "b") => session.bandwidths.push(value.to_owned()),
            (None, "t") => session.timing = value.to_owned(),
            (None, "a") => session.attributes.push(attribute()),
            (Some(current), "c") => current.connection = Some(value.to_owned()),
            (Some(current), "b") => current.bandwidths.push(value.to_owned()),
            (Some(current), "a") => current.attributes.push(attribute()),
            _ => {}
        }
    }
    Ok(SessionDescription { session, media })
}

/// Compact, content-free diagnostics for SDP troubleshooting. This purposely
/// omits addresses, ICE credentials, candidate strings, and participant data.
pub fn media_shape_summary(sdp: &str) -> String {
    let Ok(description) = parse(sdp) else {
        return String::from("parse_error=true");
    };

    description
        .media
        .iter()
        .map(|media| {
            let label = media.value("label").unwrap_or("-");
            let direction = media.direction().unwrap_or("sendrecv");
            let range = media.value("x-ssrc-range").unwrap_or("-");
            let range_valid = range
                .split_once('-')
                .and_then(|(start, end)| {
                    Some((start.parse::<u32>().ok()?, end.parse::<u32>().ok()?))
                })
                .is_some_and(|(start, end)| {
                    start > 0
                        && end >= start
                        && end <= MAX_MS_SDP_SSRC
                        && (label != "main-video" || end - start + 1 == SSRC_RANGE_SIZE)
                });
            let primary_ssrc = media
                .values("ssrc")
                .find_map(|value| value.split(' ').next()?.parse::<u32>().ok());
            let primary_ssrc_in_range = range
                .split_once('-')
                .and_then(|(start, end)| {
                    Some((start.parse::<u32>().ok()?, end.parse::<u32>().ok()?))
                })
                .zip(primary_ssrc)
                .map(|((start, end), ssrc)| {
                    if start <= ssrc && ssrc <= end {
                        "true"
                    } else {
                        "false"
                    }
                })
                .unwrap_or("none");
            let profile = media
                .values("fmtp")
                .flat_map(|value| value.split([';', ' ']))
                .find_map(|parameter| parameter.strip_prefix("profile-level-id="))
                .unwrap_or("-");
            let source_streamid = media.value("x-source-streamid").unwrap_or("-");
            let h264_payloads = media
                .values("rtpmap")
                .filter_map(|value| {
                    let (payload, encoding) = value.split_once(' ')?;
                    encoding
                        .split('/')
                        .next()
                        .is_some_and(|name| name.eq_ignore_ascii_case("h264"))
                        .then_some(payload)
                })
                .collect::<Vec<_>>()
                .join(",");
            let message_feedback = media
                .values("rtcp-fb")
                .any(|value| value.contains("x-message app"));
            let formats = media.formats.join(",");
            format!(
                "{}:{} label={} dir={} setup={} formats={} range={} range_valid={} ssrcs={} ssrc_in_range={} extmaps={} candidates={} rtcp_rsize={} xmsg_fb={} x_source={} source_streamid={} h264_payloads={} h264_profile={}",
                media.kind,
                media.mid().unwrap_or("-"),
                label,
                direction,
                media.value("setup").unwrap_or("-"),
                if formats.is_empty() { "-" } else { &formats },
                range,
                range_valid,
                media.values("ssrc").count(),
                primary_ssrc_in_range,
                media.values("extmap").count(),
                media.values("candidate").count(),
                media.has("rtcp-rsize"),
                message_feedback,
                media.value("x-source").is_some(),
                source_streamid,
                if h264_payloads.is_empty() { "-" } else { &h264_payloads },
                profile,
            )
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn session_rank(name: &str) -> usize {
    match name {
        "x-mediabw" => 0,
        "extmap-allow-mixed" => 1,
        "msid-semantic" => 2,
        "group" => 3,
        _ => 99,
    }
}

fn media_rank(name: &str) -> usize {
    match name {
        "x-multi-stream" => 0,
        "x-data-protocol" => 1,
        "x-signaling-fb" => 2,
        "x-ssrc-range" => 3,
        "x-source-streamid" => 4,
        "rtpmap" => 10,
        "fmtp" => 11,
        "rtcp" => 12,
        "rtcp-fb" => 13,
        "extmap" => 14,
        "extmap-allow-mixed" => 15,
        "setup" => 16,
        "mid" => 17,
        "msid" => 18,
        "ptime" => 19,
        "maxptime" => 20,
        "sendrecv" | "sendonly" | "recvonly" | "inactive" => 21,
        "ice-ufrag" => 22,
        "ice-pwd" => 23,
        "fingerprint" => 24,
        "candidate" => 25,
        "end-of-candidates" => 26,
        "ice-options" => 27,
        "ssrc" => 28,
        "ssrc-group" => 29,
        "rtcp-mux" => 30,
        "rtcp-rsize" => 31,
        "rid" => 32,
        "simulcast" => 33,
        "label" => 34,
        "sctp-port" => 35,
        "max-message-size" => 36,
        _ => 99,
    }
}

pub fn write(description: &SessionDescription) -> String {
    let session = &description.session;
    let mut lines = vec![
        format!("v={}", session.version),
        format!("o={}", session.origin),
        format!("s={}", session.name),
    ];
    lines.extend(
        session
            .connection
            .iter()
            .map(|connection| format!("c={connection}")),
    );
    lines.extend(
        session
            .bandwidths
            .iter()
            .map(|bandwidth| format!("b={bandwidth}")),
    );
    lines.push(format!("t={}", session.timing));
    let mut session_attributes: Vec<&Attribute> = session.attributes.iter().collect();
    session_attributes.sort_by_key(|attribute| session_rank(&attribute.name));
    lines.extend(session_attributes.into_iter().map(Attribute::render));
    for media in &description.media {
        let mut header = vec![media.kind.clone(), media.port.clone(), media.proto.clone()];
        header.extend(media.formats.iter().cloned());
        lines.push(format!("m={}", header.join(" ")));
        lines.extend(
            media
                .connection
                .iter()
                .map(|connection| format!("c={connection}")),
        );
        lines.extend(
            media
                .bandwidths
                .iter()
                .map(|bandwidth| format!("b={bandwidth}")),
        );
        let mut attributes: Vec<&Attribute> = media.attributes.iter().collect();
        attributes.sort_by_key(|attribute| media_rank(&attribute.name));
        lines.extend(attributes.into_iter().map(Attribute::render));
    }
    let mut text = lines.join("\r\n");
    text.push_str("\r\n");
    text
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineRole {
    MainAudio,
    MainVideo,
    ScreenShare,
    Data,
}

impl LineRole {
    fn label(self) -> &'static str {
        match self {
            LineRole::MainAudio => "main-audio",
            LineRole::MainVideo => "main-video",
            LineRole::ScreenShare => "applicationsharing-video",
            LineRole::Data => "data",
        }
    }

    fn stream_prefix(self) -> &'static str {
        match self {
            LineRole::MainAudio => "mainAudio",
            LineRole::MainVideo => "mainVideo",
            LineRole::ScreenShare => "applicationsharingVideo",
            LineRole::Data => "data",
        }
    }
}

/// Which browser m-lines play which Teams role.
/// `gallery_mids` / `fold_groups` collapse several browser mids into one Teams `x-multi-stream` line.
#[derive(Debug, Clone, Default)]
pub struct OfferPlan {
    pub screen_share_mids: Vec<String>,
    pub gallery_mids: Vec<String>,
    /// Each group is one Teams line; the last mid is the carrier written back to Teams.
    pub fold_groups: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignaledLine {
    pub browser_mids: Vec<String>,
    pub role: LineRole,
}

#[derive(Debug, Clone)]
pub struct SignaledOffer {
    pub sdp: String,
    pub lines: Vec<SignaledLine>,
}

/// Random numbers for SSRCs; injected so tests stay deterministic.
pub trait NumberSource {
    fn next_u32(&mut self) -> u32;
}

impl<F: FnMut() -> u32> NumberSource for F {
    fn next_u32(&mut self) -> u32 {
        self()
    }
}

pub fn to_teams_offer(
    browser_sdp: &str,
    plan: &OfferPlan,
    numbers: &mut impl NumberSource,
) -> Result<SignaledOffer> {
    let browser = parse(browser_sdp)?;
    let cname = browser
        .media
        .iter()
        .flat_map(|media| media.values("ssrc"))
        .find_map(|value| {
            value
                .split_once(" cname:")
                .map(|(_, cname)| cname.to_owned())
        })
        .unwrap_or_else(|| format!("{:08x}{:08x}", numbers.next_u32(), numbers.next_u32()));
    let fold_groups = effective_fold_groups(plan);
    let mut lines = Vec::new();
    let mut media = Vec::new();
    let mut main_video_ssrc_ranges = Vec::new();
    for source in &browser.media {
        let mid = source.mid().unwrap_or_default().to_owned();
        let fold_group = fold_groups
            .iter()
            .find(|group| group.iter().any(|entry| entry == &mid));
        let fold_carrier = fold_group.and_then(|group| group.last());
        if fold_group.is_some() && Some(&mid) != fold_carrier {
            continue;
        }
        let role = match source.kind.as_str() {
            "audio" => LineRole::MainAudio,
            "application" => LineRole::Data,
            _ if plan.screen_share_mids.contains(&mid) => LineRole::ScreenShare,
            _ => LineRole::MainVideo,
        };
        let multi_stream = fold_group.map(|group| group.len());
        let is_first = media.is_empty();
        let signaled = if source.port == "0" {
            signal_rejected_line(source, role, multi_stream)
        } else if role == LineRole::Data {
            signal_data_line(source, numbers)
        } else {
            signal_rtp_line(
                source,
                role,
                multi_stream,
                &cname,
                is_first,
                numbers,
                &mut main_video_ssrc_ranges,
            )
        };
        media.push(signaled);
        lines.push(SignaledLine {
            browser_mids: match fold_group {
                Some(group) => group.clone(),
                None => vec![mid],
            },
            role,
        });
    }
    let mut session = browser.session.clone();
    session.bandwidths = vec![SESSION_BANDWIDTH.to_owned()];
    for attribute in &mut session.attributes {
        match attribute.name.as_str() {
            "msid-semantic" => attribute.value = Some(" WMS *".to_owned()),
            "group"
                if attribute
                    .value
                    .as_deref()
                    .is_some_and(|value| value.starts_with("BUNDLE")) =>
            {
                let mids: Vec<&str> = media
                    .iter()
                    .filter(|line| line.port != "0")
                    .filter_map(Media::mid)
                    .collect();
                attribute.value = Some(format!("BUNDLE {}", mids.join(" ")));
            }
            _ => {}
        }
    }
    let description = SessionDescription { session, media };
    let mut sdp = write(&description);
    let browser_candidates: Vec<String> = browser
        .media
        .iter()
        .flat_map(|line| line.values("candidate"))
        .map(str::to_owned)
        .collect();
    if !browser_candidates.is_empty() {
        sdp = with_candidates(&sdp, &browser_candidates)?;
    }
    Ok(SignaledOffer { sdp, lines })
}

fn teams_candidate_from_browser(browser: &str) -> Option<String> {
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

fn default_candidate_address(candidates: &[String]) -> Option<(String, String)> {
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
        .map(|(_, address, port)| (address, port))
}

fn with_candidates(teams_sdp: &str, browser_candidates: &[String]) -> Result<String> {
    let mut description = parse(teams_sdp)?;
    let candidates: Vec<String> = browser_candidates
        .iter()
        .filter_map(|candidate| teams_candidate_from_browser(candidate))
        .collect();
    let Some((address, port)) = default_candidate_address(&candidates) else {
        return Ok(teams_sdp.to_owned());
    };
    let connection = if address.contains(':') {
        format!("IN IP6 {address}")
    } else {
        format!("IN IP4 {address}")
    };
    if description.session.connection.is_some() {
        description.session.connection = Some(connection.clone());
    }
    for media in &mut description.media {
        if media.port == "0" {
            continue;
        }
        media.port = port.clone();
        media.connection = Some(connection.clone());
        let carried_candidates = media
            .attributes
            .iter()
            .any(|attribute| attribute.name == "candidate");
        let mut attributes = Vec::with_capacity(media.attributes.len() + candidates.len());
        for attribute in media.attributes.drain(..) {
            match attribute.name.as_str() {
                "candidate" => {}
                "rtcp" => attributes.push(Attribute::with_value("rtcp", &port)),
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
    Ok(write(&description))
}

fn signal_rejected_line(source: &Media, role: LineRole, multi_stream: Option<usize>) -> Media {
    let mut attributes = Vec::new();
    if let Some(count) = multi_stream {
        attributes.push(Attribute::new("x-multi-stream", format!("{count} 1 1 1")));
    }
    attributes.push(Attribute::new("mid", source.mid().unwrap_or_default()));
    attributes.push(Attribute::flag("inactive"));
    attributes.push(Attribute::new("label", role.label()));
    Media {
        kind: if role == LineRole::Data {
            "x-data".to_owned()
        } else {
            source.kind.clone()
        },
        port: "0".to_owned(),
        proto: SIGNALED_PROTO.to_owned(),
        formats: source.formats.clone(),
        connection: Some(PLACEHOLDER_CONNECTION.to_owned()),
        bandwidths: Vec::new(),
        attributes,
    }
}

fn signal_rtp_line(
    source: &Media,
    role: LineRole,
    multi_stream: Option<usize>,
    cname: &str,
    carries_candidate: bool,
    numbers: &mut impl NumberSource,
    main_video_ssrc_ranges: &mut Vec<(u32, u32)>,
) -> Media {
    let mut media = source.clone();
    media.port = SIGNALED_PORT.to_owned();
    media.proto = SIGNALED_PROTO.to_owned();
    media.connection = Some(PLACEHOLDER_CONNECTION.to_owned());
    let rtpmap = source.rtpmap();
    let is_rtx = |payload: &str| {
        rtpmap
            .get(payload)
            .is_some_and(|encoding| encoding.starts_with("rtx/"))
    };
    let mid = source.mid().unwrap_or_default().to_owned();

    let mut attributes = Vec::new();
    if let Some(count) = multi_stream {
        attributes.push(Attribute::new("x-multi-stream", format!("{count} 1 1 1")));
    }
    let signaling_feedback = match role {
        LineRole::MainAudio => "* x-message app send:dsh recv:dsh",
        _ => "* x-message app send:src,x-pli recv:src,x-pli",
    };
    attributes.push(Attribute::new("rtcp-fb", signaling_feedback));
    let signaling_feedback = match role {
        LineRole::MainAudio => "* x-message app recv:dsh",
        _ => "* x-message app send:src recv:src,vc",
    };
    attributes.push(Attribute::new("x-signaling-fb", signaling_feedback));
    if matches!(
        role,
        LineRole::MainAudio | LineRole::MainVideo | LineRole::ScreenShare
    ) && !source.has("rtcp-rsize")
    {
        attributes.push(Attribute::flag("rtcp-rsize"));
    }
    let browser_ssrcs: Vec<u32> = source
        .values("ssrc")
        .filter_map(|value| value.split(' ').next()?.parse().ok())
        .collect();
    let simulcast = source.has("simulcast");
    let receive_only = source.direction() == Some("recvonly");
    let (range, ssrc_lines, copy_ssrc_groups) = if multi_stream.is_some() {
        // Teams rejects x-ssrc-range / ssrc-group on x-multi-stream lines with SdpParsingFailure (301000).
        (
            None,
            vec![Attribute::new("ssrc", format!("1 cname:{cname}"))],
            false,
        )
    } else if let Some(&first) = browser_ssrcs.first() {
        let lines = source
            .values("ssrc")
            .map(|value| Attribute::new("ssrc", rewrite_ssrc_msid(value, &mid)))
            .collect();
        let range = if role == LineRole::MainVideo {
            Some(reserve_main_video_ssrc_range(
                Some(first),
                main_video_ssrc_ranges,
                numbers,
            ))
        } else {
            Some((first, first))
        };
        (range, lines, true)
    } else if simulcast {
        let range = if role == LineRole::MainVideo {
            reserve_main_video_ssrc_range(None, main_video_ssrc_ranges, numbers)
        } else {
            let base = numbers.next_u32().max(1);
            (base, base.saturating_add(SSRC_RANGE_SIZE - 1))
        };
        let lines = vec![Attribute::new(
            "ssrc",
            format!("{} fake_attribute:fake_value", range.0),
        )];
        (Some(range), lines, false)
    } else if receive_only && role != LineRole::MainAudio {
        let range = if role == LineRole::MainVideo {
            reserve_main_video_ssrc_range(None, main_video_ssrc_ranges, numbers)
        } else {
            (1, 1)
        };
        let ssrc_lines = (role != LineRole::MainVideo)
            .then(|| Attribute::new("ssrc", format!("{} cname:{cname}", range.0)))
            .into_iter()
            .collect();
        (Some(range), ssrc_lines, false)
    } else {
        let base = numbers.next_u32().max(1);
        (
            Some(if role == LineRole::MainVideo {
                reserve_main_video_ssrc_range(Some(base), main_video_ssrc_ranges, numbers)
            } else {
                (base, base)
            }),
            vec![Attribute::new("ssrc", format!("{base} cname:{cname}"))],
            false,
        )
    };
    if let Some((first, last)) = range {
        attributes.push(Attribute::new("x-ssrc-range", format!("{first}-{last}")));
    }

    let video = source.kind == "video";
    let feedback_by_payload = feedback_by_payload(source);
    let shared_feedback = shared_feedback(&feedback_by_payload, source, &is_rtx);
    let mut fmtp: Vec<(usize, Attribute)> = Vec::new();
    for attribute in &source.attributes {
        let value = attribute.value.as_deref().unwrap_or_default();
        match attribute.name.as_str() {
            "ssrc" | "ssrc-group" | "rid" | "simulcast" | "rtcp-xr" | "rtcp-fb" | "candidate"
            | "end-of-candidates" | "x-signaling-fb" => {}
            "rtpmap" => attributes.push(Attribute::new("rtpmap", signal_rtpmap(value))),
            "fmtp" => {
                let payload = value.split(' ').next().unwrap_or_default();
                let position = source
                    .formats
                    .iter()
                    .position(|format| format == payload)
                    .unwrap_or(usize::MAX);
                let is_opus = rtpmap
                    .get(payload)
                    .is_some_and(|encoding| encoding.to_ascii_lowercase().starts_with("opus/"));
                let is_h264 = rtpmap
                    .get(payload)
                    .is_some_and(|encoding| encoding.to_ascii_lowercase().starts_with("h264/"));
                let cleaned = if video && is_h264 {
                    let without_teams_hint = value.replace(";sps-pps-idr-in-keyframe=1", "");
                    with_h264_send_quality(&without_teams_hint)
                } else if video {
                    value.replace(";sps-pps-idr-in-keyframe=1", "")
                } else if is_opus {
                    with_fmtp_parameters(value, &OPUS_RECEIVE_FULLBAND)
                } else {
                    value.to_owned()
                };
                fmtp.push((position, Attribute::new("fmtp", cleaned)));
            }
            "rtcp" => attributes.push(Attribute::new("rtcp", SIGNALED_PORT)),
            "extmap" => {
                if let Some(signaled) = signal_extmap(value) {
                    attributes.push(Attribute::new("extmap", signaled));
                }
            }
            _ => attributes.push(attribute.clone()),
        }
    }
    fmtp.sort_by_key(|(position, _)| *position);
    attributes.extend(fmtp.into_iter().map(|(_, attribute)| attribute));
    match shared_feedback {
        Some(feedback) => attributes.extend(
            feedback
                .iter()
                .map(|kind| Attribute::new("rtcp-fb", format!("* {kind}"))),
        ),
        None => attributes.extend(
            source
                .attributes
                .iter()
                .filter(|attribute| attribute.name == "rtcp-fb")
                .cloned(),
        ),
    }
    if carries_candidate {
        attributes.push(Attribute::new("candidate", PLACEHOLDER_CANDIDATE));
    }
    attributes.extend(ssrc_lines);
    if copy_ssrc_groups {
        attributes.extend(
            source
                .attributes
                .iter()
                .filter(|attribute| attribute.name == "ssrc-group")
                .cloned(),
        );
    }
    attributes.push(Attribute::new("label", role.label()));
    if role == LineRole::MainVideo && !receive_only {
        attributes.push(Attribute::new("x-source", "main-video"));
    }
    if !source.has("rtcp-mux") {
        attributes.push(Attribute::flag("rtcp-mux"));
    }
    media.attributes = attributes;
    media
}

fn reserve_main_video_ssrc_range(
    preferred_ssrc: Option<u32>,
    used: &mut Vec<(u32, u32)>,
    numbers: &mut impl NumberSource,
) -> (u32, u32) {
    let max_start = MAX_MS_SDP_SSRC - (SSRC_RANGE_SIZE - 1);
    let mut start = if let Some(ssrc) = preferred_ssrc.filter(|ssrc| *ssrc > 0) {
        // Keep the sender's actual SSRC inside its announced range, including
        // the small portion of the namespace that cannot be the range start.
        ssrc.min(max_start)
    } else {
        (numbers.next_u32() % max_start).saturating_add(1)
    };

    if let Some(ssrc) = preferred_ssrc.filter(|ssrc| *ssrc > 0) {
        let preferred_start = ssrc.min(max_start);
        let earliest_start = ssrc.saturating_sub(SSRC_RANGE_SIZE - 1).max(1);
        // Teams assigns `rid=1` to the start of `x-ssrc-range`, so place the
        // sender's actual SSRC at `start` whenever that range is free.
        for candidate in
            std::iter::once(preferred_start).chain((earliest_start..preferred_start).rev())
        {
            let end = candidate + SSRC_RANGE_SIZE - 1;
            let overlaps = used
                .iter()
                .any(|(used_start, used_end)| candidate <= *used_end && *used_start <= end);
            if !overlaps {
                start = candidate;
                break;
            }
        }
    }

    let attempts = used.len().saturating_mul(2).saturating_add(1);
    for _ in 0..attempts {
        let end = start + SSRC_RANGE_SIZE - 1;
        let overlaps = used
            .iter()
            .any(|(used_start, used_end)| start <= *used_end && *used_start <= end);
        if !overlaps {
            used.push((start, end));
            return (start, end);
        }
        start = if start > max_start.saturating_sub(SSRC_RANGE_SIZE) {
            1
        } else {
            start + SSRC_RANGE_SIZE
        };
    }

    // With a normal meeting offer there are at most ten main-video lines, so
    // the retry window above always finds a gap. Keep a valid, deterministic
    // fallback if a future caller supplies an unusually dense plan.
    let end = start + SSRC_RANGE_SIZE - 1;
    used.push((start, end));
    (start, end)
}

fn rewrite_ssrc_msid(value: &str, mid: &str) -> String {
    match value.split_once(" msid:") {
        Some((ssrc, msid)) => {
            let stream = msid.split(' ').next().unwrap_or("-");
            format!("{ssrc} msid:{stream} {mid}")
        }
        None => value.to_owned(),
    }
}

fn signal_rtpmap(value: &str) -> String {
    match value.split_once(' ') {
        Some((payload, encoding)) if encoding.eq_ignore_ascii_case("red/48000/2") => {
            format!("{payload} RED/8000")
        }
        _ => value.to_owned(),
    }
}

fn signal_extmap(value: &str) -> Option<String> {
    let (identifier, uri) = value.split_once(' ')?;
    if DROPPED_EXTENSIONS.contains(&uri) {
        return None;
    }
    if BACKSLASHED_EXTENSIONS.contains(&uri) {
        return Some(format!("{identifier} {}", uri.replace('/', "\\")));
    }
    if uri == LAYERS_ALLOCATION {
        return Some(format!("{identifier} {uri}{NOT_ADVERTISED_SUFFIX}"));
    }
    Some(value.to_owned())
}

fn feedback_by_payload(source: &Media) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for value in source.values("rtcp-fb") {
        if let Some((payload, kind)) = value.split_once(' ') {
            map.entry(payload.to_owned())
                .or_default()
                .push(kind.to_owned());
        }
    }
    map
}

fn shared_feedback(
    by_payload: &HashMap<String, Vec<String>>,
    source: &Media,
    is_rtx: &impl Fn(&str) -> bool,
) -> Option<Vec<String>> {
    let mut codecs = source.formats.iter().filter(|payload| !is_rtx(payload));
    let first = by_payload.get(codecs.next()?)?;
    codecs
        .all(|payload| by_payload.get(payload) == Some(first))
        .then(|| first.clone())
}

fn signal_data_line(source: &Media, numbers: &mut impl NumberSource) -> Media {
    let ssrc = numbers.next_u32();
    let mut attributes = vec![
        Attribute::new("x-data-protocol", "sctp"),
        Attribute::new("x-ssrc-range", format!("{ssrc}-{ssrc}")),
        Attribute::new("rtpmap", "127 x-data/90000"),
        Attribute::new("rtpmap", "126 rtx/90000"),
        Attribute::new("fmtp", "126 apt=127"),
        Attribute::flag("sendrecv"),
        Attribute::flag("rtcp-mux"),
        Attribute::new("label", LineRole::Data.label()),
    ];
    attributes.extend(source.attributes.iter().cloned());
    Media {
        kind: "x-data".to_owned(),
        port: SIGNALED_PORT.to_owned(),
        proto: SIGNALED_PROTO.to_owned(),
        formats: vec!["127".to_owned(), "126".to_owned()],
        connection: Some(PLACEHOLDER_CONNECTION.to_owned()),
        bandwidths: Vec::new(),
        attributes,
    }
}

pub fn to_browser_answer(
    teams_sdp: &str,
    offer: &SignaledOffer,
    browser_offer_sdp: &str,
) -> Result<String> {
    let answer = parse(teams_sdp)?;
    let browser_offer = parse(browser_offer_sdp)?;
    if answer.media.len() != offer.lines.len() {
        return Err(MeetingSdpError::new(format!(
            "answer has {} m-lines, offer signaled {}",
            answer.media.len(),
            offer.lines.len()
        )));
    }
    let offered: HashMap<&str, &Media> = browser_offer
        .media
        .iter()
        .filter_map(|media| Some((media.mid()?, media)))
        .collect();
    let mut media = Vec::new();
    for (index, (teams_line, signaled)) in answer.media.iter().zip(&offer.lines).enumerate() {
        for (stream_index, browser_mid) in signaled.browser_mids.iter().enumerate() {
            let offered_line = offered
                .get(browser_mid.as_str())
                .ok_or_else(|| MeetingSdpError::new(format!("offer has no mid {browser_mid}")))?;
            let section = if signaled.role == LineRole::Data {
                browser_data_line(teams_line, offered_line, &answer.session)
            } else {
                browser_rtp_line(
                    teams_line,
                    offered_line,
                    signaled.role,
                    stream_index as u32,
                    index == 0,
                    &answer.session,
                )
            };
            media.push(section);
        }
    }
    let mut session = answer.session.clone();
    session
        .attributes
        .retain(|attribute| attribute.name.starts_with("x-") || attribute.name == "ice-lite");
    session
        .attributes
        .push(Attribute::flag("extmap-allow-mixed"));
    session
        .attributes
        .push(Attribute::new("msid-semantic", " WMS *"));
    session.attributes.push(Attribute::new(
        "group",
        bundle_group(media.iter().map(|line| (line.port.as_str(), line.mid()))),
    ));
    Ok(write(&SessionDescription { session, media }))
}

/// Payload numbers are scoped to a media line and can change in the answer.
pub fn send_payload_type(sdp: &str, mid: &str, codec: &str) -> Option<u8> {
    let answer = parse(sdp).ok()?;
    let line = answer.media.iter().find(|line| line.mid() == Some(mid))?;
    if line.port == "0" || matches!(line.direction(), Some("sendonly" | "inactive")) {
        return None;
    }
    let codecs = line.rtpmap();
    line.formats.iter().find_map(|payload| {
        let (name, _) = codecs.get(payload)?.split_once('/')?;
        name.eq_ignore_ascii_case(codec)
            .then(|| payload.parse().ok())
            .flatten()
    })
}

fn bundle_group<'a>(lines: impl Iterator<Item = (&'a str, Option<&'a str>)>) -> String {
    let mids: Vec<&str> = lines
        .filter(|(port, _)| *port != "0")
        .filter_map(|(_, mid)| mid)
        .collect();
    format!("BUNDLE {}", mids.join(" "))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamLine {
    pub mid: String,
    pub browser_mid: String,
    pub role: LineRole,
    pub source_stream_id: Option<u32>,
}

pub fn stream_lines(teams_sdp: &str, lines: &[SignaledLine]) -> Result<Vec<StreamLine>> {
    let teams = parse(teams_sdp)?;
    if teams.media.len() != lines.len() {
        return Err(MeetingSdpError::new(format!(
            "sdp has {} m-lines, {} were signaled",
            teams.media.len(),
            lines.len()
        )));
    }
    let mut streams = Vec::new();
    for (media, line) in teams.media.iter().zip(lines) {
        let source_stream_id = media
            .value("x-source-streamid")
            .and_then(|value| value.trim().parse().ok());
        let mid = media.mid().unwrap_or_default().to_owned();
        match line.browser_mids.as_slice() {
            [browser_mid] => streams.push(StreamLine {
                mid,
                browser_mid: browser_mid.clone(),
                role: line.role,
                source_stream_id,
            }),
            folded => {
                let last = folded.len().saturating_sub(1);
                streams.extend(folded.iter().enumerate().map(|(index, browser_mid)| {
                    StreamLine {
                        mid: mid.clone(),
                        browser_mid: browser_mid.clone(),
                        role: line.role,
                        source_stream_id: (line.role == LineRole::ScreenShare && index == last)
                            .then_some(source_stream_id)
                            .flatten(),
                    }
                }))
            }
        }
    }
    Ok(streams)
}

/// Maps each receiving gallery MID to the Teams stream id advertised for it.
/// The first main-video line is the local camera; subsequent lines are remote
/// receive slots, matching the Teams client receive-plan contract.
pub fn remote_video_slots_from_answer(
    teams_sdp: &str,
    offer: &SignaledOffer,
) -> Result<Vec<(String, u32)>> {
    let streams = stream_lines(teams_sdp, &offer.lines)?;
    let main_video_count = streams
        .iter()
        .filter(|line| line.role == LineRole::MainVideo)
        .count();
    let skip_local_camera = usize::from(main_video_count > 1);
    Ok(streams
        .iter()
        .filter(|line| line.role == LineRole::MainVideo)
        .skip(skip_local_camera)
        .filter_map(|line| Some((line.browser_mid.clone(), line.source_stream_id?)))
        .collect())
}

fn transport_attributes(teams_line: &Media, session: &Session) -> Vec<Attribute> {
    ["setup", "ice-ufrag", "ice-pwd", "fingerprint"]
        .into_iter()
        .filter_map(|name| {
            teams_line
                .attributes
                .iter()
                .chain(&session.attributes)
                .find(|attribute| attribute.name == name)
                .cloned()
        })
        .collect()
}

const OPUS_SEND_QUALITY: [(&str, &str); 2] =
    [("maxaveragebitrate", "40000"), ("maxplaybackrate", "48000")];

const OPUS_RECEIVE_FULLBAND: [(&str, &str); 2] = [
    ("maxplaybackrate", "48000"),
    ("sprop-maxcapturerate", "48000"),
];

const H264_SEND_START: [(&str, &str); 1] = [("x-google-start-bitrate", "1500")];
const H264_PROFILE_LEVEL_ID: &str = "profile-level-id";

/// Advertise the Opus send quality expected by the local RTC peer.
fn with_opus_send_quality(fmtp: &str) -> String {
    with_fmtp_parameters(fmtp, &OPUS_SEND_QUALITY)
}

/// Keep H.264's declared level consistent with its frame-size/rate limits.
/// Teams can return a level below the max-fs/max-mbps it advertises, which
/// causes the negotiated video path to start below the requested quality.
fn with_h264_send_quality(fmtp: &str) -> String {
    let (payload, parameters) = fmtp
        .split_once(' ')
        .map_or((None, fmtp), |(payload, parameters)| {
            (Some(payload), parameters)
        });
    let mut max_fs = None;
    let mut max_mbps = None;
    let mut has_profile_level_id = false;
    for parameter in parameters.split(';') {
        let Some((name, value)) = parameter.trim().split_once('=') else {
            continue;
        };
        if name.eq_ignore_ascii_case("max-fs") {
            max_fs = value.trim().parse::<u32>().ok();
        } else if name.eq_ignore_ascii_case("max-mbps") {
            max_mbps = value.trim().parse::<u32>().ok();
        } else if name.eq_ignore_ascii_case(H264_PROFILE_LEVEL_ID) {
            has_profile_level_id = true;
        }
    }
    if !has_profile_level_id {
        return fmtp.to_owned();
    }

    let needed_level = max_fs
        .zip(max_mbps)
        .and_then(|(max_fs, max_mbps)| h264_level_for(max_fs, max_mbps));
    let mut updated_parameters = Vec::new();
    for parameter in parameters
        .split(';')
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let Some((name, value)) = parameter.split_once('=') else {
            updated_parameters.push(parameter.to_owned());
            continue;
        };
        if name.eq_ignore_ascii_case(H264_PROFILE_LEVEL_ID)
            && value.len() == 6
            && let Some(needed_level) = needed_level
            && let Ok(current_level) = u8::from_str_radix(&value[4..], 16)
            && current_level < needed_level
        {
            updated_parameters.push(format!("{name}={}{needed_level:02x}", &value[..4]));
        } else {
            updated_parameters.push(parameter.to_owned());
        }
    }
    let updated = match payload {
        Some(payload) => format!("{payload} {}", updated_parameters.join(";")),
        None => updated_parameters.join(";"),
    };
    with_fmtp_parameters(&updated, &H264_SEND_START)
}

fn h264_level_for(max_fs: u32, max_mbps: u32) -> Option<u8> {
    const LEVELS: [(u8, u32, u32); 16] = [
        (0x0a, 99, 1_485),
        (0x0b, 396, 3_000),
        (0x0c, 396, 6_000),
        (0x0d, 396, 11_880),
        (0x14, 396, 11_880),
        (0x15, 792, 19_800),
        (0x16, 1_620, 20_250),
        (0x1e, 1_620, 40_500),
        (0x1f, 3_600, 108_000),
        (0x20, 5_120, 216_000),
        (0x28, 8_192, 245_760),
        (0x29, 8_192, 245_760),
        (0x2a, 8_704, 522_240),
        (0x32, 22_080, 589_824),
        (0x33, 36_864, 983_040),
        (0x34, 36_864, 2_073_600),
    ];
    LEVELS
        .into_iter()
        .find(|(_, fs, mbps)| *fs >= max_fs && *mbps >= max_mbps)
        .map(|(level, _, _)| level)
}

fn with_fmtp_parameters(fmtp: &str, parameters: &[(&str, &str)]) -> String {
    let mut value = fmtp.to_owned();
    for &(name, setting) in parameters {
        if value
            .split([' ', ';'])
            .any(|parameter| parameter.split('=').next() == Some(name))
        {
            continue;
        }
        if !value.ends_with(' ') {
            value.push(if value.contains(' ') { ';' } else { ' ' });
        }
        value.push_str(&format!("{name}={setting}"));
    }
    value
}

fn browser_rtp_line(
    teams_line: &Media,
    offered: &Media,
    role: LineRole,
    stream_index: u32,
    carries_candidates: bool,
    session: &Session,
) -> Media {
    let offered_rtpmap = offered.rtpmap();
    let offered_codecs: HashMap<String, String> = offered_rtpmap
        .values()
        .filter_map(|encoding| {
            let (name, rest) = encoding.split_once('/')?;
            Some((name.to_ascii_lowercase(), rest.to_owned()))
        })
        .collect();
    let answer_rtpmap = teams_line.rtpmap();
    let kept: Vec<String> = teams_line
        .formats
        .iter()
        .filter(|payload| {
            answer_rtpmap
                .get(*payload)
                .and_then(|encoding| encoding.split('/').next())
                .is_some_and(|name| offered_codecs.contains_key(&name.to_ascii_lowercase()))
        })
        .cloned()
        .collect();
    let kept_set: HashSet<&str> = kept.iter().map(String::as_str).collect();
    let payload_of = |value: &str| value.split(' ').next().unwrap_or_default().to_owned();
    let codec_payload = |codec: &str| {
        kept.iter().find(|payload| {
            answer_rtpmap.get(*payload).is_some_and(|encoding| {
                encoding
                    .to_ascii_lowercase()
                    .starts_with(&format!("{codec}/"))
            })
        })
    };

    let mut attributes = Vec::new();
    attributes.extend(
        teams_line
            .values("x-source-streamid")
            .map(|value| Attribute::new("x-source-streamid", value)),
    );
    for value in teams_line.values("rtpmap") {
        let payload = payload_of(value);
        if !kept_set.contains(payload.as_str()) {
            continue;
        }
        let encoding = answer_rtpmap.get(&payload).cloned().unwrap_or_default();
        let name = encoding.split('/').next().unwrap_or_default();
        let offered_rest = offered_codecs.get(&name.to_ascii_lowercase());
        let rewritten = match offered_rest {
            Some(rest) if name.eq_ignore_ascii_case("red") => format!("{payload} {name}/{rest}"),
            _ => value.to_owned(),
        };
        attributes.push(Attribute::new("rtpmap", rewritten));
    }
    let mut fmtp_payloads = HashSet::new();
    for value in teams_line.values("fmtp") {
        let payload = payload_of(value);
        if !kept_set.contains(payload.as_str()) {
            continue;
        }
        let cleaned = value
            .split(';')
            .filter(|parameter| !parameter.starts_with("rtx-time="))
            .collect::<Vec<_>>()
            .join(";");
        let is_opus = codec_payload("opus").is_some_and(|opus| *opus == payload);
        let is_h264 = codec_payload("h264").is_some_and(|h264| *h264 == payload);
        fmtp_payloads.insert(payload);
        attributes.push(Attribute::new(
            "fmtp",
            if is_opus {
                with_opus_send_quality(&cleaned)
            } else if is_h264 {
                with_h264_send_quality(&cleaned)
            } else {
                cleaned
            },
        ));
    }
    if let Some(opus) = codec_payload("opus").filter(|payload| !fmtp_payloads.contains(*payload)) {
        attributes.push(Attribute::new(
            "fmtp",
            with_opus_send_quality(&format!("{opus} usedtx=1")),
        ));
    }
    if let (Some(red), Some(opus)) = (codec_payload("red"), codec_payload("opus"))
        && !fmtp_payloads.contains(red)
    {
        attributes.push(Attribute::new("fmtp", format!("{red} {opus}/{opus}")));
    }
    attributes.extend(
        teams_line
            .values("rtcp")
            .map(|value| Attribute::new("rtcp", value)),
    );
    let answer_feedback: Vec<&str> = teams_line
        .values("rtcp-fb")
        .filter(|value| !value.contains("x-message"))
        .collect();
    if answer_feedback.is_empty() && !teams_line.has("rtcp-fb") {
        attributes.extend(
            offered
                .values("rtcp-fb")
                .filter(|value| kept_set.contains(payload_of(value).as_str()))
                .map(|value| Attribute::new("rtcp-fb", value)),
        );
    } else {
        attributes.extend(
            answer_feedback
                .into_iter()
                .map(|value| Attribute::new("rtcp-fb", value)),
        );
    }
    for value in teams_line.values("extmap") {
        let restored = value.replace('\\', "/").replace(NOT_ADVERTISED_SUFFIX, "");
        attributes.push(Attribute::new("extmap", restored));
    }
    attributes.extend(transport_attributes(teams_line, session));
    attributes.push(Attribute::new("mid", offered.mid().unwrap_or_default()));
    attributes.extend(
        teams_line
            .values("ptime")
            .map(|value| Attribute::new("ptime", value)),
    );
    if let Some(direction) = teams_line.direction() {
        attributes.push(Attribute::flag(direction));
    }
    if carries_candidates {
        attributes.extend(
            teams_line
                .values("candidate")
                .chain(teams_line.values("x-candidate-ipv6"))
                .map(|value| Attribute::new("candidate", browser_candidate(value))),
        );
    }
    attributes.extend(stream_ssrc_attributes(teams_line, stream_index, role));
    attributes.push(Attribute::flag("rtcp-mux"));
    if teams_line.has("rtcp-rsize") {
        attributes.push(Attribute::flag("rtcp-rsize"));
    }
    if let Some(simulcast) = offered
        .value("simulcast")
        .and_then(|value| value.strip_prefix("send "))
    {
        let rids: Vec<String> = simulcast
            .split(';')
            .map(|rid| rid.trim_start_matches('~').to_owned())
            .collect();
        attributes.extend(
            rids.iter()
                .map(|rid| Attribute::new("rid", format!("{rid} recv"))),
        );
        attributes.push(Attribute::new(
            "simulcast",
            format!("recv {}", rids.join(";")),
        ));
    }
    // A rejected line still needs a format. Teams rejects with a static payload
    // such as `34` that has no rtpmap, so fall back to the offered payload.
    let formats = if kept.is_empty() && teams_line.port == "0" {
        offered.formats.iter().take(1).cloned().collect()
    } else {
        kept
    };
    Media {
        kind: offered.kind.clone(),
        port: teams_line.port.clone(),
        proto: offered.proto.clone(),
        formats,
        connection: teams_line
            .connection
            .clone()
            .or_else(|| session.connection.clone()),
        bandwidths: teams_line.bandwidths.clone(),
        attributes,
    }
}

fn stream_ssrc_attributes(teams_line: &Media, stream_index: u32, role: LineRole) -> Vec<Attribute> {
    let (Some(primary), retransmission) = stream_ssrcs(teams_line, stream_index) else {
        return Vec::new();
    };
    let stream = format!("{}-{primary}", role.stream_prefix());
    let mut attributes = Vec::new();
    for ssrc in [Some(primary), retransmission].into_iter().flatten() {
        attributes.push(Attribute::new(
            "ssrc",
            format!("{ssrc} cname:{}", stream_cname(primary)),
        ));
        attributes.push(Attribute::new(
            "ssrc",
            format!("{ssrc} msid:{stream} {stream}"),
        ));
    }
    if let Some(retransmission) = retransmission {
        attributes.push(Attribute::new(
            "ssrc-group",
            format!("FID {primary} {retransmission}"),
        ));
    }
    attributes
}

fn stream_cname(primary: u32) -> String {
    format!("teams{primary}")
}

fn stream_ssrcs(teams_line: &Media, stream_index: u32) -> (Option<u32>, Option<u32>) {
    let offset = stream_index * SSRC_RANGE_SIZE;
    if let Some(group) = teams_line
        .value("ssrc-group")
        .and_then(|value| value.strip_prefix("FID "))
    {
        let mut ssrcs = group
            .split(' ')
            .filter_map(|value| value.parse::<u32>().ok());
        let primary = ssrcs.next().map(|ssrc| ssrc + offset);
        return (primary, ssrcs.next().map(|ssrc| ssrc + offset));
    }
    let first = teams_line
        .value("x-ssrc-range")
        .and_then(|range| range.split('-').next()?.parse::<u32>().ok())
        .map(|ssrc| ssrc + offset);
    (first, None)
}

fn browser_candidate(value: &str) -> String {
    let mut parts: Vec<&str> = value.split(' ').collect();
    if let Some(position) = parts.iter().position(|part| *part == "MTURNID") {
        parts.truncate(position);
    }
    let tcp_type = match parts
        .get(2)
        .map(|transport| transport.to_ascii_lowercase())
        .as_deref()
    {
        Some("tcp-pass") => Some("passive"),
        Some("tcp-act") => Some("active"),
        Some("tcp-so") => Some("so"),
        _ => None,
    };
    if tcp_type.is_some() {
        parts[2] = "tcp";
    }
    let mut candidate = parts.join(" ");
    if let Some(tcp_type) = tcp_type {
        candidate.push_str(" tcptype ");
        candidate.push_str(tcp_type);
    }
    candidate
}

fn browser_data_line(teams_line: &Media, offered: &Media, session: &Session) -> Media {
    let mut attributes = Vec::new();
    attributes.extend(
        teams_line
            .values("x-source-streamid")
            .map(|value| Attribute::new("x-source-streamid", value)),
    );
    attributes.extend(transport_attributes(teams_line, session));
    attributes.push(Attribute::new("mid", offered.mid().unwrap_or_default()));
    attributes.extend(
        offered
            .values("sctp-port")
            .map(|value| Attribute::new("sctp-port", value)),
    );
    Media {
        kind: offered.kind.clone(),
        port: teams_line.port.clone(),
        proto: offered.proto.clone(),
        formats: offered.formats.clone(),
        connection: teams_line
            .connection
            .clone()
            .or_else(|| session.connection.clone()),
        bandwidths: Vec::new(),
        attributes,
    }
}

const BROWSER_PORT: &str = "9";
const BROWSER_PROTO: &str = "UDP/TLS/RTP/SAVPF";
const BROWSER_CONNECTION: &str = "IN IP4 0.0.0.0";
const BROWSER_RTCP: &str = "9 IN IP4 0.0.0.0";
const BROWSER_DATA_PROTO: &str = "UDP/DTLS/SCTP";
const BROWSER_DATA_FORMAT: &str = "webrtc-datachannel";
const SCTP_PORT: &str = "5000";
const SCTP_MAX_MESSAGE_SIZE: &str = "262144";
const PLACEHOLDER_CANDIDATE_TAIL: &str = " 1234 typ host";
const TEAMS_ONLY_ATTRIBUTES: [&str; 6] = [
    "x-multi-stream",
    "x-signaling-fb",
    "x-ssrc-range",
    "x-source-streamid",
    "x-data-protocol",
    "label",
];
const TRANSPORT_ATTRIBUTES: [&str; 5] = [
    "setup",
    "ice-ufrag",
    "ice-pwd",
    "fingerprint",
    "ice-options",
];

/// A Teams offer normalized for the local RTC peer; `lines` maps each peer media line to its Teams line.
#[derive(Debug, Clone)]
pub struct RemoteOffer {
    pub browser_sdp: String,
    pub lines: Vec<SignaledLine>,
}

impl RemoteOffer {
    pub fn plan(&self) -> OfferPlan {
        let mut plan = OfferPlan::default();
        for line in &self.lines {
            match line.role {
                LineRole::ScreenShare => plan
                    .screen_share_mids
                    .extend(line.browser_mids.iter().cloned()),
                _ => {}
            }
            if line.browser_mids.len() > 1 {
                plan.gallery_mids.extend(line.browser_mids.iter().cloned());
                plan.fold_groups.push(line.browser_mids.clone());
            }
        }
        plan
    }
}

fn effective_fold_groups(plan: &OfferPlan) -> Vec<Vec<String>> {
    if !plan.fold_groups.is_empty() {
        return plan.fold_groups.clone();
    }
    if plan.gallery_mids.len() > 1 {
        vec![plan.gallery_mids.clone()]
    } else {
        Vec::new()
    }
}

fn role_of_teams_line(line: &Media) -> LineRole {
    match line.value("label") {
        Some("main-audio") => LineRole::MainAudio,
        Some("main-video") => LineRole::MainVideo,
        Some("applicationsharing-video") => LineRole::ScreenShare,
        Some("data") => LineRole::Data,
        _ => match line.kind.as_str() {
            "audio" => LineRole::MainAudio,
            "x-data" | "application" => LineRole::Data,
            _ => LineRole::MainVideo,
        },
    }
}

/// Folded gallery lines get the mids just below the carrier line's own mid, unless another line already uses one of them.
fn folded_mids(carrier: &str, count: usize, taken: &[String]) -> Vec<String> {
    let below = match carrier.parse::<usize>() {
        Ok(last) if last + 1 >= count => Some(
            (last + 1 - count..=last)
                .map(|mid| mid.to_string())
                .collect::<Vec<_>>(),
        ),
        _ => None,
    };
    match below.filter(|mids| {
        mids.iter()
            .all(|mid| mid == carrier || !taken.contains(mid))
    }) {
        Some(mids) => mids,
        None => (0..count)
            .map(|index| {
                if index + 1 == count {
                    carrier.to_owned()
                } else {
                    format!("{carrier}-{index}")
                }
            })
            .collect(),
    }
}

pub fn from_teams_offer(teams_sdp: &str) -> Result<RemoteOffer> {
    let teams = parse(teams_sdp)?;
    let mut media = Vec::new();
    let mut lines = Vec::new();
    let mut taken: Vec<String> = teams
        .media
        .iter()
        .filter_map(|line| line.mid().map(str::to_owned))
        .collect();
    for source in &teams.media {
        let role = role_of_teams_line(source);
        let carrier = source.mid().unwrap_or_default().to_owned();
        let folded = source
            .value("x-multi-stream")
            .and_then(|value| value.split(' ').next()?.parse::<usize>().ok())
            .filter(|count| *count > 1);
        let mids = match folded {
            Some(count) => folded_mids(&carrier, count, &taken),
            None => vec![carrier.clone()],
        };
        taken.extend(mids.iter().cloned());
        for (index, mid) in mids.iter().enumerate() {
            let converted = if role == LineRole::Data {
                browser_data_from_teams(source, mid, &teams.session)
            } else {
                browser_rtp_from_teams(
                    source,
                    mid,
                    role,
                    folded.is_some(),
                    index == 0 && lines.is_empty(),
                    &teams.session,
                )
            };
            media.push(converted);
        }
        lines.push(SignaledLine {
            browser_mids: mids,
            role,
        });
    }
    let mut session = teams.session.clone();
    session.bandwidths.clear();
    session.connection = None;
    session.attributes.retain(|attribute| {
        matches!(
            attribute.name.as_str(),
            "extmap-allow-mixed" | "msid-semantic"
        )
    });
    session.attributes.push(Attribute::new(
        "group",
        bundle_group(media.iter().map(|line| (line.port.as_str(), line.mid()))),
    ));
    Ok(RemoteOffer {
        browser_sdp: write(&SessionDescription { session, media }),
        lines,
    })
}

fn transport_from_teams(source: &Media, session: &Session) -> Vec<Attribute> {
    TRANSPORT_ATTRIBUTES
        .iter()
        .filter_map(|name| {
            source
                .attributes
                .iter()
                .chain(&session.attributes)
                .find(|attribute| attribute.name == *name)
                .cloned()
        })
        .collect()
}

fn browser_data_from_teams(source: &Media, mid: &str, session: &Session) -> Media {
    let mut attributes = transport_from_teams(source, session);
    attributes.push(Attribute::new("mid", mid));
    attributes.push(Attribute::new("sctp-port", SCTP_PORT));
    attributes.push(Attribute::new("max-message-size", SCTP_MAX_MESSAGE_SIZE));
    Media {
        kind: "application".to_owned(),
        port: BROWSER_PORT.to_owned(),
        proto: BROWSER_DATA_PROTO.to_owned(),
        formats: vec![BROWSER_DATA_FORMAT.to_owned()],
        connection: Some(BROWSER_CONNECTION.to_owned()),
        bandwidths: Vec::new(),
        attributes,
    }
}

fn browser_rtp_from_teams(
    source: &Media,
    mid: &str,
    role: LineRole,
    folded: bool,
    carries_candidate: bool,
    session: &Session,
) -> Media {
    let rtpmap = source.rtpmap();
    let is_rtx = |payload: &str| {
        rtpmap
            .get(payload)
            .is_some_and(|encoding| encoding.starts_with("rtx/"))
    };
    let mut attributes = Vec::new();
    let mut expanded_feedback: Vec<Attribute> = Vec::new();
    let mut signals_ssrc = false;
    let mut ssrc_groups = Vec::new();
    for attribute in &source.attributes {
        let value = attribute.value.as_deref().unwrap_or_default();
        match attribute.name.as_str() {
            name if TEAMS_ONLY_ATTRIBUTES.contains(&name) => {}
            "x-candidate-ipv6" => {
                if carries_candidate {
                    attributes.push(Attribute::new("candidate", browser_candidate(value)));
                }
            }
            name if name.starts_with("x-") => {}
            "mid" | "rtcp-mux" => {}
            name if TRANSPORT_ATTRIBUTES.contains(&name) => {}
            "candidate" => {
                if carries_candidate && !value.contains(PLACEHOLDER_CANDIDATE_TAIL) {
                    attributes.push(Attribute::new("candidate", browser_candidate(value)));
                }
            }
            "ssrc" => {
                let placeholder = value.contains("fake_attribute") || value.starts_with("1 ");
                if !folded && !placeholder {
                    signals_ssrc = true;
                    attributes.push(attribute.clone());
                }
            }
            "ssrc-group" => {
                if !folded {
                    ssrc_groups.push(attribute.clone());
                }
            }
            "rtcp" => attributes.push(Attribute::new("rtcp", BROWSER_RTCP)),
            "rtpmap" => attributes.push(Attribute::new("rtpmap", browser_rtpmap(value))),
            "extmap" => attributes.push(Attribute::new("extmap", browser_extmap(value))),
            "rtcp-fb" => match value.strip_prefix("* ") {
                Some(kind) => expanded_feedback.extend(
                    source
                        .formats
                        .iter()
                        .filter(|payload| !is_rtx(payload))
                        .map(|payload| Attribute::new("rtcp-fb", format!("{payload} {kind}"))),
                ),
                None => attributes.push(attribute.clone()),
            },
            _ => attributes.push(attribute.clone()),
        }
    }
    attributes.extend(expanded_feedback);
    attributes.extend(transport_from_teams(source, session));
    attributes.push(Attribute::new("mid", mid));
    if signals_ssrc {
        attributes.extend(ssrc_groups);
    } else if !folded {
        attributes.extend(stream_ssrc_attributes(source, 0, role));
    }
    attributes.push(Attribute::flag("rtcp-mux"));
    Media {
        kind: source.kind.clone(),
        port: BROWSER_PORT.to_owned(),
        proto: BROWSER_PROTO.to_owned(),
        formats: source.formats.clone(),
        connection: Some(BROWSER_CONNECTION.to_owned()),
        bandwidths: Vec::new(),
        attributes,
    }
}

fn browser_rtpmap(value: &str) -> String {
    match value.split_once(' ') {
        Some((payload, encoding)) if encoding.eq_ignore_ascii_case("red/8000") => {
            format!("{payload} red/48000/2")
        }
        _ => value.to_owned(),
    }
}

fn browser_extmap(value: &str) -> String {
    value.replace('\\', "/").replace(NOT_ADVERTISED_SUFFIX, "")
}

/// The RTC peer answers offered media lines in their negotiated order and keeps their mids, so the offer plan applies unchanged.
pub fn to_teams_answer(
    browser_answer_sdp: &str,
    remote: &RemoteOffer,
    numbers: &mut impl NumberSource,
) -> Result<SignaledOffer> {
    to_teams_offer(browser_answer_sdp, &remote.plan(), numbers)
}

#[cfg(test)]
mod participant_audio_extension_tests {
    use super::audio_level_extension_id;

    #[test]
    fn finds_audio_level_extension_on_audio_media_line() {
        let sdp = "v=0\r\na=group:BUNDLE 0 1\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=extmap:7 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=extmap:5/sendonly urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\n";
        assert_eq!(audio_level_extension_id(sdp), Some(5));
    }

    #[test]
    fn ignores_audio_level_extension_advertised_only_for_video() {
        let sdp = "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=extmap:7 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=mid:audio\r\n";
        assert_eq!(audio_level_extension_id(sdp), None);
    }

    #[test]
    fn accepts_audio_level_extension_at_session_scope() {
        let sdp = "v=0\r\na=extmap:4 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=mid:audio\r\n";
        assert_eq!(audio_level_extension_id(sdp), Some(4));
    }
}

#[cfg(test)]
mod remote_video_receive_plan_tests {
    use super::{
        LineRole, SignaledLine, SignaledOffer, remote_video_slots_from_answer, send_payload_type,
    };

    #[test]
    fn camera_sends_the_answer_payload_for_its_mid() {
        let answer = concat!(
            "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n",
            "m=video 9 RTP/SAVP 107\r\na=mid:1\r\na=sendrecv\r\na=rtpmap:107 H264/90000\r\n",
            "m=video 9 RTP/SAVP 102\r\na=mid:2\r\na=sendonly\r\na=rtpmap:102 H264/90000\r\n",
        );
        assert_eq!(send_payload_type(answer, "1", "h264"), Some(107));
        assert_eq!(send_payload_type(answer, "2", "h264"), None);
    }

    #[test]
    fn maps_remote_video_source_ids_to_receive_mids_and_skips_local_camera() {
        let answer = concat!(
            "v=0\r\n",
            "o=- 1 1 IN IP4 127.0.0.1\r\n",
            "s=-\r\n",
            "t=0 0\r\n",
            "m=video 9 RTP/SAVP 102\r\n",
            "a=label:main-video\r\n",
            "a=mid:1\r\n",
            "a=x-source-streamid:100\r\n",
            "m=video 9 RTP/SAVP 102\r\n",
            "a=label:main-video\r\n",
            "a=mid:2\r\n",
            "a=x-source-streamid:201\r\n",
            "m=video 9 RTP/SAVP 102\r\n",
            "a=label:main-video\r\n",
            "a=mid:3\r\n",
            "a=x-source-streamid:202\r\n",
            "m=video 9 RTP/SAVP 102\r\n",
            "a=label:applicationsharing-video\r\n",
            "a=mid:4\r\n",
            "a=x-source-streamid:301\r\n",
        );
        let offer = SignaledOffer {
            sdp: String::new(),
            lines: [
                ("1", LineRole::MainVideo),
                ("2", LineRole::MainVideo),
                ("3", LineRole::MainVideo),
                ("4", LineRole::ScreenShare),
            ]
            .into_iter()
            .map(|(mid, role)| SignaledLine {
                browser_mids: vec![mid.to_owned()],
                role,
            })
            .collect(),
        };

        assert_eq!(
            remote_video_slots_from_answer(answer, &offer).unwrap(),
            vec![("2".to_owned(), 201), ("3".to_owned(), 202)]
        );
    }
}
