//! Receive-side video reordering with deadlines tied to local packet arrival.
//!
//! The RTP clock is useful for media ordering and decoder timestamps, but it is not a reliable
//! wall-clock for playout deadlines. A remote sender's clock can drift from this process and turn
//! a nominally short jitter buffer into a growing delay line. The upstream packet store handles
//! ordering and deduplication. This interceptor supplies the local video playout policy through
//! the registry driven by WebRTC.rs. Audio passes through without buffering here.
use std::time::{Duration, Instant};

#[cfg(feature = "dev-profiling")]
use rtc_interceptor::Rejected;
use rtc_interceptor::{Interceptor, JitterBuffer, Packet, StreamInfo, TaggedPacket};
use sansio::Protocol;
use tokio::sync::broadcast;
use webrtc::error::Error;

#[cfg(feature = "dev-profiling")]
use super::REMOTE_VIDEO_RTP_STALL_TIMEOUT;

const VIDEO_JITTER_DEPTH: Duration = Duration::from_millis(80);
const VIDEO_JITTER_MAX_PACKET_RESIDENCE: Duration = Duration::from_millis(300);
const VIDEO_JITTER_CAPACITY: usize = 512;
const MAX_DROPPED_VIDEO_TIMESTAMPS: usize = 256;
const MAX_RETIRED_VIDEO_SSRCS: usize = 256;
const PASSTHROUGH_QUEUE_CAPACITY: usize = 512;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
struct VideoPacketKey {
    ssrc: u32,
    sequence: u16,
    timestamp: u32,
}

fn video_packet_key(packet: &TaggedPacket) -> Option<VideoPacketKey> {
    let Packet::Rtp(rtp) = &packet.message.packet else {
        return None;
    };
    Some(VideoPacketKey {
        ssrc: rtp.header.ssrc,
        sequence: rtp.header.sequence_number,
        timestamp: rtp.header.timestamp,
    })
}

struct VideoJitterStream {
    info: StreamInfo,
    buffer: JitterBuffer,
    /// Playout deadline keyed by the jitter buffer's extended RTP sequence number.
    deadlines: std::collections::HashMap<u64, Instant>,
    /// Local arrival time keyed by the wire packet identity, used for expiry and diagnostics.
    packet_arrivals: std::collections::HashMap<VideoPacketKey, (u64, Instant)>,
    arrival_order: std::collections::BinaryHeap<std::cmp::Reverse<(Instant, VideoPacketKey)>>,
    last_received_sequence: Option<u16>,
    last_received_timestamp: Option<u32>,
    dropped_timestamps: std::collections::HashSet<u32>,
    dropped_timestamp_order: std::collections::VecDeque<u32>,
}

impl VideoJitterStream {
    fn new(info: StreamInfo) -> Self {
        Self {
            info,
            buffer: JitterBuffer::new(VIDEO_JITTER_CAPACITY),
            deadlines: std::collections::HashMap::new(),
            packet_arrivals: std::collections::HashMap::new(),
            arrival_order: std::collections::BinaryHeap::new(),
            last_received_sequence: None,
            last_received_timestamp: None,
            dropped_timestamps: std::collections::HashSet::new(),
            dropped_timestamp_order: std::collections::VecDeque::new(),
        }
    }

    /// Reset ordering only for a genuine timestamp discontinuity. Ordinary reordering is left to
    /// `JitterBuffer`, which is sequence-aware and deduplicates retransmissions.
    fn prepare_packet(&mut self, key: VideoPacketKey) -> Option<usize> {
        let restarted = self
            .last_received_timestamp
            .is_some_and(|previous_timestamp| {
                let clock_rate = if self.info.clock_rate == 0 {
                    90_000
                } else {
                    self.info.clock_rate
                };
                let delta = key.timestamp.wrapping_sub(previous_timestamp) as i32;
                delta.unsigned_abs() > clock_rate.saturating_mul(10)
            });

        let dropped = if restarted {
            let dropped = self.buffer.len();
            self.buffer.reset();
            self.deadlines.clear();
            self.packet_arrivals.clear();
            self.arrival_order.clear();
            self.dropped_timestamps.clear();
            self.dropped_timestamp_order.clear();
            Some(dropped)
        } else {
            None
        };

        let is_newer = self.last_received_sequence.is_none_or(|previous| {
            let delta = key.sequence.wrapping_sub(previous);
            delta != 0 && delta < 0x8000
        });
        if restarted || is_newer {
            self.last_received_sequence = Some(key.sequence);
            self.last_received_timestamp = Some(key.timestamp);
        }
        dropped
    }

    fn front_deadline(&self) -> Option<Instant> {
        self.deadlines.get(&self.buffer.front_sequence()?).copied()
    }

    fn insert_packet(&mut self, key: VideoPacketKey, extended_sequence: u64, arrived_at: Instant) {
        self.deadlines
            .insert(extended_sequence, arrived_at + VIDEO_JITTER_DEPTH);
        self.packet_arrivals
            .insert(key, (extended_sequence, arrived_at));
        self.arrival_order
            .push(std::cmp::Reverse((arrived_at, key)));
    }

    fn remove_packet(&mut self, key: VideoPacketKey) -> Option<Instant> {
        let (sequence, arrived_at) = self.packet_arrivals.remove(&key)?;
        self.deadlines.remove(&sequence);
        Some(arrived_at)
    }

    fn remember_dropped_timestamp(&mut self, timestamp: u32) {
        if self.dropped_timestamps.insert(timestamp) {
            self.dropped_timestamp_order.push_back(timestamp);
        }
        while self.dropped_timestamp_order.len() > MAX_DROPPED_VIDEO_TIMESTAMPS {
            if let Some(oldest) = self.dropped_timestamp_order.pop_front() {
                self.dropped_timestamps.remove(&oldest);
            }
        }
    }

    /// Drop a complete RTP access unit, never an arbitrary fragment, and preserve sequence
    /// ordering state so late fragments from the same frame cannot re-enter the decoder.
    fn drop_access_unit(&mut self, timestamp: u32) -> Vec<(VideoPacketKey, Instant, bool)> {
        self.remember_dropped_timestamp(timestamp);
        let mut dropped = Vec::new();
        while let Some(packet) = self.buffer.pop_at_timestamp(timestamp) {
            if let Some(key) = video_packet_key(&packet)
                && let Some(arrived_at) = self.remove_packet(key)
            {
                let marker =
                    matches!(&packet.message.packet, Packet::Rtp(rtp) if rtp.header.marker);
                dropped.push((key, arrived_at, marker));
            }
        }
        dropped
    }

    fn prune_arrival_order(&mut self) {
        loop {
            let Some(std::cmp::Reverse((arrived_at, key))) = self.arrival_order.peek().copied()
            else {
                return;
            };
            let is_live = self
                .packet_arrivals
                .get(&key)
                .is_some_and(|(_, recorded_at)| *recorded_at == arrived_at);
            if is_live {
                return;
            }
            self.arrival_order.pop();
        }
    }

    fn oldest_arrival_deadline(&mut self) -> Option<Instant> {
        self.prune_arrival_order();
        self.arrival_order
            .peek()
            .and_then(|std::cmp::Reverse((arrived_at, _))| {
                arrived_at.checked_add(VIDEO_JITTER_MAX_PACKET_RESIDENCE)
            })
    }

    fn expired_timestamps(&mut self, now: Instant) -> Vec<(u32, Duration)> {
        let mut expired = std::collections::HashMap::<u32, Duration>::new();
        self.prune_arrival_order();
        loop {
            let Some(std::cmp::Reverse((arrived_at, key))) = self.arrival_order.peek().copied()
            else {
                break;
            };
            let age = now.saturating_duration_since(arrived_at);
            if age < VIDEO_JITTER_MAX_PACKET_RESIDENCE {
                break;
            }
            self.arrival_order.pop();
            expired
                .entry(key.timestamp)
                .and_modify(|oldest| *oldest = (*oldest).max(age))
                .or_insert(age);
        }
        expired.into_iter().collect()
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct VideoExpiry {
    pub(super) ssrc: u32,
    pub(super) observed_at: Instant,
}

pub(super) struct VideoJitter {
    expiry: broadcast::Sender<VideoExpiry>,
    streams: std::collections::HashMap<u32, VideoJitterStream>,
    retired_video_ssrcs: std::collections::HashSet<u32>,
    retired_video_ssrc_order: std::collections::VecDeque<u32>,
    passthrough_read: std::collections::VecDeque<TaggedPacket>,
    write_queue: std::collections::VecDeque<TaggedPacket>,
    last_now: Instant,
    #[cfg(feature = "dev-profiling")]
    diagnostics: VideoJitterDiagnostics,
}

impl VideoJitter {
    pub(super) fn new(expiry: broadcast::Sender<VideoExpiry>) -> Self {
        Self {
            expiry,
            streams: std::collections::HashMap::new(),
            retired_video_ssrcs: std::collections::HashSet::new(),
            retired_video_ssrc_order: std::collections::VecDeque::new(),
            passthrough_read: std::collections::VecDeque::new(),
            write_queue: std::collections::VecDeque::new(),
            last_now: Instant::now(),
            #[cfg(feature = "dev-profiling")]
            diagnostics: VideoJitterDiagnostics::new(),
        }
    }

    fn drop_expired_access_units(&mut self, now: Instant) {
        let expired: Vec<_> = self
            .streams
            .iter_mut()
            .flat_map(|(&ssrc, stream)| {
                stream
                    .expired_timestamps(now)
                    .into_iter()
                    .map(move |(timestamp, age)| (ssrc, timestamp, age))
            })
            .collect();

        let mut notified = std::collections::HashSet::new();
        for (ssrc, timestamp, _age) in expired {
            let dropped = self
                .streams
                .get_mut(&ssrc)
                .map(|stream| stream.drop_access_unit(timestamp))
                .unwrap_or_default();
            if dropped.is_empty() {
                continue;
            }
            // Notify once per source for a batch of expired frames. The
            // track can request an IDR before another RTP packet is released.
            if notified.insert(ssrc) {
                let _ = self.expiry.send(VideoExpiry {
                    ssrc,
                    observed_at: now,
                });
            }
            #[cfg(feature = "dev-profiling")]
            {
                for (key, _, _) in &dropped {
                    self.diagnostics.packet_dropped(*key);
                }
                self.diagnostics
                    .access_unit_dropped(ssrc, now, timestamp, _age, &dropped);
            }
        }
    }

    fn push_passthrough(
        queue: &mut std::collections::VecDeque<TaggedPacket>,
        packet: TaggedPacket,
    ) {
        if queue.len() >= PASSTHROUGH_QUEUE_CAPACITY {
            // Feedback and unknown-stream packets are time-sensitive; under sustained backpressure
            // keep the newest control/media observations instead of growing an unbounded queue.
            queue.pop_front();
        }
        queue.push_back(packet);
    }
}

#[cfg(feature = "dev-profiling")]
struct VideoJitterDiagnostics {
    enabled: bool,
    video_ssrcs: std::collections::HashSet<u32>,
    clock_rates: std::collections::HashMap<u32, u32>,
    arrivals: std::collections::HashMap<(u32, u16), Instant>,
    arrival_order: std::collections::VecDeque<((u32, u16), Instant)>,
    streams: std::collections::HashMap<u32, JitterWindow>,
    timeout_lateness_us: Vec<u64>,
    last_ingress: std::collections::HashMap<u32, (Instant, Instant, u16, u32)>,
}

#[cfg(feature = "dev-profiling")]
struct JitterWindow {
    started_at: Instant,
    packets_received: u64,
    packets_released: u64,
    packets_reordered: u64,
    duplicates: u64,
    late_packets: u64,
    overflow_packets: u64,
    pending: usize,
    pending_high_water: usize,
    access_units_dropped: u64,
    stale_packets_dropped: u64,
    tracking_misses: u64,
    residence_us: Vec<u64>,
    last_release_at: Option<Instant>,
    current_release_burst: u64,
    release_burst_sizes: Vec<u64>,
    media_timeline_anchor: Option<(Instant, u32)>,
    timestamp_lead_us: Vec<i64>,
}

#[cfg(feature = "dev-profiling")]
impl VideoJitterDiagnostics {
    const MAX_TRACKED_PACKETS: usize = 16_384;
    const MAX_SAMPLES: usize = 512;

    fn new() -> Self {
        Self {
            enabled: crate::startup_trace::meeting_enabled(),
            video_ssrcs: std::collections::HashSet::new(),
            clock_rates: std::collections::HashMap::new(),
            arrivals: std::collections::HashMap::new(),
            arrival_order: std::collections::VecDeque::new(),
            streams: std::collections::HashMap::new(),
            timeout_lateness_us: Vec::new(),
            last_ingress: std::collections::HashMap::new(),
        }
    }

    fn bind_remote_stream(&mut self, info: &StreamInfo) {
        if self.enabled && info.mime_type.starts_with("video/") {
            self.video_ssrcs.insert(info.ssrc);
            self.clock_rates.insert(info.ssrc, info.clock_rate.max(1));
        }
    }

    fn unbind_remote_stream(&mut self, info: &StreamInfo) {
        self.video_ssrcs.remove(&info.ssrc);
        self.last_ingress.remove(&info.ssrc);
        self.clock_rates.remove(&info.ssrc);
        self.arrivals.retain(|(ssrc, _), _| *ssrc != info.ssrc);
        self.arrival_order
            .retain(|((ssrc, _), _)| *ssrc != info.ssrc);
        self.streams.remove(&info.ssrc);
    }

    // Observe before reordering, expiry or rejection. Record both the transport's
    // arrival clock and the local invocation clock so driver backlog is visible.
    fn observe_ingress(&mut self, key: VideoPacketKey, arrived_at: Instant) {
        if !self.enabled || !self.video_ssrcs.contains(&key.ssrc) {
            return;
        }
        let observed_at = Instant::now();
        let previous = self.last_ingress.insert(
            key.ssrc,
            (arrived_at, observed_at, key.sequence, key.timestamp),
        );
        let Some((previous_arrival, previous_observation, sequence, timestamp)) = previous else {
            return;
        };
        let arrival_gap = arrived_at.saturating_duration_since(previous_arrival);
        let observation_gap = observed_at.saturating_duration_since(previous_observation);
        if arrival_gap < REMOTE_VIDEO_RTP_STALL_TIMEOUT
            && observation_gap < REMOTE_VIDEO_RTP_STALL_TIMEOUT
        {
            return;
        }
        let sequence_delta = key.sequence.wrapping_sub(sequence) as i16;
        let timestamp_delta = key.timestamp.wrapping_sub(timestamp) as i32;
        let clock_rate = self
            .clock_rates
            .get(&key.ssrc)
            .copied()
            .unwrap_or(90_000)
            .max(1);
        crate::startup_trace::meeting_event(
            "meeting_video_ingress_gap",
            crate::startup_trace::generation(),
            "remote-video",
            &format!(
                "ssrc_hash={} arrival_gap_ms={} observation_gap_ms={} arrival_to_observation_us={} previous_sequence={} sequence={} sequence_delta={} timestamp_delta_ticks={} timestamp_delta_ms={} stage=before_jitter",
                crate::startup_trace::short_hash(&key.ssrc.to_string()),
                arrival_gap.as_millis(),
                observation_gap.as_millis(),
                observed_at
                    .saturating_duration_since(arrived_at)
                    .as_micros(),
                sequence,
                key.sequence,
                sequence_delta,
                timestamp_delta,
                i64::from(timestamp_delta) * 1000 / i64::from(clock_rate),
            ),
        );
    }

    fn packet_arrived(&mut self, key: VideoPacketKey, now: Instant) {
        if !self.enabled || !self.video_ssrcs.contains(&key.ssrc) {
            return;
        }
        self.trim_arrivals(now);
        let window = self
            .streams
            .entry(key.ssrc)
            .or_insert_with(|| JitterWindow::new(now));
        let clock_rate = self.clock_rates.get(&key.ssrc).copied().unwrap_or(90_000);
        if let Some((anchor_at, anchor_timestamp)) = window.media_timeline_anchor {
            let delta_ticks = key.timestamp.wrapping_sub(anchor_timestamp) as i32;
            if delta_ticks >= 0 {
                let media_elapsed_us =
                    u128::from(delta_ticks as u32) * 1_000_000 / u128::from(clock_rate.max(1));
                let arrival_elapsed_us = now.saturating_duration_since(anchor_at).as_micros();
                let lead = media_elapsed_us as i128 - arrival_elapsed_us as i128;
                if window.timestamp_lead_us.len() < Self::MAX_SAMPLES {
                    window
                        .timestamp_lead_us
                        .push(lead.clamp(i64::MIN as i128, i64::MAX as i128) as i64);
                }
                if media_elapsed_us > 10_000_000 {
                    window.media_timeline_anchor = Some((now, key.timestamp));
                }
            } else if delta_ticks.unsigned_abs() > clock_rate.saturating_mul(10) {
                window.media_timeline_anchor = Some((now, key.timestamp));
            }
        } else {
            window.media_timeline_anchor = Some((now, key.timestamp));
        }

        let arrival_key = (key.ssrc, key.sequence);
        if self.arrivals.contains_key(&arrival_key) {
            return;
        }
        if self.arrivals.len() >= Self::MAX_TRACKED_PACKETS {
            if let Some(window) = self.streams.get_mut(&key.ssrc) {
                window.tracking_misses = window.tracking_misses.saturating_add(1);
            }
            return;
        }
        self.arrivals.insert(arrival_key, now);
        self.arrival_order.push_back((arrival_key, now));
        if let Some(window) = self.streams.get_mut(&key.ssrc) {
            window.packets_received = window.packets_received.saturating_add(1);
            window.pending = window.pending.saturating_add(1);
            window.pending_high_water = window.pending_high_water.max(window.pending);
        }
    }

    fn packet_reordered(&mut self, ssrc: u32, now: Instant) {
        if let Some(window) = self.streams.get_mut(&ssrc) {
            window.packets_reordered = window.packets_reordered.saturating_add(1);
        } else if self.enabled && self.video_ssrcs.contains(&ssrc) {
            self.streams.insert(ssrc, JitterWindow::new(now));
        }
    }

    fn packet_rejected(&mut self, ssrc: u32, reason: Rejected, now: Instant) {
        if !self.enabled || !self.video_ssrcs.contains(&ssrc) {
            return;
        }
        let window = self
            .streams
            .entry(ssrc)
            .or_insert_with(|| JitterWindow::new(now));
        match reason {
            Rejected::Duplicate => window.duplicates = window.duplicates.saturating_add(1),
            Rejected::Late => window.late_packets = window.late_packets.saturating_add(1),
            Rejected::Overflow => {
                window.overflow_packets = window.overflow_packets.saturating_add(1)
            }
            Rejected::ForeignSsrc => {}
        }
    }

    fn packet_released(&mut self, key: VideoPacketKey, now: Instant) {
        if !self.enabled || !self.video_ssrcs.contains(&key.ssrc) {
            return;
        }
        let window = self
            .streams
            .entry(key.ssrc)
            .or_insert_with(|| JitterWindow::new(now));
        match window.last_release_at {
            Some(previous) if previous == now => {
                window.current_release_burst = window.current_release_burst.saturating_add(1);
            }
            Some(_) => {
                if window.release_burst_sizes.len() < Self::MAX_SAMPLES {
                    window
                        .release_burst_sizes
                        .push(window.current_release_burst);
                }
                window.last_release_at = Some(now);
                window.current_release_burst = 1;
            }
            None => {
                window.last_release_at = Some(now);
                window.current_release_burst = 1;
            }
        }
        window.packets_released = window.packets_released.saturating_add(1);
        if let Some(arrived_at) = self.arrivals.remove(&(key.ssrc, key.sequence)) {
            window.pending = window.pending.saturating_sub(1);
            if window.pending == 0 {
                window.media_timeline_anchor = None;
            }
            if window.residence_us.len() < Self::MAX_SAMPLES {
                window.residence_us.push(
                    now.saturating_duration_since(arrived_at)
                        .as_micros()
                        .min(u128::from(u64::MAX)) as u64,
                );
            }
        } else {
            window.tracking_misses = window.tracking_misses.saturating_add(1);
        }

        if window.started_at.elapsed() >= Duration::from_secs(5) {
            let hold = percentile_summary(&mut window.residence_us);
            if window.current_release_burst > 0
                && window.release_burst_sizes.len() < Self::MAX_SAMPLES
            {
                window
                    .release_burst_sizes
                    .push(window.current_release_burst);
            }
            window.current_release_burst = 0;
            window.last_release_at = None;
            let release_burst = percentile_summary(&mut window.release_burst_sizes);
            let timeout_lateness = percentile_summary(&mut self.timeout_lateness_us);
            let timestamp_lead = percentile_summary_signed(&mut window.timestamp_lead_us);
            crate::startup_trace::meeting_event(
                "meeting_video_jitter_window",
                crate::startup_trace::generation(),
                "remote-video",
                &format!(
                    "ssrc_hash={} configured_depth_ms={} max_residence_ms={} received={} released={} pending={} pending_high_water={} reordered={} duplicates={} late={} overflow={} access_units_dropped={} stale_packets_dropped={} tracking_misses={} residence={hold} timeout_lateness={timeout_lateness} release_burst_packets={release_burst} rtp_timestamp_lead={timestamp_lead}",
                    crate::startup_trace::short_hash(&key.ssrc.to_string()),
                    VIDEO_JITTER_DEPTH.as_millis(),
                    VIDEO_JITTER_MAX_PACKET_RESIDENCE.as_millis(),
                    window.packets_received,
                    window.packets_released,
                    window.pending,
                    window.pending_high_water,
                    window.packets_reordered,
                    window.duplicates,
                    window.late_packets,
                    window.overflow_packets,
                    window.access_units_dropped,
                    window.stale_packets_dropped,
                    window.tracking_misses,
                ),
            );
            window.started_at = now;
            window.packets_received = 0;
            window.packets_released = 0;
            window.packets_reordered = 0;
            window.duplicates = 0;
            window.late_packets = 0;
            window.overflow_packets = 0;
            window.pending_high_water = window.pending;
            window.access_units_dropped = 0;
            window.stale_packets_dropped = 0;
            window.tracking_misses = 0;
        }
    }

    fn packet_dropped(&mut self, key: VideoPacketKey) {
        if !self.enabled {
            return;
        }
        if self.arrivals.remove(&(key.ssrc, key.sequence)).is_some()
            && let Some(window) = self.streams.get_mut(&key.ssrc)
        {
            window.pending = window.pending.saturating_sub(1);
        }
    }

    fn access_unit_dropped(
        &mut self,
        ssrc: u32,
        now: Instant,
        timestamp: u32,
        age: Duration,
        packets: &[(VideoPacketKey, Instant, bool)],
    ) {
        if !self.enabled || !self.video_ssrcs.contains(&ssrc) {
            return;
        }
        let sequence_start = packets.first().map(|(key, _, _)| key.sequence);
        let sequence_end = packets.last().map(|(key, _, _)| key.sequence);
        let pending_marker = packets.iter().any(|(_, _, marker)| *marker);
        let pending_arrival_span = packets
            .iter()
            .map(|(_, arrived, _)| *arrived)
            .min()
            .zip(packets.iter().map(|(_, arrived, _)| *arrived).max())
            .map_or(0, |(first, last)| last.duration_since(first).as_micros());
        let window = self
            .streams
            .entry(ssrc)
            .or_insert_with(|| JitterWindow::new(now));
        window.access_units_dropped = window.access_units_dropped.saturating_add(1);
        window.stale_packets_dropped = window
            .stale_packets_dropped
            .saturating_add(packets.len() as u64);
        crate::startup_trace::meeting_event(
            "meeting_video_jitter_access_unit_dropped",
            crate::startup_trace::generation(),
            "remote-video",
            &format!(
                "ssrc_hash={} rtp_timestamp={} sequence_start={:?} sequence_end={:?} age_ms={} packets={} pending_marker={pending_marker} pending_arrival_span_us={pending_arrival_span} policy=drop_expired_timestamp",
                crate::startup_trace::short_hash(&ssrc.to_string()),
                timestamp,
                sequence_start,
                sequence_end,
                age.as_millis(),
                packets.len(),
            ),
        );
    }

    fn stream_restarted(&mut self, ssrc: u32, now: Instant, pending: usize) {
        if !self.enabled || !self.video_ssrcs.contains(&ssrc) {
            return;
        }
        self.arrivals
            .retain(|(tracked_ssrc, _), _| *tracked_ssrc != ssrc);
        self.arrival_order
            .retain(|((tracked_ssrc, _), _)| *tracked_ssrc != ssrc);
        let window = self
            .streams
            .entry(ssrc)
            .or_insert_with(|| JitterWindow::new(now));
        window.pending = 0;
        window.pending_high_water = 0;
        window.access_units_dropped = window.access_units_dropped.saturating_add(1);
        window.stale_packets_dropped = window.stale_packets_dropped.saturating_add(pending as u64);
        window.media_timeline_anchor = None;
        crate::startup_trace::meeting_event(
            "meeting_video_jitter_stream_restart",
            crate::startup_trace::generation(),
            "remote-video",
            &format!(
                "ssrc_hash={} pending_packets={} policy=reset_timestamp_discontinuity",
                crate::startup_trace::short_hash(&ssrc.to_string()),
                pending,
            ),
        );
    }

    fn timeout(&mut self, deadline: Option<Instant>, now: Instant) {
        let Some(deadline) = deadline else {
            return;
        };
        if self.timeout_lateness_us.len() < Self::MAX_SAMPLES {
            self.timeout_lateness_us.push(
                now.saturating_duration_since(deadline)
                    .as_micros()
                    .min(u128::from(u64::MAX)) as u64,
            );
        }
    }

    fn trim_arrivals(&mut self, now: Instant) {
        loop {
            let Some(&(key, arrived_at)) = self.arrival_order.front() else {
                return;
            };
            let tracked = self
                .arrivals
                .get(&key)
                .is_some_and(|recorded| *recorded == arrived_at);
            let expired = now.saturating_duration_since(arrived_at) > Duration::from_secs(2);
            let at_capacity = self.arrivals.len() >= Self::MAX_TRACKED_PACKETS;
            if tracked && !expired && !at_capacity {
                return;
            }
            self.arrival_order.pop_front();
            if tracked {
                self.arrivals.remove(&key);
                if let Some(window) = self.streams.get_mut(&key.0) {
                    window.pending = window.pending.saturating_sub(1);
                    window.tracking_misses = window.tracking_misses.saturating_add(1);
                }
            }
        }
    }
}

#[cfg(feature = "dev-profiling")]
impl JitterWindow {
    fn new(now: Instant) -> Self {
        Self {
            started_at: now,
            packets_received: 0,
            packets_released: 0,
            packets_reordered: 0,
            duplicates: 0,
            late_packets: 0,
            overflow_packets: 0,
            pending: 0,
            pending_high_water: 0,
            access_units_dropped: 0,
            stale_packets_dropped: 0,
            tracking_misses: 0,
            residence_us: Vec::new(),
            last_release_at: None,
            current_release_burst: 0,
            release_burst_sizes: Vec::new(),
            media_timeline_anchor: None,
            timestamp_lead_us: Vec::new(),
        }
    }
}

#[cfg(feature = "dev-profiling")]
fn percentile_summary(samples: &mut Vec<u64>) -> String {
    if samples.is_empty() {
        return String::from("n=0");
    }
    samples.sort_unstable();
    let percentile = |percent: usize| samples[(samples.len() - 1) * percent / 100];
    let summary = format!(
        "n={} p50_us={} p95_us={} p99_us={} max_us={}",
        samples.len(),
        percentile(50),
        percentile(95),
        percentile(99),
        samples[samples.len() - 1],
    );
    samples.clear();
    summary
}

#[cfg(feature = "dev-profiling")]
fn percentile_summary_signed(samples: &mut Vec<i64>) -> String {
    if samples.is_empty() {
        return String::from("n=0");
    }
    samples.sort_unstable();
    let percentile = |percent: usize| samples[(samples.len() - 1) * percent / 100];
    let summary = format!(
        "n={} p50_us={} p95_us={} p99_us={} min_us={} max_us={}",
        samples.len(),
        percentile(50),
        percentile(95),
        percentile(99),
        samples[0],
        samples[samples.len() - 1],
    );
    samples.clear();
    summary
}

impl Protocol<TaggedPacket, TaggedPacket, ()> for VideoJitter {
    type Rout = TaggedPacket;
    type Wout = TaggedPacket;
    type Eout = ();
    type Error = Error;
    type Time = Instant;

    fn handle_read(&mut self, msg: TaggedPacket) -> Result<(), Self::Error> {
        self.last_now = self.last_now.max(msg.now);
        self.drop_expired_access_units(self.last_now);
        let Some(key) = video_packet_key(&msg) else {
            Self::push_passthrough(&mut self.passthrough_read, msg);
            return Ok(());
        };

        let Some(stream) = self.streams.get_mut(&key.ssrc) else {
            if !self.retired_video_ssrcs.contains(&key.ssrc) {
                Self::push_passthrough(&mut self.passthrough_read, msg);
            }
            return Ok(());
        };
        let arrived_at = msg.now;
        #[cfg(feature = "dev-profiling")]
        self.diagnostics.observe_ingress(key, arrived_at);
        let pending_before_restart = stream.buffer.len();
        let restarted = stream.prepare_packet(key).is_some();
        if restarted {
            #[cfg(feature = "dev-profiling")]
            self.diagnostics
                .stream_restarted(key.ssrc, msg.now, pending_before_restart);
        }

        let stream = self.streams.get_mut(&key.ssrc).expect("stream is bound");
        if stream.dropped_timestamps.contains(&key.timestamp) {
            #[cfg(feature = "dev-profiling")]
            self.diagnostics
                .packet_rejected(key.ssrc, Rejected::Late, arrived_at);
            return Ok(());
        }
        let previous_front = stream.buffer.front_sequence();
        let previous_front_key = stream.buffer.peek().and_then(video_packet_key);
        #[cfg(feature = "dev-profiling")]
        let out_of_order_before = stream.buffer.stats().out_of_order;
        match stream.buffer.push(msg) {
            Ok(extended_sequence) => {
                if let (Some(previous_front), Some(previous_key)) =
                    (previous_front, previous_front_key)
                    && stream.buffer.find(previous_front).is_none()
                {
                    stream.remove_packet(previous_key);
                    #[cfg(feature = "dev-profiling")]
                    self.diagnostics.packet_dropped(previous_key);
                }
                stream.insert_packet(key, extended_sequence, arrived_at);
                #[cfg(feature = "dev-profiling")]
                {
                    if stream.buffer.stats().out_of_order > out_of_order_before {
                        self.diagnostics.packet_reordered(key.ssrc, arrived_at);
                    }
                    self.diagnostics.packet_arrived(key, arrived_at);
                }
            }
            Err(reason) => {
                #[cfg(feature = "dev-profiling")]
                self.diagnostics
                    .packet_rejected(key.ssrc, reason, arrived_at);
            }
        }
        Ok(())
    }

    fn poll_read(&mut self) -> Option<Self::Rout> {
        if let Some(packet) = self.passthrough_read.pop_front() {
            return Some(packet);
        }

        let next = self
            .streams
            .iter_mut()
            .filter_map(|(&ssrc, stream)| {
                let sequence = stream.buffer.front_sequence()?;
                let deadline = stream.deadlines.get(&sequence).copied()?;
                (deadline <= self.last_now).then_some((deadline, ssrc, sequence))
            })
            .min_by_key(|(deadline, _, _)| *deadline);
        let (_, ssrc, sequence) = next?;
        let stream = self.streams.get_mut(&ssrc)?;
        let mut packet = stream.buffer.pop_at(sequence)?;
        let key = video_packet_key(&packet)?;
        stream.remove_packet(key);
        packet.now = self.last_now;
        #[cfg(feature = "dev-profiling")]
        self.diagnostics.packet_released(key, self.last_now);
        Some(packet)
    }

    fn handle_write(&mut self, msg: TaggedPacket) -> Result<(), Self::Error> {
        Self::push_passthrough(&mut self.write_queue, msg);
        Ok(())
    }

    fn poll_write(&mut self) -> Option<Self::Wout> {
        self.write_queue.pop_front()
    }

    fn handle_timeout(&mut self, now: Instant) -> Result<(), Self::Error> {
        self.last_now = self.last_now.max(now);
        self.drop_expired_access_units(self.last_now);
        #[cfg(feature = "dev-profiling")]
        {
            let deadline = self
                .streams
                .values()
                .filter_map(VideoJitterStream::front_deadline)
                .min();
            self.diagnostics.timeout(deadline, self.last_now);
        }
        Ok(())
    }

    fn poll_timeout(&mut self) -> Option<Instant> {
        self.streams
            .values_mut()
            .flat_map(|stream| {
                stream
                    .front_deadline()
                    .into_iter()
                    .chain(stream.oldest_arrival_deadline())
            })
            .min()
    }

    fn close(&mut self) -> Result<(), Self::Error> {
        self.streams.clear();
        self.passthrough_read.clear();
        self.write_queue.clear();
        Ok(())
    }
}

impl Interceptor for VideoJitter {
    fn bind_remote_stream(&mut self, info: &StreamInfo) {
        #[cfg(feature = "dev-profiling")]
        self.diagnostics.bind_remote_stream(info);
        self.retired_video_ssrcs.remove(&info.ssrc);
        self.retired_video_ssrc_order
            .retain(|ssrc| *ssrc != info.ssrc);
        if info.mime_type.starts_with("video/") {
            self.streams
                .insert(info.ssrc, VideoJitterStream::new(info.clone()));
        }
    }

    fn unbind_remote_stream(&mut self, info: &StreamInfo) {
        #[cfg(feature = "dev-profiling")]
        self.diagnostics.unbind_remote_stream(info);
        if info.mime_type.starts_with("video/") {
            self.streams.remove(&info.ssrc);
            if self.retired_video_ssrcs.insert(info.ssrc) {
                self.retired_video_ssrc_order.push_back(info.ssrc);
            }
            while self.retired_video_ssrc_order.len() > MAX_RETIRED_VIDEO_SSRCS {
                if let Some(retired_ssrc) = self.retired_video_ssrc_order.pop_front() {
                    self.retired_video_ssrcs.remove(&retired_ssrc);
                }
            }
        }
    }

    fn bind_local_stream(&mut self, _: &StreamInfo) {}
    fn unbind_local_stream(&mut self, _: &StreamInfo) {}
}

#[cfg(test)]
mod tests {
    use rtc_interceptor::AttributedPacket;
    use rtc_rtp::{header::Header, packet::Packet as RtpPacket};
    use rtc_shared::TransportContext;

    use super::*;

    fn stream() -> StreamInfo {
        StreamInfo {
            ssrc: 17,
            mime_type: "video/H264".to_owned(),
            clock_rate: 90_000,
            ..StreamInfo::default()
        }
    }

    fn tagged_packet(now: Instant, sequence: u16, timestamp: u32) -> TaggedPacket {
        TaggedPacket {
            now,
            transport: TransportContext::default(),
            message: AttributedPacket::new(Packet::Rtp(RtpPacket {
                header: Header {
                    ssrc: 17,
                    sequence_number: sequence,
                    timestamp,
                    ..Default::default()
                },
                ..Default::default()
            })),
        }
    }

    fn sequence(packet: TaggedPacket) -> u16 {
        let Packet::Rtp(packet) = packet.message.packet else {
            panic!("test expected RTP packet");
        };
        packet.header.sequence_number
    }

    fn jitter() -> VideoJitter {
        let mut jitter = VideoJitter::new(broadcast::channel(32).0);
        jitter.bind_remote_stream(&stream());
        jitter
    }

    #[test]
    fn playout_deadlines_use_local_arrival_not_rtp_timestamp_drift() {
        let epoch = Instant::now();
        let mut jitter = jitter();
        jitter
            .handle_read(tagged_packet(epoch, 10, 0))
            .expect("first packet");
        jitter
            .handle_read(tagged_packet(epoch + Duration::from_millis(33), 11, 6_000))
            .expect("second packet with a faster RTP clock");

        let stream = jitter.streams.get(&17).expect("bound stream");
        let first = stream.buffer.front_sequence().expect("first sequence");
        assert_eq!(stream.deadlines[&first], epoch + VIDEO_JITTER_DEPTH);
        let second = stream
            .packet_arrivals
            .iter()
            .find_map(|(key, (sequence, _))| (key.sequence == 11).then_some(*sequence))
            .expect("second extended sequence");
        assert_eq!(
            stream.deadlines[&second],
            epoch + Duration::from_millis(33) + VIDEO_JITTER_DEPTH
        );
    }

    #[test]
    fn reordered_packets_release_in_sequence_order() {
        let epoch = Instant::now();
        let mut jitter = jitter();
        for (at, sequence, timestamp) in [(0, 10, 0), (1, 12, 6_000), (3, 11, 3_000)] {
            jitter
                .handle_read(tagged_packet(
                    epoch + Duration::from_millis(at),
                    sequence,
                    timestamp,
                ))
                .expect("enqueue reordered packet");
        }

        jitter
            .handle_timeout(epoch + VIDEO_JITTER_DEPTH)
            .expect("advance first deadline");
        assert_eq!(sequence(jitter.poll_read().expect("packet 10")), 10);
        assert!(jitter.poll_read().is_none(), "packet 11 is not due yet");

        jitter
            .handle_timeout(epoch + VIDEO_JITTER_DEPTH + Duration::from_millis(3))
            .expect("advance packet 11 deadline");
        assert_eq!(sequence(jitter.poll_read().expect("packet 11")), 11);
        assert_eq!(sequence(jitter.poll_read().expect("packet 12")), 12);
    }

    #[test]
    fn missing_h264_fragment_is_rejected_and_late_repair_cannot_restore_it() {
        let epoch = Instant::now();
        let mut jitter = jitter();
        let mut depacketizer = super::super::H264Depacketizer::default();
        let fragment = |sequence, timestamp, marker, payload: &'static [u8]| {
            let mut packet = tagged_packet(epoch, sequence, timestamp);
            let Packet::Rtp(rtp) = &mut packet.message.packet else {
                unreachable!("fixture is RTP");
            };
            rtp.header.marker = marker;
            rtp.payload = bytes::Bytes::from_static(payload);
            packet
        };

        // Deliver the first and last FU-A fragments of a NAL, with the middle
        // fragment absent. An IDR in the next timestamp can still be assembled.
        for packet in [
            fragment(10, 90_000, false, &[0x7c, 0x81, 0x01]),
            fragment(12, 90_000, true, &[0x7c, 0x41, 0x03]),
            fragment(13, 93_000, true, &[0x65, 0x04]),
        ] {
            jitter.handle_read(packet).expect("enqueue RTP");
        }
        let playout = epoch + VIDEO_JITTER_DEPTH;
        jitter.handle_timeout(playout).expect("advance playout");
        for expected_sequence in [10, 12, 13] {
            let packet = jitter.poll_read().expect("packet due");
            let Packet::Rtp(rtp) = packet.message.packet else {
                panic!("expected RTP");
            };
            assert_eq!(rtp.header.sequence_number, expected_sequence);
            let output = depacketizer.push(
                rtp.header.sequence_number,
                rtp.header.timestamp,
                rtp.header.marker,
                &rtp.payload,
            );
            if expected_sequence == 13 {
                assert_eq!(output.as_deref(), Some(&[0, 0, 0, 1, 0x65, 0x04][..]));
            } else {
                assert!(output.is_none(), "partial access unit must not escape");
            }
        }
        assert_eq!(depacketizer.discontinuities, 1);

        // A repair arriving on the primary SSRC after playout must not be
        // delivered behind the already consumed RTP sequence.
        let mut repair = fragment(11, 90_000, false, &[0x7c, 0x01, 0x02]);
        repair.now = playout + Duration::from_millis(1);
        jitter.handle_read(repair).expect("receive late repair");
        jitter
            .handle_timeout(playout + VIDEO_JITTER_DEPTH + Duration::from_millis(1))
            .expect("advance past the late fragment's deadline");
        assert!(jitter.poll_read().is_none());
        assert!(jitter.streams[&17].buffer.is_empty());
    }

    #[test]
    fn stale_access_unit_is_dropped_whole_and_late_fragments_stay_rejected() {
        let epoch = Instant::now();
        let mut jitter = jitter();
        let mut expiry = jitter.expiry.subscribe();
        jitter
            .handle_read(tagged_packet(epoch, 10, 90_000))
            .expect("enqueue first fragment");
        jitter
            .handle_read(tagged_packet(epoch, 11, 90_000))
            .expect("enqueue second fragment");
        jitter
            .handle_read(tagged_packet(
                epoch + VIDEO_JITTER_MAX_PACKET_RESIDENCE - Duration::from_millis(50),
                12,
                93_000,
            ))
            .expect("enqueue fresh access unit");

        jitter
            .handle_timeout(epoch + VIDEO_JITTER_MAX_PACKET_RESIDENCE)
            .expect("expire old access unit");
        let notification = expiry
            .try_recv()
            .expect("recovery is notified before fresh RTP");
        assert_eq!(notification.ssrc, 17);
        assert_eq!(
            notification.observed_at,
            epoch + VIDEO_JITTER_MAX_PACKET_RESIDENCE
        );
        assert!(matches!(
            expiry.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        assert!(jitter.poll_read().is_none(), "fresh frame is not due yet");
        jitter
            .handle_timeout(epoch + VIDEO_JITTER_MAX_PACKET_RESIDENCE + VIDEO_JITTER_DEPTH)
            .expect("fresh access unit reaches its deadline");
        assert_eq!(sequence(jitter.poll_read().expect("fresh access unit")), 12);
        assert!(jitter.poll_read().is_none());

        jitter
            .handle_read(tagged_packet(
                epoch + VIDEO_JITTER_MAX_PACKET_RESIDENCE + VIDEO_JITTER_DEPTH,
                13,
                90_000,
            ))
            .expect("late fragment of dropped timestamp");
        assert!(jitter.poll_read().is_none());
    }

    #[test]
    fn sequence_wrap_and_reordering_do_not_restart_the_stream() {
        let epoch = Instant::now();
        let mut jitter = jitter();
        for (sequence, timestamp) in [(u16::MAX, 90_000), (0, 93_000), (u16::MAX, 90_000)] {
            jitter
                .handle_read(tagged_packet(epoch, sequence, timestamp))
                .expect("enqueue sequence wrap packet");
        }
        let stream = jitter.streams.get(&17).expect("bound stream");
        assert_eq!(
            stream.buffer.len(),
            2,
            "duplicate is rejected by the buffer"
        );
        assert_eq!(stream.packet_arrivals.len(), 2);
    }

    #[test]
    fn timestamp_restart_resets_only_that_stream_buffer() {
        let epoch = Instant::now();
        let mut jitter = jitter();
        jitter
            .handle_read(tagged_packet(epoch, 100, 90_000))
            .expect("first packet");
        jitter
            .handle_read(tagged_packet(
                epoch + Duration::from_millis(100),
                1,
                990_001,
            ))
            .expect("timestamp discontinuity");
        let stream = jitter.streams.get(&17).expect("bound stream");
        assert_eq!(stream.buffer.len(), 1);
        assert_eq!(stream.packet_arrivals.len(), 1);
    }
}
