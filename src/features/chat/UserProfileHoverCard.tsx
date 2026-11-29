import { useLocale } from "../../i18n/LocaleProvider";
import { createPortal } from "react-dom";
import { createContext, useCallback, useContext, useEffect, useId, useMemo, useRef, useState, type FocusEvent, type PointerEvent, type ReactNode } from "react";
import { BriefcaseBusiness, ChevronRight, Clock3, Mail, MessageCircle, Network, Phone, RefreshCw, Video } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { PresenceIndicator } from "../../components/Avatar";
import { ProfilePhoto } from "../../components/ProfilePhoto";
import { readAppError } from "../../lib/app-error";
import { presenceKey, usePresenceStore } from "../../stores/presence.store";
import { describePresence, toAvatarPresence } from "./presence-display";
import { loadChatUserProfile, readCachedChatUserProfile, type ChatUserProfile } from "./user-profile-cache";


export type ProfileHoverPerson = { id: string | null | undefined; displayName: string | null | undefined };
export type ProfileHoverAction = "chat" | "audio" | "video";

type HoverTargetProps = {
  "aria-haspopup"?: "dialog";
  onPointerEnter?: (event: PointerEvent<HTMLElement>) => void;
  onPointerLeave?: () => void;
  onFocus?: (event: FocusEvent<HTMLElement>) => void;
  onBlur?: (event: FocusEvent<HTMLElement>) => void;
};

type HoverContextValue = {
  openFor: (person: ProfileHoverPerson, target: HTMLElement, immediate?: boolean) => void;
  scheduleClose: () => void;
  cancelClose: () => void;
  close: () => void;
  dismiss: () => void;
  onShowMore: (person: { id: string; displayName: string }) => void;
  onAction: (person: { id: string; displayName: string }, action: ProfileHoverAction) => void;
};

type HoverCardState = { person: ProfileHoverPerson; target: HTMLElement; anchor: DOMRect; phase: "open" | "closing" };
type HoverPosition = { top: number; left: number; width: number; height: number };
type PresenceSnapshot = { presence: Array<{ userId: string; availability: string; activity: string | null; outOfOffice: boolean; observedAt: number }> };

const HoverContext = createContext<HoverContextValue | null>(null);
const OPEN_DELAY_MS = 260;
const CLOSE_DELAY_MS = 210;
const CLOSE_ANIMATION_MS = 150;
const CARD_WIDTH = 227;
const CARD_HEIGHT = 373;

function usablePerson(person: ProfileHoverPerson) {
  return Boolean(person.id?.trim()) && !/^@?(everyone|todos)$/i.test(person.displayName?.trim() ?? "");
}

export function useUserProfileHoverTarget(person: ProfileHoverPerson): HoverTargetProps {
  const context = useContext(HoverContext);
  return useMemo(() => {
    if (!context || !usablePerson(person)) return {};
    return {
      "aria-haspopup": "dialog",
      onPointerEnter: (event) => {
        if (event.pointerType !== "touch") context.openFor(person, event.currentTarget);
      },
      onPointerLeave: () => context.scheduleClose(),
      onFocus: (event) => context.openFor(person, event.currentTarget, true),
      onBlur: (event) => {
        if (event.relatedTarget instanceof Node && event.currentTarget.parentElement?.contains(event.relatedTarget)) return;
        context.scheduleClose();
      },
    };
  }, [context, person.id, person.displayName]);
}

/** Attach the profile hover behavior to an existing semantic control. */
export function UserProfileHoverTarget({ person, children }: {
  person: ProfileHoverPerson;
  children: (props: HoverTargetProps) => ReactNode;
}) {
  return children(useUserProfileHoverTarget(person));
}

export function UserProfileHoverProvider({ children, onShowMore, onAction }: {
  children: ReactNode;
  onShowMore: (person: { id: string; displayName: string }) => void;
  onAction: (person: { id: string; displayName: string }, action: ProfileHoverAction) => void;
}) {
  const [card, setCard] = useState<HoverCardState | null>(null);
  const openTimer = useRef<number | null>(null);
  const closeTimer = useRef<number | null>(null);
  const removeTimer = useRef<number | null>(null);

  const clearTimer = (timer: { current: number | null }) => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = null;
  };
  const cancelClose = useCallback(() => {
    clearTimer(closeTimer);
    clearTimer(removeTimer);
    setCard((current) => current?.phase === "closing" ? { ...current, phase: "open" } : current);
  }, []);
  const close = useCallback(() => {
    clearTimer(openTimer);
    clearTimer(closeTimer);
    setCard((current) => current ? { ...current, phase: "closing" } : null);
    clearTimer(removeTimer);
    removeTimer.current = window.setTimeout(() => setCard(null), CLOSE_ANIMATION_MS);
  }, []);
  const dismiss = useCallback(() => {
    clearTimer(openTimer);
    clearTimer(closeTimer);
    clearTimer(removeTimer);
    setCard(null);
  }, []);
  const scheduleClose = useCallback(() => {
    clearTimer(openTimer);
    clearTimer(closeTimer);
    closeTimer.current = window.setTimeout(close, CLOSE_DELAY_MS);
  }, [close]);
  const openFor = useCallback((person: ProfileHoverPerson, target: HTMLElement, immediate = false) => {
    if (!usablePerson(person)) return;
    clearTimer(openTimer);
    cancelClose();
    const open = () => {
      const anchor = target.getBoundingClientRect();
      setCard({ person: { id: person.id!.trim(), displayName: person.displayName?.trim() || null }, target, anchor, phase: "open" });
    };
    if (immediate) open();
    else openTimer.current = window.setTimeout(open, OPEN_DELAY_MS);
  }, [cancelClose]);

  useEffect(() => () => {
    clearTimer(openTimer);
    clearTimer(closeTimer);
    clearTimer(removeTimer);
  }, []);

  const contextValue = useMemo<HoverContextValue>(() => ({ openFor, scheduleClose, cancelClose, close, dismiss, onShowMore, onAction }), [openFor, scheduleClose, cancelClose, close, dismiss, onShowMore, onAction]);

  return <HoverContext.Provider value={contextValue}>
    {children}
    {card && createPortal(<ProfileHoverPopover
      card={card}
      onEnter={cancelClose}
      onLeave={scheduleClose}
      onDismiss={dismiss}
      onShowMore={onShowMore}
      onAction={onAction}
    />, document.body)}
  </HoverContext.Provider>;
}

function positionCard(anchor: DOMRect): HoverPosition {
  const margin = 10;
  const gap = 8;
  const width = Math.min(CARD_WIDTH, window.innerWidth - margin * 2);
  const desiredHeight = Math.min(CARD_HEIGHT, window.innerHeight - margin * 2);
  const availableAbove = Math.max(0, anchor.top - margin - gap);
  const availableBelow = Math.max(0, window.innerHeight - anchor.bottom - margin - gap);
  const placeAbove = availableBelow < desiredHeight && availableAbove > availableBelow;
  const available = placeAbove ? availableAbove : availableBelow;
  const height = Math.min(desiredHeight, available);
  const top = placeAbove
    ? Math.max(margin, anchor.top - height - gap)
    : Math.min(window.innerHeight - height - margin, anchor.bottom + gap);
  const anchorCenter = anchor.left + anchor.width / 2;
  const left = Math.max(margin, Math.min(anchorCenter - width / 2, window.innerWidth - width - margin));
  return { top, left, width, height };
}

function ProfileHoverPopover({ card, onEnter, onLeave, onDismiss, onShowMore, onAction }: {
  card: HoverCardState;
  onEnter: () => void;
  onLeave: () => void;
  onDismiss: () => void;
  onShowMore: (person: { id: string; displayName: string }) => void;
  onAction: (person: { id: string; displayName: string }, action: ProfileHoverAction) => void;
}) {
  const { t, locale } = useLocale();

  const titleId = useId();
  const userId = card.person.id!.trim();
  const displayNameHint = card.person.displayName?.trim() || t("profile-hover.unknownUser");
  const cached = readCachedChatUserProfile(userId);
  const [profileResult, setProfileResult] = useState<{ id: string; profile: ChatUserProfile | null; status: "loading" | "success" | "error"; issue: string }>(() => ({
    id: userId,
    profile: cached,
    status: cached ? "success" : "loading",
    issue: "",
  }));
  const [retry, setRetry] = useState(0);
  const presence = usePresenceStore((state) => state.byUserId[presenceKey(userId)]);
  const [presenceLoading, setPresenceLoading] = useState(() => {
    const current = usePresenceStore.getState().byUserId[presenceKey(userId)];
    return !current || Date.now() - current.observedAt >= 5 * 60_000;
  });
  const [presenceIssue, setPresenceIssue] = useState("");
  const currentProfile = profileResult.id === userId ? profileResult.profile : cached;
  const loading = profileResult.id !== userId || profileResult.status === "loading";
  const issue = profileResult.id === userId ? profileResult.issue : "";
  const displayName = currentProfile?.displayName?.trim() || displayNameHint;
  const department = currentProfile?.department?.trim() || "";
  const title = currentProfile?.jobTitle?.trim() || "";
  const email = currentProfile?.mail?.trim() || currentProfile?.userPrincipalName?.trim() || "";
  const profilePerson = { id: userId, displayName };
  const presenceValue = presence ? toAvatarPresence(presence.availability, presence.activity, presence.outOfOffice) : null;
  const presenceLabel = presence ? describePresence(presence.availability, presence.activity, presence.outOfOffice, locale) : "";
  const [anchor, setAnchor] = useState(card.anchor);
  const position = positionCard(anchor);
  const style = { top: position.top, left: position.left, width: position.width, height: position.height };

  useEffect(() => {
    let active = true;
    const cachedProfile = readCachedChatUserProfile(userId);
    setProfileResult({ id: userId, profile: cachedProfile, status: cachedProfile ? "success" : "loading", issue: "" });
    void loadChatUserProfile(userId).then((profile) => {
      if (active) setProfileResult({ id: userId, profile, status: "success", issue: "" });
    }).catch((error: unknown) => {
      if (!active) return;
      setProfileResult({ id: userId, profile: cachedProfile, status: cachedProfile ? "success" : "error", issue: readAppError(error, t("profile-hover.profileUnavailable")).message });
    });
    return () => { active = false; };
  }, [t("profile-hover.profileUnavailable"), retry, userId]);

  useEffect(() => {
    let active = true;
    const current = usePresenceStore.getState().byUserId[presenceKey(userId)];
    if (current && Date.now() - current.observedAt < 5 * 60_000) {
      setPresenceLoading(false);
      setPresenceIssue("");
      return () => { active = false; };
    }
    setPresenceLoading(true);
    setPresenceIssue("");
    void invoke<PresenceSnapshot>("watch_chat_presence", { userIds: [userId] }).then((snapshot) => {
      if (active) usePresenceStore.getState().applyUpdates(snapshot.presence);
    }).catch((error: unknown) => {
      if (active && !usePresenceStore.getState().byUserId[presenceKey(userId)]) {
        setPresenceIssue(readAppError(error, t("profile-hover.presenceLoading")).message);
      }
    }).finally(() => { if (active) setPresenceLoading(false); });
    return () => { active = false; };
  }, [t("profile-hover.presenceLoading"), userId]);

  useEffect(() => {
    const updatePosition = () => {
      if (!card.target.isConnected) {
        onLeave();
        return;
      }
      setAnchor(card.target.getBoundingClientRect());
    };
    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", updatePosition, true);
    updatePosition();
    return () => {
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", updatePosition, true);
    };
  }, [card.target, onLeave]);

  useEffect(() => {
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      onDismiss();
    };
    window.addEventListener("keydown", closeOnEscape, true);
    return () => window.removeEventListener("keydown", closeOnEscape, true);
  }, [onDismiss]);

  const runAction = (action: ProfileHoverAction) => {
    onDismiss();
    onAction(profilePerson, action);
  };
  const showMore = () => {
    onDismiss();
    onShowMore(profilePerson);
  };

  return <section
    className={`fixed z-[1300] flex h-[373px] w-[227px] max-h-[calc(100dvh-20px)] max-w-[calc(100vw-20px)] flex-col overflow-hidden rounded-md border border-line bg-profile-dialog-background text-app-text shadow-[0_14px_44px_rgba(0,0,0,0.48)] ${card.phase === "closing" ? "animate-profile-hover-exit" : "animate-profile-hover-enter"} motion-reduce:animate-none`}
    style={style}
    role="dialog"
    aria-modal="false"
    aria-labelledby={titleId}
    onPointerEnter={onEnter}
    onPointerLeave={onLeave}
    onFocusCapture={onEnter}
    onBlurCapture={(event) => {
      if (event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget)) return;
      onLeave();
    }}
  >
    <header className="flex shrink-0 items-center gap-2 border-b border-line px-2 py-2">
      <div className="relative size-11 shrink-0 rounded-full bg-surface-3 text-xs font-semibold text-muted">
        {loading && <span className="absolute inset-0 animate-pulse rounded-full bg-surface-3" aria-hidden="true" />}
        <ProfilePhoto userId={userId} displayName={displayName} fallback={<span className="absolute inset-0 grid place-items-center rounded-full bg-surface-3">{initials(displayName)}</span>} />
        {presenceValue
          ? <PresenceIndicator presence={presenceValue} label={presenceLabel} variant="avatar" placement="avatar" ringClassName="border-profile-dialog-background" />
          : presenceLoading && <span className="absolute bottom-0 right-0 z-10 size-presence-badge-avatar animate-pulse rounded-full bg-surface-3 ring-2 ring-profile-dialog-background" aria-label={t("profile-hover.presenceLoading")} />}
      </div>
      <div className="min-w-0 flex-1">
        <h2 id={titleId} className="m-0 truncate text-xs font-semibold leading-4" title={displayName}>{displayName}</h2>
        {(department || title) ? <p className="m-0 mt-0.5 truncate text-[10px] leading-3 text-muted" title={department || title}>{department || title}</p> : loading ? <span className="mt-0.5 block h-3 w-24 animate-pulse rounded bg-surface-3" aria-label={t("profile-hover.profileLoading")} /> : <p className="m-0 mt-0.5 h-3 truncate text-[10px] text-muted"> </p>}
        <div className="mt-1 flex items-center gap-0.5" aria-label={t("profile-hover.profileActions")}>
          <ActionButton label={t("profile-hover.chat")} onClick={() => runAction("chat")} icon={<MessageCircle size={14} strokeWidth={1.7} aria-hidden="true" />} />
          <ActionButton label={t("profile-hover.org")} onClick={showMore} icon={<Network size={14} strokeWidth={1.7} aria-hidden="true" />} />
          <ActionButton label={t("profile-hover.video")} onClick={() => runAction("video")} icon={<Video size={14} strokeWidth={1.7} aria-hidden="true" />} />
          <ActionButton label={t("profile-hover.audio")} onClick={() => runAction("audio")} icon={<Phone size={14} strokeWidth={1.7} aria-hidden="true" />} />
          <span className="grid size-6 place-items-center text-microsoft-blue" title={t("profile-hover.linkedin")} aria-label={t("profile-hover.linkedin")}><span className="grid size-3 place-items-center rounded-[1px] bg-microsoft-blue text-[8px] font-bold leading-none text-surface-1">in</span></span>
        </div>
      </div>
    </header>

    <div className="min-h-0 flex-1 overflow-y-auto px-2 py-2">
      <button type="button" className="mb-2 flex min-h-8 w-full cursor-pointer items-center gap-1.5 rounded-md bg-surface-1 px-2 text-left text-[11px] text-muted transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={() => runAction("chat")}>
        <span className="min-w-0 flex-1 truncate">{t("profile-hover.quickMessage")}</span><ChevronRight size={14} className="shrink-0" aria-hidden="true" />
      </button>

      <section className="rounded-md border border-line px-2 py-2" aria-label={t("profile-hover.workHours")}>
        <div className="flex items-start gap-1.5">
          <span className="mt-0.5 grid size-4 shrink-0 place-items-center text-muted">
            {presenceValue ? <PresenceIndicator presence={presenceValue} label={presenceLabel} variant="compact" /> : presenceLoading ? <span className="size-3 animate-pulse rounded-full bg-surface-3" /> : <Clock3 size={14} />}
          </span>
          <div className="min-w-0 flex-1">
            <p className="m-0 truncate text-[11px] font-medium leading-4 text-app-text">{presenceLabel || (presenceLoading ? t("profile-hover.presenceLoading") : presenceIssue || t("profile-hover.presenceUnavailable"))}</p>
            {department && <p className="m-0 mt-0.5 truncate text-[10px] leading-3 text-muted">{department}</p>}
          </div>
        </div>
        {(email || loading) && <div className="mt-1.5 flex min-h-6 items-center gap-1.5 border-t border-line-soft pt-1.5">
          <Mail size={13} className="shrink-0 text-muted" aria-hidden="true" />
          {email ? <a className="min-w-0 truncate text-[10px] leading-3 text-link hover:underline" href={`mailto:${encodeURIComponent(email)}`}>{email}</a> : <span className="h-3 w-28 animate-pulse rounded bg-surface-3" aria-label={t("profile-hover.profileLoading")} />}
        </div>}
      </section>

      <div className="mt-2 flex items-center gap-1.5 px-0.5 text-[10px]">
        <BriefcaseBusiness size={13} className="shrink-0 text-muted" aria-hidden="true" />
        <span className="min-w-0 flex-1 truncate text-muted">{title || department || t("profile-hover.workHours")}</span>
        <button type="button" className="shrink-0 cursor-pointer text-link hover:underline" onClick={showMore}>{t("profile-hover.profile")}<ChevronRight size={12} className="ml-0.5 inline" /></button>
      </div>

      {!email && !department && !title && !loading && <p className="m-0 mt-2 px-1 text-[10px] text-muted">{t("profile-hover.noContact")}</p>}
      {issue && !currentProfile && <div className="mt-2 flex items-center justify-between gap-1 rounded-md border border-line px-2 py-1.5 text-[10px] text-muted" role="status">
        <span className="min-w-0 flex-1 truncate">{t("profile-hover.profileUnavailable")}</span>
        <button type="button" className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded px-1 py-0.5 text-link hover:bg-surface-2" onClick={() => setRetry((value) => value + 1)}><RefreshCw size={11} />{t("profile-hover.retry")}</button>
      </div>}
      {loading && <span className="mt-2 block h-3 w-20 animate-pulse rounded bg-surface-3" aria-hidden="true" />}
    </div>
    <footer className="flex shrink-0 justify-end border-t border-line-soft px-2 py-1.5">
      <button type="button" className="cursor-pointer text-[11px] text-link transition-colors hover:underline focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={showMore}>{t("profile-hover.showMore")}</button>
    </footer>
  </section>;
}

function ActionButton({ icon, label, onClick }: { icon: ReactNode; label: string; onClick: () => void }) {
  return <button type="button" className="grid size-6 shrink-0 cursor-pointer place-items-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={label} title={label} onClick={onClick}>{icon}</button>;
}

function initials(name: string) {
  const words = name.trim().split(/\s+/).filter(Boolean);
  return (words.length > 1 ? `${words[0]?.[0] ?? ""}${words[words.length - 1]?.[0] ?? ""}` : (words[0] ?? "?").slice(0, 2)).toLocaleUpperCase();
}
