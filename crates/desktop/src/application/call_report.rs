//! Privacy-preserving local reports for completed native calls.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use chrono::{DateTime, Utc};
use serde::Serialize;

const REPORT_LIMIT: usize = 30;

fn serialize_rfc3339<S: serde::Serializer>(
    value: &DateTime<Utc>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_rfc3339())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReport {
    #[serde(serialize_with = "serialize_rfc3339")]
    pub generated_at: DateTime<Utc>,
    pub duration_ms: u64,
    pub outcome: String,
    /// Normalized call teardown state. The source signaling API does not
    /// always identify which participant initiated an end event.
    pub end_reason: String,
    pub devices: CallReportDevices,
    pub sdp: CallReportSdpSummary,
    pub features: CallReportFeatures,
    pub timeline: Vec<CallReportEvent>,
    pub network_samples: Vec<CallReportNetworkSample>,
    pub network_summary: CallReportNetworkSummary,
    pub notices: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReportDevices {
    pub microphone: String,
    pub speaker: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReportSdpSummary {
    pub offer_created: bool,
    pub answer_received: bool,
    pub audio_media_negotiated: bool,
    pub video_media_negotiated: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReportFeatures {
    pub echo_bot_connected: bool,
    pub microphone_capture: &'static str,
    pub playback: &'static str,
    pub camera_enabled: bool,
    pub screen_sharing_used: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReportEvent {
    pub at_ms: u64,
    pub phase: String,
    pub result: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReportNetworkSample {
    pub at_ms: u64,
    pub connection_state: String,
    pub round_trip_ms: Option<f32>,
    pub packet_loss_percent: Option<f32>,
    pub jitter_ms: Option<f32>,
    pub bitrate_kbps: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricRange {
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub last: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReportNetworkSummary {
    pub round_trip_ms: MetricRange,
    pub packet_loss_percent: MetricRange,
    pub jitter_ms: MetricRange,
    pub bitrate_kbps: MetricRange,
}

impl CallReport {
    pub fn with_summary(mut self) -> Self {
        self.network_summary = CallReportNetworkSummary {
            round_trip_ms: metric_range(
                self.network_samples
                    .iter()
                    .filter_map(|sample| sample.round_trip_ms),
            ),
            packet_loss_percent: metric_range(
                self.network_samples
                    .iter()
                    .filter_map(|sample| sample.packet_loss_percent),
            ),
            jitter_ms: metric_range(
                self.network_samples
                    .iter()
                    .filter_map(|sample| sample.jitter_ms),
            ),
            bitrate_kbps: metric_range(
                self.network_samples
                    .iter()
                    .filter_map(|sample| sample.bitrate_kbps.map(|value| value as f32)),
            ),
        };
        self
    }
}

fn metric_range(values: impl Iterator<Item = f32>) -> MetricRange {
    let values = values.filter(|value| value.is_finite()).collect::<Vec<_>>();
    let Some(last) = values.last().copied() else {
        return MetricRange::default();
    };
    MetricRange {
        min: values.iter().copied().reduce(f32::min),
        max: values.iter().copied().reduce(f32::max),
        last: Some(last),
    }
}

/// Write a paired JSON and Markdown report, then retain only the newest 30.
/// Report fields are deliberately limited to anonymized call state and media
/// quality; caller identities, chat content, URLs, addresses and credentials
/// are not accepted by this type.
pub fn write_report(directory: &Path, report: &CallReport) -> std::io::Result<PathBuf> {
    fs::create_dir_all(directory)?;
    let stem = format!(
        "call-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    );
    let json_path = directory.join(format!("{stem}.json"));
    let markdown_path = directory.join(format!("{stem}.md"));
    let json_temp = directory.join(format!(".{stem}.json.tmp"));
    let markdown_temp = directory.join(format!(".{stem}.md.tmp"));
    let json = serde_json::to_vec_pretty(report).map_err(std::io::Error::other)?;
    fs::write(&json_temp, json)?;
    fs::write(&markdown_temp, markdown(report))?;
    fs::rename(&json_temp, &json_path)?;
    fs::rename(&markdown_temp, &markdown_path)?;
    prune_reports(directory);
    Ok(json_path)
}

fn markdown(report: &CallReport) -> String {
    let mut output = format!(
        "# Call report\n\n- Generated: {}\n- Duration: {} ms\n- Result: {}\n- End reason: {}\n- Microphone: {}\n- Speaker: {}\n- Echo bot connected: {}\n- Microphone capture: {}\n- Playback: {}\n\n## Network summary\n\n| Metric | Minimum | Maximum | Last |\n|---|---:|---:|---:|\n",
        report.generated_at.to_rfc3339(),
        report.duration_ms,
        report.outcome,
        report.end_reason,
        report.devices.microphone,
        report.devices.speaker,
        report.features.echo_bot_connected,
        report.features.microphone_capture,
        report.features.playback,
    );
    for (label, range) in [
        ("Round trip (ms)", report.network_summary.round_trip_ms),
        (
            "Packet loss (%)",
            report.network_summary.packet_loss_percent,
        ),
        ("Jitter (ms)", report.network_summary.jitter_ms),
        ("Bitrate (kbps)", report.network_summary.bitrate_kbps),
    ] {
        output.push_str(&format!(
            "| {label} | {} | {} | {} |\n",
            number(range.min),
            number(range.max),
            number(range.last),
        ));
    }
    output.push_str("\n## Timeline\n\n| Elapsed (ms) | Phase | Result |\n|---:|---|---|\n");
    for event in &report.timeline {
        output.push_str(&format!(
            "| {} | {} | {} |\n",
            event.at_ms,
            markdown_cell(&event.phase),
            markdown_cell(&event.result),
        ));
    }
    output.push_str("\n## Network samples\n\n| Elapsed (ms) | State | RTT (ms) | Loss (%) | Jitter (ms) | Bitrate (kbps) |\n|---:|---|---:|---:|---:|---:|\n");
    for sample in &report.network_samples {
        output.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            sample.at_ms,
            sample.connection_state,
            number(sample.round_trip_ms),
            number(sample.packet_loss_percent),
            number(sample.jitter_ms),
            sample
                .bitrate_kbps
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unavailable".into()),
        ));
    }
    if !report.notices.is_empty() {
        output.push_str("\n## Notices\n");
        for notice in &report.notices {
            output.push_str(&format!("\n- {}", markdown_cell(notice)));
        }
        output.push('\n');
    }
    output
}

fn number(value: Option<f32>) -> String {
    value
        .filter(|value| value.is_finite())
        .map(|value| format!("{value:.1}"))
        .unwrap_or_else(|| "unavailable".into())
}

fn markdown_cell(value: &str) -> String {
    value.replace('|', "\\|").replace(['\n', '\r'], " ")
}

fn prune_reports(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut json_reports = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension().and_then(|value| value.to_str()) == Some("json")).then(|| {
                let modified = entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                (modified, path)
            })
        })
        .collect::<Vec<_>>();
    json_reports.sort_by(|left, right| right.0.cmp(&left.0));
    for (_, path) in json_reports.into_iter().skip(REPORT_LIMIT) {
        let _ = fs::remove_file(&path);
        let markdown_path = path.with_extension("md");
        let _ = fs::remove_file(markdown_path);
    }
}
