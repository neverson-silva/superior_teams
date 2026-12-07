import { formatMessage } from "../../i18n/format";
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { emit, listen } from "@tauri-apps/api/event";
import { PrejoinScreen, type MeetingBackgroundOption, type MeetingJoinOptions, type MeetingPrejoinParticipant } from "./PrejoinScreen";
import { LiveMeetingScreen, type MeetingCallState } from "./LiveMeetingScreen";

import { resolveMeetingTitle, type InstantMeeting } from "./meeting";
import { readAppError } from "../../lib/app-error";
import { useLocale } from "../../i18n/LocaleProvider";
import { useAuthStore } from "../../stores/auth.store";

const params = new URLSearchParams(window.location.search);

const initialMeetingTitle = params.get("title")?.trim() || formatMessage("meeting.instantTitle");
const initialJoinUrl = params.get("joinUrl") || "";
const pendingMeetingId = params.get("pendingMeetingId") || "";
const inviteOnJoin = params.get("inviteOnJoin") === "true";
const accountId = params.get("accountId") || undefined;
const initialMediaPreferences = {
  cameraOn: params.get("cameraOn") === "true",
  microphoneOn: params.get("microphoneOn") === "true",
};
const initialMeetingData = parseMeetingData(params.get("meetingData"));

type MeetingPreparationUpdate = {
  requestId: string;
  type: "ready";
  meeting: InstantMeeting;
};

export function MeetingPrejoinWindow() {
  const { t } = useLocale();
  const cachedProfile = useAuthStore((state) => state.currentUserProfile);
  const profileCacheSafe = useAuthStore((state) => state.profileCacheSafe);
  const joinedRef = useRef(false);
  const closingRef = useRef(false);
  const joinRequestRef = useRef<Promise<void> | null>(null);
  const [meetingTitle, setMeetingTitle] = useState(initialMeetingTitle);
  const [joinUrl, setJoinUrl] = useState(initialJoinUrl);
  const [meetingData, setMeetingData] = useState(initialMeetingData);
  const [preparingMeeting, setPreparingMeeting] = useState(Boolean(pendingMeetingId));
  const [joining, setJoining] = useState(false);
  const [joined, setJoined] = useState(false);
  const [joinIssue, setJoinIssue] = useState("");
  const [backgrounds, setBackgrounds] = useState<MeetingBackgroundOption[]>([]);
  const [backgroundsLoading, setBackgroundsLoading] = useState(true);
  const [backgroundsUnavailable, setBackgroundsUnavailable] = useState(false);
  const [participants, setParticipants] = useState<MeetingPrejoinParticipant[]>([]);
  const [participantPhotos, setParticipantPhotos] = useState<Record<string, string>>({});
  const [callState, setCallState] = useState<MeetingCallState>({ state: "connecting", participants: [], participantCount: 0, camera: false, cameraFrameReady: false, microphone: false, audioDisabled: false, screenShare: false, localScreenShare: false, shareSources: [], audioInputs: [], audioOutputs: [], cameras: [], captions: [], captionsState: "off", recording: false, recordingPending: false, ownHandRaised: false });
  const accountMatchesProfile = Boolean(accountId && cachedProfile && [cachedProfile.id, cachedProfile.mail, cachedProfile.userPrincipalName].some((value) => value?.trim().toLowerCase() === accountId.trim().toLowerCase()));
  const currentUserProfile = profileCacheSafe && accountMatchesProfile && cachedProfile
    ? { id: cachedProfile.id, displayName: cachedProfile.displayName }
    : null;
  const currentUserName = currentUserProfile?.displayName?.trim() ?? "";
  const resolvedMeetingTitle = resolveMeetingTitle(meetingTitle, currentUserName);

  useEffect(() => {
    if (!useAuthStore.getState().initialized) void useAuthStore.getState().initialize();
  }, []);

  useEffect(() => {
    const title = joined ? resolvedMeetingTitle : t("meeting.prejoinWindowTitle", { title: resolvedMeetingTitle });
    void getCurrentWindow().setTitle(title).catch(() => {});
  }, [joined, resolvedMeetingTitle, t]);

  useEffect(() => {
    let active = true;
    void invoke<MeetingBackgroundOption[]>("list_meeting_backgrounds")
      .then((items) => { if (active) setBackgrounds(items); })
      .catch(() => { if (active) setBackgroundsUnavailable(true); })
      .finally(() => { if (active) setBackgroundsLoading(false); });
    return () => { active = false; };
  }, []);

  useEffect(() => {
    if (!pendingMeetingId) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    void (async () => {
      const dispose = await listen<MeetingPreparationUpdate>("meeting-preparation-update", ({ payload }) => {
        if (!active || payload.requestId !== pendingMeetingId || payload.type !== "ready") return;
        if (!payload.meeting?.joinUrl || !payload.meeting.meetingData) return;
        setMeetingTitle(payload.meeting.title?.trim() || initialMeetingTitle);
        setJoinUrl(payload.meeting.joinUrl);
        setMeetingData(payload.meeting.meetingData);
        setPreparingMeeting(false);
      });
      if (!active) {
        dispose();
        return;
      }
      unlisten = dispose;
      await emit("meeting-prejoin-ready", { requestId: pendingMeetingId });
    })().catch(() => {
      // The launcher will close this window if the readiness handshake fails.
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (!joinUrl) return;
    let active = true;
    void (async () => {
      try {
        const roster = await invoke<MeetingPrejoinParticipant[]>("get_meeting_prejoin_participants", {
          joinUrl,
          meetingData: meetingData ?? null,
        });
        if (!active) return;
        setParticipants(roster);

        // Photos improve the at-a-glance roster, but they are optional and
        // never delay the names or camera preview. Bound the request to the
        // visible avatar stack to keep the pre-join window light.
        const photoIds = roster.slice(0, 7).flatMap((person) => {
          const id = person.id.replace(/^8:orgid:/i, "");
          return /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(id)
            ? [{ participantId: person.id, userId: id }]
            : [];
        });
        if (photoIds.length === 0) return;
        const userIds = photoIds.map(({ userId }) => userId);
        const applyPhotos = (photos: Record<string, string | null>) => {
          if (!active) return;
          setParticipantPhotos((current) => {
            const next = { ...current };
            for (const { participantId, userId } of photoIds) {
              const photo = photos[userId];
              if (photo) next[participantId] = photo;
            }
            return next;
          });
        };
        const cached = await invoke<Record<string, string | null>>("get_cached_chat_avatar_photos", { userIds }).catch(() => ({}));
        applyPhotos(cached);
        const fresh = await invoke<Record<string, string | null>>("get_chat_avatar_photos", { userIds }).catch(() => ({}));
        applyPhotos(fresh);
      } catch {
        // Roster lookup is opportunistic; an unavailable snapshot leaves the
        // avatar area empty and does not affect joining.
      }
    })();
    return () => { active = false; };
  }, [joinUrl, meetingData]);

  useEffect(() => {
    let active = true;
    const unlisten = listen<Record<string, unknown>>("meeting-call-update", (event) => {
      if (!active) return;
      const payload = event.payload;
      setCallState((current) => {
        if (payload.type === "state" && typeof payload.value === "string") return { ...current, state: payload.value as MeetingCallState["state"], detail: typeof payload.detail === "string" ? payload.detail : undefined };
        if (payload.type === "roster" && Array.isArray(payload.participants)) return { ...current, participants: payload.participants.filter((person): person is MeetingCallState["participants"][number] => Boolean(person && typeof person === "object" && "id" in person && "name" in person)), participantCount: typeof payload.count === "number" ? payload.count : payload.participants.length, isOrganizer: typeof payload.isOrganizer === "boolean" ? payload.isOrganizer : current.isOrganizer };
        if ((payload.type === "camera" || payload.type === "microphone") && typeof payload.enabled === "boolean") return payload.type === "camera" ? { ...current, camera: payload.enabled, cameraFrameReady: payload.frameReady === true } : { ...current, microphone: payload.enabled };
        if (payload.type === "levels" && typeof payload.local === "number") return { ...current, localAudioLevel: payload.local <= 1 ? payload.local * 100 : payload.local };
        if (payload.type === "devices") return { ...current, audioInputs: readMeetingDevices(payload.inputs), audioOutputs: readMeetingDevices(payload.outputs) };
        if (payload.type === "selectedDevices") return { ...current, selectedInput: typeof payload.input === "string" ? payload.input : current.selectedInput, selectedOutput: typeof payload.output === "string" ? payload.output : current.selectedOutput };
        if (payload.type === "cameras" && Array.isArray(payload.items)) return { ...current, cameras: readMeetingDevices(payload.items) };
        if (payload.type === "screenShare" && typeof payload.active === "boolean") return { ...current, screenShare: payload.active };
        if (payload.type === "localScreenShare" && typeof payload.active === "boolean") return { ...current, localScreenShare: payload.active };
        if (payload.type === "reaction" && typeof payload.participant === "string" && typeof payload.value === "string") return { ...current, latestReaction: { participantId: payload.participant, value: payload.value, nonce: Date.now() } };
        if (payload.type === "shareSources" && Array.isArray(payload.sources)) return { ...current, shareSources: payload.sources.filter((source): source is MeetingCallState["shareSources"][number] => Boolean(source && typeof source === "object" && "id" in source && "kind" in source && "title" in source)) };
        if (payload.type === "ownHand" && typeof payload.raised === "boolean") return { ...current, ownHandRaised: payload.raised };
        if (payload.type === "captions" && (payload.state === "off" || payload.state === "starting" || payload.state === "on" || payload.state === "failed")) return { ...current, captionsState: payload.state };
        if (payload.type === "caption" && typeof payload.id === "string" && typeof payload.name === "string" && typeof payload.text === "string") {
          const caption = { id: payload.id, name: payload.name, text: payload.text, final: payload.final === true };
          return { ...current, captions: [...(current.captions ?? []).filter((item) => item.id !== caption.id), caption].slice(-50) };
        }
        if (payload.type === "recording" && typeof payload.active === "boolean") return { ...current, recording: payload.active, recordingPending: false };
        if (payload.type === "recordingPending" && typeof payload.active === "boolean") return { ...current, recordingPending: payload.active };
        if (payload.type === "recordingConsent" && typeof payload.required === "boolean") return { ...current, recordingConsentRequired: payload.required };
        if (payload.type === "capability") return { ...current, recordingAllowed: typeof payload.recordingAllowed === "boolean" ? payload.recordingAllowed : current.recordingAllowed, transcriptionAllowed: typeof payload.transcriptionAllowed === "boolean" ? payload.transcriptionAllowed : current.transcriptionAllowed };
        if (payload.type === "meetingChat" && typeof payload.message === "string") return { ...current, meetingChatThreadId: payload.message };
        if (payload.type === "notice" && typeof payload.message === "string") return { ...current, detail: payload.message };
        if (payload.type === "organizer" && payload.action === "invite" && typeof payload.success === "boolean") return { ...current, inviteOutcome: { success: payload.success, nonce: Date.now() } };
        return current;
      });
    });
    return () => { active = false; void unlisten.then((dispose) => dispose()); };
  }, []);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void listen<{ type: string; key?: string }>("meeting-video-update", ({ payload }) => {
      if (!active || payload.key !== "local-camera") return;
      if (payload.type === "frame") setCallState((current) => ({ ...current, cameraFrameReady: true }));
      if (payload.type === "stopped") setCallState((current) => ({ ...current, cameraFrameReady: false }));
    }).then((dispose) => {
      if (active) unlisten = dispose;
      else dispose();
    }).catch(() => {});
    return () => { active = false; unlisten?.(); };
  }, []);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void getCurrentWindow().onCloseRequested((event) => {
      if (closingRef.current) return;
      event.preventDefault();
      void closeMeetingWindow();
    }).then((dispose) => {
      if (active) unlisten = dispose;
      else dispose();
    });
    return () => { active = false; unlisten?.(); };
  }, []);

  useEffect(() => {
    if (!callState.latestReaction) return;
    const nonce = callState.latestReaction.nonce;
    const timer = window.setTimeout(() => setCallState((current) => current.latestReaction?.nonce === nonce ? { ...current, latestReaction: undefined } : current), 2400);
    return () => window.clearTimeout(timer);
  }, [callState.latestReaction]);

  async function join(media: MeetingJoinOptions) {
    if (!joinUrl || joining) return;
    setJoining(true);
    setJoinIssue("");
    const joinRequest = invoke<void>("join_meeting", {
      joinUrl,
      meetingData,
      cameraOn: media.cameraOn,
      microphoneOn: media.microphoneOn,
      audioMode: media.audioMode,
      cameraId: media.cameraId,
      cameraLabel: media.cameraLabel,
      microphoneId: media.microphoneId,
      microphoneLabel: media.microphoneLabel,
      speakerId: media.speakerId,
      speakerLabel: media.speakerLabel,
      backgroundChoice: media.backgroundChoice,
      backgroundImagePath: media.backgroundImagePath,
      cameraEffects: media.cameraEffects,
    });
    joinRequestRef.current = joinRequest;
    try {
      await joinRequest;
      joinedRef.current = true;
      setCallState((current) => ({ ...current, camera: media.cameraOn, cameraFrameReady: current.cameraFrameReady, microphone: media.microphoneOn, audioDisabled: media.audioMode === "none" }));
      setJoined(true);
    } catch (error) {
      setJoinIssue(formatJoinIssue(error));
      setJoining(false);
    } finally {
      if (joinRequestRef.current === joinRequest) joinRequestRef.current = null;
    }
  }

  async function closeMeetingWindow() {
    if (closingRef.current) return;
    closingRef.current = true;
    await joinRequestRef.current?.catch(() => {});
    try {
      await invoke("close_meeting_window", { joined: joinedRef.current });
    } catch {
      await invoke(joinedRef.current ? "leave_meeting" : "stop_meeting_preview").catch(() => {});
      await getCurrentWindow().close().catch(() => {});
    }
  }

  if (joined) return <LiveMeetingScreen title={resolvedMeetingTitle} joinUrl={joinUrl} inviteOnJoin={inviteOnJoin} state={callState} currentUserProfile={currentUserProfile} onLeave={() => void closeMeetingWindow()} />;
  return <PrejoinScreen
    title={resolvedMeetingTitle}
    onJoin={(media) => void join(media)}
    onCancel={() => void closeMeetingWindow()}
    joining={joining}
    preparingMeeting={preparingMeeting}
    joinIssue={joinIssue}
    backgrounds={backgrounds}
    backgroundsLoading={backgroundsLoading}
    backgroundsUnavailable={backgroundsUnavailable}
    accountId={accountId}
    initialMediaPreferences={initialMediaPreferences}
    participants={participants}
    participantPhotos={participantPhotos}
  />;
}

function readMeetingDevices(value: unknown): Array<{ id: string; name: string }> {
  if (!Array.isArray(value)) return [];
  return value.filter((item): item is { id: string; name: string } => Boolean(item && typeof item === "object" && "id" in item && typeof item.id === "string" && "name" in item && typeof item.name === "string"));
}

function formatJoinIssue(error: unknown): string {
  const code = typeof error === "object" && error !== null && "code" in error
    ? String((error as { code: unknown }).code)
    : "";
  return readAppError(error, code.startsWith("meeting_background_") ? formatMessage("meeting.backgroundJoinFailed") : formatMessage("meeting.openMeetingFailed")).message;
}

function parseMeetingData(value: string | null): Record<string, unknown> | undefined {
  if (!value) return undefined;
  try {
    const parsed: unknown = JSON.parse(value);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed as Record<string, unknown> : undefined;
  } catch {
    return undefined;
  }
}
