import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Camera, CameraOff, LoaderCircle, Mic, MicOff, MonitorUp, PhoneOff, Smile, Users, Video } from "lucide-react";
import { MeetingVideoTile } from "./MeetingVideoTile";
import { MeetingInviteDialog } from "./MeetingInviteDialog";
import { meetingCopy } from "./meeting-copy";

export type MeetingCallState = {
  state: "idle" | "connecting" | "connected" | "reconnecting" | "ended" | "failed";
  participants: Array<{ id: string; name: string; hasVideo: boolean; sharing: boolean; muted: boolean; inLobby: boolean }>;
  participantCount: number;
  camera: boolean;
  microphone: boolean;
  audioDisabled: boolean;
  screenShare: boolean;
  localScreenShare: boolean;
  shareSources: Array<{ id: number; kind: "screen" | "window"; title: string }>;
  latestReaction?: { participantId: string; value: string; nonce: number };
  inviteOutcome?: { success: boolean; nonce: number };
  detail?: string;
};

export function LiveMeetingScreen({ title, joinUrl, inviteOnJoin = false, state, onLeave }: { title: string; joinUrl: string; inviteOnJoin?: boolean; state: MeetingCallState; onLeave: () => void }) {
  const t = meetingCopy();
  const [elapsed, setElapsed] = useState(0);
  const [sharePickerOpen, setSharePickerOpen] = useState(false);
  const [portalSharePicker, setPortalSharePicker] = useState(false);
  const [reactionPickerOpen, setReactionPickerOpen] = useState(false);
  const [localReaction, setLocalReaction] = useState<{ emoji: string; nonce: number } | null>(null);
  const [actionIssue, setActionIssue] = useState("");
  const [inviteDialogOpen, setInviteDialogOpen] = useState(inviteOnJoin);

  useEffect(() => {
    if (state.state !== "connected") return;
    const timer = window.setInterval(() => setElapsed((value) => value + 1), 1000);
    return () => window.clearInterval(timer);
  }, [state.state]);

  const status = state.state === "connected" ? t.callConnected
    : state.state === "reconnecting" ? t.callReconnecting
      : state.state === "ended" ? t.callEnded
        : state.state === "failed" ? t.callFailed
          : t.connectingCall;
  const duration = `${String(Math.floor(elapsed / 60)).padStart(2, "0")}:${String(elapsed % 60).padStart(2, "0")}`;

  async function toggleMicrophone() {
    if (state.audioDisabled) return;
    await invoke("set_meeting_microphone", { enabled: !state.microphone });
  }

  async function toggleCamera() {
    await invoke("set_meeting_camera", { enabled: !state.camera });
  }

  async function toggleShare() {
    setActionIssue("");
    try {
      if (state.localScreenShare) {
        await invoke("stop_meeting_share");
        return;
      }
      const usesSystemPicker = await invoke<boolean>("prepare_meeting_share");
      setPortalSharePicker(usesSystemPicker);
      setSharePickerOpen(true);
    } catch (error) {
      setActionIssue(error instanceof Error ? error.message : String(error));
    }
  }

  async function chooseShareSource(source: MeetingCallState["shareSources"][number]) {
    setActionIssue("");
    try {
      await invoke("start_meeting_share_source", source);
      setSharePickerOpen(false);
    } catch (error) {
      setActionIssue(error instanceof Error ? error.message : String(error));
    }
  }

  async function choosePortalShare(kind: "screen" | "window") {
    setActionIssue("");
    try {
      await invoke("start_meeting_portal_share", { kind });
      setSharePickerOpen(false);
    } catch (error) {
      setActionIssue(error instanceof Error ? error.message : String(error));
    }
  }

  async function sendReaction(name: string, emoji: string) {
    setActionIssue("");
    try {
      await invoke("send_meeting_reaction", { name });
      setLocalReaction({ emoji, nonce: Date.now() });
      setReactionPickerOpen(false);
    } catch (error) {
      setActionIssue(error instanceof Error ? error.message : String(error));
    }
  }

  useEffect(() => {
    if (!localReaction) return;
    const timer = window.setTimeout(() => setLocalReaction(null), 2400);
    return () => window.clearTimeout(timer);
  }, [localReaction]);

  return (
    <main className="flex h-dvh min-h-0 flex-col overflow-hidden bg-live-meeting-bg text-app-text motion-safe:animate-[meeting-enter_180ms_ease-out_both]">
      <header className="flex min-h-14 shrink-0 items-center gap-4 border-b border-line bg-surface-0 px-5">
        <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-brand-wash text-brand-bright"><Video size={18} /></span>
        <div className="min-w-0 flex-1">
          <h1 className="m-0 truncate text-sm font-semibold">{title}</h1>
          <p className="m-0 mt-0.5 text-[11px] text-muted">{status}{state.state === "connected" ? ` · ${duration}` : ""}</p>
        </div>
        <span className="inline-flex items-center gap-1.5 text-xs text-muted"><Users size={15} />{state.participantCount > 0 ? t.participantCount.replace("{count}", String(state.participantCount)) : t.noParticipants}</span>
      </header>

      <section className="grid min-h-0 flex-1 grid-cols-[repeat(auto-fit,minmax(min(100%,300px),1fr))] content-center gap-3 overflow-auto p-4" aria-live="polite">
        {state.camera && <article className="relative aspect-video min-h-0 overflow-hidden rounded-xl border border-line bg-surface-2"><MeetingVideoTile frameKey="local-camera" label={t.camera} /><span className="absolute bottom-2 left-2 rounded bg-app-bg/80 px-2 py-1 text-[11px]">{t.you}</span></article>}
        {state.participants.filter((person) => !person.inLobby).slice(0, 3).map((person) => <article key={person.id} className="relative aspect-video min-h-0 overflow-hidden rounded-xl border border-line bg-surface-2">
          {person.hasVideo ? <MeetingVideoTile frameKey={`person:${person.id}`} label={person.name} /> : <div className="grid h-full place-items-center text-muted"><span className="grid size-16 place-items-center rounded-full bg-surface-3 text-lg font-semibold">{person.name.split(/\s+/).map((part) => part[0]).slice(0, 2).join("").toUpperCase()}</span></div>}
          <span className="absolute bottom-2 left-2 rounded bg-app-bg/80 px-2 py-1 text-[11px]">{person.name}{person.muted ? ` · ${t.microphoneMuted}` : ""}</span>
        </article>)}
        {state.screenShare && <article className="relative col-span-full aspect-video min-h-0 overflow-hidden rounded-xl border border-line bg-surface-2"><MeetingVideoTile frameKey="screen" label={t.sharedScreen} /><span className="absolute bottom-2 left-2 rounded bg-app-bg/80 px-2 py-1 text-[11px]">{t.sharedScreen}</span></article>}
        {state.localScreenShare && <article className="relative col-span-full aspect-video min-h-0 overflow-hidden rounded-xl border border-line bg-surface-2"><MeetingVideoTile frameKey="local-screen" label={t.yourSharedScreen} /><span className="absolute bottom-2 left-2 rounded bg-app-bg/80 px-2 py-1 text-[11px]">{t.yourSharedScreen}</span></article>}
        {(localReaction || state.latestReaction) && <div key={localReaction?.nonce ?? state.latestReaction?.nonce} className="fixed left-1/2 top-1/3 z-20 -translate-x-1/2 rounded-full border border-line bg-surface-2/95 px-6 py-4 text-5xl shadow-2xl">{localReaction?.emoji ?? reactionGlyph(state.latestReaction?.value)}</div>}
        {state.state === "connecting" || state.state === "reconnecting" ? <div className="fixed left-1/2 top-20 inline-flex -translate-x-1/2 items-center gap-2 rounded-full border border-line bg-surface-2 px-3 py-2 text-xs text-app-text shadow-lg"><LoaderCircle size={14} className="animate-spin text-brand-bright" />{status}</div> : null}
        {!state.camera && state.participants.filter((person) => !person.inLobby).length === 0 && !state.screenShare && <div className="col-span-full flex min-h-56 flex-col items-center justify-center gap-3 text-center text-muted"><Video size={28} /><p className="m-0 text-sm">{state.state === "connected" ? t.noParticipants : status}</p><span className="text-xs">{t.nativeCallNotice}</span></div>}
      </section>

      <footer className="relative flex shrink-0 items-center justify-center gap-3 border-t border-line bg-surface-0 px-4 py-4">
        <ControlButton active={state.microphone} label={state.microphone ? t.microphoneOff : t.microphoneOn} disabled={state.audioDisabled} onClick={() => void toggleMicrophone()}>{state.microphone ? <Mic size={18} /> : <MicOff size={18} />}</ControlButton>
        <ControlButton active={state.camera} label={state.camera ? t.cameraOff : t.cameraOn} onClick={() => void toggleCamera()}>{state.camera ? <Camera size={18} /> : <CameraOff size={18} />}</ControlButton>
        <button type="button" title={state.localScreenShare ? t.stopSharing : t.shareScreen} aria-label={state.localScreenShare ? t.stopSharing : t.shareScreen} onClick={() => void toggleShare()} className={`grid size-10 cursor-pointer place-items-center rounded-full border transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright ${state.localScreenShare ? "border-brand bg-brand-wash text-brand-bright" : "border-line bg-surface-2 text-app-text hover:bg-surface-3"}`}><MonitorUp size={18} /></button>
        <button type="button" title={t.react} aria-label={t.react} aria-expanded={reactionPickerOpen} onClick={() => setReactionPickerOpen((open) => !open)} className="grid size-10 cursor-pointer place-items-center rounded-full border border-line bg-surface-2 text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright"><Smile size={18} /></button>
        <button type="button" onClick={onLeave} className="inline-flex h-10 cursor-pointer items-center gap-2 rounded-full bg-danger px-5 text-xs font-semibold text-white transition-colors hover:bg-danger/85 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-danger"><PhoneOff size={16} />{t.leave}</button>
        {sharePickerOpen && <div className="absolute bottom-full left-1/2 z-20 mb-3 max-h-72 w-[min(340px,calc(100vw-24px))] -translate-x-1/2 overflow-auto rounded-xl border border-line bg-surface-2 p-2 shadow-2xl"><p className="px-2 pb-1 pt-1 text-xs font-semibold text-app-text">{t.chooseShareSource}</p>{portalSharePicker ? <><button type="button" onClick={() => void choosePortalShare("screen")} className="flex w-full cursor-pointer items-center gap-2 rounded-lg px-2 py-2 text-left text-xs text-app-text hover:bg-surface-3"><MonitorUp size={15} className="shrink-0 text-brand-bright" />{t.wholeScreen}</button><button type="button" onClick={() => void choosePortalShare("window")} className="flex w-full cursor-pointer items-center gap-2 rounded-lg px-2 py-2 text-left text-xs text-app-text hover:bg-surface-3"><MonitorUp size={15} className="shrink-0 text-brand-bright" />{t.applicationWindow}</button></> : state.shareSources.length === 0 ? <p className="px-2 py-3 text-xs text-muted">{t.noShareSources}</p> : state.shareSources.map((source) => <button key={`${source.kind}-${source.id}`} type="button" onClick={() => void chooseShareSource(source)} className="flex w-full cursor-pointer items-center gap-2 rounded-lg px-2 py-2 text-left text-xs text-app-text hover:bg-surface-3"><MonitorUp size={15} className="shrink-0 text-brand-bright" /><span className="truncate">{source.title || (source.kind === "screen" ? t.wholeScreen : t.applicationWindow)}</span></button>)}</div>}
        {reactionPickerOpen && <div className="absolute bottom-full left-1/2 z-20 mb-3 flex -translate-x-1/2 gap-1 rounded-xl border border-line bg-surface-2 p-2 shadow-2xl">{([["like", "👍", t.reactionLike], ["heart", "❤️", t.reactionHeart], ["applause", "👏", t.reactionApplause], ["laugh", "😂", t.reactionLaugh], ["surprised", "😮", t.reactionSurprised]] as const).map(([name, emoji, label]) => <button key={name} type="button" title={label} aria-label={label} onClick={() => void sendReaction(name, emoji)} className="grid size-10 cursor-pointer place-items-center rounded-lg text-xl transition-colors hover:bg-surface-3">{emoji}</button>)}</div>}
        {actionIssue && <p role="alert" className="absolute bottom-full right-3 mb-2 max-w-sm rounded-lg border border-danger-border bg-danger-subtle px-3 py-2 text-xs text-danger">{actionIssue}</p>}
      </footer>
      {inviteDialogOpen && <MeetingInviteDialog title={title} joinUrl={joinUrl} inviteOutcome={state.inviteOutcome} onClose={() => setInviteDialogOpen(false)} />}
    </main>
  );
}

function reactionGlyph(value?: string) {
  if (value === "Like") return "👍";
  if (value === "Heart") return "❤️";
  if (value === "Applause") return "👏";
  if (value === "Laugh") return "😂";
  if (value === "Surprised") return "😮";
  return "✨";
}

function ControlButton({ active, label, onClick, children, disabled = false }: { active: boolean; label: string; onClick: () => void; children: ReactNode; disabled?: boolean }) {
  return <button type="button" title={label} aria-label={label} aria-pressed={active} disabled={disabled} onClick={onClick} className={`grid size-10 cursor-pointer place-items-center rounded-full border transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-50 ${active ? "border-line bg-surface-2 text-app-text hover:bg-surface-3" : "border-danger/30 bg-danger/15 text-danger hover:bg-danger/25"}`}>{children}</button>;
}
