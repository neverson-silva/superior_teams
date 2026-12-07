import { useLocale } from "../i18n/LocaleProvider";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useState, type FormEvent, type MouseEvent, type PointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import {
  AlertRegular,
  BuildingRegular,
  ChatRegular,
  CheckmarkRegular,
  ChevronLeftRegular,
  ChevronRightRegular,
  DismissRegular,
  HomeRegular,
  OpenRegular,
  PersonRegular,
  SignOutRegular,
  SquareRegular,
  SubtractRegular,
} from "@fluentui/react-icons";
import { useAuthStore } from "../stores/auth.store";
import { MessageSearch } from "../features/search/MessageSearch";
import type { GlobalSearchCalendarEvent, GlobalSearchCategory, GlobalSearchPerson } from "../features/search/search-types";
import { describePresence, toAvatarPresence } from "../features/chat/presence-display";
import { shouldShowAccountPresenceIndicator } from "../lib/account-identity";
import { useCurrentTeamsUserId } from "../features/chat/useCurrentTeamsUserId";
import { presenceKey, usePresenceStore } from "../stores/presence.store";
import { PresenceIndicator } from "./Avatar";
import { AppNavigationIcon } from "./AppNavigationIcon";
import { ProfilePhoto } from "./ProfilePhoto";
import type { MessageId } from "../i18n/messages";

import { readAppError } from "../lib/app-error";
import { accountDate, accountDayBoundary, dayjs } from "../lib/date-time";

type DesktopPlatform = "macos" | "windows" | "linux";
type CurrentUserPresence = { availability: string; activity: string | null; outOfOffice?: boolean; statusMessage: string | null };
type PreferredAvailability = "available" | "busy" | "doNotDisturb" | "beRightBack" | "away" | "offline";
type PresenceDuration = "oneHour" | "fourHours" | "oneDay";
type StatusMessageDuration = "oneHour" | "fourHours" | "oneDay";
type ProfileMenuPage = "home" | "presence" | "notifications" | "work-location" | "status-message";

const presenceValues: { value: PreferredAvailability; availability: string; activity: string; labelKey: string }[] = [
  { value: "available", labelKey: "available", availability: "Available", activity: "Available" },
  { value: "busy", labelKey: "busy", availability: "Busy", activity: "Busy" },
  { value: "doNotDisturb", labelKey: "dnd", availability: "DoNotDisturb", activity: "DoNotDisturb" },
  { value: "beRightBack", labelKey: "brb", availability: "BeRightBack", activity: "BeRightBack" },
  { value: "away", labelKey: "away", availability: "Away", activity: "Away" },
  { value: "offline", labelKey: "offline", availability: "Offline", activity: "OffWork" },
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
  onOpenPerson,
  onOpenChannel,
  onOpenCalendarEvent,
  onShowResults,
}: {
  authStatus: "checking" | "authenticated" | "needs-attention" | "anonymous";
  onOpenConversation: (chatId: string, messageId?: string) => void;
  onOpenPerson: (person: GlobalSearchPerson) => void;
  onOpenChannel: (channelId: string) => void;
  onOpenCalendarEvent: (event: GlobalSearchCalendarEvent) => void;
  onShowResults: (query: string, category: GlobalSearchCategory) => void;
}) {
  const { t, locale, timeZone } = useLocale();


  const presenceChoices = presenceValues.map((choice) => ({ ...choice, label: t(`top-bar.presence.${choice.labelKey}` as MessageId) }));
  const profile = useAuthStore((state) => state.currentUserProfile);
  const profileIssue = useAuthStore((state) => state.profileIssue);
  const profileCacheSafe = useAuthStore((state) => state.profileCacheSafe);
  const signingOut = useAuthStore((state) => state.signingOut);
  const signOut = useAuthStore((state) => state.signOut);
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
  const toggleWindowSize = () => appWindow?.toggleMaximize();
  const closeWindow = () => appWindow?.close();
  const isInteractiveTarget = (target: EventTarget) =>
    target instanceof Element && Boolean(target.closest("button, input, label, a, textarea, select, [role='button'], [role='search'], [role='dialog']"));

  const handleTitlebarPointerDown = (event: PointerEvent<HTMLElement>) => {
    if (event.button !== 0 || isInteractiveTarget(event.target)) return;

    dragStart.current = { x: event.clientX, y: event.clientY, pointerId: event.pointerId };
  };

  const handleTitlebarPointerMove = (event: PointerEvent<HTMLElement>) => {
    const start = dragStart.current;
    if (!start || start.pointerId !== event.pointerId || !(event.buttons & 1)) return;
    if (Math.hypot(event.clientX - start.x, event.clientY - start.y) < 4) return;

    dragStart.current = null;
    void appWindow?.startDragging();
  };

  const handleTitlebarDoubleClick = (event: MouseEvent<HTMLElement>) => {
    // The custom title-bar content is inside the WebView, so AppKit does not
    // consistently receive its double-click. Handle it once here on every OS.
    if (isInteractiveTarget(event.target)) return;
    toggleWindowSize();
  };

  const windowControls = (
    <div className="-mr-[10px] ml-0 flex shrink-0 items-stretch gap-0.5 max-[900px]:[&>button]:w-10" aria-label={t("top-bar.windowControls")}>
      <button className="inline-flex h-full w-[46px] shrink-0 cursor-pointer items-center justify-center rounded-none border-0 bg-transparent p-0 text-muted hover:bg-surface-2 hover:text-app-text" type="button" aria-label={t("top-bar.minimize")} title={t("top-bar.minimize")} onClick={minimizeWindow}><SubtractRegular fontSize={16} /></button>
      <button className="inline-flex h-full w-[46px] shrink-0 cursor-pointer items-center justify-center rounded-none border-0 bg-transparent p-0 text-muted hover:bg-surface-2 hover:text-app-text" type="button" aria-label={t("top-bar.maximize")} title={t("top-bar.maximize")} onClick={toggleWindowSize}><SquareRegular fontSize={13} /></button>
      <button className="inline-flex h-full w-[46px] shrink-0 cursor-pointer items-center justify-center rounded-none border-0 bg-transparent p-0 text-muted hover:bg-window-controls-desktop-background hover:text-text-on-accent" type="button" aria-label={t("top-bar.close")} title={t("top-bar.close")} onClick={closeWindow}><DismissRegular fontSize={16} /></button>
    </div>
  );
  const profileName = profile?.displayName || profile?.mail || profile?.userPrincipalName;
  const effectivePresence = livePresence ?? presence;
  const presenceDisplay = { label: describePresence(effectivePresence?.availability, effectivePresence?.activity, effectivePresence?.outOfOffice, locale) };
  const accountPresence = toAvatarPresence(effectivePresence?.availability, effectivePresence?.activity, effectivePresence?.outOfOffice);
  const profileLabel = profileName
    ? `${profileName} · ${t("top-bar.presenceLabel")}: ${presenceDisplay.label}`
    : profileIssue && authStatus === "authenticated"
      ? `${t("top-bar.accountUnavailable")} · ${t("top-bar.presenceLabel")}: ${presenceDisplay.label}`
      : `${t("top-bar.microsoftAccount")} · ${t("top-bar.presenceLabel")}: ${presenceDisplay.label}`;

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
      setPresenceIssue(readAppError(error, t("top-bar.changePresenceFailed")).message);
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
      setStatusMessageIssue(readAppError(error, t("top-bar.updateStatusMessageFailed")).message);
    } finally {
      setPresencePending(false);
    }
  }

  async function changeWorkLocation(location: "office" | "remote" | "clear") {
    if (authStatus !== "authenticated" || workLocationPending) return;
    setWorkLocationPending(true);
    setPresenceIssue("");
    try {
      const today = accountDate(undefined, timeZone).format("YYYY-MM-DD");
      const nextMidnight = accountDayBoundary(today, true, timeZone);
      const endsAt = location === "clear" ? null : dayjs.utc(nextMidnight.valueOf() - 1).toISOString();
      await invoke<void>("set_current_user_work_location", { location, endsAt });
      setWorkLocation(location === "clear" ? null : location);
      closeProfileMenu();
    } catch (error) {
      setPresenceIssue(readAppError(error, t("top-bar.workLocationFailed")).message);
    } finally {
      setWorkLocationPending(false);
    }
  }

  async function openAccountPortal() {
    try {
      await invoke<void>("open_account_portal");
    } catch (error) {
      setPresenceIssue(readAppError(error, t("top-bar.openAccountFailed")).message);
    }
  }

  return (
    <header
      className="grid h-11 shrink-0 select-none grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-2 border-b border-line bg-[var(--chrome-panel)] px-[10px] group-data-[native-window-material=true]/app:bg-[color-mix(in_srgb,var(--window-titlebar-material)_90%,transparent)] group-data-[native-window-material=true]/app:[-webkit-backdrop-filter:blur(22px)_saturate(135%)] group-data-[native-window-material=true]/app:[backdrop-filter:blur(22px)_saturate(135%)] group-data-[native-window-material=true]/app:[border-top-left-radius:12px] group-data-[native-window-material=true]/app:[border-top-right-radius:12px] max-[900px]:h-11 max-[900px]:gap-1 max-[900px]:px-2"
      onPointerDown={handleTitlebarPointerDown}
      onPointerMove={handleTitlebarPointerMove}
      onPointerUp={() => { dragStart.current = null; }}
      onPointerCancel={() => { dragStart.current = null; }}
      onDoubleClick={handleTitlebarDoubleClick}
    >
      <div className="flex h-full min-w-0 items-center justify-self-start">
      </div>
      <div className="flex min-w-0 items-center justify-self-center gap-2 max-[900px]:gap-1">
        <div className="flex shrink-0 items-center gap-px max-[680px]:hidden" role="group" aria-label={t("top-bar.navigation")}>
          <button type="button" disabled className="inline-flex size-8 items-center justify-center rounded-[7px] border-0 bg-transparent text-muted" aria-label={t("top-bar.back")}>
            <AppNavigationIcon glyph="chevronLeft" className="size-4.5" />
          </button>
          <button type="button" disabled className="inline-flex size-8 items-center justify-center rounded-[7px] border-0 bg-transparent text-muted" aria-label={t("top-bar.forward")}>
            <AppNavigationIcon glyph="chevronRight" className="size-4.5" />
          </button>
        </div>
        <MessageSearch
          authStatus={authStatus}
          onOpenConversation={onOpenConversation}
          onOpenPerson={onOpenPerson}
          onShowResults={onShowResults}
          onOpenChannel={onOpenChannel}
          onOpenCalendarEvent={onOpenCalendarEvent}
        />
      </div>
      <div className="flex h-full min-w-0 items-center justify-self-end gap-1.5">
        <div ref={profileMenuRef} className="relative z-50 shrink-0">
          <button
            ref={profileTriggerRef}
            type="button"
            className="relative grid size-7 shrink-0 cursor-pointer place-items-center rounded-full border-0 bg-transparent p-0 text-[12px] font-semibold text-text-on-accent hover:cursor-pointer focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand"
            aria-label={`${profileLabel}. ${t("top-bar.openStatusOptions")}`}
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
            <section ref={profileMenuPanelRef} role="dialog" aria-label={t("top-bar.profileMenu")} aria-modal="false" style={{ top: profileMenuPosition.top, left: profileMenuPosition.left, width: profileMenuPosition.width }} className="animate-profile-menu-enter fixed z-[1000] max-h-[calc(100dvh-72px)] overflow-y-auto rounded-lg border border-line bg-chat-menu-background text-app-text shadow-lg motion-reduce:animate-none">
              <div className="flex h-9 items-center justify-between gap-3 px-3 pt-1">
                <span className="truncate text-[13px] font-semibold text-app-text">{t("top-bar.accountTitle")}</span>
                {authStatus === "authenticated" || signingOut ? <button type="button" aria-label={t("top-bar.signOutAria")} className="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1.5 rounded-md border border-line px-2 text-[11px] font-medium text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-wait disabled:opacity-60" onClick={() => void signOut()} disabled={signingOut || authStatus !== "authenticated"}>
                  <SignOutRegular fontSize={13} aria-hidden="true" />{signingOut ? t("top-bar.signingOut") : t("top-bar.signOut")}
                </button> : <span className="shrink-0 text-[11px] text-muted">{t("top-bar.disconnected")}</span>}
              </div>
              <div className="flex min-w-0 items-center gap-3 px-3 py-2">
                <span className="relative grid size-11 shrink-0 place-items-center rounded-full bg-top-profile-background text-sm font-semibold text-text-on-accent">
                  <span className="absolute inset-0 grid place-items-center overflow-hidden rounded-full">
                    {profileUserId ? <ProfilePhoto userId={profileUserId} displayName={profile?.displayName ?? null} currentUser /> : profileInitials(profile?.displayName)}
                  </span>
                  {authStatus === "authenticated" && <PresenceIndicator presence={accountPresence} label={presenceDisplay.label} variant="avatar" placement="avatar" ringClassName="border-chat-menu-background" />}
                </span>
                <div className="min-w-0 flex-1">
                  <p className="truncate text-sm font-semibold leading-5">{profile?.displayName || t("top-bar.microsoftAccount")}</p>
                  <div className="mt-0.5 flex min-w-0 items-center gap-2">
                    <p className="min-w-0 flex-1 truncate text-[11px] leading-4 text-muted">{profile?.mail || profile?.userPrincipalName || t("top-bar.identityUnavailable")}</p>
                    <button type="button" className="inline-flex shrink-0 items-center gap-1 text-[11px] leading-4 text-muted transition-colors hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand" onClick={() => void openAccountPortal()}>{t("top-bar.showAccount")} <OpenRegular fontSize={12} /></button>
                  </div>
                </div>
              </div>
              {profileUserId && <div className="grid gap-0 px-2 pb-2">
                <ProfileMenuRow icon={<PresenceIndicator presence={accountPresence} label={presenceDisplay.label} variant="compact" ringClassName="border-transparent" />} label={presenceDisplay.label} onClick={(event) => openProfileSubmenu("presence", event)} submenuExpanded={profileMenuPage === "presence"} trailing="chevron" />
                <ProfileMenuRow icon={<AlertRegular fontSize={16} />} label={t("top-bar.pauseNotifications")} onClick={(event) => openProfileSubmenu("notifications", event)} submenuExpanded={profileMenuPage === "notifications"} trailing="chevron" />
                <ProfileMenuRow icon={<HomeRegular fontSize={16} />} label={workLocation === "office" ? t("top-bar.inOffice") : workLocation === "remote" ? t("top-bar.remoteWork") : t("top-bar.setWorkLocation")} onClick={(event) => openProfileSubmenu("work-location", event)} submenuExpanded={profileMenuPage === "work-location"} trailing="chevron" />
                <ProfileMenuRow icon={<ChatRegular fontSize={16} />} label={presence?.statusMessage ? t("top-bar.statusMessage") : t("top-bar.setStatusMessage")} onClick={(event) => { setStatusMessageDraft(presence?.statusMessage ?? ""); openProfileSubmenu("status-message", event); }} submenuExpanded={profileMenuPage === "status-message"} trailing="chevron" />
              </div>}
              <div className="border-t border-line bg-surface-0/70 px-2 py-2">
                <button type="button" className="flex min-h-8 w-full items-center gap-2.5 rounded-md px-2 text-left text-xs font-medium transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-60" onClick={() => void useAuthStore.getState().startSignIn()} disabled={authStatus !== "authenticated"}>
                  <span className="grid size-5 shrink-0 place-items-center text-muted"><PersonRegular fontSize={16} /></span>{t("top-bar.connectAnotherAccount")}
                </button>
              </div>
            </section>
            {profileMenuPage !== "home" && <section id="profile-menu-submenu" ref={profileMenuSubmenuRef} role="group" aria-label={profileMenuPage === "presence" ? t("top-bar.status") : profileMenuPage === "notifications" ? t("top-bar.pauseNotifications") : profileMenuPage === "work-location" ? t("top-bar.workLocation") : t("top-bar.statusMessage")} style={{ top: profileSubmenuPosition.top, left: profileSubmenuPosition.left, width: profileSubmenuPosition.width }} className="animate-profile-submenu-enter fixed z-[1001] max-h-[calc(100dvh-24px)] overflow-y-auto rounded-lg border border-line bg-chat-menu-background text-app-text shadow-lg motion-reduce:animate-none">
              <div className="flex h-10 items-center gap-2 border-b border-line px-2.5">
                <button type="button" aria-label={t("top-bar.backToProfile")} className="grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand" onClick={returnToProfileMenu}><ChevronLeftRegular fontSize={16} /></button>
                <h2 className="min-w-0 flex-1 truncate text-[13px] font-semibold">{profileMenuPage === "presence" ? t("top-bar.status") : profileMenuPage === "notifications" ? t("top-bar.pauseNotifications") : profileMenuPage === "work-location" ? t("top-bar.workLocation") : t("top-bar.statusMessage")}</h2>
              </div>
              <div className="max-h-[calc(100dvh-112px)] overflow-y-auto px-3 py-2">
                {profileMenuPage === "presence" && <>
                  <p className="mb-1 px-2 text-[11px] text-muted">{t("top-bar.changeStatus")}</p>
                  <ul className="grid gap-0" aria-label={t("top-bar.chooseStatus")}>
                    {presenceChoices.map((choice) => {
                      const selected = effectivePresence?.availability.toLocaleLowerCase() === choice.availability.toLocaleLowerCase();
                      return <li key={choice.value}><button type="button" aria-pressed={selected} className={`flex min-h-8 w-full cursor-pointer items-center gap-2 rounded-md border-0 px-2 text-left text-xs leading-5 transition-colors focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-60 ${selected ? "bg-brand-wash text-app-text hover:bg-surface-2" : "bg-transparent hover:bg-surface-2"}`} disabled={presencePending || authStatus !== "authenticated"} onClick={() => void changePresence(choice)}><span className="grid size-5 shrink-0 place-items-center"><PresenceIndicator presence={toAvatarPresence(choice.availability, choice.activity)} label={choice.label} variant="compact" ringClassName="border-chat-menu-background" /></span><span className="min-w-0 flex-1 truncate text-xs">{choice.label}</span><span className="grid size-4 shrink-0 place-items-center">{selected && <CheckmarkRegular fontSize={14} className="text-brand-bright" />}</span></button></li>;
                    })}
                  </ul>
                  <div className="mt-2 border-t border-line pt-2">
                    <label className="flex min-h-8 items-center justify-between gap-2 text-[11px] text-muted" htmlFor="presence-duration"><span className="leading-4">{t("top-bar.resetStatusAfter")}</span><select id="presence-duration" className="min-h-8 w-28 rounded-md border border-line bg-surface-0 px-2 text-xs text-app-text focus-visible:outline-2 focus-visible:outline-brand" value={presenceDuration} onChange={(event) => setPresenceDuration(event.target.value as PresenceDuration)} disabled={presencePending}><option value="oneHour">{t("top-bar.oneHour")}</option><option value="fourHours">{t("top-bar.fourHours")}</option><option value="oneDay">{t("top-bar.oneDay")}</option></select></label>
                  </div>
                </>}
                {profileMenuPage === "notifications" && <div className="grid gap-0"><p className="px-2 pb-1 text-[11px] leading-4 text-muted">{t("top-bar.notificationsPaused")}</p>{(["oneHour", "fourHours", "oneDay"] as const).map((duration) => <button key={duration} type="button" className="flex min-h-8 w-full cursor-pointer items-center justify-between rounded-md px-2 text-left text-xs transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-60" disabled={presencePending} onClick={() => void changePresence(presenceChoices.find((choice) => choice.value === "doNotDisturb")!, duration)}>{duration === "oneHour" ? t("top-bar.forOneHour") : duration === "fourHours" ? t("top-bar.forFourHours") : t("top-bar.forOneDay")}<ChevronRightRegular fontSize={14} className="text-muted" /></button>)}</div>}
                {profileMenuPage === "work-location" && <div className="grid gap-0"><p className="mb-1 px-2 text-xs leading-4 text-muted">{t("top-bar.locationActiveToday")}</p><ProfileMenuRow icon={<BuildingRegular fontSize={15} />} label={t("top-bar.inOffice")} onClick={() => void changeWorkLocation("office")} disabled={workLocationPending} selected={workLocation === "office"} trailing="none" /><ProfileMenuRow icon={<HomeRegular fontSize={15} />} label={t("top-bar.remoteWork")} onClick={() => void changeWorkLocation("remote")} disabled={workLocationPending} selected={workLocation === "remote"} trailing="none" /><ProfileMenuRow icon={<DismissRegular fontSize={15} />} label={t("top-bar.clearWorkLocation")} onClick={() => void changeWorkLocation("clear")} disabled={workLocationPending} trailing="none" />{workLocationPending && <p className="px-2 pt-1 text-xs text-muted" role="status">{t("top-bar.savingTeams")}</p>}</div>}
                {profileMenuPage === "status-message" && <form className="grid gap-2" onSubmit={(event) => void saveStatusMessage(event)}>
                  {presence?.statusMessage && <p className="whitespace-pre-wrap break-words rounded-md bg-surface-2 px-2 py-1.5 text-xs leading-4 text-muted">{t("top-bar.current")} {presence.statusMessage}</p>}
                  <label className="text-[11px] leading-4 text-muted" htmlFor="presence-status-message">{t("top-bar.statusMessageLabel")}</label>
                  <div className="relative">
                    <textarea id="presence-status-message" className="min-h-[72px] w-full resize-y rounded-md border border-line bg-surface-0 px-2.5 py-2 pb-6 text-xs leading-5 text-app-text placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand" value={statusMessageDraft} maxLength={560} placeholder={t("top-bar.statusMessagePlaceholder")} onChange={(event) => { setStatusMessageDraft(Array.from(event.target.value).slice(0, 280).join("")); setStatusMessageSaved(false); setStatusMessageIssue(""); }} disabled={presencePending} />
                    <span className="pointer-events-none absolute bottom-1.5 right-7 text-[11px] leading-4 text-muted" aria-live="polite">{Array.from(statusMessageDraft).length}/280</span>
                  </div>
                  <label className="flex min-h-8 items-center justify-between gap-2 text-[11px] text-muted" htmlFor="status-message-duration"><span>{t("top-bar.clearMessageAfter")}</span><select id="status-message-duration" className="min-h-8 w-28 rounded-md border border-line bg-surface-0 px-2 text-xs text-app-text focus-visible:outline-2 focus-visible:outline-brand" value={statusMessageDuration} onChange={(event) => setStatusMessageDuration(event.target.value as StatusMessageDuration)} disabled={presencePending}><option value="oneHour">{t("top-bar.oneHour")}</option><option value="fourHours">{t("top-bar.fourHours")}</option><option value="oneDay">{t("top-bar.oneDay")}</option></select></label>
                  <button type="submit" className="mt-1 inline-flex min-h-8 justify-self-end items-center justify-center rounded-md border border-brand bg-brand px-3 text-xs font-medium text-text-on-accent transition-colors hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-60" disabled={presencePending || !statusMessageDraft.trim()}>{t("top-bar.saveMessage")}</button>{statusMessageSaved && <p className="text-[11px] text-good" role="status">{t("top-bar.messageUpdated")}</p>}{statusMessageIssue && <p className="text-[11px] text-danger" role="alert">{statusMessageIssue}</p>}
                </form>}
                {presencePending && profileMenuPage !== "notifications" && <p className="mt-2 text-[11px] text-muted" role="status">{t("top-bar.savingChange")}</p>}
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
    <span className="grid size-4 shrink-0 place-items-center">{selected ? <CheckmarkRegular fontSize={14} className="text-brand-bright" /> : trailing === "chevron" ? <ChevronRightRegular fontSize={14} className="text-muted" /> : null}</span>
  </button>;
}
