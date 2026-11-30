import { useLocale } from "../../i18n/LocaleProvider";
import { useCallback, useEffect, useRef, useState, type FormEvent, type MouseEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  CallEndRegular,
  CameraOffRegular,
  CameraRegular,
  ChatRegular,
  CheckmarkRegular,
  ChevronDownRegular,
  ClosedCaptionRegular,
  DismissRegular,
  EmojiRegular,
  GridRegular,
  HandRightRegular,
  InfoRegular,
  MicOffRegular,
  MicRegular,
  MoreHorizontalRegular,
  OpenRegular,
  OptionsRegular,
  PeopleRegular,
  PersonAddRegular,
  RecordRegular,
  RecordStopRegular,
  ShareAndroidRegular,
  ShareScreenStartRegular,
  ShieldCheckmarkRegular,
  SpinnerIosRegular,
  TimerRegular,
  VideoRegular,
} from "@fluentui/react-icons";
import { MeetingVideoTile } from "./MeetingVideoTile";
import { MeetingInviteDialog } from "./MeetingInviteDialog";
import type { MeetingBackgroundOption } from "./PrejoinScreen";
import { readAppError } from "../../lib/app-error";
import { ProfilePhoto } from "../../components/ProfilePhoto";
import { useMeetingDismissableLayer } from "./useMeetingDismissableLayer";

type MeetingParticipant = {
  id: string; name: string; hasVideo: boolean; sharing: boolean; muted: boolean;
  inLobby: boolean; organizer?: boolean; handRaised?: boolean;
};
type MeetingMessage = {
  id: string; senderName: string; body: string; createdAt: string; isMine: boolean;
};
type MeetingDevice = { id: string; name: string };
type Caption = { id: string; name: string; text: string; final: boolean };

export type MeetingCallState = {
  state: "idle" | "connecting" | "connected" | "reconnecting" | "ended" | "failed";
  participants: MeetingParticipant[];
  participantCount: number;
  camera: boolean;
  cameraFrameReady: boolean;
  microphone: boolean;
  audioDisabled: boolean;
  screenShare: boolean;
  localScreenShare: boolean;
  shareSources: Array<{ id: number; kind: "screen" | "window"; title: string }>;
  latestReaction?: { participantId: string; value: string; nonce: number };
  inviteOutcome?: { success: boolean; nonce: number };
  detail?: string;
  localAudioLevel?: number;
  audioInputs?: MeetingDevice[];
  audioOutputs?: MeetingDevice[];
  cameras?: MeetingDevice[];
  selectedInput?: string;
  selectedOutput?: string;
  selectedCamera?: string;
  isOrganizer?: boolean;
  ownHandRaised?: boolean;
  captionsState?: "off" | "starting" | "on" | "failed";
  captions?: Caption[];
  recording?: boolean;
  recordingPending?: boolean;
  recordingConsentRequired?: boolean;
  recordingAllowed?: boolean;
  transcriptionAllowed?: boolean;
  meetingChatThreadId?: string;
};

type Panel = "audio" | "camera" | "share" | "reactions" | "people" | "chat" | "controls" | "display" | "joinInfo" | "more" | "leave" | null;
type BackgroundSelection = { choice: string | null; imagePath: string | null };
type CameraEffects = { autoFraming: boolean; adjustBrightness: boolean; softFocus: boolean; softFocusStrength: number };

export function LiveMeetingScreen({ title, joinUrl, inviteOnJoin = false, state, currentUserProfile, onLeave }: { title: string; joinUrl: string; inviteOnJoin?: boolean; state: MeetingCallState; currentUserProfile: { id: string; displayName: string | null } | null; onLeave: () => void }) {
  const { t } = useLocale();
  const [elapsed, setElapsed] = useState(0);
  const [panel, setPanel] = useState<Panel>(null);
  const [displayMode, setDisplayMode] = useState<"gallery" | "focus">("gallery");
  const [portalSharePicker, setPortalSharePicker] = useState(false);
  const [localReaction, setLocalReaction] = useState<{ emoji: string; nonce: number } | null>(null);
  const [actionIssue, setActionIssue] = useState("");
  const [linkCopied, setLinkCopied] = useState(false);
  const [inviteDialogOpen, setInviteDialogOpen] = useState(inviteOnJoin);
  const panelContentRef = useRef<HTMLElement | null>(null);
  const panelTriggerRef = useRef<HTMLElement | null>(null);
  const inviteTriggerRef = useRef<HTMLElement | null>(null);
  const [backgrounds, setBackgrounds] = useState<MeetingBackgroundOption[]>([]);
  const [backgroundLoading, setBackgroundLoading] = useState(false);
  const [backgroundSelection, setBackgroundSelection] = useState<BackgroundSelection>({ choice: null, imagePath: null });
  const [effects, setEffects] = useState<CameraEffects>({ autoFraming: false, adjustBrightness: false, softFocus: false, softFocusStrength: 44 });
  const [noiseSuppression, setNoiseSuppression] = useState("auto");
  const [musicMode, setMusicMode] = useState(false);
  const [meetingMessages, setMeetingMessages] = useState<MeetingMessage[]>([]);
  const [chatDraft, setChatDraft] = useState("");
  const [chatLoading, setChatLoading] = useState(false);
  const [chatSending, setChatSending] = useState(false);
  const chatEndRef = useRef<HTMLDivElement>(null);

  useMeetingDismissableLayer({
    open: panel !== null,
    contentRef: panelContentRef,
    triggerRef: panelTriggerRef,
    onDismiss: () => setPanel(null),
  });

  const togglePanel = (next: Exclude<Panel, null>, event: MouseEvent<HTMLButtonElement>) => {
    panelTriggerRef.current = event.currentTarget;
    setPanel((current) => current === next ? null : next);
  };

  const closePanel = () => {
    setPanel(null);
    requestAnimationFrame(() => panelTriggerRef.current?.focus({ preventScroll: true }));
  };

  useEffect(() => {
    if (state.state !== "connected") return;
    const timer = window.setInterval(() => setElapsed((value) => value + 1), 1000);
    return () => window.clearInterval(timer);
  }, [state.state]);

  const runAction = useCallback(async (action: () => Promise<unknown>) => {
    setActionIssue("");
    try { await action(); }
    catch (error) { setActionIssue(readAppError(error, t("meeting.callFailed")).message); }
  }, [t]);

  const loadMessages = useCallback(async (threadId: string) => {
    try {
      const page = await invoke<{ items: MeetingMessage[] }>("get_latest_messages", { chatId: threadId });
      setMeetingMessages((page.items ?? []).slice(-60));
    } catch (error) {
      setActionIssue(readAppError(error, t("meeting.chatLoadFailed")).message);
    }
  }, [t]);

  useEffect(() => {
    if (panel !== "chat" || !state.meetingChatThreadId) return;
    let active = true;
    setChatLoading(true);
    void loadMessages(state.meetingChatThreadId).finally(() => { if (active) setChatLoading(false); });
    const timer = window.setInterval(() => { if (active) void loadMessages(state.meetingChatThreadId!); }, 12000);
    return () => { active = false; window.clearInterval(timer); };
  }, [panel, state.meetingChatThreadId, loadMessages]);

  useEffect(() => { chatEndRef.current?.scrollIntoView({ block: "end" }); }, [meetingMessages]);

  useEffect(() => {
    if (panel !== "camera" || backgrounds.length > 0 || backgroundLoading) return;
    let active = true;
    setBackgroundLoading(true);
    void invoke<MeetingBackgroundOption[]>("list_meeting_backgrounds")
      .then((items) => { if (active) setBackgrounds(items); })
      .catch((error) => { if (active) setActionIssue(readAppError(error, t("meeting.noBackgrounds")).message); })
      .finally(() => { if (active) setBackgroundLoading(false); });
    return () => { active = false; };
  }, [panel, backgrounds.length, backgroundLoading, t]);

  useEffect(() => {
    if (!localReaction) return;
    const timer = window.setTimeout(() => setLocalReaction(null), 2400);
    return () => window.clearTimeout(timer);
  }, [localReaction]);

  const status = state.state === "connected" ? t("meeting.callConnected")
    : state.state === "reconnecting" ? t("meeting.callReconnecting")
      : state.state === "ended" ? t("meeting.callEnded")
        : state.state === "failed" ? t("meeting.callFailed") : t("meeting.connectingCall");
  const duration = `${String(Math.floor(elapsed / 60)).padStart(2, "0")}:${String(elapsed % 60).padStart(2, "0")}`;
  const visibleParticipants = state.participants.filter((person) => !person.inLobby);
  const stageParticipants = displayMode === "focus"
    ? (state.screenShare || state.localScreenShare ? [] : visibleParticipants.slice(0, 1))
    : visibleParticipants.slice(0, 8);
  const soloStage = visibleParticipants.length === 0 && !state.screenShare && !state.localScreenShare;

  async function sendReaction(name: string, emoji: string) {
    setActionIssue("");
    try {
      await invoke("send_meeting_reaction", { name });
      setLocalReaction({ emoji, nonce: Date.now() });
      setPanel(null);
    } catch (error) {
      setActionIssue(readAppError(error, t("meeting.callFailed")).message);
    }
  }

  async function toggleShare() {
    setActionIssue("");
    try {
      if (!state.localScreenShare && panel === "share") {
        setPanel(null);
        return;
      }
      if (state.localScreenShare) {
        await invoke("stop_meeting_share");
        setPanel(null);
        return;
      }
      setPortalSharePicker(await invoke<boolean>("prepare_meeting_share"));
      setPanel("share");
    } catch (error) { setActionIssue(readAppError(error, t("meeting.callFailed")).message); }
  }

  async function chooseShareSource(source: MeetingCallState["shareSources"][number]) {
    await runAction(async () => { await invoke("start_meeting_share_source", source); setPanel(null); });
  }
  async function choosePortalShare(kind: "screen" | "window") {
    await runAction(async () => { await invoke("start_meeting_portal_share", { kind }); setPanel(null); });
  }
  async function chooseBackground(background: MeetingBackgroundOption | null, choice: "none" | "blur" | "catalog" = "catalog") {
    const next = { choice: choice === "catalog" ? background?.id ?? null : choice, imagePath: null };
    await runAction(async () => {
      await invoke("set_meeting_background", { backgroundChoice: next.choice, backgroundImagePath: null });
      setBackgroundSelection(next);
    });
  }
  async function sendMeetingMessage(event: FormEvent) {
    event.preventDefault();
    const body = chatDraft.trim();
    const threadId = state.meetingChatThreadId;
    if (!body || !threadId || chatSending) return;
    setChatSending(true);
    setActionIssue("");
    try {
      const message = await invoke<MeetingMessage>("send_message", { chatId: threadId, body, clientMessageId: crypto.randomUUID() });
      setMeetingMessages((current) => [...current, message].slice(-60));
      setChatDraft("");
    } catch (error) { setActionIssue(readAppError(error, t("meeting.chatSendFailed")).message); }
    finally { setChatSending(false); }
  }

  async function toggleRecording() {
    if (!state.recording && state.recordingConsentRequired) {
      await runAction(async () => {
        await invoke("consent_to_meeting_recording");
        await invoke("set_meeting_recording", { enabled: true, title });
      });
      return;
    }
    await runAction(() => invoke("set_meeting_recording", { enabled: !state.recording, title }));
  }

  async function copyMeetingLink() {
    try {
      await navigator.clipboard.writeText(joinUrl);
      setActionIssue("");
      setLinkCopied(true);
      setPanel(null);
      window.setTimeout(() => setLinkCopied(false), 2200);
    } catch {
      setLinkCopied(false);
      setActionIssue(t("meeting.meetingLinkCopyFailed"));
    }
  }

  return (
    <main className="flex h-dvh min-h-0 flex-col overflow-hidden bg-[#1f1f1f] text-app-text">
      <div className="relative z-10 grid min-h-16 shrink-0 grid-cols-[1fr_auto_1fr] items-center border-b border-[#414141] bg-[#292929] px-3">
        <div className="flex min-w-0 items-center gap-3 text-muted">
          <ShieldCheckmarkRegular fontSize={18} aria-hidden="true"/>
          <span className="inline-flex items-center gap-1.5 text-xs tabular-nums"><TimerRegular fontSize={15}/>{duration}</span>
          <span className="hidden text-xs sm:inline">{t("meeting.participantCount", { count: String(state.participantCount) })}</span>
        </div>
        <div className="flex items-center justify-center gap-0.5">
          <MediaToolbarControl className="order-1" label={t("meeting.toolbarMicrophone")} active={state.microphone} activeLabel={t("meeting.microphoneOff")} inactiveLabel={t("meeting.microphoneOn")} expanded={panel === "audio"} onToggle={() => void runAction(() => invoke("set_meeting_microphone", { enabled: !state.microphone }))} onOpen={(event) => togglePanel("audio", event)} icon={state.microphone ? <MicRegular fontSize={20} /> : <MicOffRegular fontSize={20} />}>
            {panel === "audio" && <div ref={(element) => { panelContentRef.current = element; }} className="absolute left-0 top-full z-30 mt-2 w-80 rounded-lg border border-[#414141] bg-[#292929] p-4 text-left shadow-2xl">
              <p className="mb-2 mt-0 text-xs font-semibold">{t("meeting.audioOutput")}</p>
              <DeviceList items={state.audioOutputs ?? []} selected={state.selectedOutput} empty={t("meeting.noDevice")} onSelect={(id) => void runAction(() => invoke("select_meeting_audio_device", { kind: "output", id }))} />
              <p className="mb-2 mt-4 border-t border-[#414141] pt-4 text-xs font-semibold">{t("meeting.audioInput")}</p>
              <DeviceList items={state.audioInputs ?? []} selected={state.selectedInput} empty={t("meeting.noDevice")} onSelect={(id) => void runAction(() => invoke("select_meeting_audio_device", { kind: "input", id }))} />
              <div className="mt-3 flex items-center gap-2" aria-label={t("meeting.microphoneLevel")}><MicRegular fontSize={15} className="shrink-0 text-muted"/><div className="h-2 flex-1 overflow-hidden rounded-full bg-surface-3"><div className="h-full rounded-full bg-brand-bright transition-[width] duration-75" style={{ width: `${Math.max(0, Math.min(100, state.localAudioLevel ?? 0))}%` }} /></div></div>
              <label className="mt-4 flex items-center justify-between gap-3 border-t border-[#414141] pt-4 text-xs"><span>{t("meeting.noiseSuppression")}</span><select value={noiseSuppression} onChange={(event) => { const value = event.target.value; setNoiseSuppression(value); void runAction(() => invoke("set_meeting_mic_processing", { noiseSuppression: value, musicMode })); }} className="max-w-40 cursor-pointer rounded-md border border-line bg-[#1a1a1a] px-2 py-1 text-app-text"><option value="auto">{t("meeting.noiseAuto")}</option><option value="low">{t("meeting.noiseLow")}</option><option value="off">{t("meeting.noiseOff")}</option></select></label>
              <label className="mt-3 flex cursor-pointer items-center justify-between gap-3 text-xs"><span>{t("meeting.musicMode")}</span><input type="checkbox" checked={musicMode} onChange={(event) => { const value = event.target.checked; setMusicMode(value); void runAction(() => invoke("set_meeting_mic_processing", { noiseSuppression, musicMode: value })); }} /></label>
            </div>}
          </MediaToolbarControl>
          <MediaToolbarControl className="order-2" label={t("meeting.toolbarCamera")} active={state.camera} activeLabel={t("meeting.cameraOff")} inactiveLabel={t("meeting.cameraOn")} expanded={panel === "camera"} onToggle={() => void runAction(() => invoke("set_meeting_camera", { enabled: !state.camera }))} onOpen={(event) => togglePanel("camera", event)} icon={state.camera ? <CameraRegular fontSize={20} /> : <CameraOffRegular fontSize={20} />}>
            {panel === "camera" && <div ref={(element) => { panelContentRef.current = element; }} className="absolute left-0 top-full z-30 mt-2 max-h-[min(75vh,720px)] w-[min(400px,calc(100vw-24px))] overflow-auto rounded-lg border border-[#414141] bg-[#292929] p-4 text-left shadow-2xl">
              <div className="mb-3 flex items-center justify-between"><h2 className="m-0 text-sm font-semibold">{t("meeting.cameraSettings")}</h2><button type="button" aria-label={t("meeting.closePanel")} onClick={closePanel} className="grid size-8 cursor-pointer place-items-center rounded-md hover:bg-surface-3"><DismissRegular fontSize={16}/></button></div>
              <p className="mb-2 text-xs">{t("meeting.selectCamera")}</p><DeviceList items={state.cameras ?? []} selected={state.selectedCamera} empty={t("meeting.noDevice")} onSelect={(id) => void runAction(() => invoke("select_meeting_camera", { id }))} />
              <p className="mb-2 mt-4 border-t border-[#414141] pt-4 text-xs font-semibold">{t("meeting.backgrounds")}</p>
              <div className="grid grid-cols-3 gap-2">
                <BackgroundButton label={t("meeting.noBackground")} selected={backgroundSelection.choice === "none"} onClick={() => void chooseBackground(null, "none")} />
                <BackgroundButton label={t("meeting.blurBackground")} selected={backgroundSelection.choice === "blur"} onClick={() => void chooseBackground(null, "blur")} />
                {backgrounds.map((background) => <button key={background.id} type="button" title={background.name} aria-pressed={backgroundSelection.choice === background.id} onClick={() => void chooseBackground(background)} className={`relative aspect-video cursor-pointer overflow-hidden rounded-md border bg-surface-3 text-[10px] ${backgroundSelection.choice === background.id ? "border-brand-bright ring-1 ring-brand-bright" : "border-line"}`}><img src={background.thumbnailUrl} alt="" className="size-full object-cover"/><span className="absolute inset-x-0 bottom-0 truncate bg-black/70 px-1 py-1 text-white">{background.name}</span></button>)}
              </div>
              {backgroundLoading && <p className="text-xs text-muted">{t("meeting.loadingBackgrounds")}</p>}
              {!backgroundLoading && backgrounds.length === 0 && <p className="text-xs text-muted">{t("meeting.noBackgrounds")}</p>}
              <div className="mt-4 border-t border-[#414141] pt-4"><p className="mb-3 text-xs font-semibold">{t("meeting.cameraAdjustmentsTitle")}</p>
                <EffectToggle label={t("meeting.autoFraming")} checked={effects.autoFraming} onChange={(checked) => updateEffects({ ...effects, autoFraming: checked })}/>
                <EffectToggle label={t("meeting.adjustBrightness")} checked={effects.adjustBrightness} onChange={(checked) => updateEffects({ ...effects, adjustBrightness: checked })}/>
                <EffectToggle label={t("meeting.softFocus")} checked={effects.softFocus} onChange={(checked) => updateEffects({ ...effects, softFocus: checked })}/>
                {effects.softFocus && <label className="mt-2 block text-xs text-muted">{t("meeting.softFocusStrength")}<input type="range" min="0" max="100" value={effects.softFocusStrength} onChange={(event) => updateEffects({ ...effects, softFocusStrength: Number(event.target.value) })} className="mt-2 w-full cursor-pointer accent-brand-bright"/></label>}
              </div>
            </div>}
          </MediaToolbarControl>
          <ToolbarControl className="order-3" label={state.localScreenShare ? t("meeting.stopSharing") : t("meeting.share")} active={state.localScreenShare} expanded={panel === "share"} onClick={(event) => { panelTriggerRef.current = event.currentTarget; void toggleShare(); }} icon={<ShareAndroidRegular fontSize={20}/> }>
            {panel === "share" && <div ref={(element) => { panelContentRef.current = element; }} className="absolute left-0 top-full z-30 mt-2 w-72 rounded-lg border border-[#414141] bg-[#292929] p-2 shadow-2xl" ><p className="m-2 text-xs font-semibold">{t("meeting.chooseShareSource")}</p>{portalSharePicker ? <><MenuAction icon={<ShareScreenStartRegular fontSize={24}/>} label={t("meeting.wholeScreen")} onClick={() => void choosePortalShare("screen")}/><MenuAction icon={<ShareScreenStartRegular fontSize={24}/>} label={t("meeting.applicationWindow")} onClick={() => void choosePortalShare("window")}/></> : state.shareSources.length === 0 ? <p className="px-2 py-3 text-xs text-muted">{t("meeting.noShareSources")}</p> : state.shareSources.map((source) => <MenuAction key={`${source.kind}-${source.id}`} icon={<ShareScreenStartRegular fontSize={24}/>} label={source.title || (source.kind === "screen" ? t("meeting.wholeScreen") : t("meeting.applicationWindow"))} onClick={() => void chooseShareSource(source)}/>)}</div>}
          </ToolbarControl>
          <span aria-hidden="true" className="order-4 mx-2 h-10 border-l border-[#555]" />
          <ToolbarControl className="order-5" label={t("meeting.react")} active={false} expanded={panel === "reactions"} onClick={(event) => togglePanel("reactions", event)} icon={<EmojiRegular fontSize={24}/>}>
            {panel === "reactions" && <div ref={(element) => { panelContentRef.current = element; }} className="absolute left-0 top-full z-30 mt-2 flex gap-1 rounded-lg border border-[#414141] bg-[#292929] p-2 shadow-2xl" >{([ ["like","👍",t("meeting.reactionLike")], ["heart","❤️",t("meeting.reactionHeart")], ["applause","👏",t("meeting.reactionApplause")], ["laugh","😂",t("meeting.reactionLaugh")], ["surprised","😮",t("meeting.reactionSurprised")] ] as const).map(([name, emoji, label]) => <button key={name} type="button" title={label} aria-label={label} onClick={() => void sendReaction(name, emoji)} className="grid size-10 cursor-pointer place-items-center rounded-md text-xl hover:bg-surface-3">{emoji}</button>)}</div>}
          </ToolbarControl>
          <ToolbarControl className="order-7" label={t("meeting.people")} active={false} expanded={panel === "people"} onClick={(event) => togglePanel("people", event)} icon={<PeopleRegular fontSize={24}/>}>
            {panel === "people" && <div ref={(element) => { panelContentRef.current = element; }} className="absolute left-0 top-full z-30 mt-2 max-h-[70vh] w-80 overflow-auto rounded-lg border border-[#414141] bg-[#292929] p-3 shadow-2xl" ><div className="mb-2 flex items-center justify-between gap-3"><h2 className="m-0 text-sm font-semibold">{t("meeting.people")} · {state.participantCount}</h2><button type="button" title={t("meeting.invitePeopleTitle")} aria-label={t("meeting.invitePeopleTitle")} onClick={() => { inviteTriggerRef.current = panelTriggerRef.current; setPanel(null); setInviteDialogOpen(true); }} className="grid size-8 shrink-0 cursor-pointer place-items-center rounded-md text-muted hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright"><PersonAddRegular fontSize={18}/></button></div>{state.participants.length === 0 ? <p className="p-3 text-xs text-muted">{t("meeting.noParticipants")}</p> : state.participants.map((person) => <div key={person.id} className="flex items-center gap-3 rounded-md px-2 py-2 hover:bg-surface-3"><span className="grid size-9 shrink-0 place-items-center rounded-full bg-surface-3 text-xs font-semibold">{person.name.split(/\s+/).map((part) => part[0]).slice(0,2).join("").toUpperCase()}</span><span className="min-w-0 flex-1 truncate text-xs">{person.name}{person.organizer && <span className="ml-2 text-muted">· {t("meeting.organizer")}</span>}</span>{person.handRaised && <HandRightRegular fontSize={15} className="text-brand-bright"/>}{person.muted && <MicOffRegular fontSize={15} className="text-muted"/>}</div>)}</div>}
          </ToolbarControl>
          <ToolbarControl className="order-6" label={t("meeting.chat")} active={false} expanded={panel === "chat"} onClick={(event) => togglePanel("chat", event)} icon={<ChatRegular fontSize={24}/>}>
            {panel === "chat" && <section ref={(element) => { panelContentRef.current = element; }} className="absolute right-0 top-full z-30 mt-2 flex h-[min(70vh,560px)] w-[min(360px,calc(100vw-24px))] flex-col rounded-lg border border-[#414141] bg-[#292929] shadow-2xl" ><header className="flex items-center justify-between border-b border-line px-3 py-3"><h2 className="m-0 text-sm font-semibold">{t("meeting.chat")}</h2><button type="button" aria-label={t("meeting.closePanel")} onClick={closePanel} className="grid size-7 cursor-pointer place-items-center rounded hover:bg-surface-3"><DismissRegular fontSize={15}/></button></header><div className="min-h-0 flex-1 overflow-auto p-3">{chatLoading && meetingMessages.length === 0 && <p className="text-xs text-muted">{t("meeting.loadingChat")}</p>}{meetingMessages.map((message) => <article key={message.id} className={`mb-3 max-w-[90%] rounded-lg px-3 py-2 text-xs ${message.isMine ? "ml-auto bg-brand-wash" : "bg-surface-2"}`}><p className="mb-1 mt-0 font-semibold">{message.isMine ? t("meeting.you") : message.senderName}</p><p className="m-0 whitespace-pre-wrap break-words">{message.body}</p></article>)}{!chatLoading && meetingMessages.length === 0 && <p className="text-xs text-muted">{t("meeting.chatEmpty")}</p>}<div ref={chatEndRef}/></div>{state.meetingChatThreadId ? <form onSubmit={(event) => void sendMeetingMessage(event)} className="flex gap-2 border-t border-line p-2"><input value={chatDraft} onChange={(event) => setChatDraft(event.target.value)} placeholder={t("meeting.writeMessage")} className="min-w-0 flex-1 rounded-md border border-line bg-[#1a1a1a] px-2 py-2 text-xs outline-none focus:border-brand-bright"/><button type="submit" disabled={chatSending || !chatDraft.trim()} className="cursor-pointer rounded-md bg-brand px-3 text-xs text-white disabled:cursor-not-allowed disabled:opacity-50">{t("meeting.sendMessage")}</button></form> : <p className="m-0 border-t border-line p-3 text-xs text-muted">{t("meeting.chatUnavailable")}</p>}</section>}
          </ToolbarControl>
          <ToolbarControl className="order-8" label={t("meeting.controlsTitle")} active={false} expanded={panel === "controls"} onClick={(event) => togglePanel("controls", event)} icon={<OptionsRegular fontSize={24}/>}>
            {panel === "controls" && <div ref={(element) => { panelContentRef.current = element; }} className="absolute left-0 top-full z-30 mt-2 w-72 rounded-lg border border-[#414141] bg-[#292929] p-2 shadow-2xl" >
              <p className="m-2 text-xs font-semibold">{t("meeting.controlsTitle")}</p>
              <MenuAction icon={state.microphone ? <MicRegular fontSize={24}/> : <MicOffRegular fontSize={24}/>} label={state.microphone ? t("meeting.microphoneOff") : t("meeting.microphoneOn")} onClick={() => void runAction(() => invoke("set_meeting_microphone", { enabled: !state.microphone }))}/>
              <MenuAction icon={state.camera ? <CameraRegular fontSize={24}/> : <CameraOffRegular fontSize={24}/>} label={state.camera ? t("meeting.cameraOff") : t("meeting.cameraOn")} onClick={() => void runAction(() => invoke("set_meeting_camera", { enabled: !state.camera }))}/>
              <MenuAction icon={<OptionsRegular fontSize={24}/>} label={t("meeting.cameraSettings")} onClick={() => setPanel("camera")}/>
              <MenuAction icon={<InfoRegular fontSize={24}/>} label={t("meeting.audioInput")} onClick={() => setPanel("audio")}/>
              <label className="flex items-center justify-between gap-3 border-t border-line px-3 py-3 text-xs"><span>{t("meeting.noiseSuppression")}</span><select value={noiseSuppression} onChange={(event) => { const value = event.target.value; setNoiseSuppression(value); void runAction(() => invoke("set_meeting_mic_processing", { noiseSuppression: value, musicMode })); }} className="max-w-36 cursor-pointer rounded-md border border-line bg-[#1a1a1a] px-2 py-1 text-app-text"><option value="auto">{t("meeting.noiseAuto")}</option><option value="low">{t("meeting.noiseLow")}</option><option value="off">{t("meeting.noiseOff")}</option></select></label>
            </div>}
          </ToolbarControl>
          <ToolbarControl className="order-9" label={t("meeting.more")} active={false} expanded={panel === "more" || panel === "display" || panel === "joinInfo"} onClick={(event) => togglePanel("more", event)} icon={<MoreHorizontalRegular fontSize={24}/>}>
            {(panel === "more" || panel === "display" || panel === "joinInfo") && <div ref={(element) => { panelContentRef.current = element; }} className="absolute right-0 top-full z-30 mt-2 max-h-[min(75vh,640px)] w-72 overflow-y-auto rounded-lg border border-[#414141] bg-[#292929] p-2 shadow-2xl" >
              {panel === "display" ? <>
                <MenuAction icon={<GridRegular fontSize={24}/>} label={t("meeting.galleryView")} onClick={() => { setDisplayMode("gallery"); setPanel(null); }}/>
                <MenuAction icon={<VideoRegular fontSize={24}/>} label={t("meeting.focusView")} onClick={() => { setDisplayMode("focus"); setPanel(null); }}/>
                <MenuAction icon={<ChevronDownRegular fontSize={24} className="rotate-90"/>} label={t("message-actions.back")} onClick={() => setPanel("more")}/>
              </> : panel === "joinInfo" ? <>
                <p className="m-2 text-xs font-semibold">{t("meeting.joinInformation")}</p>
                <p className="mx-2 break-all rounded-md bg-[#1a1a1a] p-2 text-[11px] text-muted">{joinUrl}</p>
                <MenuAction icon={<InfoRegular fontSize={24}/>} label={t("meeting.copyMeetingLink")} onClick={() => void copyMeetingLink()}/>
                <MenuAction icon={<ChevronDownRegular fontSize={24} className="rotate-90"/>} label={t("message-actions.back")} onClick={() => setPanel("more")}/>
              </> : <>
              <div className="grid grid-cols-3 gap-1 border-b border-line pb-2">
                <MenuTile icon={state.recording ? <RecordStopRegular fontSize={24}/> : <RecordRegular fontSize={24}/>} label={state.recording ? t("meeting.stopRecording") : t("meeting.startRecording")} disabled={state.recordingAllowed === false || state.recordingPending} disabledReason={state.recordingAllowed === false ? t("meeting.unavailableInCall") : undefined} onClick={() => { setPanel(null); void toggleRecording(); }}/>
                <MenuTile icon={<ClosedCaptionRegular fontSize={24}/>} label={t("meeting.transcription")} disabled disabledReason={t("meeting.unavailableInCall")} onClick={() => {}}/>
                <MenuTile icon={<TimerRegular fontSize={24}/>} label={t("meeting.timer")} disabled disabledReason={t("meeting.unavailableInCall")} onClick={() => {}}/>
                <MenuTile icon={<ChatRegular fontSize={24}/>} label={t("meeting.notes")} disabled disabledReason={t("meeting.unavailableInCall")} onClick={() => {}}/>
                <MenuTile icon={<ClosedCaptionRegular fontSize={24}/>} label={state.captionsState === "on" ? t("meeting.stopCaptions") : t("meeting.startCaptions")} disabled={state.transcriptionAllowed === false || state.captionsState === "starting"} disabledReason={state.transcriptionAllowed === false ? t("meeting.unavailableInCall") : undefined} onClick={() => void runAction(async () => { await invoke("set_meeting_captions", { enabled: state.captionsState !== "on" }); setPanel(null); })}/>
                <MenuTile icon={<PeopleRegular fontSize={24}/>} label={t("meeting.rooms")} disabled disabledReason={t("meeting.unavailableInCall")} onClick={() => {}}/>
                <MenuTile icon={<ChatRegular fontSize={24}/>} label={t("meeting.rtt")} disabled disabledReason={t("meeting.unavailableInCall")} onClick={() => {}}/>
              </div>
              {state.recording && <p className="px-2 py-2 text-xs text-danger">{t("meeting.recording")}</p>}
              {state.captions?.length ? <div className="max-h-40 overflow-auto border-b border-line py-2">{state.captions.slice(-6).map((caption) => <p key={caption.id} className="px-2 py-1 text-xs"><strong>{caption.name}: </strong>{caption.text}</p>)}</div> : null}
              <MenuAction icon={<OpenRegular fontSize={24}/>} label={t("meeting.moreApps")} disabled disabledReason={t("meeting.unavailableInCall")} onClick={() => {}}/>
              <div className="border-y border-line py-1">
                <MenuAction icon={<GridRegular fontSize={24}/>} label={t("meeting.display")} onClick={() => setPanel("display")}/>
                <MenuAction icon={<InfoRegular fontSize={24}/>} label={t("meeting.joinInformation")} onClick={() => setPanel("joinInfo")}/>
                <MenuAction icon={<OptionsRegular fontSize={24}/>} label={t("meeting.controlsTitle")} onClick={() => setPanel("controls")}/>
              </div>
              <MenuAction icon={<InfoRegular fontSize={24}/>} label={t("meeting.reportConcern")} disabled disabledReason={t("meeting.unavailableInCall")} onClick={() => setPanel(null)}/>
              <a href={t("meeting.helpUrl")} target="_blank" rel="noreferrer" className="flex w-full cursor-pointer items-center gap-3 rounded-md px-3 py-2.5 text-left text-xs text-app-text hover:bg-surface-3"><InfoRegular fontSize={16}/><span>{t("meeting.help")}</span></a>
              {state.isOrganizer && <MenuAction icon={<RecordStopRegular fontSize={24}/>} label={t("meeting.endMeeting")} danger onClick={() => { setPanel(null); if (window.confirm(t("meeting.endMeetingConfirm"))) void runAction(() => invoke("end_meeting_for_everyone")); }}/ >}
              </>}
            </div>}
          </ToolbarControl>
        </div>
        <div className="relative flex items-center justify-self-end border-l border-[#555] pl-2">
          <button type="button" aria-label={t("meeting.leaveMeeting")} onClick={() => { setPanel(null); onLeave(); }} className="flex h-14 min-w-14 cursor-pointer flex-col items-center justify-center gap-0.5 rounded-md px-2 text-[10px] text-danger hover:bg-danger/10"><CallEndRegular fontSize={20}/><span>{t("meeting.leaveShort")}</span></button>
          <button type="button" aria-label={t("meeting.leaveMeeting")} aria-expanded={panel === "leave"} onClick={(event) => togglePanel("leave", event)} className="grid h-14 w-6 cursor-pointer place-items-center rounded-md text-app-text hover:bg-surface-3"><ChevronDownRegular fontSize={14}/></button>
          {panel === "leave" && <div ref={(element) => { panelContentRef.current = element; }} className="absolute right-0 top-full z-30 mt-2 w-64 rounded-lg border border-[#414141] bg-[#292929] p-2 shadow-2xl"><MenuAction icon={<CallEndRegular fontSize={24}/>} label={t("meeting.leaveMeeting")} onClick={() => { setPanel(null); onLeave(); }}/>{state.isOrganizer && <MenuAction icon={<RecordStopRegular fontSize={24}/>} label={t("meeting.endMeeting")} danger onClick={() => { setPanel(null); if (window.confirm(t("meeting.endMeetingConfirm"))) void runAction(() => invoke("end_meeting_for_everyone")); }}/>}</div>}
        </div>
      </div>

      <section className={"relative flex min-h-0 flex-1 overflow-auto bg-[#1f1f1f] p-4 " + (soloStage ? "items-center justify-center" : "content-center gap-3 " + (displayMode === "focus" ? "grid grid-cols-1" : "grid grid-cols-[repeat(auto-fit,minmax(min(100%,420px),1fr))]"))} aria-live="polite">
        {soloStage ? state.camera ? (
          state.cameraFrameReady
            ? <div className="relative aspect-video max-h-full w-full max-w-[min(100%,1280px)] overflow-hidden rounded-md"><MeetingVideoTile frameKey="local-camera" label={t("meeting.camera")}/></div>
            : <div className="flex flex-col items-center gap-3 text-center text-muted"><SpinnerIosRegular fontSize={24} className="animate-spin text-brand-bright"/><span className="text-sm">{t("meeting.connectingCamera")}</span></div>
        ) : (
          <div className="flex flex-col items-center gap-5 text-center">
            <div className="relative size-24 overflow-hidden rounded-full bg-surface-3">
              <ProfilePhoto userId={currentUserProfile?.id ?? null} displayName={currentUserProfile?.displayName ?? t("meeting.you")} currentUser className="absolute inset-0 size-full rounded-full object-cover" />
            </div>
            <button type="button" onClick={(event) => { inviteTriggerRef.current = event.currentTarget; setPanel(null); setInviteDialogOpen(true); }} className="cursor-pointer text-base font-semibold text-app-text hover:underline focus-visible:outline-2 focus-visible:outline-brand-bright">{t("meeting.invitePeopleTitle")}</button>
          </div>
        ) : <>
          {state.camera && (displayMode === "gallery" || visibleParticipants.length === 0) && <article className={"relative min-h-0 overflow-hidden rounded-lg border border-line bg-surface-2 " + (displayMode === "focus" ? "h-full min-h-[min(70vh,560px)]" : "aspect-video")}><MeetingVideoTile frameKey="local-camera" label={t("meeting.camera")}/><span className="absolute bottom-2 left-2 rounded bg-black/70 px-2 py-1 text-xs">{t("meeting.you")}</span></article>}
          {stageParticipants.map((person) => <article key={person.id} className={"relative min-h-0 overflow-hidden rounded-lg border border-line bg-surface-2 " + (displayMode === "focus" ? "h-full min-h-[min(70vh,560px)]" : "aspect-video")}>{person.hasVideo ? <MeetingVideoTile frameKey={"person:" + person.id} label={person.name}/> : <div className="grid h-full place-items-center text-muted"><span className="grid size-20 place-items-center rounded-full bg-surface-3 text-xl font-semibold">{person.name.split(/\s+/).map((part) => part[0]).slice(0,2).join("").toUpperCase()}</span></div>}<span className="absolute bottom-2 left-2 rounded bg-black/70 px-2 py-1 text-xs">{person.name}{person.muted ? " · " + t("meeting.microphoneMuted") : ""}</span>{person.handRaised && <HandRightRegular fontSize={24} className="absolute right-3 top-3 text-brand-bright"/>}</article>)}
          {state.screenShare && <article className={"relative min-h-0 overflow-hidden rounded-lg border border-line bg-surface-2 " + (displayMode === "focus" ? "col-span-full h-full" : "col-span-full aspect-video")}><MeetingVideoTile frameKey="screen" label={t("meeting.sharedScreen")}/></article>}
          {state.localScreenShare && <article className={"relative min-h-0 overflow-hidden rounded-lg border border-line bg-surface-2 " + (displayMode === "focus" ? "col-span-full h-full" : "col-span-full aspect-video")}><MeetingVideoTile frameKey="local-screen" label={t("meeting.yourSharedScreen")}/></article>}
        </>}
        {(localReaction || state.latestReaction) && <div key={localReaction?.nonce ?? state.latestReaction?.nonce} className="fixed left-1/2 top-1/3 z-20 -translate-x-1/2 rounded-full border border-line bg-surface-2 px-6 py-4 text-5xl shadow-2xl">{localReaction?.emoji ?? reactionGlyph(state.latestReaction?.value)}</div>}
        {state.state === "connecting" || state.state === "reconnecting" ? <div className="absolute left-1/2 top-5 inline-flex -translate-x-1/2 items-center gap-2 rounded-full border border-line bg-surface-2 px-3 py-2 text-xs shadow-lg"><SpinnerIosRegular fontSize={14} className="animate-spin text-brand-bright"/>{status}</div> : null}
      </section>
      {actionIssue && <p role="alert" className="absolute bottom-20 left-1/2 z-40 m-0 max-w-[min(600px,90vw)] -translate-x-1/2 rounded-lg border border-danger-border bg-danger-subtle px-3 py-2 text-xs text-danger shadow-xl">{actionIssue}</p>}
      {linkCopied && <p role="status" className="absolute bottom-20 left-1/2 z-40 m-0 -translate-x-1/2 rounded-lg border border-line bg-[#292929] px-3 py-2 text-xs text-app-text shadow-xl">{t("meeting.meetingLinkCopied")}</p>}
      {inviteDialogOpen && <MeetingInviteDialog title={title} joinUrl={joinUrl} inviteOutcome={state.inviteOutcome} triggerRef={inviteTriggerRef} onClose={() => setInviteDialogOpen(false)}/>}
    </main>
  );

  function updateEffects(next: CameraEffects) {
    setEffects(next);
    void runAction(() => invoke("set_meeting_camera_effects", { effects: next }));
  }
}

function ToolbarControl({ label, active, expanded, onClick, icon, children, className = "" }: { label: string; active: boolean; expanded: boolean; onClick: (event: MouseEvent<HTMLButtonElement>) => void; icon: ReactNode; children?: ReactNode; className?: string }) {
  return <div className={`relative ${className}`}><button type="button" title={label} aria-label={label} aria-expanded={expanded} onClick={onClick} className={`flex h-14 min-w-[56px] cursor-pointer flex-col items-center justify-center gap-0.5 rounded-sm px-1 text-[10px] transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright ${active ? "text-brand-bright" : "text-app-text"}`}><span className="[&>svg]:size-5">{icon}</span><span className="max-w-[62px] truncate">{label}</span></button>{children}</div>;
}

function MediaToolbarControl({ label, active, activeLabel, inactiveLabel, expanded, onToggle, onOpen, icon, children, className = "" }: { label: string; active: boolean; activeLabel: string; inactiveLabel: string; expanded: boolean; onToggle: () => void; onOpen: (event: MouseEvent<HTMLButtonElement>) => void; icon: ReactNode; children?: ReactNode; className?: string }) {
  return <div className={`relative flex h-14 items-stretch rounded-sm text-[10px] hover:bg-surface-3 ${className}`}>
    <button type="button" title={active ? activeLabel : inactiveLabel} aria-label={active ? activeLabel : inactiveLabel} onClick={onToggle} className={`flex min-w-[56px] cursor-pointer flex-col items-center justify-center gap-0.5 rounded-sm px-1 focus-visible:outline-2 focus-visible:outline-brand-bright ${active ? "text-brand-bright" : "text-app-text"}`}>
      <span className="[&>svg]:size-5">{icon}</span><span className="max-w-[62px] truncate">{label}</span>
    </button>
    <button type="button" title={label} aria-label={label} aria-expanded={expanded} onClick={onOpen} className={`grid w-5 cursor-pointer place-items-center rounded-sm text-muted hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright ${expanded ? "text-brand-bright" : ""}`}><ChevronDownRegular fontSize={13}/></button>
    {children}
  </div>;
}

function DeviceList({ items, selected, empty, onSelect }: { items: MeetingDevice[]; selected?: string; empty: string; onSelect: (id: string) => void }) {
  if (items.length === 0) return <p className="m-0 px-2 py-2 text-xs text-muted">{empty}</p>;
  return <div className="max-h-36 overflow-auto">{items.map((device) => <button key={device.id} type="button" onClick={() => onSelect(device.id)} className="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-2 text-left text-xs hover:bg-surface-3"><span className="grid size-4 place-items-center">{selected === device.id && <CheckmarkRegular fontSize={13} className="text-brand-bright"/>}</span><span className="truncate">{device.name}</span></button>)}</div>;
}

function BackgroundButton({ label, selected, onClick }: { label: string; selected: boolean; onClick: () => void }) {
  return <button type="button" aria-pressed={selected} onClick={onClick} className={`flex aspect-video cursor-pointer flex-col items-center justify-center gap-1 rounded-md border bg-surface-2 px-2 text-[10px] ${selected ? "border-brand-bright ring-1 ring-brand-bright" : "border-line hover:border-muted"}`}><OptionsRegular fontSize={18}/>{label}</button>;
}

function EffectToggle({ label, checked, onChange }: { label: string; checked: boolean; onChange: (checked: boolean) => void }) {
  return <label className="flex cursor-pointer items-center justify-between border-b border-line py-2 text-xs last:border-0"><span>{label}</span><input type="checkbox" checked={checked} onChange={(event) => onChange(event.target.checked)} className="cursor-pointer accent-brand-bright"/></label>;
}

function MenuAction({ icon, label, onClick, danger = false, disabled = false, disabledReason }: { icon: ReactNode; label: string; onClick: () => void; danger?: boolean; disabled?: boolean; disabledReason?: string }) {
  return <button type="button" disabled={disabled} onClick={onClick} title={disabled ? disabledReason : undefined} className={`flex w-full items-center gap-3 rounded-md px-3 py-2.5 text-left text-xs ${disabled ? "cursor-not-allowed opacity-45" : "cursor-pointer hover:bg-surface-3"} ${danger ? "text-danger" : "text-app-text"}`}><span className="[&>svg]:size-4">{icon}</span><span>{label}</span></button>;
}

function MenuTile({ icon, label, onClick, disabled = false, disabledReason }: { icon: ReactNode; label: string; onClick: () => void; disabled?: boolean; disabledReason?: string }) {
  return <button type="button" disabled={disabled} title={disabled ? disabledReason : undefined} onClick={onClick} className={`flex min-h-20 flex-col items-center justify-center gap-2 rounded-md px-2 py-3 text-center text-[11px] ${disabled ? "cursor-not-allowed opacity-45" : "cursor-pointer hover:bg-surface-3"}`}><span className="[&>svg]:size-5">{icon}</span><span>{label}</span></button>;
}

function reactionGlyph(value?: string) {
  if (value === "Like") return "👍";
  if (value === "Heart") return "❤️";
  if (value === "Applause") return "👏";
  if (value === "Laugh") return "😂";
  if (value === "Surprised") return "😮";
  return "✨";
}
