import { invoke } from "@tauri-apps/api/core";

export type ChatOpenSample = {
  elapsedMs: number;
  renderedMessages: number;
  remoteMessagePageRequestsDuringOpen: number | null;
};

let pending: {
  chatId: string;
  startedAt: number;
  baselineRequests: Promise<number | null>;
} | null = null;
const samples: ChatOpenSample[] = [];

export function startChatOpenMeasurement(chatId: string) {
  pending = {
    chatId,
    startedAt: performance.now(),
    // Snapshot the engine's actual outbound message-page counter without
    // waiting on it, keeping this instrumentation off the navigation path.
    baselineRequests: invoke<{ remotePageRequests: number }>("get_message_sync_stats")
      .then((stats) => stats.remotePageRequests)
      .catch(() => null),
  };
}

export function finishChatOpenMeasurement(chatId: string, renderedMessages: number) {
  if (!pending || pending.chatId !== chatId) return;
  const measurement = pending;
  const finishedAt = performance.now();
  pending = null;
  void Promise.all([
    measurement.baselineRequests,
    invoke<{ remotePageRequests: number }>("get_message_sync_stats")
      .then((stats) => stats.remotePageRequests)
      .catch(() => null),
  ]).then(([baseline, current]) => {
    samples.push({
      elapsedMs: Math.round((finishedAt - measurement.startedAt) * 10) / 10,
      renderedMessages,
      remoteMessagePageRequestsDuringOpen: baseline === null || current === null
        ? null
        : Math.max(0, current - baseline),
    });
    if (samples.length > 100) samples.shift();
    window.dispatchEvent(new Event("superior-teams-chat-open-metric"));
  });
}

export function readChatOpenMetrics() {
  const sorted = samples.map((sample) => sample.elapsedMs).sort((a, b) => a - b);
  const percentile = (value: number) => sorted.length
    ? sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * value) - 1)]
    : null;
  return {
    samples: samples.length,
    p50Ms: percentile(0.5),
    p95Ms: percentile(0.95),
    last: samples[samples.length - 1] ?? null,
    window: [...samples],
  };
}
