import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  CameraOffRegular,
  CameraRegular,
  CheckmarkRegular,
  ChevronDownRegular,
  DismissRegular,
  ErrorCircleRegular,
  ImageAddRegular,
  MicRegular,
  PersonRegular,
  SparkleRegular,
  Speaker2Regular,
  SpinnerIosRegular,
  VideoOffRegular,
} from "@fluentui/react-icons";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { AppBrandMark } from "../../components/AppBrandMark";
import { saveMeetingMediaPreferences, type MeetingMediaPreferences } from "./meeting-preferences";
import { MeetingVideoTile } from "./MeetingVideoTile";
import { useLocale } from "../../i18n/LocaleProvider";
import type { MessageId } from "../../i18n/messages";

export type MeetingBackgroundOption = { id: string; name: string; thumbnailUrl: string };
export type MeetingPrejoinParticipant = { id: string; name: string };
export type MeetingCameraEffects = {
  autoFraming: boolean;
  adjustBrightness: boolean;
  softFocus: boolean;
  softFocusStrength: number;
};
type MeetingCameraOption = { id: string; name: string; isDefault: boolean };
type SelectableDevice = { deviceId: string; label: string; isDefault?: boolean };
type MeetingAudioDeviceOption = { id: string; name: string; kind: "audioinput" | "audiooutput"; isDefault: boolean };
export type MeetingJoinOptions = {
  cameraOn: boolean;
  microphoneOn: boolean;
  audioMode: "computer" | "none";
  cameraEffects: MeetingCameraEffects;
  cameraId?: string;
  cameraLabel?: string;
  microphoneId?: string;
  microphoneLabel?: string;
  speakerId?: string;
  speakerLabel?: string;
  backgroundChoice: string;
  backgroundImagePath?: string;
};

type DeviceList = {
  cameras: SelectableDevice[];
  microphones: SelectableDevice[];
  speakers: SelectableDevice[];
};

type DeviceState = "off" | "requesting" | "ready" | "denied" | "unavailable";

export function PrejoinScreen({
  title,
  onJoin,
  joining,
  preparingMeeting,
  joinIssue,
  backgrounds,
  backgroundsLoading,
  backgroundsUnavailable,
  accountId,
  initialMediaPreferences,
  participants,
  participantPhotos,
  onCancel,
}: {
  title: string;
  onJoin: (media: MeetingJoinOptions) => void;
  joining: boolean;
  preparingMeeting: boolean;
  joinIssue: string;
  backgrounds: MeetingBackgroundOption[];
  backgroundsLoading: boolean;
  backgroundsUnavailable: boolean;
  accountId?: string;
  initialMediaPreferences: MeetingMediaPreferences;
  participants: MeetingPrejoinParticipant[];
  participantPhotos: Record<string, string>;
  onCancel: () => void;
}) {
  const { t } = useLocale();
  const copyRef = useRef(t);
  copyRef.current = t;
  const previewIdRef = useRef<number | null>(null);
  const [cameraOn, setCameraOn] = useState(initialMediaPreferences.cameraOn);
  const [micOn, setMicOn] = useState(initialMediaPreferences.microphoneOn);
  const [audioMode, setAudioMode] = useState<"computer" | "none">("computer");
  const [cameraEffects, setCameraEffects] = useState<MeetingCameraEffects>({ autoFraming: false, adjustBrightness: false, softFocus: false, softFocusStrength: 50 });
  const [captureAttempt, setCaptureAttempt] = useState(0);
  const [cameraReady, setCameraReady] = useState(false);
  const [cameraState, setCameraState] = useState<DeviceState>("off");
  const [devices, setDevices] = useState<DeviceList>({ cameras: [], microphones: [], speakers: [] });
  const [cameraId, setCameraId] = useState("");
  const [microphoneId, setMicrophoneId] = useState("");
  const [speakerId, setSpeakerId] = useState("");
  const [deviceIssue, setDeviceIssue] = useState("");
  const [testingAudio, setTestingAudio] = useState(false);
  const [microphoneTestLevel, setMicrophoneTestLevel] = useState(0);
  const [backgroundChoice, setBackgroundChoice] = useState("none");
  const [backgroundImagePath, setBackgroundImagePath] = useState("");
  const [backgroundPopoverOpen, setBackgroundPopoverOpen] = useState(false);
  const [backgroundDrawerOpen, setBackgroundDrawerOpen] = useState(false);
  const [backgroundApplying, setBackgroundApplying] = useState(false);
  const [backgroundPopoverPosition, setBackgroundPopoverPosition] = useState({ left: 16, top: 16 });
  const backgroundTriggerRef = useRef<HTMLButtonElement>(null);
  const backgroundPopoverRef = useRef<HTMLElement>(null);
  const backgroundRequestRef = useRef(0);
  const audioTestFrameRef = useRef<number | null>(null);
  const audioTestTimerRef = useRef<number | null>(null);
  const audioTestStreamRef = useRef<MediaStream | null>(null);
  const audioTestContextRef = useRef<AudioContext | null>(null);
  const cameraEffectsRef = useRef(cameraEffects);
  const confirmedCameraEffectsRef = useRef(cameraEffects);
  const cameraEffectsQueueRef = useRef<Promise<void>>(Promise.resolve());

  function toggleCamera() {
    const nextCameraOn = !cameraOn;
    setCameraOn(nextCameraOn);
    void saveMeetingMediaPreferences(accountId, { cameraOn: nextCameraOn, microphoneOn: micOn }).catch(() => {});
  }

  function toggleMicrophone() {
    const nextMicrophoneOn = !micOn;
    setMicOn(nextMicrophoneOn);
    void saveMeetingMediaPreferences(accountId, { cameraOn, microphoneOn: nextMicrophoneOn }).catch(() => {});
  }

  const refreshDevices = useCallback(async () => {
    const cameraRequest = invoke<MeetingCameraOption[]>("list_meeting_cameras").catch(() => []);
    const audioRequest = invoke<MeetingAudioDeviceOption[]>("list_meeting_audio_devices").catch(() => []);
    try {
      const [availableCameras, availableAudio] = await Promise.all([cameraRequest, audioRequest]);
      const next: DeviceList = {
        cameras: availableCameras.map((device) => ({ deviceId: device.id, label: device.name, isDefault: device.isDefault })),
        microphones: availableAudio.filter((device) => device.kind === "audioinput").map((device) => ({ deviceId: device.id, label: device.name, isDefault: device.isDefault })),
        speakers: availableAudio.filter((device) => device.kind === "audiooutput").map((device) => ({ deviceId: device.id, label: device.name, isDefault: device.isDefault })),
      };
      setDevices(next);
      setCameraId((current) => current && next.cameras.some((device) => device.deviceId === current) ? current : "");
      setMicrophoneId((current) => current && next.microphones.some((device) => device.deviceId === current) ? current : "");
      setSpeakerId((current) => current && next.speakers.some((device) => device.deviceId === current) ? current : "");
    } catch {
      // Device enumeration is optional; the native Teams client can still handle the call.
    }
  }, []);

  useEffect(() => {
    const mediaDevices = navigator.mediaDevices;
    if (!mediaDevices?.addEventListener) return;
    const onDeviceChange = () => { void refreshDevices(); };
    mediaDevices.addEventListener("devicechange", onDeviceChange);
    return () => mediaDevices.removeEventListener("devicechange", onDeviceChange);
  }, [refreshDevices]);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    const pending = listen<{ type: string; message?: string }>("meeting-preview-update", (event) => {
      if (!active) return;
      if (event.payload.type === "background-unavailable") {
        setDeviceIssue(copyRef.current("meeting.backgroundEffectUnavailable"));
        return;
      }
      if (event.payload.type !== "error") return;
      const currentCopy = copyRef.current;
      const message = mediaErrorMessage(event.payload.message ?? "", currentCopy("meeting.camera"), currentCopy);
      setCameraReady(false);
      setCameraState(message === currentCopy("meeting.cameraPermission") ? "denied" : "unavailable");
      setDeviceIssue(message);
    });
    void pending.then((dispose) => {
      if (active) unlisten = dispose;
      else dispose();
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let active = true;
    setCameraReady(false);
    if (!cameraOn) {
      setCameraState("off");
      // Device selection is useful while the camera is off. When it is on,
      // defer enumeration until capture has opened so AVFoundation doesn't
      // enumerate the camera immediately before starting its stream.
      void refreshDevices();
      return () => { active = false; };
    }

    setCameraState("requesting");
    setDeviceIssue("");
    void invoke<number>("start_meeting_preview", { cameraId: cameraId || null })
      .then((previewId) => {
        if (!active) {
          void invoke("stop_meeting_preview", { previewId }).catch(() => {});
          return;
        }
        previewIdRef.current = previewId;
        setCameraReady(true);
        setCameraState("ready");
        void refreshDevices();
      })
      .catch((error: unknown) => {
        if (!active) return;
        setCameraReady(false);
        const currentCopy = copyRef.current;
        const message = mediaErrorMessage(error, currentCopy("meeting.camera"), currentCopy);
        setCameraState(message === currentCopy("meeting.cameraPermission") ? "denied" : "unavailable");
        setDeviceIssue(message);
        void refreshDevices();
      });

    return () => {
      active = false;
      const previewId = previewIdRef.current;
      previewIdRef.current = null;
      if (previewId !== null) void invoke("stop_meeting_preview", { previewId }).catch(() => {});
    };
  }, [cameraId, cameraOn, captureAttempt, refreshDevices]);

  // The microphone is opened once by the native call engine on join. Opening a
  // second WebView getUserMedia stream here caused repeated permission prompts
  // and captured the device without contributing to the preview.

  useEffect(() => {
    if (!backgroundPopoverOpen) return;
    const updatePosition = () => {
      const anchor = backgroundTriggerRef.current?.getBoundingClientRect();
      if (!anchor) return;
      const width = Math.min(360, window.innerWidth - 32);
      const left = Math.max(16, Math.min(anchor.left, window.innerWidth - width - 16));
      const height = backgroundPopoverRef.current?.getBoundingClientRect().height ?? 360;
      const below = window.innerHeight - anchor.bottom - 8;
      const above = anchor.top - 8;
      const top = below >= height || below >= above
        ? anchor.bottom + 8
        : anchor.top - height - 8;
      const clampedTop = Math.max(16, Math.min(top, window.innerHeight - height - 16));
      setBackgroundPopoverPosition({ left, top: clampedTop });
    };
    updatePosition();
    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", updatePosition, true);
    return () => {
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", updatePosition, true);
    };
  }, [backgroundPopoverOpen, backgrounds.length, backgroundsLoading]);

  useEffect(() => {
    void invoke("set_meeting_preview_mask_warmup", {
      enabled: backgroundPopoverOpen || backgroundDrawerOpen,
    }).catch(() => {});
  }, [backgroundDrawerOpen, backgroundPopoverOpen]);

  useEffect(() => () => {
    void invoke("set_meeting_preview_mask_warmup", { enabled: false }).catch(() => {});
  }, []);

  useEffect(() => {
    if (!backgroundPopoverOpen && !backgroundDrawerOpen) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setBackgroundPopoverOpen(false);
      setBackgroundDrawerOpen(false);
      backgroundTriggerRef.current?.focus();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [backgroundDrawerOpen, backgroundPopoverOpen]);

  async function selectBackground(choice: string, imagePath = "") {
    const request = ++backgroundRequestRef.current;
    const previousChoice = backgroundChoice;
    const previousImagePath = backgroundImagePath;
    setBackgroundChoice(choice);
    setBackgroundImagePath(imagePath);
    setBackgroundApplying(true);
    setDeviceIssue("");
    try {
      await invoke("set_meeting_preview_background", {
        backgroundChoice: choice,
        backgroundImagePath: choice === "custom" ? imagePath : null,
      });
    } catch {
      if (request === backgroundRequestRef.current) {
        setBackgroundChoice(previousChoice);
        setBackgroundImagePath(previousImagePath);
        setDeviceIssue(t("meeting.backgroundJoinFailed"));
      }
    } finally {
      if (request === backgroundRequestRef.current) setBackgroundApplying(false);
    }
  }

  async function updateCameraEffects(patch: Partial<MeetingCameraEffects>) {
    const previous = cameraEffectsRef.current;
    const next = { ...previous, ...patch };
    cameraEffectsRef.current = next;
    setCameraEffects(next);
    setDeviceIssue("");
    // Inputs such as the strength slider can produce several updates before
    // Tauri replies. Preserve user order so an older value cannot win later.
    const update = cameraEffectsQueueRef.current
      .catch(() => {})
      .then(async () => {
        await invoke("set_meeting_preview_effects", { cameraEffects: next });
        confirmedCameraEffectsRef.current = next;
      });
    cameraEffectsQueueRef.current = update.then(() => {}, () => {});
    try {
      await update;
    } catch {
      if (cameraEffectsRef.current === next) {
        const confirmed = confirmedCameraEffectsRef.current;
        cameraEffectsRef.current = confirmed;
        setCameraEffects(confirmed);
        setDeviceIssue(t("meeting.cameraEffectsUnavailable"));
      }
    }
  }

  useEffect(() => () => {
    const previewId = previewIdRef.current;
    if (previewId !== null) void invoke("stop_meeting_preview", { previewId }).catch(() => {});
  }, []);

  useEffect(() => () => {
    if (audioTestFrameRef.current !== null) cancelAnimationFrame(audioTestFrameRef.current);
    if (audioTestTimerRef.current !== null) window.clearTimeout(audioTestTimerRef.current);
    audioTestStreamRef.current?.getTracks().forEach((track) => track.stop());
    void audioTestContextRef.current?.close().catch(() => {});
  }, []);

  async function testAudio() {
    if (testingAudio) return;
    if (typeof AudioContext === "undefined") {
      setDeviceIssue(t("meeting.speakerTestUnavailable"));
      return;
    }
    setTestingAudio(true);
    setDeviceIssue("");
    let context: AudioContext | undefined;
    let stream: MediaStream | undefined;
    try {
      if (!navigator.mediaDevices?.getUserMedia) throw new Error(t("meeting.speakerTestUnavailable"));
      stream = await navigator.mediaDevices.getUserMedia({
        audio: microphoneId ? { deviceId: { exact: microphoneId } } : true,
      });
      audioTestStreamRef.current = stream;
      context = new AudioContext();
      audioTestContextRef.current = context;
      const sinkContext = context as AudioContext & { setSinkId?: (sinkId: string) => Promise<void> };
      if (speakerId && sinkContext.setSinkId) await sinkContext.setSinkId(speakerId);
      await context.resume();
      const source = context.createMediaStreamSource(stream);
      const analyser = context.createAnalyser();
      analyser.fftSize = 256;
      source.connect(analyser);
      const samples = new Uint8Array(analyser.fftSize);
      const startedAt = performance.now();
      const readMicrophone = () => {
        if (!context || performance.now() - startedAt > 4000) return;
        analyser.getByteTimeDomainData(samples);
        let sum = 0;
        for (const sample of samples) {
          const normalized = (sample - 128) / 128;
          sum += normalized * normalized;
        }
        setMicrophoneTestLevel(Math.min(1, Math.sqrt(sum / samples.length) * 4));
        audioTestFrameRef.current = window.requestAnimationFrame(readMicrophone);
      };
      readMicrophone();
      const oscillator = context.createOscillator();
      const gain = context.createGain();
      oscillator.type = "sine";
      oscillator.frequency.value = 440;
      gain.gain.setValueAtTime(0.06, context.currentTime);
      gain.gain.exponentialRampToValueAtTime(0.001, context.currentTime + 0.35);
      oscillator.connect(gain);
      gain.connect(context.destination);
      oscillator.start();
      oscillator.stop(context.currentTime + 0.36);
      audioTestTimerRef.current = window.setTimeout(() => {
        if (audioTestFrameRef.current !== null) cancelAnimationFrame(audioTestFrameRef.current);
        audioTestFrameRef.current = null;
        stream?.getTracks().forEach((track) => track.stop());
        audioTestStreamRef.current = null;
        void context?.close().catch(() => {});
        audioTestContextRef.current = null;
        setMicrophoneTestLevel(0);
        setTestingAudio(false);
      }, 4000);
      return;
    } catch (error) {
      setDeviceIssue(error instanceof DOMException && (error.name === "NotAllowedError" || error.name === "SecurityError")
        ? t("meeting.microphonePermission")
        : error instanceof Error && error.message === t("meeting.speakerTestUnavailable")
          ? t("meeting.speakerTestUnavailable")
          : t("meeting.speakerTestFailed"));
      if (audioTestFrameRef.current !== null) cancelAnimationFrame(audioTestFrameRef.current);
      audioTestFrameRef.current = null;
      stream?.getTracks().forEach((track) => track.stop());
      audioTestStreamRef.current = null;
      await context?.close().catch(() => {});
      audioTestContextRef.current = null;
    }
    setMicrophoneTestLevel(0);
    setTestingAudio(false);
  }

  async function chooseCustomBackground() {
    try {
      const selected = await openFileDialog({
        multiple: false,
        directory: false,
        filters: [{ name: t("meeting.backgroundImageFiles"), extensions: ["png", "jpg", "jpeg"] }],
      });
      if (typeof selected === "string" && selected.length > 0) {
        await selectBackground("custom", selected);
      }
    } catch {
      setDeviceIssue(t("meeting.backgroundUploadFailed"));
    }
  }

  function beginJoin() {
    onJoin({
      cameraOn,
      microphoneOn: audioMode === "computer" && micOn,
      audioMode,
      cameraEffects,
      cameraId: cameraId || undefined,
      cameraLabel: devices.cameras.find((device) => device.deviceId === cameraId)?.label || undefined,
      microphoneId: microphoneId || undefined,
      microphoneLabel: devices.microphones.find((device) => device.deviceId === microphoneId)?.label || undefined,
      speakerId: speakerId || undefined,
      speakerLabel: devices.speakers.find((device) => device.deviceId === speakerId)?.label || undefined,
      backgroundChoice,
      backgroundImagePath: backgroundChoice === "custom" ? backgroundImagePath : undefined,
    });
  }

  return (
    <main className="relative grid h-dvh min-h-[620px] grid-rows-[minmax(48px,12dvh)_auto_minmax(24px,4dvh)_auto_minmax(12px,2dvh)_minmax(0,1fr)_auto_minmax(48px,10dvh)] overflow-x-hidden overflow-y-auto bg-surface-1 text-app-text motion-safe:animate-[meeting-enter_180ms_ease-out_both] max-[900px]:grid-rows-[minmax(44px,8dvh)_auto_minmax(18px,3dvh)_auto_minmax(12px,2dvh)_auto_auto_minmax(42px,8dvh)]" aria-label={t("meeting.regionLabel")}>
      <div aria-hidden="true" />
      <header className="flex items-center justify-center">
        <AppBrandMark className="size-12 drop-shadow-lg" />
      </header>
      <div aria-hidden="true" />
      <section className="relative flex flex-col items-center justify-center gap-2.5 px-6 text-center max-[900px]:px-4">
        <h1 className="m-0 text-xl font-medium leading-6 text-app-text">{t("meeting.prejoinHeading")}</h1>
        <input readOnly type="text" aria-label={t("meeting.meetingName")} title={title || t("meeting.instantTitle")} value={title || t("meeting.instantTitle")} className="h-10 w-[min(360px,80vw)] rounded-md border border-camera-preview-border border-b-2 border-b-transparent bg-surface-2 px-4 text-base font-normal text-app-text transition-colors focus-visible:border-transparent focus-visible:border-b-brand-bright focus-visible:outline-none" />
        {participants.length > 0 && <div role="group" className="absolute right-[6.5%] top-1/2 flex -translate-y-1/2 items-center -space-x-2 max-[900px]:static max-[900px]:mt-3 max-[900px]:translate-y-0" aria-label={t("meeting.presentParticipants")}>
          {participants.slice(0, 7).map((person, index) => <span key={person.id} role="img" aria-label={person.name} title={person.name} className={`grid size-7 shrink-0 place-items-center overflow-hidden rounded-full border-2 border-surface-1 text-[10px] font-semibold text-app-text ${participantAvatarTone(index)}`}>
            {participantPhotos[person.id] ? <img src={participantPhotos[person.id]} alt="" className="size-full object-cover" /> : <span>{participantInitials(person.name)}</span>}
          </span>)}
          {participants.length > 7 && <span role="img" aria-label={t("meeting.participantsOverflow", { count: participants.length - 7 })} title={t("meeting.participantsOverflow", { count: participants.length - 7 })} className="grid size-7 shrink-0 place-items-center rounded-full border-2 border-surface-1 bg-surface-3 text-[10px] font-semibold">+{participants.length - 7}</span>}
        </div>}
      </section>
      <div aria-hidden="true" />

      <div className="mx-auto grid min-h-0 w-[87%] max-w-[1240px] grid-cols-[minmax(0,1.06fr)_minmax(0,0.94fr)] items-stretch gap-4 max-[900px]:w-[calc(100%-32px)] max-[900px]:grid-cols-1 max-[900px]:gap-4">
        <section className="flex min-w-0 flex-col" aria-label={t("meeting.previewLabel")}>
          <div className="overflow-hidden rounded-md border border-camera-preview-border bg-surface-1">
            <div className="relative grid aspect-video place-items-center overflow-hidden bg-surface-2">
              {cameraOn && cameraState !== "denied" && cameraState !== "unavailable" && <div className="absolute inset-0"><MeetingVideoTile frameKey="local-preview" label={t("meeting.previewLabel")} /></div>}
              {cameraOn && !cameraReady && cameraState === "requesting" && <span role="status" className="absolute left-1/2 top-3 z-20 inline-flex -translate-x-1/2 items-center gap-2 rounded-md border border-camera-preview-border bg-surface-1 px-3 py-2 text-xs text-app-text"><SpinnerIosRegular fontSize={15} className="animate-spin text-brand-bright" />{t("meeting.connectingCamera")}</span>}
              {!cameraOn && <div className="z-10 flex flex-col items-center gap-3 text-center text-muted"><VideoOffRegular fontSize={28} aria-hidden="true" /><p className="m-0 text-base font-normal leading-6">{t("meeting.cameraOffTitle")}</p></div>}
              {cameraOn && cameraState !== "requesting" && !cameraReady && <div className="z-10 flex max-w-[320px] flex-col items-center gap-2 px-6 text-center">
                <CameraOffRegular fontSize={24} className="text-muted" aria-hidden="true" />
                <div><h2 className="m-0 text-sm font-semibold text-app-text">{t("meeting.previewUnavailable")}</h2><p className="mb-0 mt-1 text-xs text-muted">{t("meeting.previewUnavailableBody")}</p>
                  {(cameraState === "denied" || cameraState === "unavailable") && <button type="button" onClick={() => { setCaptureAttempt((attempt) => attempt + 1); void refreshDevices(); }} className="mt-2 cursor-pointer text-xs text-brand-bright underline underline-offset-2">{t("meeting.retry")}</button>}
                </div>
              </div>}
            </div>
            <div className="flex min-h-11 items-center gap-3 border-t border-line px-3 py-1.5 max-[560px]:flex-wrap">
              <CameraDeviceControl
                cameraOn={cameraOn}
                cameraId={cameraId}
                devices={devices.cameras}
                defaultLabel={devices.cameras.find((device) => device.isDefault)?.label || t("meeting.systemDefault")}
                emptyLabel={t("meeting.noCamera")}
                cameraLabel={t("meeting.cameraLabel")}
                cameraOnLabel={t("meeting.cameraOn")}
                cameraOffLabel={t("meeting.cameraOff")}
                onSelect={setCameraId}
                onToggle={toggleCamera}
              />
              <span className="h-7 w-px shrink-0 bg-line" aria-hidden="true" />
              <button ref={backgroundTriggerRef} type="button" aria-haspopup="dialog" aria-expanded={backgroundPopoverOpen} onClick={() => setBackgroundPopoverOpen(true)} className="inline-flex h-9 min-w-0 cursor-pointer items-center gap-2 rounded-sm px-2 text-left text-sm font-medium text-app-text transition-colors hover:bg-line-soft focus-visible:outline-2 focus-visible:outline-brand-bright">
                {backgroundApplying ? <SpinnerIosRegular fontSize={16} className="shrink-0 animate-spin text-brand-bright" /> : <SparkleRegular fontSize={16} className="shrink-0 text-muted" />}
                <span className="truncate">{t("meeting.effectsAndAvatars")}</span>
              </button>
              {backgroundChoice !== "none" && <span className="ml-auto max-w-[32%] truncate text-[11px] text-muted" title={backgroundChoice === "blur" ? t("meeting.backgroundSelectedBlur") : backgroundChoice === "custom" ? t("meeting.backgroundCustom") : backgrounds.find((item) => item.id === backgroundChoice)?.name}>{backgroundChoice === "blur" ? t("meeting.backgroundSelectedBlur") : backgroundChoice === "custom" ? t("meeting.backgroundCustom") : backgrounds.find((item) => item.id === backgroundChoice)?.name}</span>}
            </div>
          </div>
        </section>

        <aside className="flex min-h-0 min-w-0 flex-col" aria-label={t("meeting.audioModes")}>
          <div role="radiogroup" aria-label={t("meeting.audioModes")} className="grid content-start gap-2 overflow-y-auto">
            <AudioModeOption label={t("meeting.computerAudio")} checked={audioMode === "computer"} disabled={false} onSelect={() => setAudioMode("computer")}>
              <div className="grid gap-0 border-t border-line bg-surface-1 px-3 py-2">
                <div className="flex min-h-10 items-center gap-4">
                  <MicRegular fontSize={20} className="shrink-0 text-muted" aria-hidden="true" />
                  <InlineDeviceSelect label={t("meeting.microphoneLabel")} value={microphoneId} devices={devices.microphones} emptyLabel={t("meeting.noMicrophone")} defaultLabel={devices.microphones.find((device) => device.isDefault)?.label || t("meeting.systemDefault")} onChange={setMicrophoneId} />
                  <ToggleSwitch label={t("meeting.microphone")} enabled={micOn} onClick={toggleMicrophone} />
                </div>
                <div className="flex min-h-10 items-center gap-4">
                  <Speaker2Regular fontSize={20} className="shrink-0 text-muted" aria-hidden="true" />
                  <InlineDeviceSelect label={t("meeting.speakerLabel")} value={speakerId} devices={devices.speakers} emptyLabel={t("meeting.noSpeaker")} defaultLabel={devices.speakers.find((device) => device.isDefault)?.label || t("meeting.systemDefault")} onChange={setSpeakerId} />
                </div>
                <div className="flex items-center justify-end gap-3 pt-1">
                  {testingAudio && <span className="h-1 w-16 overflow-hidden rounded-full bg-line-soft" role="meter" aria-label={t("meeting.microphoneTestLevel")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(microphoneTestLevel * 100)}><span className="block h-full rounded-full bg-brand-bright transition-[width] duration-75" style={{ width: `${Math.round(microphoneTestLevel * 100)}%` }} /></span>}
                  <button type="button" onClick={() => void testAudio()} disabled={testingAudio} className="inline-flex min-h-8 cursor-pointer items-center gap-2 rounded-sm px-1 text-xs text-brand-bright underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-50">
                    {testingAudio && <SpinnerIosRegular fontSize={13} className="animate-spin" />}{testingAudio ? t("meeting.testingAudio") : t("meeting.testAudio")}
                  </button>
                </div>
              </div>
            </AudioModeOption>
            <AudioModeOption label={t("meeting.phoneAudio")} checked={false} disabled onSelect={() => {}} />
            <AudioModeOption label={t("meeting.roomAudio")} checked={false} disabled onSelect={() => {}} />
            <AudioModeOption label={t("meeting.noAudio")} checked={audioMode === "none"} disabled={false} onSelect={() => setAudioMode("none")} />
          </div>

          {(deviceIssue || joinIssue) && <div className="mt-3 flex items-start gap-2 rounded-md border border-danger-border bg-danger-subtle px-3 py-2 text-xs leading-4 text-danger" role="alert"><ErrorCircleRegular fontSize={15} className="mt-0.5 shrink-0" /><span>{joinIssue || deviceIssue}</span></div>}
        </aside>
      </div>
      <div className="mx-auto flex w-[87%] max-w-[1240px] shrink-0 items-center justify-end gap-2 max-[900px]:w-[calc(100%-32px)]">
        <button type="button" className="inline-flex h-9 shrink-0 cursor-pointer items-center justify-center rounded-md border border-camera-preview-border bg-transparent px-4 text-sm font-medium text-app-text transition-colors hover:bg-line-soft focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={onCancel}>{t("meeting.cancel")}</button>
        <button type="button" className="inline-flex h-9 min-w-[136px] shrink-0 cursor-pointer items-center justify-center gap-2 rounded-md border border-brand bg-brand px-4 text-sm font-semibold text-text-on-accent transition-colors hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-65" onClick={beginJoin} disabled={joining || preparingMeeting || backgroundApplying}>
          {(joining || preparingMeeting) && <SpinnerIosRegular fontSize={15} className="animate-spin" />}{joining ? t("meeting.openingTeams") : preparingMeeting ? t("meeting.quickMeetingPreparing") : t("meeting.join")}
        </button>
      </div>
      <div className="flex shrink-0 items-center justify-center px-5 pb-3 pt-3 text-center text-xs text-brand-bright underline underline-offset-2"><a href={t("meeting.helpUrl")} target="_blank" rel="noreferrer" className="cursor-pointer focus-visible:outline-2 focus-visible:outline-brand-bright">{t("meeting.helpLink")}</a></div>
      {backgroundPopoverOpen && createPortal(
        <div className="fixed inset-0 z-[1000] bg-transparent" role="presentation" onMouseDown={(event) => {
          if (event.target === event.currentTarget) setBackgroundPopoverOpen(false);
        }}>
          <section ref={backgroundPopoverRef} role="dialog" aria-modal="true" aria-label={t("meeting.backgroundPickerTitle")} onMouseDown={(event) => event.stopPropagation()} style={backgroundPopoverPosition} className="fixed max-h-[calc(100dvh-32px)] w-[min(360px,calc(100vw-32px))] overflow-y-auto rounded-xl border border-camera-preview-border bg-surface-1 p-3 text-app-text shadow-2xl shadow-shadow-color motion-safe:animate-[quick-meeting-enter_150ms_ease-out_both]">
            <header className="mb-3 flex items-center justify-between gap-3">
              <h2 className="m-0 text-sm font-semibold">{t("meeting.backgroundPickerTitle")}</h2>
              {backgroundsLoading && <span role="status" className="inline-flex items-center gap-1.5 text-[10px] text-muted"><SpinnerIosRegular fontSize={12} className="animate-spin" />{t("meeting.backgroundLoading")}</span>}
            </header>
            <div className="grid grid-cols-3 gap-2">
              <button type="button" aria-pressed={backgroundChoice === "none"} onClick={() => { void selectBackground("none"); setBackgroundPopoverOpen(false); }} className={`flex cursor-pointer flex-col gap-1.5 rounded-lg border p-1.5 text-left text-[10px] transition-colors focus-visible:outline-2 focus-visible:outline-brand-bright ${backgroundChoice === "none" ? "border-brand-bright bg-brand-wash" : "border-camera-preview-border bg-surface-1 hover:bg-line-soft"}`}><span className="grid aspect-video w-full place-items-center rounded-md bg-line-soft text-muted"><PersonRegular fontSize={18} /></span>{t("meeting.backgroundNone")}</button>
              <button type="button" aria-pressed={backgroundChoice === "blur"} onClick={() => { void selectBackground("blur"); setBackgroundPopoverOpen(false); }} className={`flex cursor-pointer flex-col gap-1.5 rounded-lg border p-1.5 text-left text-[10px] transition-colors focus-visible:outline-2 focus-visible:outline-brand-bright ${backgroundChoice === "blur" ? "border-brand-bright bg-brand-wash" : "border-camera-preview-border bg-surface-1 hover:bg-line-soft"}`}><span className="grid aspect-video w-full place-items-center rounded-md bg-line-soft text-brand-bright"><SparkleRegular fontSize={18} /></span>{t("meeting.backgroundBlur")}</button>
              {backgrounds.slice(0, 4).map((background) => <button key={background.id} type="button" aria-label={background.name} aria-pressed={backgroundChoice === background.id} title={background.name} onClick={() => { void selectBackground(background.id); setBackgroundPopoverOpen(false); }} className={`relative flex cursor-pointer flex-col gap-1.5 overflow-hidden rounded-lg border p-1.5 text-left text-[10px] transition-colors focus-visible:outline-2 focus-visible:outline-brand-bright ${backgroundChoice === background.id ? "border-brand-bright bg-brand-wash" : "border-camera-preview-border bg-surface-1 hover:bg-line-soft"}`}><span className="relative aspect-video w-full overflow-hidden rounded-md bg-line-soft"><img src={background.thumbnailUrl} alt="" loading="lazy" className="size-full object-cover" />{backgroundChoice === background.id && <span className="absolute inset-0 grid place-items-center bg-overlay-soft"><CheckmarkRegular fontSize={18} className="rounded-full bg-brand p-0.5 text-text-on-accent" /></span>}</span><span className="block truncate">{background.name}</span></button>)}
              <button type="button" aria-pressed={backgroundChoice === "custom"} onClick={() => { setBackgroundPopoverOpen(false); void chooseCustomBackground(); }} className={`flex cursor-pointer flex-col gap-1.5 rounded-lg border p-1.5 text-left text-[10px] transition-colors focus-visible:outline-2 focus-visible:outline-brand-bright ${backgroundChoice === "custom" ? "border-brand-bright bg-brand-wash" : "border-camera-preview-border bg-surface-1 hover:bg-line-soft"}`}><span className="grid aspect-video w-full place-items-center rounded-md bg-line-soft text-muted"><ImageAddRegular fontSize={18} /></span>{t("meeting.backgroundUpload")}</button>
            </div>
            {backgroundsUnavailable && <p className="mb-0 mt-2 text-[10px] leading-4 text-muted">{t("meeting.backgroundUnavailable")}</p>}
            <button type="button" onClick={() => { setBackgroundPopoverOpen(false); setBackgroundDrawerOpen(true); }} className="mt-3 flex h-9 w-full cursor-pointer items-center justify-center rounded-lg border border-camera-preview-border bg-surface-1 text-xs font-medium text-brand-bright transition-colors hover:bg-line-soft focus-visible:outline-2 focus-visible:outline-brand-bright">{t("meeting.backgroundSeeMore")}</button>
          </section>
        </div>,
        document.body,
      )}
      {backgroundDrawerOpen && createPortal(
        <div className="fixed inset-0 z-[1001] bg-overlay-modal backdrop-blur-[2px]" role="presentation" onMouseDown={(event) => {
          if (event.target === event.currentTarget) setBackgroundDrawerOpen(false);
        }}>
          <section role="dialog" aria-modal="true" aria-labelledby="meeting-background-drawer-title" className="absolute inset-y-0 right-0 flex w-[min(440px,100vw)] flex-col border-l border-camera-preview-border bg-surface-1 text-app-text shadow-2xl shadow-shadow-color motion-safe:animate-[meeting-enter_180ms_ease-out_both]">
            <header className="flex shrink-0 items-start gap-3 border-b border-camera-preview-border bg-surface-1 px-5 py-4">
              <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-brand-wash text-brand-bright"><SparkleRegular fontSize={17} /></span>
              <div className="min-w-0 flex-1"><h2 id="meeting-background-drawer-title" className="m-0 text-sm font-semibold">{t("meeting.backgroundPickerTitle")}</h2><p className="mb-0 mt-1 text-[11px] leading-4 text-muted">{t("meeting.backgroundHint")}</p></div>
              <button type="button" aria-label={t("meeting.quickMeetingClose")} onClick={() => setBackgroundDrawerOpen(false)} className="grid size-8 cursor-pointer place-items-center rounded-lg text-muted transition-colors hover:bg-line-soft hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright"><DismissRegular fontSize={17} /></button>
            </header>
            <div className="min-h-0 flex-1 overflow-y-auto p-4">
              <div className="mb-4 grid grid-cols-2 gap-2">
                <button type="button" aria-pressed={backgroundChoice === "none"} onClick={() => { void selectBackground("none"); setBackgroundDrawerOpen(false); }} className={`inline-flex h-10 cursor-pointer items-center justify-center gap-2 rounded-lg border px-3 text-xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-brand-bright ${backgroundChoice === "none" ? "border-brand bg-brand-wash text-brand-bright" : "border-camera-preview-border bg-surface-1 hover:bg-line-soft"}`}><PersonRegular fontSize={15} />{t("meeting.backgroundNone")}</button>
                <button type="button" aria-pressed={backgroundChoice === "blur"} onClick={() => { void selectBackground("blur"); setBackgroundDrawerOpen(false); }} className={`inline-flex h-10 cursor-pointer items-center justify-center gap-2 rounded-lg border px-3 text-xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-brand-bright ${backgroundChoice === "blur" ? "border-brand bg-brand-wash text-brand-bright" : "border-camera-preview-border bg-surface-1 hover:bg-line-soft"}`}><SparkleRegular fontSize={15} />{t("meeting.backgroundBlur")}</button>
              </div>
              <section aria-labelledby="meeting-camera-adjustments-title" className="mb-5 rounded-lg border border-camera-preview-border bg-surface-1 p-3">
                <h3 id="meeting-camera-adjustments-title" className="mb-2 mt-0 text-xs font-semibold">{t("meeting.cameraAdjustmentsTitle")}</h3>
                <div className="divide-y divide-camera-preview-border">
                  <CameraEffectSwitch label={t("meeting.autoFraming")} enabled={cameraEffects.autoFraming} onChange={(enabled) => void updateCameraEffects({ autoFraming: enabled })} />
                  <CameraEffectSwitch label={t("meeting.adjustBrightness")} enabled={cameraEffects.adjustBrightness} onChange={(enabled) => void updateCameraEffects({ adjustBrightness: enabled })} />
                  <CameraEffectSwitch label={t("meeting.softFocus")} enabled={cameraEffects.softFocus} onChange={(enabled) => void updateCameraEffects({ softFocus: enabled })} />
                </div>
                {cameraEffects.softFocus && <label className="mt-3 flex items-center gap-3 text-[11px] text-muted">
                  <span className="shrink-0">{t("meeting.softFocusStrength")}</span>
                  <input type="range" min="0" max="100" value={cameraEffects.softFocusStrength} onChange={(event) => void updateCameraEffects({ softFocusStrength: Number(event.target.value) })} aria-label={t("meeting.softFocusStrength")} className="min-w-0 flex-1 cursor-pointer accent-brand-bright" />
                  <span className="w-8 text-right tabular-nums">{cameraEffects.softFocusStrength}%</span>
                </label>}
              </section>
              <h3 className="mb-2 mt-0 text-[11px] font-semibold uppercase tracking-wide text-muted">{t("meeting.backgroundImages")}</h3>
              {backgroundsLoading && backgrounds.length === 0 && <div role="status" className="flex items-center gap-2 rounded-lg border border-camera-preview-border bg-surface-1 p-3 text-xs text-muted"><SpinnerIosRegular fontSize={14} className="animate-spin" />{t("meeting.backgroundLoading")}</div>}
              {backgroundsUnavailable && <p className="rounded-lg border border-camera-preview-border bg-surface-1 p-3 text-xs leading-5 text-muted">{t("meeting.backgroundUnavailable")}</p>}
              <div className="grid grid-cols-2 gap-3">
                {backgrounds.map((background) => <button key={background.id} type="button" aria-label={background.name} aria-pressed={backgroundChoice === background.id} title={background.name} onClick={() => { void selectBackground(background.id); setBackgroundDrawerOpen(false); }} className={`relative cursor-pointer overflow-hidden rounded-lg border bg-surface-1 text-left transition-colors focus-visible:outline-2 focus-visible:outline-brand-bright ${backgroundChoice === background.id ? "border-2 border-brand-bright" : "border-camera-preview-border hover:border-muted-2"}`}><span className="relative block aspect-video overflow-hidden"><img src={background.thumbnailUrl} alt="" loading="lazy" className="size-full object-cover" />{backgroundChoice === background.id && <span className="absolute inset-0 grid place-items-center bg-overlay-soft"><CheckmarkRegular fontSize={20} className="rounded-full bg-brand p-0.5 text-text-on-accent" /></span>}</span><span className="block truncate px-2.5 py-2 text-[11px]">{background.name}</span></button>)}
              </div>
              <button type="button" onClick={() => void chooseCustomBackground()} className="mt-4 flex h-11 w-full cursor-pointer items-center justify-center gap-2 rounded-lg border border-dashed border-camera-preview-border bg-surface-1 px-3 text-xs font-medium text-app-text transition-colors hover:bg-line-soft focus-visible:outline-2 focus-visible:outline-brand-bright"><ImageAddRegular fontSize={16} />{t("meeting.backgroundUpload")}</button>
            </div>
            <footer className="shrink-0 border-t border-camera-preview-border bg-surface-1 p-4"><button type="button" onClick={() => setBackgroundDrawerOpen(false)} className="h-10 w-full cursor-pointer rounded-lg border border-camera-preview-border bg-surface-1 text-xs font-medium text-app-text transition-colors hover:bg-line-soft focus-visible:outline-2 focus-visible:outline-brand-bright">{t("meeting.cancel")}</button></footer>
          </section>
        </div>,
        document.body,
      )}
    </main>
  );
}

function CameraDeviceControl({ cameraOn, cameraId, devices, defaultLabel, emptyLabel, cameraLabel, cameraOnLabel, cameraOffLabel, onSelect, onToggle }: {
  cameraOn: boolean;
  cameraId: string;
  devices: SelectableDevice[];
  emptyLabel: string;
  defaultLabel: string;
  cameraLabel: string;
  cameraOnLabel: string;
  cameraOffLabel: string;
  onSelect: (value: string) => void;
  onToggle: () => void;
}) {
  return <div className="flex min-w-0 flex-1 items-center gap-2">
    <CameraRegular fontSize={20} className="shrink-0 text-app-text" aria-hidden="true" />
    <span className={`relative min-w-0 ${cameraOn ? "flex-1" : "w-6 shrink-0"}`}>
      <select aria-label={cameraLabel} value={cameraId} disabled={devices.length === 0} onChange={(event) => onSelect(event.target.value)} className={`h-8 w-full cursor-pointer appearance-none truncate bg-transparent pr-5 text-sm text-app-text outline-none focus-visible:border-b-2 focus-visible:border-b-brand-bright focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-60 ${cameraOn ? "" : "opacity-0"}`}>
        {devices.length === 0 ? <option value="">{emptyLabel}</option> : <><option value="">{deviceDisplayName(defaultLabel, cameraLabel)}</option>{devices.map((device, index) => <option key={device.deviceId || index} value={device.deviceId}>{deviceDisplayName(device.label, `${cameraLabel} ${index + 1}`)}</option>)}</>}
      </select><ChevronDownRegular fontSize={15} className="pointer-events-none absolute right-0 top-1/2 -translate-y-1/2 text-muted" aria-hidden="true" />
    </span>
    <ToggleSwitch label={cameraOn ? cameraOffLabel : cameraOnLabel} enabled={cameraOn} onClick={onToggle} />
  </div>;
}

function deviceDisplayName(label: string, fallback: string) {
  const normalized = label.trim().replace(/^(?:system\s+)?default(?:\s*[-:|–—]\s*|\s+)/i, "").trim();
  return normalized && !/^default$/i.test(normalized) ? normalized : fallback;
}

function InlineDeviceSelect({ label, value, devices, emptyLabel, defaultLabel, onChange }: {
  label: string;
  value: string;
  devices: SelectableDevice[];
  emptyLabel: string;
  defaultLabel: string;
  onChange: (value: string) => void;
}) {
  return <span className="relative min-w-0 flex-1">
    <select aria-label={label} value={value} disabled={devices.length === 0} onChange={(event) => onChange(event.target.value)} className="h-9 w-full cursor-pointer appearance-none truncate bg-transparent pr-6 text-sm text-app-text outline-none hover:text-brand-bright focus-visible:border-b-2 focus-visible:border-b-brand-bright focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-60">
      {devices.length === 0 ? <option value="">{emptyLabel}</option> : <><option value="">{deviceDisplayName(defaultLabel, emptyLabel)}</option>{devices.map((device, index) => <option key={device.deviceId || index} value={device.deviceId}>{deviceDisplayName(device.label, `${label} ${index + 1}`)}</option>)}</>}
    </select><ChevronDownRegular fontSize={14} className="pointer-events-none absolute right-1 top-1/2 -translate-y-1/2 text-muted" aria-hidden="true" />
  </span>;
}

function ToggleSwitch({ label, enabled, disabled = false, onClick }: { label: string; enabled: boolean; disabled?: boolean; onClick: () => void }) {
  return <button type="button" role="switch" aria-label={label} aria-checked={enabled} disabled={disabled} onClick={onClick} className={`relative inline-flex h-5 w-10 shrink-0 cursor-pointer items-center rounded-full border px-0.5 transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-50 ${enabled ? "border-brand bg-brand" : "border-camera-preview-border bg-device-toggle-background"}`}>
    <span className={`size-4 rounded-full transition-[transform,background-color] duration-150 motion-reduce:transition-none ${enabled ? "translate-x-4 bg-camera-disabled-background" : "translate-x-0 bg-muted"}`} />
  </button>;
}

function CameraEffectSwitch({ label, enabled, onChange }: { label: string; enabled: boolean; onChange: (enabled: boolean) => void }) {
  return <div className="flex min-h-9 items-center justify-between gap-3 py-1.5 text-xs text-app-text">
    <span>{label}</span>
    <ToggleSwitch label={label} enabled={enabled} onClick={() => onChange(!enabled)} />
  </div>;
}

function AudioModeOption({ label, checked, disabled, onSelect, children }: { label: string; checked: boolean; disabled: boolean; onSelect: () => void; children?: ReactNode }) {
  return <div className={`overflow-hidden rounded-md border bg-surface-1 transition-colors ${checked ? "border-brand" : "border-camera-preview-border hover:border-audio-option-hover-border-color"}`}>
    <label className={`flex ${checked ? "min-h-[52px] bg-surface-2" : "min-h-11"} ${disabled ? "cursor-not-allowed text-muted-2" : "cursor-pointer text-app-text hover:bg-line-soft"} items-center gap-3 px-4 py-2 text-sm`}>
      <input type="radio" name="meeting-audio-mode" checked={checked} disabled={disabled} onChange={onSelect} className="peer sr-only" />
      <span aria-hidden="true" className={`grid size-5 shrink-0 place-items-center rounded-full border ${checked ? "border-brand-bright" : "border-muted-2"} peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-brand-bright`}>
        {checked && <span className="size-2.5 rounded-full bg-brand-bright" />}
      </span>
      <span className={`font-semibold ${disabled ? "text-muted-2" : "text-app-text"}`}>{label}</span>
    </label>
    {checked && children}
  </div>;
}

type Translate = (id: MessageId, values?: Record<string, string | number | Date | boolean | null | undefined>) => string;

function mediaErrorMessage(error: unknown, device: string, t: Translate) {
  if (error instanceof DOMException) {
    if (error.name === "NotAllowedError" || error.name === "SecurityError") return device === t("meeting.camera") ? t("meeting.cameraPermission") : t("meeting.microphonePermission");
    if (error.name === "NotFoundError" || error.name === "DevicesNotFoundError") return t("meeting.noMatchingDevice");
    if (error.name === "NotReadableError" || error.name === "TrackStartError") return t("meeting.deviceInUse");
  }
  const details = typeof error === "string"
    ? error
    : typeof error === "object" && error !== null && "message" in error
      ? String((error as { message: unknown }).message)
      : "";
  if (/denied|permission|not authorized|not allowed|permiss|negad|acesso/i.test(details)) {
    return device === t("meeting.camera") ? t("meeting.cameraPermission") : t("meeting.microphonePermission");
  }
  if (/not found|no camera|no device|não encontrado|nenhuma câmera/i.test(details)) return t("meeting.noMatchingDevice");
  if (/in use|busy|ocupad/i.test(details)) return t("meeting.deviceInUse");
  if (device === t("meeting.camera") && details) return `${t("meeting.cameraStartFailed")} ${details}`;
  return details ? `${t("meeting.deviceUnavailable")} ${details}` : t("meeting.deviceUnavailable");
}

function participantInitials(name: string) {
  const initials = name.trim().split(/\s+/).slice(0, 2).map((part) => part[0] ?? "").join("").toLocaleUpperCase();
  return initials || "?";
}

function participantAvatarTone(index: number) {
  return ["bg-brand-wash", "bg-surface-3", "bg-brand/35", "bg-surface-2"][index % 4];
}
