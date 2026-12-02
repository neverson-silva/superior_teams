import { dayjs } from "../../lib/date-time";

export type VideoTrackSnapshot = {
  kind: "audio" | "video";
  enabled: boolean;
  muted: boolean;
  readyState: MediaStreamTrackState;
  width?: number;
  height?: number;
  frameRate?: number;
};

export type VideoCallPerformanceSample = {
  capturedAt: string;
  tracks: VideoTrackSnapshot[];
  inbound: Array<{
    kind: string | null;
    framesPerSecond: number | null;
    framesDecoded: number | null;
    framesDropped: number | null;
    decodeTimeMs: number | null;
    packetsLost: number | null;
    jitterMs: number | null;
    bitrateKbps: number | null;
    codec: string | null;
  }>;
  outbound: Array<{
    kind: string | null;
    framesPerSecond: number | null;
    framesEncoded: number | null;
    framesSent: number | null;
    encodeTimeMs: number | null;
    qualityLimitationReason: string | null;
    bitrateKbps: number | null;
    codec: string | null;
  }>;
  candidatePairs: Array<{
    currentRoundTripTimeMs: number | null;
    availableOutgoingBitrateKbps: number | null;
    availableIncomingBitrateKbps: number | null;
  }>;
};

type CounterSnapshot = {
  timestamp: number;
  bytes: number;
};

/**
 * Samples WebRTC stats on demand; it intentionally owns no timer and retains
 * only the previous byte counters needed to calculate bitrate.
 */
export class VideoCallPerformanceSampler {
  private readonly counters = new Map<string, CounterSnapshot>();

  async sample(peer: RTCPeerConnection, tracks: MediaStreamTrack[] = []): Promise<VideoCallPerformanceSample> {
    const stats = await peer.getStats();
    const codecs = new Map<string, string>();
    for (const report of stats.values()) {
      if (report.type === "codec") codecs.set(report.id, `${report.mimeType ?? "codec"}${report.sdpFmtpLine ? ` (${report.sdpFmtpLine})` : ""}`);
    }

    const bitrate = (id: string, timestamp: number, bytes: number | undefined) => {
      if (bytes == null) return null;
      const previous = this.counters.get(id);
      this.counters.set(id, { timestamp, bytes });
      if (!previous || timestamp <= previous.timestamp || bytes < previous.bytes) return null;
      return Math.round(((bytes - previous.bytes) * 8) / (timestamp - previous.timestamp));
    };
    const numberOrNull = (value: unknown) => typeof value === "number" && Number.isFinite(value) ? value : null;
    const inbound: VideoCallPerformanceSample["inbound"] = [];
    const outbound: VideoCallPerformanceSample["outbound"] = [];
    const candidatePairs: VideoCallPerformanceSample["candidatePairs"] = [];

    for (const report of stats.values()) {
      const value = report as RTCStats & Record<string, unknown>;
      if (report.type === "inbound-rtp" && !value.isRemote) {
        const id = String(value.id);
        inbound.push({
          kind: typeof value.kind === "string" ? value.kind : typeof value.mediaType === "string" ? value.mediaType : null,
          framesPerSecond: numberOrNull(value.framesPerSecond),
          framesDecoded: numberOrNull(value.framesDecoded),
          framesDropped: numberOrNull(value.framesDropped),
          decodeTimeMs: typeof value.totalDecodeTime === "number" ? value.totalDecodeTime * 1000 : null,
          packetsLost: numberOrNull(value.packetsLost),
          jitterMs: typeof value.jitter === "number" ? value.jitter * 1000 : null,
          bitrateKbps: bitrate(`in:${id}`, report.timestamp, numberOrNull(value.bytesReceived) ?? undefined),
          codec: typeof value.codecId === "string" ? codecs.get(value.codecId) ?? null : null,
        });
      }
      if (report.type === "outbound-rtp" && !value.isRemote) {
        const id = String(value.id);
        outbound.push({
          kind: typeof value.kind === "string" ? value.kind : typeof value.mediaType === "string" ? value.mediaType : null,
          framesPerSecond: numberOrNull(value.framesPerSecond),
          framesEncoded: numberOrNull(value.framesEncoded),
          framesSent: numberOrNull(value.framesSent),
          encodeTimeMs: typeof value.totalEncodeTime === "number" ? value.totalEncodeTime * 1000 : null,
          qualityLimitationReason: typeof value.qualityLimitationReason === "string" ? value.qualityLimitationReason : null,
          bitrateKbps: bitrate(`out:${id}`, report.timestamp, numberOrNull(value.bytesSent) ?? undefined),
          codec: typeof value.codecId === "string" ? codecs.get(value.codecId) ?? null : null,
        });
      }
      if (report.type === "candidate-pair" && value.state === "succeeded" && value.nominated === true) {
        candidatePairs.push({
          currentRoundTripTimeMs: typeof value.currentRoundTripTime === "number" ? value.currentRoundTripTime * 1000 : null,
          availableOutgoingBitrateKbps: typeof value.availableOutgoingBitrate === "number" ? value.availableOutgoingBitrate / 1000 : null,
          availableIncomingBitrateKbps: typeof value.availableIncomingBitrate === "number" ? value.availableIncomingBitrate / 1000 : null,
        });
      }
    }

    return {
      capturedAt: dayjs.utc().toISOString(),
      tracks: tracks.map((track) => {
        const settings = track.getSettings();
        return {
          kind: track.kind as "audio" | "video",
          enabled: track.enabled,
          muted: track.muted,
          readyState: track.readyState,
          width: settings.width,
          height: settings.height,
          frameRate: settings.frameRate,
        };
      }),
      inbound,
      outbound,
      candidatePairs,
    };
  }

  reset() { this.counters.clear(); }
}
