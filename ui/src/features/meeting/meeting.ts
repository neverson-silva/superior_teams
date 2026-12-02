import { invoke } from "@tauri-apps/api/core";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import { emitTo, listen } from "@tauri-apps/api/event";
import { formatMessage } from "../../i18n/format";
import { readMeetingMediaPreferences, readMeetingMediaPreferencesSync } from "./meeting-preferences";
import { useAuthStore } from "../../stores/auth.store";

export type InstantMeeting = {
  id: string;
  title: string;
  startsAt: string;
  endsAt: string;
  joinUrl: string;
  attendeeCount: number;
  attendeeListLoaded: boolean;
  meetingData: Record<string, unknown>;
};

export function resolveMeetingTitle(title: string, currentUserName = useAuthStore.getState().currentUserProfile?.displayName?.trim() ?? "") {
  const fallback = currentUserName
    ? formatMessage("meeting.quickMeetingDefaultName", { name: currentUserName })
    : formatMessage("meeting.instantTitle");
  const candidate = title.trim();
  if (!candidate) return fallback;
  if (!/\{name\}/i.test(candidate)) return candidate;
  return currentUserName ? candidate.replace(/\{name\}/gi, currentUserName) : fallback;
}

function formatPrejoinWindowTitle(title: string) {
  return formatMessage("meeting.prejoinWindowTitle", { title: resolveMeetingTitle(title) });
}

export function createInstantMeeting(title: string) {
  return invoke<InstantMeeting>("create_instant_meeting", { title });
}

export function prepareInstantMeeting() {
  return invoke<void>("prepare_instant_meeting");
}

export async function openMeetingPrejoinWindow(title: string, joinUrl: string, meetingData?: Record<string, unknown>) {
  const url = new URL("meeting.html", window.location.href);
  url.searchParams.set("title", title);
  url.searchParams.set("joinUrl", joinUrl);
  const profile = useAuthStore.getState().currentUserProfile;
  const accountId = profile?.id || profile?.mail || profile?.userPrincipalName || undefined;
  if (accountId) url.searchParams.set("accountId", accountId);
  const mediaPreferences = await readMeetingMediaPreferences(accountId);
  url.searchParams.set("cameraOn", String(mediaPreferences.cameraOn));
  url.searchParams.set("microphoneOn", String(mediaPreferences.microphoneOn));
  if (meetingData) url.searchParams.set("meetingData", JSON.stringify(meetingData));

  const label = `meeting-${Date.now()}`;
  const meetingWindow = new WebviewWindow(label, {
    url: url.toString(),
    title: formatPrejoinWindowTitle(title),
    width: 1120,
    height: 760,
    minWidth: 820,
    minHeight: 620,
    center: true,
    maximized: false,
    focus: true,
    decorations: true,
    resizable: true,
    shadow: true,
  });

  await new Promise<void>((resolve, reject) => {
    void meetingWindow.once("tauri://created", () => resolve());
    void meetingWindow.once<string>("tauri://error", (event) => reject(new Error(event.payload)));
  });
  await meetingWindow.center();
  await meetingWindow.show();
  await meetingWindow.setFocus();
}

export type PendingMeetingPrejoin = {
  ready: Promise<void>;
  complete: (meeting: InstantMeeting) => Promise<void>;
  close: () => Promise<void>;
};

export function openPendingInstantMeetingPrejoinWindow(title: string): PendingMeetingPrejoin {
  const profile = useAuthStore.getState().currentUserProfile;
  const accountId = profile?.id || profile?.mail || profile?.userPrincipalName || undefined;
  const requestId = globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random().toString(36).slice(2)}`;
  const label = `meeting-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
  const url = new URL("meeting.html", window.location.href);
  url.searchParams.set("title", title);
  url.searchParams.set("pendingMeetingId", requestId);
  url.searchParams.set("inviteOnJoin", "true");
  const mediaPreferences = readMeetingMediaPreferencesSync(accountId);
  url.searchParams.set("cameraOn", String(mediaPreferences.cameraOn));
  url.searchParams.set("microphoneOn", String(mediaPreferences.microphoneOn));
  if (accountId) url.searchParams.set("accountId", accountId);

  let meetingWindow: WebviewWindow | undefined;
  let stopReadyListener: (() => void) | undefined;
  let cancelled = false;
  let resolveReady!: () => void;
  let rejectReady!: (error: Error) => void;
  const ready = new Promise<void>((resolve, reject) => {
    resolveReady = resolve;
    rejectReady = reject;
  });
  // A launch can be cancelled before the caller reaches Promise.all.
  void ready.catch(() => {});

  const initialization = (async () => {
    let timeout: number | undefined;
    try {
      const unlisten = await listen<{ requestId: string }>("meeting-prejoin-ready", ({ payload }) => {
        if (payload.requestId === requestId) resolveReady();
      });
      stopReadyListener = unlisten;
      if (cancelled) return;

      meetingWindow = new WebviewWindow(label, {
        url: url.toString(),
        title: formatPrejoinWindowTitle(title),
        width: 1120,
        height: 760,
        minWidth: 820,
        minHeight: 620,
        center: true,
        maximized: false,
        focus: true,
        decorations: true,
        resizable: true,
        shadow: true,
      });

      await new Promise<void>((resolve, reject) => {
        void meetingWindow!.once("tauri://created", () => resolve());
        void meetingWindow!.once<string>("tauri://error", (event) => reject(new Error(event.payload)));
      });
      await meetingWindow.center();
      await meetingWindow.show();
      await meetingWindow.setFocus();

      timeout = window.setTimeout(() => rejectReady(new Error("Meeting pre-join window did not become ready.")), 20_000);
      await ready;
    } catch (error) {
      rejectReady(error instanceof Error ? error : new Error(String(error)));
      if (meetingWindow) await meetingWindow.close().catch(() => {});
    } finally {
      if (timeout !== undefined) window.clearTimeout(timeout);
      stopReadyListener?.();
      stopReadyListener = undefined;
    }
  })();
  void initialization.catch(() => {});

  return {
    ready,
    async complete(meeting) {
      await ready;
      if (cancelled) throw new Error("Meeting pre-join was closed.");
      await emitTo(label, "meeting-preparation-update", { requestId, type: "ready", meeting });
    },
    async close() {
      cancelled = true;
      rejectReady(new Error("Meeting pre-join was closed."));
      stopReadyListener?.();
      stopReadyListener = undefined;
      if (meetingWindow) await meetingWindow.close().catch(() => {});
      await initialization.catch(() => {});
    },
  };
}
