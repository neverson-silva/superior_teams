type StartupMilestone =
  | "session-ready"
  | "local-snapshot-ready"
  | "local-snapshot-degraded"
  | "sections-cache-ready"
  | "presence-cache-applied"
  | "presence-initial-ready"
  | "presence-initial-degraded"
  | "presence-initial-timeout"
  | "presence-wait-settled"
  | "remote-sync-started"
  | "remote-sync-ready"
  | "remote-sync-degraded"
  | "calendar-cache-ready"
  | "calendar-cache-degraded"
  | "chat-module-ready"
  | "startup-ready"
  | "startup-fail-open"
  | "main-dom-committed"
  | "native-window-presented"
  | "first-visible-frame"
  | "splash-closed";

type StartupCycle = {
  reason: "app-open" | "post-login";
  startedAt: number;
  milestones: Partial<Record<StartupMilestone, number>>;
};

let currentCycle: StartupCycle | null = null;

export function beginStartupCycle(reason: StartupCycle["reason"]) {
  currentCycle = { reason, startedAt: performance.now(), milestones: {} };
}

export function markStartupMilestone(name: StartupMilestone, details?: Record<string, number | string | boolean | null>) {
  if (!currentCycle) return;
  currentCycle.milestones[name] = performance.now();
  if (import.meta.env.DEV) {
    console.debug("[startup-trace]", {
      milestone: name,
      elapsedMs: Math.round((performance.now() - currentCycle.startedAt) * 10) / 10,
      ...details,
    });
  }
  window.dispatchEvent(new Event("superior-teams-startup-metric"));
}

export function readStartupTimeline() {
  if (!currentCycle) return null;
  const elapsed = (time: number | undefined) => time == null
    ? null
    : Math.round((time - currentCycle!.startedAt) * 10) / 10;
  return {
    reason: currentCycle.reason,
    elapsedMs: Math.round((performance.now() - currentCycle.startedAt) * 10) / 10,
    sessionReadyMs: elapsed(currentCycle.milestones["session-ready"]),
    localSnapshotReadyMs: elapsed(currentCycle.milestones["local-snapshot-ready"]),
    localSnapshotDegradedMs: elapsed(currentCycle.milestones["local-snapshot-degraded"]),
    sectionsCacheReadyMs: elapsed(currentCycle.milestones["sections-cache-ready"]),
    presenceCacheAppliedMs: elapsed(currentCycle.milestones["presence-cache-applied"]),
    presenceInitialReadyMs: elapsed(currentCycle.milestones["presence-initial-ready"]),
    presenceInitialDegradedMs: elapsed(currentCycle.milestones["presence-initial-degraded"]),
    presenceInitialTimeoutMs: elapsed(currentCycle.milestones["presence-initial-timeout"]),
    presenceWaitSettledMs: elapsed(currentCycle.milestones["presence-wait-settled"]),
    remoteSyncStartedMs: elapsed(currentCycle.milestones["remote-sync-started"]),
    remoteSyncReadyMs: elapsed(currentCycle.milestones["remote-sync-ready"]),
    remoteSyncDegradedMs: elapsed(currentCycle.milestones["remote-sync-degraded"]),
    calendarCacheReadyMs: elapsed(currentCycle.milestones["calendar-cache-ready"]),
    calendarCacheDegradedMs: elapsed(currentCycle.milestones["calendar-cache-degraded"]),
    chatModuleReadyMs: elapsed(currentCycle.milestones["chat-module-ready"]),
    startupReadyMs: elapsed(currentCycle.milestones["startup-ready"]),
    startupFailOpenMs: elapsed(currentCycle.milestones["startup-fail-open"]),
    mainDomCommittedMs: elapsed(currentCycle.milestones["main-dom-committed"]),
    nativeWindowPresentedMs: elapsed(currentCycle.milestones["native-window-presented"]),
    firstVisibleFrameMs: elapsed(currentCycle.milestones["first-visible-frame"]),
    splashClosedMs: elapsed(currentCycle.milestones["splash-closed"]),
  };
}
