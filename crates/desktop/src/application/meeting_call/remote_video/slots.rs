//! Slots for remote video.
use super::*;

/// Teams publishes the SSRC under each participant endpoint's
/// call.mediaStreams with type
/// `applicationsharing-video` and a sending direction.
#[derive(Default)]
pub(in crate::application::meeting_call) struct RemoteVideoSlots {
    pub(in crate::application::meeting_call) slots: Vec<RemoteVideoSlot>,
    pub(in crate::application::meeting_call) revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::application::meeting_call) struct RemoteVideoSlot {
    pub(in crate::application::meeting_call) mid: String,
    pub(in crate::application::meeting_call) stream_id: u32,
    pub(in crate::application::meeting_call) desired_source: Option<u32>,
    pub(in crate::application::meeting_call) applied_source: Option<u32>,
    pub(in crate::application::meeting_call) desired_detail: RemoteVideoDetail,
    pub(in crate::application::meeting_call) applied_detail: RemoteVideoDetail,
    pub(in crate::application::meeting_call) failed_request:
        Option<(Option<u32>, RemoteVideoDetail)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::application::meeting_call) enum RemoteVideoDetail {
    #[default]
    Gallery,
    Focused,
}

impl RemoteVideoDetail {
    pub(in crate::application::meeting_call) fn max_fs(self) -> u32 {
        match self {
            Self::Gallery => 920,
            Self::Focused => 8160,
        }
    }

    pub(in crate::application::meeting_call) fn max_mbps(self) -> u32 {
        match self {
            Self::Gallery => 27_600,
            Self::Focused => 244_800,
        }
    }

    pub(in crate::application::meeting_call) fn max_br(self) -> Option<u32> {
        match self {
            Self::Gallery => None,
            Self::Focused => Some(4_000),
        }
    }

    pub(in crate::application::meeting_call) fn profile_level_id(self) -> &'static str {
        match self {
            Self::Gallery => "64001f",
            // Level 4.0 is required for the focused 1080p macroblock limits.
            Self::Focused => "640028",
        }
    }

    pub(in crate::application::meeting_call) fn as_str(self) -> &'static str {
        match self {
            Self::Gallery => "gallery",
            Self::Focused => "focused",
        }
    }
}

#[derive(Default)]
pub(in crate::application::meeting_call) struct VideoControlFmtSummary {
    pub(in crate::application::meeting_call) has_params: bool,
    pub(in crate::application::meeting_call) keyframe: bool,
    pub(in crate::application::meeting_call) max_bitrate_bps: Option<u64>,
    pub(in crate::application::meeting_call) max_fs: Option<u32>,
    pub(in crate::application::meeting_call) detail: String,
}

pub(in crate::application::meeting_call) fn summarize_video_control_fmt_params(
    info: &Value,
) -> VideoControlFmtSummary {
    let entries: Vec<&Value> = match (info.get("fmtParamsList"), info.get("fmtParams")) {
        (Some(Value::Array(list)), _) => list.iter().take(8).collect(),
        (_, Some(Value::Array(list))) => list.iter().take(8).collect(),
        (_, Some(single)) if !single.is_null() => vec![single],
        _ => Vec::new(),
    };
    if entries.is_empty() {
        return VideoControlFmtSummary {
            has_params: false,
            keyframe: false,
            max_bitrate_bps: None,
            max_fs: None,
            detail: "-".to_owned(),
        };
    }
    let mut keyframe = false;
    let mut max_bitrate_bps = None;
    let mut max_fs = None;
    let mut rendered = Vec::new();
    for entry in entries {
        match entry {
            Value::String(text) => {
                let mut pairs = Vec::new();
                for pair in text.split(';') {
                    let Some((key, value)) = pair.split_once('=') else {
                        continue;
                    };
                    let key = key.trim();
                    let value = value.trim();
                    if key.eq_ignore_ascii_case("KeyFrame")
                        && value != "0"
                        && !value.eq_ignore_ascii_case("false")
                    {
                        keyframe = true;
                    }
                    if key.eq_ignore_ascii_case("max-br")
                        && let Ok(br) = value.parse::<u64>()
                        && br > 0
                    {
                        max_bitrate_bps = Some(br.saturating_mul(1200));
                    }
                    if key.eq_ignore_ascii_case("max-fs")
                        && let Ok(fs) = value.parse::<u32>()
                        && fs > 0
                    {
                        max_fs = Some(fs);
                    }
                    pairs.push(format!("{key}={value}"));
                }
                rendered.push(pairs.join(";"));
            }
            Value::Object(map) => {
                let mut pairs = Vec::new();
                for (key, value) in map {
                    let text = match value {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        Value::Bool(b) => b.to_string(),
                        _ => continue,
                    };
                    if key.eq_ignore_ascii_case("KeyFrame")
                        && text != "0"
                        && !text.eq_ignore_ascii_case("false")
                    {
                        keyframe = true;
                    }
                    if key.eq_ignore_ascii_case("max-br")
                        && let Ok(br) = text.parse::<u64>()
                        && br > 0
                    {
                        max_bitrate_bps = Some(br.saturating_mul(1200));
                    }
                    if key.eq_ignore_ascii_case("max-fs")
                        && let Ok(fs) = text.parse::<u32>()
                        && fs > 0
                    {
                        max_fs = Some(fs);
                    }
                    pairs.push(format!("{key}={text}"));
                }
                rendered.push(pairs.join(";"));
            }
            _ => {}
        }
    }
    VideoControlFmtSummary {
        has_params: true,
        keyframe,
        max_bitrate_bps,
        max_fs,
        detail: if rendered.is_empty() {
            "-".to_owned()
        } else {
            rendered.join("|")
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::application::meeting_call) struct VideoControlRequest {
    pub(in crate::application::meeting_call) revision: u64,
    pub(in crate::application::meeting_call) slot_index: usize,
    pub(in crate::application::meeting_call) mid: String,
    pub(in crate::application::meeting_call) stream_id: u32,
    pub(in crate::application::meeting_call) source_id: Option<u32>,
    pub(in crate::application::meeting_call) detail: RemoteVideoDetail,
}

impl RemoteVideoSlots {
    pub(in crate::application::meeting_call) fn sync(&mut self, negotiated: &[(String, u32)]) {
        let unchanged = self.slots.len() == negotiated.len()
            && self
                .slots
                .iter()
                .zip(negotiated)
                .all(|(slot, (mid, stream_id))| slot.mid == *mid && slot.stream_id == *stream_id);
        if unchanged {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        self.slots = negotiated
            .iter()
            .map(|(mid, stream_id)| RemoteVideoSlot {
                mid: mid.clone(),
                stream_id: *stream_id,
                desired_source: None,
                applied_source: None,
                desired_detail: RemoteVideoDetail::Gallery,
                applied_detail: RemoteVideoDetail::Gallery,
                failed_request: None,
            })
            .collect();
    }

    pub(in crate::application::meeting_call) fn reconcile(
        &mut self,
        active_sources: &[(u32, String)],
        focused_participant: Option<&str>,
    ) {
        for slot in &mut self.slots {
            if slot
                .desired_source
                .is_some_and(|source| !active_sources.iter().any(|(active, _)| *active == source))
            {
                slot.desired_source = None;
                slot.desired_detail = RemoteVideoDetail::Gallery;
            }
        }

        let focused_source = focused_participant
            .and_then(|focused| {
                active_sources
                    .iter()
                    .find(|(_, participant_id)| participant_id.eq_ignore_ascii_case(focused))
                    .map(|(source, _)| *source)
            })
            .or_else(|| {
                // In a one-to-one call the only remote camera occupies the main
                // stage, even when this client has no explicit pin control. Ask
                // Teams for the focused layer instead of enlarging a gallery
                // quality stream.
                (active_sources.len() == 1).then(|| active_sources[0].0)
            });
        if let Some(source) = focused_source
            && !self
                .slots
                .iter()
                .any(|slot| slot.desired_source == Some(source))
        {
            let slot_index = self
                .slots
                .iter()
                .position(|slot| slot.desired_source.is_none())
                .or_else(|| {
                    self.slots
                        .iter()
                        .rposition(|slot| slot.desired_source.is_some())
                });
            if let Some(slot) = slot_index.and_then(|index| self.slots.get_mut(index)) {
                slot.desired_source = Some(source);
                slot.failed_request = None;
            }
        }

        for (source, _) in active_sources {
            if self
                .slots
                .iter()
                .any(|slot| slot.desired_source == Some(*source))
            {
                continue;
            }
            if let Some(slot) = self
                .slots
                .iter_mut()
                .find(|slot| slot.desired_source.is_none())
            {
                slot.desired_source = Some(*source);
                slot.failed_request = None;
            }
        }

        for slot in &mut self.slots {
            slot.desired_detail =
                if slot.desired_source.is_some() && slot.desired_source == focused_source {
                    RemoteVideoDetail::Focused
                } else {
                    RemoteVideoDetail::Gallery
                };
        }
    }

    pub(in crate::application::meeting_call) fn next_pending(&self) -> Option<VideoControlRequest> {
        self.slots
            .iter()
            .enumerate()
            .find(|(_, slot)| {
                (slot.applied_source != slot.desired_source
                    || slot.applied_detail != slot.desired_detail)
                    && slot.failed_request != Some((slot.desired_source, slot.desired_detail))
            })
            .map(|(index, slot)| VideoControlRequest {
                revision: self.revision,
                slot_index: index,
                mid: slot.mid.clone(),
                stream_id: slot.stream_id,
                source_id: slot.desired_source,
                detail: slot.desired_detail,
            })
    }

    pub(in crate::application::meeting_call) fn finish(
        &mut self,
        request: &VideoControlRequest,
        succeeded: bool,
    ) {
        if request.revision != self.revision {
            return;
        }
        let Some(slot) = self.slots.get_mut(request.slot_index) else {
            return;
        };
        if slot.mid != request.mid || slot.stream_id != request.stream_id {
            return;
        }
        if succeeded {
            slot.applied_source = request.source_id;
            slot.applied_detail = request.detail;
            slot.failed_request = None;
        } else {
            slot.failed_request = Some((request.source_id, request.detail));
        }
    }

    pub(in crate::application::meeting_call) fn source_for_mid(&self, mid: &str) -> Option<u32> {
        self.slots
            .iter()
            .find(|slot| slot.mid == mid)
            .and_then(|slot| slot.applied_source)
    }

    pub(in crate::application::meeting_call) fn preferred_sources(&self) -> HashSet<u32> {
        self.slots
            .iter()
            .flat_map(|slot| [slot.applied_source, slot.desired_source])
            .flatten()
            .collect()
    }
}
