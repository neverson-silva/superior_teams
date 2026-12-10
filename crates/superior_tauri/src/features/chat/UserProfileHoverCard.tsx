import { useLocale } from "../../i18n/LocaleProvider";
import { dayjs } from "../../lib/date-time";
import { createPortal } from "react-dom";
import { createContext, useCallback, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type FocusEvent, type FormEvent, type PointerEvent, type ReactNode, type Ref } from "react";
import {
  ArrowClockwiseRegular,
  ArrowUpRegular,
  BriefcaseRegular,
  CallRegular,
  ChatRegular,
  ChevronRightRegular,
  ClockRegular,
  MailRegular,
  OrganizationRegular,
  SpinnerIosRegular,
  VideoRegular,
} from "@fluentui/react-icons";
import { invoke } from "@tauri-apps/api/core";
import { PresenceIndicator, type AvatarPresence } from "../../components/Avatar";
import { ProfilePhoto } from "../../components/ProfilePhoto";
import { readAppError } from "../../lib/app-error";
import { useAuthStore } from "../../stores/auth.store";
import { presenceKey, usePresenceStore } from "../../stores/presence.store";
import { loadCalendarAvailability, type CalendarSchedule } from "../calendar/calendar";
import { toAvatarPresence } from "./presence-display";
import { normalizeTeamsIdentity } from "./presence-follow";
import { profileCalendarBusyUntil, profileTimeZone, profileTimeZoneOffsetMinutes } from "./profile-availability";
import { loadChatUserProfile, readCachedChatUserProfile, type ChatUserProfile } from "./user-profile-cache";


export type ProfileHoverPerson = { id: string | null | undefined; displayName: string | null | undefined };
export type ProfileHoverView = "overview" | "profile" | "organization";
export type ProfileQuickMessageRecipient = { id: string; displayName: string; address?: string };

type ProfileHoverActions = {
  onShowMore: (person: { id: string; displayName: string }, view: ProfileHoverView) => void;
  onAction: (person: ProfileQuickMessageRecipient) => void;
  onQuickMessage: (person: ProfileQuickMessageRecipient, body: string) => Promise<void>;
};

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
};

type HoverCardState = { person: ProfileHoverPerson; target: HTMLElement; anchor: DOMRect; phase: "open" | "closing" };
type HoverPosition = { top: number; left: number; width: number; height: number };
type PresenceSnapshot = { presence: Array<{ userId: string; availability: string; activity: string | null; outOfOffice: boolean; observedAt: number }> };

const HoverContext = createContext<HoverContextValue | null>(null);
const OPEN_DELAY_MS = 260;
const CLOSE_DELAY_MS = 210;
const CLOSE_ANIMATION_MS = 150;
const CARD_WIDTH = 340;
const CARD_HEIGHT = 447;
const SCHEDULE_CACHE_LIMIT = 48;
const SCHEDULE_CACHE_MS = 5 * 60_000;
const scheduleCache = new Map<string, { expiresAt: number; request: Promise<CalendarSchedule | null> }>();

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

export function UserProfileHoverProvider({ children, onShowMore, onAction, onQuickMessage }: ProfileHoverActions & { children: ReactNode }) {
  const accountId = useAuthStore((state) => state.status === "authenticated" ? state.currentUserProfile?.id : undefined);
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
    if (document.activeElement?.closest("[data-profile-hover-card]")) return;
    closeTimer.current = window.setTimeout(close, CLOSE_DELAY_MS);
  }, [close]);
  const openFor = useCallback((person: ProfileHoverPerson, target: HTMLElement, immediate = false) => {
    if (!usablePerson(person)) return;
    if (!immediate && document.activeElement?.closest("[data-profile-hover-card]")) return;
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

  useEffect(() => { dismiss(); }, [accountId, dismiss]);

  const contextValue = useMemo<HoverContextValue>(() => ({ openFor, scheduleClose }), [openFor, scheduleClose]);

  return <HoverContext.Provider value={contextValue}>
    {children}
    {card && createPortal(<ProfileHoverPopover
      key={card.person.id}
      card={card}
      onEnter={cancelClose}
      onLeave={scheduleClose}
      onDismiss={dismiss}
      onShowMore={onShowMore}
      onAction={onAction}
      onQuickMessage={onQuickMessage}
    />, document.body)}
  </HoverContext.Provider>;
}

function positionCard(anchor: DOMRect): HoverPosition {
  const margin = 10;
  const gap = 8;
  const width = Math.min(CARD_WIDTH, Math.max(0, window.innerWidth - margin * 2));
  const height = Math.min(CARD_HEIGHT, Math.max(0, window.innerHeight - margin * 2));
  const maxLeft = window.innerWidth - width - margin;
  const maxTop = window.innerHeight - height - margin;
  const left = Math.max(margin, Math.min(anchor.left + (anchor.width - width) / 2, maxLeft));
  const below = anchor.bottom + gap;
  const above = anchor.top - height - gap;
  if (below <= maxTop) return { top: Math.max(margin, below), left, width, height };
  if (above >= margin) return { top: Math.min(maxTop, above), left, width, height };

  const top = Math.max(margin, Math.min(anchor.top + (anchor.height - height) / 2, maxTop));
  const right = anchor.right + gap;
  const leftOfAnchor = anchor.left - width - gap;
  if (right <= maxLeft) return { top, left: Math.max(margin, right), width, height };
  if (leftOfAnchor >= margin) return { top, left: Math.min(maxLeft, leftOfAnchor), width, height };

  // Keep the header and scroll area usable when neither side can fit the card.
  return { top, left, width, height };
}

function ProfileHoverPopover({ card, onEnter, onLeave, onDismiss, onShowMore, onAction, onQuickMessage }: ProfileHoverActions & {
  card: HoverCardState;
  onEnter: () => void;
  onLeave: () => void;
  onDismiss: () => void;
}) {
  const { t } = useLocale();

  const titleId = useId();
  const popoverRef = useRef<HTMLElement>(null);
  const chatActionRef = useRef<HTMLButtonElement>(null);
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
  const mail = currentProfile?.mail?.trim() || "";
  const email = mail || currentProfile?.userPrincipalName?.trim() || "";
  const profilePerson: ProfileQuickMessageRecipient = { id: userId, displayName, address: currentProfile?.userPrincipalName?.trim() || email || undefined };
  const presenceValue = presence ? toAvatarPresence(presence.availability, presence.activity, presence.outOfOffice) : null;
  const presenceLabel = presenceValue ? t(`presence.status.${presenceValue}`) : "";
  const presenceLoadingText = t("profile-hover.presenceLoading");
  const presenceUnavailableText = t("profile-hover.presenceUnavailable");
  const profileUnavailableText = t("profile-hover.profileUnavailable");
  const linkedInUnavailableText = t("profile-hover.linkedin");
  const [anchor, setAnchor] = useState(card.anchor);

  useEffect(() => {
    let active = true;
    const cachedProfile = readCachedChatUserProfile(userId);
    setProfileResult({ id: userId, profile: cachedProfile, status: cachedProfile ? "success" : "loading", issue: "" });
    void loadChatUserProfile(userId).then((profile) => {
      if (active) setProfileResult({ id: userId, profile, status: "success", issue: "" });
    }).catch((error: unknown) => {
      if (!active) return;
      setProfileResult({ id: userId, profile: cachedProfile, status: cachedProfile ? "success" : "error", issue: readAppError(error, profileUnavailableText).message });
    });
    return () => { active = false; };
  }, [profileUnavailableText, retry, userId]);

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
        setPresenceIssue(readAppError(error, presenceUnavailableText).message);
      }
    }).finally(() => { if (active) setPresenceLoading(false); });
    return () => { active = false; };
  }, [presenceUnavailableText, userId]);

  useLayoutEffect(() => {
    const updatePosition = (event?: Event) => {
      if (event?.target instanceof Node && popoverRef.current?.contains(event.target)) return;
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

  const dismiss = useCallback(() => {
    if (popoverRef.current?.contains(document.activeElement)) card.target.focus();
    onDismiss();
  }, [card.target, onDismiss]);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.isComposing) {
        event.stopPropagation();
        dismiss();
      }
      if (event.key === "Tab" && !event.shiftKey && event.target === card.target) {
        event.preventDefault();
        chatActionRef.current?.focus();
      }
      if (event.key === "Tab" && event.shiftKey && event.target === chatActionRef.current && card.target.tabIndex >= 0) {
        event.preventDefault();
        card.target.focus();
      }
    };
    const dismissOnOutsidePress = (event: globalThis.PointerEvent) => {
      const target = event.target;
      if (target instanceof Node && !popoverRef.current?.contains(target) && !card.target.contains(target)) onDismiss();
    };
    window.addEventListener("keydown", handleKeyDown, true);
    window.addEventListener("pointerdown", dismissOnOutsidePress, true);
    return () => {
      window.removeEventListener("keydown", handleKeyDown, true);
      window.removeEventListener("pointerdown", dismissOnOutsidePress, true);
    };
  }, [card.target, dismiss, onDismiss]);

  const openChat = () => {
    onDismiss();
    onAction(profilePerson);
  };
  const showMore = (view: ProfileHoverView) => {
    onDismiss();
    onShowMore(profilePerson, view);
  };

  return <section
    ref={popoverRef}
    data-profile-hover-card
    className={`fixed z-[1300] flex origin-bottom flex-col overflow-hidden rounded-md border border-chat-row-hover-border bg-profile-dialog-background text-xs text-app-text shadow-xl ${card.phase === "closing" ? "animate-profile-hover-exit" : "animate-profile-hover-enter"} motion-reduce:animate-none [@media(max-height:420px)]:overflow-y-auto`}
    style={positionCard(anchor)}
    role="dialog"
    aria-modal="false"
    aria-labelledby={titleId}
    onPointerEnter={onEnter}
    onPointerLeave={(event) => {
      if (!event.currentTarget.contains(document.activeElement)) onLeave();
    }}
    onFocusCapture={onEnter}
    onBlurCapture={(event) => {
      if (event.relatedTarget === card.target || (event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget))) return;
      if (event.currentTarget.matches(":hover")) return;
      onLeave();
    }}
  >
    <header className="shrink-0 border-b border-line">
      <div className="flex items-center gap-4 px-4 pb-2 pt-5">
        <div className="relative grid size-18 shrink-0 place-items-center rounded-full bg-surface-3 text-xl font-semibold text-muted max-[350px]:size-14">
          <ProfilePhoto userId={userId} displayName={displayName} />
          {(presenceValue || presenceLoading) && <span className="absolute -bottom-0.5 -right-0.5 z-10 grid size-5 place-items-center rounded-full bg-profile-dialog-background ring-2 ring-profile-dialog-background">
            {presenceValue ? <PresenceIndicator presence={presenceValue} label={presenceLabel} variant="profile" ringClassName="border-profile-dialog-background" />
              : <span className="size-4 animate-pulse rounded-full bg-surface-3 motion-reduce:animate-none" aria-hidden="true" />}
          </span>}
        </div>
        <div className="min-w-0 flex-1">
          <h2 id={titleId} className="truncate text-sm font-semibold leading-5 text-chat-row-unread" title={displayName}>{displayName}</h2>
          {(department || title) ? <p className="mt-1 truncate text-xs text-muted" title={department || title}>{department || title}</p>
            : loading && <span className="mt-1 block h-3 w-24 max-w-full animate-pulse rounded bg-surface-3 motion-reduce:animate-none" aria-hidden="true" />}
        </div>
      </div>
      <div className="flex items-center gap-1.5 px-4 pb-3 pt-0.5" role="group" aria-label={t("profile-hover.profileActions")}>
        <ActionButton buttonRef={chatActionRef} label={t("profile-hover.chat")} onClick={openChat} icon={<ChatRegular fontSize={24} aria-hidden="true" />} />
        <ActionButton label={t("profile-hover.org")} onClick={() => showMore("organization")} icon={<OrganizationRegular fontSize={24} aria-hidden="true" />} />
        <ActionButton label={t("profile-hover.videoUnavailable")} icon={<VideoRegular fontSize={24} aria-hidden="true" />} />
        <ActionButton label={t("profile-hover.audioUnavailable")} icon={<CallRegular fontSize={24} aria-hidden="true" />} />
        <ActionButton label={linkedInUnavailableText} icon={<LinkedInMark />} />
      </div>
    </header>

    <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-3.5 [scrollbar-color:var(--muted-2)_transparent] [scrollbar-gutter:stable] [scrollbar-width:thin] [@media(max-height:420px)]:flex-none [@media(max-height:420px)]:overflow-visible">
      <QuickProfileMessage recipient={profilePerson} onSend={onQuickMessage} />
      <ProfileAvailability
        mail={mail}
        presence={presenceValue}
        presenceLoading={presenceLoading}
        label={presenceLabel || (presenceLoading ? presenceLoadingText : presenceIssue || presenceUnavailableText)}
      />

      <section className="px-1.5 py-3">
        <h3 className="font-semibold">
          <button type="button" className="inline-flex min-h-7 cursor-pointer items-center gap-1 rounded-sm text-chat-row-unread hover:text-link" onClick={() => showMore("profile")}>
            {t("profile-hover.profile")}<ChevronRightRegular fontSize={14} aria-hidden="true" />
          </button>
        </h3>
        {(email || loading) && <div className="mt-2 flex items-center gap-2.5">
          <MailRegular fontSize={16} className="shrink-0 text-muted" aria-hidden="true" />
          {email ? <a className="min-w-0 cursor-pointer rounded-sm text-link wrap-anywhere hover:underline" href={`mailto:${encodeURIComponent(email).replace("%40", "@")}`}>{email}</a>
            : <span className="h-4 w-40 max-w-full animate-pulse rounded bg-surface-3" role="status" aria-label={t("profile-hover.profileLoading")} />}
        </div>}
        {department && title && title !== department && <div className="mt-2 flex items-start gap-2.5 text-muted">
          <BriefcaseRegular fontSize={16} className="shrink-0" aria-hidden="true" />
          <p className="min-w-0 wrap-break-word">{title}</p>
        </div>}
        {!issue && !email && !department && !title && !loading && <p className="mt-3 text-muted">{t("profile-hover.noContact")}</p>}
        {issue && !currentProfile && <div className="mt-3 flex flex-wrap items-center gap-2 rounded-md border border-line px-3 py-2 text-muted" role="status">
          <p>{profileUnavailableText}</p>
          <button type="button" className="inline-flex min-h-8 cursor-pointer items-center gap-1.5 rounded-sm text-link hover:underline" onClick={() => setRetry((value) => value + 1)}><ArrowClockwiseRegular fontSize={14} aria-hidden="true" />{t("profile-hover.retry")}</button>
        </div>}
        <button type="button" className="mt-2 min-h-7 cursor-pointer rounded-sm font-medium text-link hover:underline" onClick={() => showMore("overview")}>{t("profile-hover.showMore")}</button>
      </section>

      <section className="border-t border-line px-1.5 pt-3">
        <h3 className="flex items-center gap-2 font-semibold"><LinkedInMark />{t("profile-hover.linkedinTitle")}</h3>
        <p className="mt-1 text-muted">{t("profile-hover.notProvided")}</p>
      </section>
    </div>
  </section>;
}

function readProfileSchedule(key: string, mail: string) {
  const now = Date.now();
  const cached = scheduleCache.get(key);
  if (cached && cached.expiresAt > now) return cached.request;
  const start = dayjs.utc(now).subtract(1, "minute");
  const end = start.add(1, "day");
  const request = loadCalendarAvailability([mail], start.toISOString(), end.toISOString())
    .then(({ schedules }) => schedules.find((schedule) => schedule.email.toLowerCase() === mail) ?? null)
    .catch(() => null);
  scheduleCache.delete(key);
  if (scheduleCache.size >= SCHEDULE_CACHE_LIMIT) {
    const oldest = scheduleCache.keys().next().value;
    if (oldest) scheduleCache.delete(oldest);
  }
  scheduleCache.set(key, { expiresAt: now + SCHEDULE_CACHE_MS, request });
  return request;
}

function ProfileAvailability({ mail, presence, presenceLoading, label }: {
  mail: string;
  presence: AvatarPresence | null;
  presenceLoading: boolean;
  label: string;
}) {
  const { t, formatDate, formatTime, formatNumber, timeZone: accountTimeZone } = useLocale();
  const accountId = useAuthStore((state) => state.status === "authenticated" && state.profileVerified ? state.currentUserProfile?.id : undefined);
  const address = mail.toLowerCase();
  const key = accountId && address.includes("@") ? `${accountId}:${address}` : "";
  const [scheduleResult, setScheduleResult] = useState<{ key: string; schedule: CalendarSchedule | null }>();
  const schedule = scheduleResult?.key === key ? scheduleResult.schedule : null;
  const [now, setNow] = useState(Date.now);

  useEffect(() => {
    if (!key) return;
    let active = true;
    void readProfileSchedule(key, address).then((result) => {
      if (active) setScheduleResult({ key, schedule: result });
    });
    return () => { active = false; };
  }, [address, key]);

  useEffect(() => {
    let timer: number;
    const updateClock = () => {
      const currentTime = Date.now();
      setNow(currentTime);
      timer = window.setTimeout(updateClock, 60_000 - currentTime % 60_000);
    };
    updateClock();
    return () => window.clearTimeout(timer);
  }, []);

  const workingHours = schedule?.workingHours;
  const timeZone = profileTimeZone(workingHours?.timeZone);
  const time = formatTime(now, { hour: "numeric", minute: "2-digit", timeZone });
  const difference = timeZone ? profileTimeZoneOffsetMinutes(timeZone, now, accountTimeZone) : null;
  const localTimeLabel = difference === null ? t("profile-hover.localTime", { time })
    : difference === 0 ? t("profile-hover.sameLocalTime", { time })
      : t(difference > 0 ? "profile-hover.timeAhead" : "profile-hover.timeBehind", {
        time,
        difference: formatNumber(Math.abs(difference) / 60, { style: "unit", unit: "hour", unitDisplay: "short", maximumFractionDigits: 2 }),
      });
  const busyUntil = schedule ? profileCalendarBusyUntil(schedule, now) : null;
  const workingHoursLabel = workingHours ? t("profile-hover.workingHours", {
    start: formatTime(`1970-01-01T${workingHours.startTime}Z`, { hour: "numeric", minute: "2-digit", timeZone: "UTC" }),
    end: formatTime(`1970-01-01T${workingHours.endTime}Z`, { hour: "numeric", minute: "2-digit", timeZone: "UTC" }),
  }) : "";

  return <section className="rounded-sm border border-chat-row-hover-border px-2.5" aria-label={t("profile-hover.availability")}>
    <div className="flex items-start gap-2.5 py-2.5">
      <span className="grid size-4 shrink-0 place-items-center" aria-hidden="true">
        {presence ? <PresenceIndicator presence={presence} label={label} variant="status" />
          : <span className={`size-3.5 rounded-full ${presenceLoading ? "animate-pulse bg-surface-3 motion-reduce:animate-none" : "border-2 border-muted"}`} />}
      </span>
      <div className="min-w-0 wrap-break-word">
        <p className="font-semibold text-chat-row-unread">{label}</p>
        {busyUntil && <p className="mt-0.5 text-muted">{t("profile-hover.calendarBusyUntil", {
          time: formatDate(busyUntil, { dateStyle: "short", timeStyle: "short" }),
        })}</p>}
        {workingHoursLabel && <p className="mt-0.5 text-muted">{workingHoursLabel}</p>}
        {presence && !busyUntil && !workingHoursLabel && <p className="mt-0.5 text-muted">{t("profile-hover.currentPresence")}</p>}
      </div>
    </div>
    <div className="flex items-center gap-2.5 border-t border-line py-2.5">
      <ClockRegular fontSize={16} className="shrink-0 text-muted" aria-hidden="true" />
      <p>{localTimeLabel}</p>
    </div>
  </section>;
}

function QuickProfileMessage({ recipient, onSend }: { recipient: ProfileQuickMessageRecipient; onSend: ProfileHoverActions["onQuickMessage"] }) {
  const { t } = useLocale();
  const ownId = useAuthStore((state) => state.currentUserProfile?.id);
  const [draft, setDraft] = useState("");
  const [status, setStatus] = useState<"idle" | "sending" | "sent" | "error">("idle");
  const [issue, setIssue] = useState("");
  const submitting = useRef(false);
  const placeholder = t("profile-hover.quickMessage");
  const sendLabel = t("profile-hover.sendQuickMessage");
  if (ownId && normalizeTeamsIdentity(recipient.id) === normalizeTeamsIdentity(ownId)) return null;

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const body = draft.trim();
    if (submitting.current || !body) return;
    submitting.current = true;
    setIssue("");
    setStatus("sending");
    try {
      await onSend(recipient, body);
      setDraft("");
      setStatus("sent");
    } catch (error) {
      const failure = readAppError(error, t("profile-hover.quickMessageFailed"));
      const deliveryUncertain = !failure.code || failure.code === "write_interrupted" || failure.code === "connection_lost" || failure.code === "browser_protocol";
      setIssue(deliveryUncertain ? t("profile-hover.quickMessageUnconfirmed") : failure.message);
      setStatus("error");
    } finally {
      submitting.current = false;
    }
  };

  return <form className="mb-3" onSubmit={submit} aria-label={placeholder}>
    <div className="flex items-center gap-2">
      <input
        type="text"
        className="h-8 w-full min-w-0 rounded-sm border border-line bg-surface-1 px-2.5 text-app-text placeholder:text-muted"
        aria-label={placeholder}
        placeholder={placeholder}
        value={draft}
        readOnly={status === "sending"}
        onChange={(event) => {
          setDraft(event.target.value);
          setStatus("idle");
          setIssue("");
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter" && event.nativeEvent.isComposing) event.preventDefault();
        }}
      />
      <button
        type="submit"
        className="grid size-8 shrink-0 place-items-center rounded-sm bg-brand-wash text-brand-bright enabled:cursor-pointer enabled:hover:bg-surface-3 disabled:cursor-not-allowed disabled:opacity-55"
        disabled={!draft.trim() || status === "sending"}
        aria-label={sendLabel}
        title={sendLabel}
      >
        {status === "sending" ? <SpinnerIosRegular fontSize={16} className="animate-spin motion-reduce:animate-none" aria-hidden="true" /> : <ArrowUpRegular fontSize={17} aria-hidden="true" />}
      </button>
    </div>
    <div role="status" className="empty:hidden">
      {status === "sending" && <p className="mt-1.5 text-muted">{t("profile-hover.quickMessageSending")}</p>}
      {status === "sent" && <p className="mt-1.5 text-good">{t("profile-hover.quickMessageSent")}</p>}
    </div>
    {issue && <p className="mt-1.5 text-danger" role="alert">{issue}</p>}
  </form>;
}

function ActionButton({ buttonRef, icon, label, onClick }: { buttonRef?: Ref<HTMLButtonElement>; icon: ReactNode; label: string; onClick?: () => void }) {
  return <span title={label} className="inline-flex shrink-0">
    <button ref={buttonRef} type="button" className="grid size-8 place-items-center rounded-sm text-muted transition-colors enabled:cursor-pointer enabled:hover:bg-brand-wash enabled:hover:text-app-text disabled:cursor-not-allowed disabled:opacity-55 [&_svg]:size-[17px] [&_svg]:stroke-[1.6]" aria-label={label} disabled={!onClick} onClick={onClick}>{icon}</button>
  </span>;
}

function LinkedInMark() {
  return <span aria-hidden="true" className="grid size-4 shrink-0 place-items-center rounded-xs bg-microsoft-blue text-[10px] font-bold leading-none text-text-on-accent">in</span>;
}
