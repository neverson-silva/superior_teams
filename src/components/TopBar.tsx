import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useState, type FormEvent, type MouseEvent, type PointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, ArrowRight, Bell, Building2, Check, ChevronLeft, ChevronRight, ExternalLink, Home, MessageSquareText, Maximize2, Minus, Square, UserRound, X } from "lucide-react";
import { useAuthStore } from "../stores/auth.store";
import { MessageSearch } from "../features/search/MessageSearch";
import { describePresence, toAvatarPresence } from "../features/chat/presence-display";
import { shouldShowAccountPresenceIndicator } from "../lib/account-identity";
import { useCurrentTeamsUserId } from "../features/chat/useCurrentTeamsUserId";
import { presenceKey, usePresenceStore } from "../stores/presence.store";
import { PresenceIndicator } from "./Avatar";
import { ProfilePhoto } from "./ProfilePhoto";

type DesktopPlatform = "macos" | "windows" | "linux";
type CurrentUserPresence = { availability: string; activity: string | null; outOfOffice?: boolean; statusMessage: string | null };
type PreferredAvailability = "available" | "busy" | "doNotDisturb" | "beRightBack" | "away" | "offline";
type PresenceDuration = "oneHour" | "fourHours" | "oneDay";
type StatusMessageDuration = "oneHour" | "fourHours" | "oneDay";
type ProfileMenuPage = "home" | "presence" | "notifications" | "work-location" | "status-message";

const presenceChoices: { value: PreferredAvailability; label: string; availability: string; activity: string }[] = [
  { value: "available", label: "Disponível", availability: "Available", activity: "Available" },
  { value: "busy", label: "Ocupado", availability: "Busy", activity: "Busy" },
  { value: "doNotDisturb", label: "Não perturbe", availability: "DoNotDisturb", activity: "DoNotDisturb" },
  { value: "beRightBack", label: "Volto logo", availability: "BeRightBack", activity: "BeRightBack" },
  { value: "away", label: "Ausente", availability: "Away", activity: "Away" },
  { value: "offline", label: "Aparecer offline", availability: "Offline", activity: "OffWork" },
];

function profileInitials(displayName: string | null | undefined) {
  const name = displayName?.trim();
  if (name) {
    const parts = name.split(/\s+/);
    return parts.length > 1
      ? `${parts[0][0]}${parts[parts.length - 1][0]}`.toLocaleUpperCase()
      : name.slice(0, 2).toLocaleUpperCase();
  }
  return "?";
}

function getDesktopPlatform(): DesktopPlatform {
  const userAgent = navigator.userAgent.toLowerCase();

  if (userAgent.includes("macintosh") || userAgent.includes("mac os x")) return "macos";
  if (userAgent.includes("windows")) return "windows";
  return "linux";
}

function getProfileMenuPosition(bounds: DOMRect | undefined, viewportWidth: number, viewportHeight: number, paired = false) {
  // Keep both popovers visible on narrow windows. When there is room, each
  // remains at the standard 316px width; otherwise they shrink equally and
  // stay side by side instead of being clamped over one another.
  const width = paired
    ? Math.min(316, Math.max(0, Math.floor((viewportWidth - 36) / 2)))
    : Math.min(316, Math.max(0, viewportWidth - 24));
  const left = bounds ? Math.max(12, Math.min(bounds.right - width, viewportWidth - width - 12)) : 12;
  const anchoredTop = bounds ? bounds.bottom + 8 : 12;
  return { top: Math.max(12, Math.min(anchoredTop, viewportHeight - 140)), left, width };
}

function getProfileSubmenuPosition(parentLeft: number, width: number, anchor: DOMRect | undefined, viewportHeight: number) {
  const left = Math.max(12, parentLeft - width - 8);
  const top = anchor?.top ?? 12;
  return { top: Math.max(12, Math.min(top, viewportHeight - 260)), left, width };
}

export function TopBar({
  authStatus,
  onOpenConversation,
}: {
  authStatus: "checking" | "authenticated" | "needs-attention" | "anonymous";
  onOpenConversation: (chatId: string) => void;
}) {
  const profile = useAuthStore((state) => state.currentUserProfile);
  const profileIssue = useAuthStore((state) => state.profileIssue);
  const profileCacheSafe = useAuthStore((state) => state.profileCacheSafe);
  const profileUserId = useCurrentTeamsUserId();
  const livePresence = usePresenceStore((state) => profileUserId ? state.byUserId[presenceKey(profileUserId)] : undefined);
  const applyPresenceUpdates = usePresenceStore((state) => state.applyUpdates);
  const restorePresenceIfUnchanged = usePresenceStore((state) => state.restoreIfUnchanged);
  const [presence, setPresence] = useState<CurrentUserPresence | null>(null);
  const [profileMenuOpen, setProfileMenuOpen] = useState(false);
  const [profileMenuMounted, setProfileMenuMounted] = useState(false);
  const [profileMenuPosition, setProfileMenuPosition] = useState({ top: 0, left: 0, width: 316 });
  const [profileSubmenuPosition, setProfileSubmenuPosition] = useState({ top: 0, left: 0, width: 316 });
  const [profileMenuPage, setProfileMenuPage] = useState<ProfileMenuPage>("home");
  const [workLocation, setWorkLocation] = useState<"office" | "remote" | null>(null);
  const [workLocationPending, setWorkLocationPending] = useState(false);
  const [presenceDuration, setPresenceDuration] = useState<PresenceDuration>("oneHour");
  const [presencePending, setPresencePending] = useState(false);
  const [presenceIssue, setPresenceIssue] = useState("");
  const [statusMessageDraft, setStatusMessageDraft] = useState("");
  const [statusMessageDuration, setStatusMessageDuration] = useState<StatusMessageDuration>("fourHours");
  const [statusMessageIssue, setStatusMessageIssue] = useState("");
  const [statusMessageSaved, setStatusMessageSaved] = useState(false);
  const platform = getDesktopPlatform();
  const appWindow = isTauri() ? getCurrentWindow() : null;
  const lastMaximizeToggleAt = useRef(0);
  const lastTitlebarPointerDownAt = useRef(0);
  const dragStart = useRef<{ x: number; y: number; pointerId: number } | null>(null);
  const profileMenuRef = useRef<HTMLDivElement>(null);
  const profileMenuPanelRef = useRef<HTMLElement>(null);
  const profileMenuSubmenuRef = useRef<HTMLElement>(null);
  const profileSubmenuReturnFocusRef = useRef<HTMLButtonElement | null>(null);
  const restoreSubmenuFocusRef = useRef(false);
  const profileTriggerRef = useRef<HTMLButtonElement>(null);

  const closeProfileMenu = (restoreFocus = false) => {
    setProfileMenuOpen(false);
    setProfileMenuMounted(false);
    setProfileMenuPage("home");
    if (restoreFocus) requestAnimationFrame(() => profileTriggerRef.current?.focus());
  };

  const openProfileMenu = () => {
    if (!useAuthStore.getState().currentUserProfile) {
      void useAuthStore.getState().loadCurrentUserProfile(true);
    }
    setProfileMenuPage("home");
    profileSubmenuReturnFocusRef.current = null;
    setPresenceIssue("");
    setProfileMenuPosition(getProfileMenuPosition(profileTriggerRef.current?.getBoundingClientRect(), window.innerWidth, window.innerHeight));
    setProfileMenuMounted(true);
    setProfileMenuOpen(true);
  };

  const openProfileSubmenu = (page: Exclude<ProfileMenuPage, "home">, event: MouseEvent<HTMLButtonElement>) => {
    profileSubmenuReturnFocusRef.current = event.currentTarget;
    const pairedMenu = getProfileMenuPosition(profileTriggerRef.current?.getBoundingClientRect(), window.innerWidth, window.innerHeight, true);
    setProfileMenuPosition(pairedMenu);
    setProfileSubmenuPosition(getProfileSubmenuPosition(
      pairedMenu.left,
      pairedMenu.width,
      event.currentTarget.getBoundingClientRect(),
      window.innerHeight,
    ));
    setProfileMenuPage(page);
  };

  const returnToProfileMenu = () => {
    restoreSubmenuFocusRef.current = true;
    setProfileMenuPosition(getProfileMenuPosition(profileTriggerRef.current?.getBoundingClientRect(), window.innerWidth, window.innerHeight));
    setProfileMenuPage("home");
    setPresenceIssue("");
  };

  useEffect(() => {
    if (!profileMenuOpen) return;
    const closeOutside = (event: globalThis.PointerEvent) => {
      if (event.target instanceof Node
        && !profileMenuRef.current?.contains(event.target)
        && !profileMenuPanelRef.current?.contains(event.target)
        && !profileMenuSubmenuRef.current?.contains(event.target)) closeProfileMenu();
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      if (profileMenuPage !== "home") returnToProfileMenu();
      else closeProfileMenu(true);
    };
    const reposition = () => {
      const paired = profileMenuPage !== "home";
      const position = getProfileMenuPosition(profileTriggerRef.current?.getBoundingClientRect(), window.innerWidth, window.innerHeight, paired);
      setProfileMenuPosition(position);
      if (paired) {
        setProfileSubmenuPosition(getProfileSubmenuPosition(
          position.left,
          position.width,
          profileSubmenuReturnFocusRef.current?.getBoundingClientRect(),
          window.innerHeight,
        ));
      }
    };
    document.addEventListener("pointerdown", closeOutside);
    document.addEventListener("keydown", closeOnEscape);
    window.addEventListener("resize", reposition);
    return () => {
      document.removeEventListener("pointerdown", closeOutside);
      document.removeEventListener("keydown", closeOnEscape);
      window.removeEventListener("resize", reposition);
    };
  }, [profileMenuOpen, profileMenuPage]);

  useEffect(() => {
    if (!profileMenuMounted) return;
    const frame = requestAnimationFrame(() => {
      if (profileMenuPage === "home" && restoreSubmenuFocusRef.current) {
        restoreSubmenuFocusRef.current = false;
        profileSubmenuReturnFocusRef.current?.focus();
        return;
      }
      const panel = profileMenuPage === "home" ? profileMenuPanelRef.current : profileMenuSubmenuRef.current;
      panel?.querySelector<HTMLElement>("button:not([disabled]), textarea:not([disabled]), select:not([disabled])")?.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [profileMenuMounted, profileMenuPage]);

  useEffect(() => {
    setPresence(null);
    if (authStatus !== "authenticated") return;
    let active = true;
    const requestedAt = Date.now();
    void invoke<CurrentUserPresence>("current_user_presence")
      .then((value) => {
        if (!active) return;
        setPresence(value);
        if (profileUserId) {
          applyPresenceUpdates([{
            userId: profileUserId,
            availability: value.availability,
            activity: value.activity,
            outOfOffice: value.outOfOffice,
            observedAt: requestedAt,
          }]);
        }
      })
      .catch(() => { if (active) setPresence(null); });
    return () => { active = false; };
  }, [applyPresenceUpdates, authStatus, profile?.id, profileUserId]);

  const minimizeWindow = () => appWindow?.minimize();
  const toggleWindowSize = () => {
    lastMaximizeToggleAt.current = Date.now();
    return appWindow?.toggleMaximize();
  };
  const closeWindow = () => appWindow?.close();
  const isInteractiveTarget = (target: EventTarget) =>
    target instanceof Element && Boolean(target.closest("button, input, label, a, textarea, select, [role='button'], [role='search'], [role='dialog']"));

  const handleTitlebarPointerDown = (event: PointerEvent<HTMLElement>) => {
    if (event.button !== 0 || isInteractiveTarget(event.target)) return;

    const now = Date.now();
    if (now - lastTitlebarPointerDownAt.current < 400) {
      lastTitlebarPointerDownAt.current = 0;
      dragStart.current = null;
      event.preventDefault();
      event.stopPropagation();
      toggleWindowSize();
      return;
    }

    lastTitlebarPointerDownAt.current = now;
    dragStart.current = { x: event.clientX, y: event.clientY, pointerId: event.pointerId };
  };

  const handleTitlebarPointerMove = (event: PointerEvent<HTMLElement>) => {
    const start = dragStart.current;
    if (!start || start.pointerId !== event.pointerId || !(event.buttons & 1)) return;
    if (Math.hypot(event.clientX - start.x, event.clientY - start.y) < 4) return;

    dragStart.current = null;
    lastTitlebarPointerDownAt.current = 0;
    void appWindow?.startDragging();
  };

  const handleTitlebarMouseDown = (event: MouseEvent<HTMLElement>) => {
    if (event.button !== 0 || event.detail < 2 || isInteractiveTarget(event.target)) return;
    if (Date.now() - lastMaximizeToggleAt.current < 300) return;

    event.preventDefault();
    event.stopPropagation();
    dragStart.current = null;
    lastTitlebarPointerDownAt.current = 0;
    toggleWindowSize();
  };

  const handleTitlebarDoubleClick = (event: MouseEvent<HTMLElement>) => {
    if (isInteractiveTarget(event.target) || Date.now() - lastMaximizeToggleAt.current < 300) return;
    toggleWindowSize();
  };

  const windowControls = platform === "macos" ? (
    <div className="group flex w-[76px] shrink-0 items-center gap-2 pl-[5px]" aria-label="Controles da janela">
      <button className="inline-flex h-4 w-4 shrink-0 cursor-pointer items-center justify-center rounded-full border-0 bg-mac-traffic-red p-0 text-window-controls-mac-color shadow-[inset_0_0_0_1px_var(--color-window-controls-mac-box-shadow)]" type="button" aria-label="Fechar janela" title="Fechar" onClick={closeWindow}><X className="opacity-0 transition-opacity duration-100 group-hover:opacity-100" size={9} strokeWidth={3} /></button>
      <button className="inline-flex h-4 w-4 shrink-0 cursor-pointer items-center justify-center rounded-full border-0 bg-mac-traffic-yellow p-0 text-window-controls-mac-color shadow-[inset_0_0_0_1px_var(--color-window-controls-mac-box-shadow)]" type="button" aria-label="Minimizar janela" title="Minimizar" onClick={minimizeWindow}><Minus className="opacity-0 transition-opacity duration-100 group-hover:opacity-100" size={9} strokeWidth={3} /></button>
      <button className="inline-flex h-4 w-4 shrink-0 cursor-pointer items-center justify-center rounded-full border-0 bg-mac-traffic-green p-0 text-window-controls-mac-color shadow-[inset_0_0_0_1px_var(--color-window-controls-mac-box-shadow)]" type="button" aria-label="Maximizar ou restaurar janela" title="Maximizar ou restaurar" onClick={toggleWindowSize}><Maximize2 className="opacity-0 transition-opacity duration-100 group-hover:opacity-100" size={9} strokeWidth={3} /></button>
    </div>
  ) : (
    <div className="-mr-[10px] ml-0 flex shrink-0 items-stretch gap-0.5 max-[900px]:[&>button]:w-10" aria-label="Controles da janela">
      <button className="inline-flex h-full w-[46px] shrink-0 cursor-pointer items-center justify-center rounded-none border-0 bg-transparent p-0 text-muted hover:bg-surface-2 hover:text-app-text" type="button" aria-label="Minimizar janela" title="Minimizar" onClick={minimizeWindow}><Minus size={16} /></button>
      <button className="inline-flex h-full w-[46px] shrink-0 cursor-pointer items-center justify-center rounded-none border-0 bg-transparent p-0 text-muted hover:bg-surface-2 hover:text-app-text" type="button" aria-label="Maximizar ou restaurar janela" title="Maximizar ou restaurar" onClick={toggleWindowSize}><Square size={13} /></button>
      <button className="inline-flex h-full w-[46px] shrink-0 cursor-pointer items-center justify-center rounded-none border-0 bg-transparent p-0 text-muted hover:bg-window-controls-desktop-background hover:text-text-on-accent" type="button" aria-label="Fechar janela" title="Fechar" onClick={closeWindow}><X size={16} /></button>
    </div>
  );
  const profileName = profile?.displayName || profile?.mail || profile?.userPrincipalName;
  const effectivePresence = livePresence ?? presence;
  const presenceDisplay = {
    label: describePresence(effectivePresence?.availability, effectivePresence?.activity, effectivePresence?.outOfOffice),
  };
  const accountPresence = toAvatarPresence(effectivePresence?.availability, effectivePresence?.activity, effectivePresence?.outOfOffice);
  const profileLabel = profileName
    ? `${profileName} · Presença: ${presenceDisplay.label}`
    : profileIssue && authStatus === "authenticated"
      ? `Identidade da conta indisponível · Presença: ${presenceDisplay.label}`
      : `Conta Microsoft · Presença: ${presenceDisplay.label}`;

  async function changePresence(
    choice: (typeof presenceChoices)[number],
    duration: PresenceDuration = presenceDuration,
  ) {
    if (!profileUserId || presencePending) return;
    const key = presenceKey(profileUserId);
    const previous = usePresenceStore.getState().byUserId[key];
    const requestedAt = Math.max(Date.now(), (previous?.observedAt ?? 0) + 1);
    const optimisticUpdate = {
      userId: profileUserId,
      availability: choice.availability,
      activity: choice.activity,
      outOfOffice: previous?.outOfOffice ?? presence?.outOfOffice,
      observedAt: requestedAt,
    };

    // Reflect the user's choice in every avatar/profile surface immediately;
    // the network write confirms it in the background.
    applyPresenceUpdates([optimisticUpdate]);
    setPresencePending(true);
    setPresenceIssue("");
    try {
      await invoke<void>("set_current_user_presence", {
        availability: choice.value,
        duration,
      });
      closeProfileMenu();
    } catch (error) {
      // Roll back only if no newer realtime/user update replaced this choice.
      restorePresenceIfUnchanged(profileUserId, requestedAt, previous);
      if (error && typeof error === "object" && "message" in error && typeof error.message === "string") {
        setPresenceIssue(error.message);
      } else {
        setPresenceIssue(typeof error === "string" ? error : "Não foi possível alterar o status.");
      }
    } finally {
      setPresencePending(false);
    }
  }

  async function saveStatusMessage(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!profileUserId || presencePending) return;
    const message = statusMessageDraft.trim();
    if (!message || Array.from(message).length > 280) return;
    setPresencePending(true);
    setStatusMessageIssue("");
    setStatusMessageSaved(false);
    try {
      await invoke<void>("set_current_user_status_message", {
        message,
        duration: statusMessageDuration,
      });
      setPresence((current) => ({
        availability: current?.availability ?? "PresenceUnknown",
        activity: current?.activity ?? null,
        statusMessage: message,
      }));
      setStatusMessageDraft("");
      setStatusMessageSaved(true);
    } catch (error) {
      if (error && typeof error === "object" && "message" in error && typeof error.message === "string") {
        setStatusMessageIssue(error.message);
      } else {
        setStatusMessageIssue(typeof error === "string" ? error : "Não foi possível atualizar a mensagem de status.");
      }
    } finally {
      setPresencePending(false);
    }
  }

  async function changeWorkLocation(location: "office" | "remote" | "clear") {
    if (authStatus !== "authenticated" || workLocationPending) return;
    setWorkLocationPending(true);
    setPresenceIssue("");
    try {
      await invoke<void>("set_current_user_work_location", { location });
      setWorkLocation(location === "clear" ? null : location);
      closeProfileMenu();
    } catch (error) {
      setPresenceIssue(error && typeof error === "object" && "message" in error && typeof error.message === "string"
        ? error.message
        : typeof error === "string" ? error : "O Teams não confirmou o local de trabalho.");
    } finally {
      setWorkLocationPending(false);
    }
  }

  async function openAccountPortal() {
    try {
      await invoke<void>("open_account_portal");
    } catch (error) {
      setPresenceIssue(error && typeof error === "object" && "message" in error && typeof error.message === "string"
        ? error.message
        : "Não foi possível abrir a conta Microsoft.");
    }
  }

  return (
    <header
      className="grid h-11 shrink-0 select-none grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-2 border-b border-line bg-chrome-panel/90 px-[10px] backdrop-blur-md max-[900px]:h-11 max-[900px]:gap-1 max-[900px]:px-2"
      onPointerDown={handleTitlebarPointerDown}
      onPointerMove={handleTitlebarPointerMove}
      onPointerUp={() => { dragStart.current = null; }}
      onPointerCancel={() => { dragStart.current = null; }}
      onMouseDown={handleTitlebarMouseDown}
      onDoubleClick={handleTitlebarDoubleClick}
    >
      <div className="flex h-full min-w-0 items-center justify-self-start">
        {platform === "macos" && windowControls}
      </div>
      <div className="flex min-w-0 items-center justify-self-center gap-2 max-[900px]:gap-1">
        <div className="flex shrink-0 items-center gap-px max-[680px]:hidden" aria-label="Navegação">
          <button className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label="Voltar"><ArrowLeft size={18} /></button>
          <button className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label="Avançar"><ArrowRight size={18} /></button>
        </div>
        <MessageSearch authStatus={authStatus} onOpenConversation={onOpenConversation} />
      </div>
      <div className="flex h-full min-w-0 items-center justify-self-end gap-1.5">
        <div ref={profileMenuRef} className="relative z-50 shrink-0">
          <button
            ref={profileTriggerRef}
            type="button"
            className="relative grid size-7 shrink-0 cursor-pointer place-items-center rounded-full border-0 bg-transparent p-0 text-[12px] font-semibold text-text-on-accent hover:cursor-pointer focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand"
            aria-label={`${profileLabel}. Abrir opções de status`}
            aria-haspopup="dialog"
            aria-expanded={profileMenuOpen}
            title={profileLabel}
            onClick={() => profileMenuOpen ? closeProfileMenu() : openProfileMenu()}
          >
            <span className="relative grid size-7 shrink-0 place-items-center rounded-full bg-top-profile-background">
              <span className="absolute inset-0 grid place-items-center overflow-hidden rounded-full">
                {profileUserId
                  ? <ProfilePhoto userId={profileUserId} displayName={profile?.displayName ?? null} currentUser />
                  : <span>{authStatus === "authenticated" && !profile && !profileIssue
                    ? "…"
                    : authStatus === "anonymous" || authStatus === "needs-attention" ? "?"
                      : profileInitials(profile?.displayName)}</span>}
              </span>
              {shouldShowAccountPresenceIndicator(profileUserId, authStatus, profileCacheSafe) && <PresenceIndicator presence={accountPresence} label={presenceDisplay.label} variant="avatar" placement="avatar" ringClassName="border-chrome-panel" />}
            </span>
          </button>
          {profileMenuMounted && createPortal(<>
            <section ref={profileMenuPanelRef} role="dialog" aria-label="Menu do perfil" aria-modal="false" style={{ top: profileMenuPosition.top, left: profileMenuPosition.left, width: profileMenuPosition.width }} className="animate-profile-menu-enter fixed z-[1000] max-h-[calc(100dvh-72px)] overflow-y-auto rounded-lg border border-line bg-chat-menu-background text-app-text shadow-lg motion-reduce:animate-none">
              <div className="flex h-9 items-center justify-between gap-3 px-3 pt-1">
                <span className="truncate text-[13px] font-semibold text-app-text">Conta Microsoft 365</span>
                <span className="shrink-0 text-[11px] text-muted">{authStatus === "authenticated" ? "Conectado" : "Desconectado"}</span>
              </div>
              <div className="flex min-w-0 items-center gap-3 px-3 py-2">
                <span className="relative grid size-11 shrink-0 place-items-center rounded-full bg-top-profile-background text-sm font-semibold text-text-on-accent">
                  <span className="absolute inset-0 grid place-items-center overflow-hidden rounded-full">
                    {profileUserId ? <ProfilePhoto userId={profileUserId} displayName={profile?.displayName ?? null} currentUser /> : profileInitials(profile?.displayName)}
                  </span>
                  {authStatus === "authenticated" && <PresenceIndicator presence={accountPresence} label={presenceDisplay.label} variant="avatar" placement="avatar" ringClassName="border-chat-menu-background" />}
                </span>
                <div className="min-w-0 flex-1">
                  <p className="truncate text-sm font-semibold leading-5">{profile?.displayName || "Conta Microsoft"}</p>
                  <div className="mt-0.5 flex min-w-0 items-center gap-2">
                    <p className="min-w-0 flex-1 truncate text-[11px] leading-4 text-muted">{profile?.mail || profile?.userPrincipalName || "Identidade não carregada"}</p>
                    <button type="button" className="inline-flex shrink-0 items-center gap-1 text-[11px] leading-4 text-muted transition-colors hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand" onClick={() => void openAccountPortal()}>Exibir conta <ExternalLink size={12} /></button>
                  </div>
                </div>
              </div>
              {profileUserId && <div className="grid gap-0 px-2 pb-2">
                <ProfileMenuRow icon={<PresenceIndicator presence={accountPresence} label={presenceDisplay.label} variant="compact" ringClassName="border-transparent" />} label={presenceDisplay.label} onClick={(event) => openProfileSubmenu("presence", event)} submenuExpanded={profileMenuPage === "presence"} trailing="chevron" />
                <ProfileMenuRow icon={<Bell size={16} />} label="Pausar notificações" onClick={(event) => openProfileSubmenu("notifications", event)} submenuExpanded={profileMenuPage === "notifications"} trailing="chevron" />
                <ProfileMenuRow icon={<Home size={16} />} label={workLocation === "office" ? "No escritório" : workLocation === "remote" ? "Trabalho remoto" : "Definir local de trabalho"} onClick={(event) => openProfileSubmenu("work-location", event)} submenuExpanded={profileMenuPage === "work-location"} trailing="chevron" />
                <ProfileMenuRow icon={<MessageSquareText size={16} />} label={presence?.statusMessage ? "Mensagem de status" : "Definir mensagem de status"} onClick={(event) => { setStatusMessageDraft(presence?.statusMessage ?? ""); openProfileSubmenu("status-message", event); }} submenuExpanded={profileMenuPage === "status-message"} trailing="chevron" />
              </div>}
              <div className="border-t border-line bg-surface-0/70 px-2 py-2">
                <button type="button" className="flex min-h-8 w-full items-center gap-2.5 rounded-md px-2 text-left text-xs font-medium transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-60" onClick={() => void useAuthStore.getState().startSignIn()} disabled={authStatus !== "authenticated"}>
                  <span className="grid size-5 shrink-0 place-items-center text-muted"><UserRound size={16} /></span>Conectar outra conta
                </button>
              </div>
            </section>
            {profileMenuPage !== "home" && <section id="profile-menu-submenu" ref={profileMenuSubmenuRef} role="group" aria-label={profileMenuPage === "presence" ? "Status" : profileMenuPage === "notifications" ? "Pausar notificações" : profileMenuPage === "work-location" ? "Local de trabalho" : "Mensagem de status"} style={{ top: profileSubmenuPosition.top, left: profileSubmenuPosition.left, width: profileSubmenuPosition.width }} className="animate-profile-submenu-enter fixed z-[1001] max-h-[calc(100dvh-24px)] overflow-y-auto rounded-lg border border-line bg-chat-menu-background text-app-text shadow-lg motion-reduce:animate-none">
              <div className="flex h-10 items-center gap-2 border-b border-line px-2.5">
                <button type="button" aria-label="Voltar ao perfil" className="grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand" onClick={returnToProfileMenu}><ChevronLeft size={16} /></button>
                <h2 className="min-w-0 flex-1 truncate text-[13px] font-semibold">{profileMenuPage === "presence" ? "Status" : profileMenuPage === "notifications" ? "Pausar notificações" : profileMenuPage === "work-location" ? "Local de trabalho" : "Mensagem de status"}</h2>
              </div>
              <div className="max-h-[calc(100dvh-112px)] overflow-y-auto px-3 py-2">
                {profileMenuPage === "presence" && <>
                  <p className="mb-1 px-2 text-[11px] text-muted">Alterar status</p>
                  <ul className="grid gap-0" aria-label="Escolher status">
                    {presenceChoices.map((choice) => {
                      const selected = effectivePresence?.availability.toLocaleLowerCase() === choice.availability.toLocaleLowerCase();
                      return <li key={choice.value}><button type="button" aria-pressed={selected} className={`flex min-h-8 w-full cursor-pointer items-center gap-2 rounded-md border-0 px-2 text-left text-xs leading-5 transition-colors focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-60 ${selected ? "bg-brand-wash text-app-text hover:bg-surface-2" : "bg-transparent hover:bg-surface-2"}`} disabled={presencePending || authStatus !== "authenticated"} onClick={() => void changePresence(choice)}><span className="grid size-5 shrink-0 place-items-center"><PresenceIndicator presence={toAvatarPresence(choice.availability, choice.activity)} label={choice.label} variant="compact" ringClassName="border-chat-menu-background" /></span><span className="min-w-0 flex-1 truncate text-xs">{choice.label}</span><span className="grid size-4 shrink-0 place-items-center">{selected && <Check size={14} className="text-brand-bright" />}</span></button></li>;
                    })}
                  </ul>
                  <div className="mt-2 border-t border-line pt-2">
                    <label className="flex min-h-8 items-center justify-between gap-2 text-[11px] text-muted" htmlFor="presence-duration"><span className="leading-4">Redefinir status após</span><select id="presence-duration" className="min-h-8 w-28 rounded-md border border-line bg-surface-0 px-2 text-xs text-app-text focus-visible:outline-2 focus-visible:outline-brand" value={presenceDuration} onChange={(event) => setPresenceDuration(event.target.value as PresenceDuration)} disabled={presencePending}><option value="oneHour">1 hora</option><option value="fourHours">4 horas</option><option value="oneDay">1 dia</option></select></label>
                  </div>
                </>}
                {profileMenuPage === "notifications" && <div className="grid gap-0"><p className="px-2 pb-1 text-[11px] leading-4 text-muted">O Teams pausa alertas quando seu status fica como Não perturbe.</p>{(["oneHour", "fourHours", "oneDay"] as const).map((duration) => <button key={duration} type="button" className="flex min-h-8 w-full cursor-pointer items-center justify-between rounded-md px-2 text-left text-xs transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-60" disabled={presencePending} onClick={() => void changePresence(presenceChoices.find((choice) => choice.value === "doNotDisturb")!, duration)}>{duration === "oneHour" ? "Por 1 hora" : duration === "fourHours" ? "Por 4 horas" : "Por 1 dia"}<ChevronRight size={14} className="text-muted" /></button>)}</div>}
                {profileMenuPage === "work-location" && <div className="grid gap-0"><p className="mb-1 px-2 text-xs leading-4 text-muted">Este local fica ativo até o fim do dia.</p><ProfileMenuRow icon={<Building2 size={15} />} label="No escritório" onClick={() => void changeWorkLocation("office")} disabled={workLocationPending} selected={workLocation === "office"} trailing="none" /><ProfileMenuRow icon={<Home size={15} />} label="Trabalho remoto" onClick={() => void changeWorkLocation("remote")} disabled={workLocationPending} selected={workLocation === "remote"} trailing="none" /><ProfileMenuRow icon={<X size={15} />} label="Limpar local de trabalho" onClick={() => void changeWorkLocation("clear")} disabled={workLocationPending} trailing="none" />{workLocationPending && <p className="px-2 pt-1 text-xs text-muted" role="status">Salvando no Teams…</p>}</div>}
                {profileMenuPage === "status-message" && <form className="grid gap-2" onSubmit={(event) => void saveStatusMessage(event)}>
                  {presence?.statusMessage && <p className="whitespace-pre-wrap break-words rounded-md bg-surface-2 px-2 py-1.5 text-xs leading-4 text-muted">Atual: {presence.statusMessage}</p>}
                  <label className="text-[11px] leading-4 text-muted" htmlFor="presence-status-message">Mensagem de status</label>
                  <div className="relative">
                    <textarea id="presence-status-message" className="min-h-[72px] w-full resize-y rounded-md border border-line bg-surface-0 px-2.5 py-2 pb-6 text-xs leading-5 text-app-text placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand" value={statusMessageDraft} maxLength={560} placeholder="Compartilhe o que as pessoas precisam saber" onChange={(event) => { setStatusMessageDraft(Array.from(event.target.value).slice(0, 280).join("")); setStatusMessageSaved(false); setStatusMessageIssue(""); }} disabled={presencePending} />
                    <span className="pointer-events-none absolute bottom-1.5 right-7 text-[11px] leading-4 text-muted" aria-live="polite">{Array.from(statusMessageDraft).length}/280</span>
                  </div>
                  <label className="flex min-h-8 items-center justify-between gap-2 text-[11px] text-muted" htmlFor="status-message-duration"><span>Limpar mensagem após</span><select id="status-message-duration" className="min-h-8 w-28 rounded-md border border-line bg-surface-0 px-2 text-xs text-app-text focus-visible:outline-2 focus-visible:outline-brand" value={statusMessageDuration} onChange={(event) => setStatusMessageDuration(event.target.value as StatusMessageDuration)} disabled={presencePending}><option value="oneHour">1 hora</option><option value="fourHours">4 horas</option><option value="oneDay">1 dia</option></select></label>
                  <button type="submit" className="mt-1 inline-flex min-h-8 justify-self-end items-center justify-center rounded-md border border-brand bg-brand px-3 text-xs font-medium text-text-on-accent transition-colors hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-60" disabled={presencePending || !statusMessageDraft.trim()}>Salvar mensagem</button>{statusMessageSaved && <p className="text-[11px] text-good" role="status">Mensagem atualizada no Teams.</p>}{statusMessageIssue && <p className="text-[11px] text-danger" role="alert">{statusMessageIssue}</p>}
                </form>}
                {presencePending && profileMenuPage !== "notifications" && <p className="mt-2 text-[11px] text-muted" role="status">Salvando alteração…</p>}
                {presenceIssue && <p className="mt-2 text-[11px] text-danger" role="alert">{presenceIssue}</p>}
              </div>
            </section>}
          </>, document.body)}
        </div>
        {platform !== "macos" && windowControls}
      </div>
    </header>
  );
}

function ProfileMenuRow({
  icon,
  label,
  detail,
  onClick,
  submenuExpanded = false,
  disabled = false,
  selected = false,
  trailing = "chevron",
}: {
  icon: ReactNode;
  label: string;
  detail?: string;
  onClick: (event: MouseEvent<HTMLButtonElement>) => void;
  submenuExpanded?: boolean;
  disabled?: boolean;
  selected?: boolean;
  trailing?: "chevron" | "none";
}) {
  const active = selected || submenuExpanded;
  return <button type="button" aria-current={selected ? "true" : undefined} aria-expanded={submenuExpanded} aria-controls={submenuExpanded ? "profile-menu-submenu" : undefined} className={`flex min-h-8 w-full min-w-0 cursor-pointer items-center gap-2.5 rounded-md border-0 px-2 text-left transition-colors focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-60 ${active ? "bg-brand-wash text-app-text hover:bg-surface-2" : "bg-transparent hover:bg-surface-2"}`} onClick={onClick} disabled={disabled}>
    <span className="grid size-5 shrink-0 place-items-center text-muted">{icon}</span>
    <span className="min-w-0 flex-1"><span className="block truncate text-xs leading-5">{label}</span>{detail && <span className="block truncate text-[11px] text-muted">{detail}</span>}</span>
    <span className="grid size-4 shrink-0 place-items-center">{selected ? <Check size={14} className="text-brand-bright" /> : trailing === "chevron" ? <ChevronRight size={14} className="text-muted" /> : null}</span>
  </button>;
}
