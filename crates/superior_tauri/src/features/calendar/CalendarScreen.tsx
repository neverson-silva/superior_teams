import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { Dayjs } from "dayjs";
import {
  AddRegular,
  ArrowClockwiseRegular,
  ArrowUpRightRegular,
  CalendarMonthRegular,
  CheckmarkRegular,
  ChevronLeftRegular,
  ChevronRightRegular,
  ClipboardRegular,
  ClockRegular,
  DeleteRegular,
  DismissRegular,
  LinkRegular,
  LocationRegular,
  SpinnerIosRegular,
  VideoRegular,
} from "@fluentui/react-icons";
import { CalendarDialog } from "./CalendarDialog";
import { CalendarAttendanceDialog } from "./CalendarAttendanceDialog";
import { CalendarTranscriptDialog } from "./CalendarTranscriptDialog";
import { MiniMonth } from "./MiniMonth";
import { ScheduleMeetingDialog } from "./ScheduleMeetingDialog";
import { CalendarEventPopover } from "./CalendarEventPopover";
import { CalendarEventContextMenu } from "./CalendarEventContextMenu";
import { calendarEventAppearance } from "./calendarEventAppearance";
import { createInstantMeeting, openMeetingPrejoinWindow, openPendingInstantMeetingPrejoinWindow, prepareInstantMeeting, resolveMeetingTitle, type InstantMeeting, type PendingMeetingPrejoin } from "../meeting/meeting";

import { WeekGrid } from "./WeekGrid";
import { MonthGrid } from "./MonthGrid";
import { useAppStore } from "../../stores/app.store";
import { useAuthStore } from "../../stores/auth.store";
import { accountDate, accountDayBoundary, dayjs } from "../../lib/date-time";

import {
  addDays, addMonths, calendarEventDayRange, calendarIssue, compareCalendarEventStart, deleteCalendarEvent, duplicateCalendarEvent, eventDayBounds, forwardCalendarEvent, loadCachedCalendarRange, loadCalendarCategories, localDateKey, monthGridDayCount, monthGridStart, parseLocalDateKey, respondToCalendarEvent, syncCalendarRangeToCache, updateCalendarPersonalFields, weekStart,
  type CalendarResponse,
  type CalendarCategory, type CalendarEvent, type CalendarRange,
} from "./calendar";

const noEvents: CalendarEvent[] = [];

export function CalendarScreen({ onOpenChat, active = true, navigationRequest = null, onNavigationHandled }: {
  onOpenChat: (chatId: string, messageId?: string) => void;
  active?: boolean;
  navigationRequest?: { eventId: string; startsAt: string; allDay?: boolean; requestId: string } | null;
  onNavigationHandled?: (requestId: string) => void;
}) {
  const { t, locale, timeZone, formatDate, formatTime, formatNumber } = useLocale();

  const view = useAppStore((state) => state.calendarView);
  const setView = useAppStore((state) => state.setCalendarView);
  const [today, setToday] = useState(() => ({ timeZone, key: localDateKey(accountDate(undefined, timeZone)) }));
  const todayKey = today.timeZone === timeZone ? today.key : localDateKey(accountDate(undefined, timeZone));
  const [browsedDateKey, setBrowsedDateKey] = useState<string | null>(null);
  const selectedDateKey = browsedDateKey ?? todayKey;
  const selectedDay = useMemo(() => parseLocalDateKey(selectedDateKey, timeZone), [selectedDateKey, timeZone]);
  const week = useMemo(() => weekStart(selectedDay, locale, timeZone), [selectedDay, locale, timeZone]);
  const accountId = useAuthStore((state) => state.currentUserProfile?.id ?? "");
  const currentUserName = useAuthStore((state) => state.currentUserProfile?.displayName?.trim() ?? "");
  const [attempt, setAttempt] = useState(0);
  const [forceRefreshAttempt, setForceRefreshAttempt] = useState<number | null>(null);
  const [calendar, setCalendar] = useState<{ key: string; data: CalendarRange }>();
  const [loading, setLoading] = useState<{ key: string }>();
  const [failure, setFailure] = useState<{ key: string; message: string }>();
  const [selected, setSelected] = useState<CalendarEvent | null>(null);
  const [selectedAnchor, setSelectedAnchor] = useState<HTMLElement | null>(null);
  const [created, setCreated] = useState<CalendarEvent | null>(null);
  const [joinIssue, setJoinIssue] = useState("");
  const [transcriptJoinUrl, setTranscriptJoinUrl] = useState<string | null>(null);
  const [attendanceJoinUrl, setAttendanceJoinUrl] = useState<string | null>(null);
  const [cancelTarget, setCancelTarget] = useState<CalendarEvent | null>(null);
  const [cancelIssue, setCancelIssue] = useState("");
  const [cancelPending, setCancelPending] = useState(false);
  const [responsePending, setResponsePending] = useState(false);
  const [scheduling, setScheduling] = useState(false);
  const [quickMeetingAction, setQuickMeetingAction] = useState<"start" | "link" | null>(null);
  const quickMeetingPending = quickMeetingAction !== null;
  const [quickMeetingIssue, setQuickMeetingIssue] = useState("");
  const [quickMeetingOpen, setQuickMeetingOpen] = useState(false);
  const [quickMeetingTitle, setQuickMeetingTitle] = useState("");
  const [quickMeeting, setQuickMeeting] = useState<InstantMeeting | null>(null);
  const [quickMeetingCopied, setQuickMeetingCopied] = useState(false);
  const [editingEvent, setEditingEvent] = useState<CalendarEvent | null>(null);
  const [contextEvent, setContextEvent] = useState<{ event: CalendarEvent; x: number; y: number } | null>(null);
  const [categories, setCategories] = useState<CalendarCategory[]>([]);
  const [categoriesLoading, setCategoriesLoading] = useState(false);
  const categoriesRequested = useRef(false);
  const pendingSearchNavigationRef = useRef<{ requestId: string; timeZone: string } | null>(null);
  const reload = () => {
    const nextAttempt = attempt + 1;
    setForceRefreshAttempt(nextAttempt);
    setAttempt(nextAttempt);
  };
  const dayCount = view === "month" ? monthGridDayCount(selectedDay, locale) : view === "day" ? 1 : 7;
  const rangeStart = useMemo(() => view === "month" ? monthGridStart(selectedDay, locale, timeZone) : view === "day" ? selectedDay : week, [view, selectedDay, week, locale, timeZone]);
  const rangeEnd = useMemo(() => addDays(rangeStart, dayCount, timeZone), [rangeStart, dayCount, timeZone]);
  const startsAt = rangeStart.toISOString();
  const endsAt = rangeEnd.toISOString();
  const rangeKey = `${accountId}:${startsAt}:${endsAt}`;
  const requestKey = `${rangeKey}:${attempt}`;
  const forceRefresh = forceRefreshAttempt === attempt;
  const result = calendar?.key === rangeKey ? calendar.data : undefined;
  const issue = failure?.key === requestKey ? failure.message : "";
  // Treat an uncached range as loading on the first render, before the effect
  // starts, so the empty-state message never flashes while SQLite is queried.
  const pending = (!result && !issue) || loading?.key === requestKey;
  const days = useMemo(() => Array.from({ length: dayCount }, (_, index) => index === 0 ? rangeStart : addDays(rangeStart, index, timeZone)), [dayCount, rangeStart, timeZone]);
  const selectedEvent = selected && (result?.events.find((event) => event.id === selected.id) ?? selected);

  useLayoutEffect(() => {
    if (!active) return;
    let midnightTimer: number | undefined;
    const refreshToday = () => {
      window.clearTimeout(midnightTimer);
      const now = accountDate(undefined, timeZone);
      const key = localDateKey(now);
      setToday((previous) => previous.timeZone === timeZone && previous.key === key ? previous : { timeZone, key });
      midnightTimer = window.setTimeout(refreshToday, accountDayBoundary(key, true, timeZone).valueOf() - now.valueOf());
    };
    refreshToday();
    window.addEventListener("focus", refreshToday);
    document.addEventListener("visibilitychange", refreshToday);
    return () => {
      window.clearTimeout(midnightTimer);
      window.removeEventListener("focus", refreshToday);
      document.removeEventListener("visibilitychange", refreshToday);
    };
  }, [active, timeZone]);

  useEffect(() => {
    if (active) void prepareInstantMeeting().catch(() => {});
  }, [active, accountId]);

  const navigationDateKey = navigationRequest ? navigationRequest.allDay
    ? navigationRequest.startsAt.slice(0, 10)
    : localDateKey(accountDate(navigationRequest.startsAt, timeZone)) : null;

  useEffect(() => {
    if (!navigationRequest || !navigationDateKey || !active) return;
    const current = pendingSearchNavigationRef.current;
    if (current?.requestId === navigationRequest.requestId && current.timeZone === timeZone) return;
    pendingSearchNavigationRef.current = { requestId: navigationRequest.requestId, timeZone };
    setView("day");
    setBrowsedDateKey(navigationDateKey);
  }, [active, navigationRequest?.requestId, navigationDateKey, timeZone]);

  useEffect(() => {
    if (!contextEvent || categoriesRequested.current) return;
    categoriesRequested.current = true;
    setCategoriesLoading(true);
    void loadCalendarCategories().then(setCategories).catch(() => setCategories([])).finally(() => setCategoriesLoading(false));
  }, [contextEvent]);

  useEffect(() => {
    if (!active) return;
    let current = true;
    setLoading({ key: requestKey });
    setFailure((current) => current?.key === requestKey ? undefined : current);

    // Render the local SQLite snapshot first. A fresh snapshot ends this pass;
    // stale or missing ranges refresh in the background.
    void (async () => {
      try {
        const cached = await loadCachedCalendarRange(rangeStart, rangeEnd);
        if (!current) return;
        if (cached) {
          setCalendar({ key: rangeKey, data: cached.range });
          if (cached.fresh && !forceRefresh) {
            setLoading((loadingState) => loadingState?.key === requestKey ? undefined : loadingState);
            return;
          }
        }
      } catch {
        // A local cache read failure should not prevent the remote refresh.
      }

      try {
        // The native command persists the response directly to SQLite and
        // returns only a small summary. Read the bounded visible range back
        // from SQLite after it finishes, avoiding a second in-memory snapshot.
        await syncCalendarRangeToCache(rangeStart, rangeEnd, forceRefresh);
        if (!current) return;
        const refreshed = await loadCachedCalendarRange(rangeStart, rangeEnd);
        if (!current) return;
        if (refreshed) setCalendar({ key: rangeKey, data: refreshed.range });
        setCreated((event) => event && refreshed?.range.events.some((item) => item.id === event.id) ? null : event);
        if (forceRefresh) setForceRefreshAttempt(null);
        setFailure((current) => current?.key === requestKey ? undefined : current);
      } catch (error: unknown) {
        if (current) {
          // Keep a valid local snapshot visible on transient provider failures.
          setFailure({ key: requestKey, message: calendarIssue(error, t("calendar-screen.issueLoad")) });
        }
      } finally {
        if (current) setLoading((loadingState) => loadingState?.key === requestKey ? undefined : loadingState);
      }
    })();

    return () => { current = false; };
  }, [active, forceRefresh, requestKey, rangeKey, accountId, startsAt, endsAt, t("calendar-screen.issueLoad")]);

  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") setAttempt((value) => value + 1);
    }, 5 * 60 * 1000);
    return () => window.clearInterval(timer);
  }, [active]);

  const events = useMemo(() => {
    const synced = result?.events ?? noEvents;
    if (!created || synced.some((event) => event.id === created.id)) return synced;
    const [start] = eventDayBounds(created, timeZone);
    return start.valueOf() >= rangeStart.valueOf() && start.valueOf() < rangeEnd.valueOf() ? [...synced, created] : synced;
  }, [created, result, rangeStart, rangeEnd, timeZone]);
  const eventRanges = useMemo(() => events.map((event) => calendarEventDayRange(event, timeZone)), [events, timeZone]);

  useEffect(() => {
    const request = navigationRequest;
    if (!request || !active || pendingSearchNavigationRef.current?.requestId !== request.requestId || pending) return;
    if (selectedDateKey !== navigationDateKey) return;
    const event = events.find((item) => item.id === request.eventId);
    if (event) select(event);
    pendingSearchNavigationRef.current = null;
    onNavigationHandled?.(request.requestId);
  }, [active, selectedDateKey, events, navigationRequest?.requestId, navigationDateKey, onNavigationHandled, pending]);

  const now = dayjs.utc().valueOf();
  const nextEvents = eventRanges
    .filter(({ event, end }) => !event.cancelled && end.valueOf() > now)
    .sort((a, b) => compareCalendarEventStart(a.event, b.event))
    .slice(0, 4);
  const clockTime = (date: Dayjs) => formatTime(date, { hour: "2-digit", minute: "2-digit" });

  function select(event: CalendarEvent, anchor?: HTMLElement) {
    setJoinIssue("");
    setSelected(event);
    setSelectedAnchor(anchor ?? null);
  }

  function closeSelected(restoreFocus = false) {
    if (restoreFocus) selectedAnchor?.focus();
    setSelected(null);
    setSelectedAnchor(null);
  }

  function navigateToDate(day: Dayjs) {
    setBrowsedDateKey(localDateKey(day));
  }

  function navigateToToday() {
    setToday({ timeZone, key: localDateKey(accountDate(undefined, timeZone)) });
    setBrowsedDateKey(null);
  }

  function navigatePeriod(direction: -1 | 1) {
    const next = view === "month" ? addMonths(selectedDay, direction, timeZone) : addDays(selectedDay, direction * (view === "week" ? 7 : 1), timeZone);
    navigateToDate(next);
  }

  function showQuickMeetingError(error: unknown) {
    setQuickMeetingIssue(calendarIssue(error, t("meeting.quickMeetingFailed")));
  }

  function startMeetingNow() {
    if (quickMeetingPending) return;

    setQuickMeetingOpen(true);
    setQuickMeetingTitle(resolveMeetingTitle(currentUserName ? t("meeting.quickMeetingDefaultName", { name: currentUserName }) : t("meeting.instantTitle"), currentUserName));
    setQuickMeeting(null);
    setQuickMeetingCopied(false);
    setQuickMeetingIssue("");
  }

  async function createQuickMeeting(action: "start" | "link") {
    const title = quickMeetingTitle.trim();
    if (!title || quickMeetingPending) return;
    setQuickMeetingAction(action);
    setQuickMeetingIssue("");
    setQuickMeetingCopied(false);
    let pendingPrejoin: PendingMeetingPrejoin | null = null;
    try {
      if (action === "start") {
        pendingPrejoin = openPendingInstantMeetingPrejoinWindow(title);
        const meetingRequest = createInstantMeeting(title);
        const [meeting] = await Promise.all([meetingRequest, pendingPrejoin.ready]);
        await pendingPrejoin.complete(meeting);
        setQuickMeetingOpen(false);
        return;
      }

      const meeting = await createInstantMeeting(title);
      setQuickMeeting(meeting);
      try {
        await navigator.clipboard.writeText(meeting.joinUrl);
        setQuickMeetingCopied(true);
      } catch {
        // Keep the generated URL visible so it can be copied manually.
        setQuickMeetingIssue(t("meeting.quickMeetingCopyFailed"));
      }
    } catch (error) {
      if (pendingPrejoin) void pendingPrejoin.close();
      showQuickMeetingError(error);
    } finally {
      setQuickMeetingAction(null);
    }
  }

  async function copyQuickMeetingLink() {
    if (!quickMeeting) return;
    try {
      await navigator.clipboard.writeText(quickMeeting.joinUrl);
      setQuickMeetingCopied(true);
    } catch {
      setQuickMeetingIssue(t("meeting.quickMeetingCopyFailed"));
    }
  }

  const periodTitle = titleCaseFirst(view === "month" ? formatDate(selectedDay, { month: "long", year: "numeric" }) : view === "day" ? formatDate(selectedDay, { weekday: "long", day: "numeric", month: "long", year: "numeric" }) : formatDateRange(days[0], days[days.length - 1], formatDate, formatNumber), locale);

  function meetingCreated(event: CalendarEvent) {
    const [start] = eventDayBounds(event, timeZone);
    setCreated(event);
    navigateToDate(start);
    setScheduling(false);
    select(event);
    reload();
  }

  function meetingUpdated(event: CalendarEvent) {
    setCalendar((current) => current ? {
      ...current,
      data: { ...current.data, events: current.data.events.map((item) => item.id === event.id ? event : item) },
    } : current);
    setCreated((current) => current?.id === event.id ? event : current);
    setEditingEvent(null);
    navigateToDate(eventDayBounds(event, timeZone)[0]);
    select(event);
    reload();
  }

  async function joinMeeting(url: string, title: string) {
    setJoinIssue("");
    try {
      await openMeetingPrejoinWindow(title, url);
    } catch (error) {
      setJoinIssue(calendarIssue(error, t("calendar-screen.issueOpenMeeting")));
    }
  }

  async function updatePersonalFields(input: { showAs?: string; categories?: string[]; sensitivity?: string }) {
    if (!contextEvent) return;
    const updated = await updateCalendarPersonalFields({ eventId: contextEvent.event.id, ...input });
    setCalendar((current) => current ? { ...current, data: { ...current.data, events: current.data.events.map((item) => item.id === updated.id ? updated : item) } } : current);
    setCreated((current) => current?.id === updated.id ? updated : current);
    setSelected((current) => current?.id === updated.id ? updated : current);
    setContextEvent(null);
    reload();
  }

  async function duplicateEvent() {
    if (!contextEvent) return;
    const copy = await duplicateCalendarEvent(contextEvent.event.id);
    setContextEvent(null);
    meetingCreated(copy);
  }

  function printEvent(event: CalendarEvent) {
    const popup = window.open("", "_blank", "popup,width=760,height=640");
    if (!popup) return;
    const escape = (value: string) => value.replace(/[&<>\"']/g, (character) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;", "'": "&#39;" })[character]!);
    const [start, end] = eventDayBounds(event, timeZone);
    const time = (value: Dayjs) => formatDate(value, { dateStyle: "full", timeStyle: event.allDay ? undefined : "short" });

    popup.document.write(`<!doctype html><html lang="${locale}"><meta charset="utf-8"><title>${escape(event.title)}</title><style>body{font:16px system-ui,sans-serif;max-width:720px;margin:48px auto}h1{font-size:24px}p{line-height:1.5}.meta{opacity:.7}</style><h1>${escape(event.title)}</h1><p class="meta">${escape(time(start))}${event.allDay ? ` · ${t("calendar-screen.allDay")}` : ` – ${escape(time(end))}`}</p>${event.location ? `<p>${t("calendar-screen.location")}: ${escape(event.location)}</p>` : ""}${event.description ? `<p>${escape(event.description).replace(/\n/g, "<br>")}</p>` : ""}<script>window.onload=()=>window.print()</script></html>`);
    popup.document.close();
  }

  function saveEventIcs(event: CalendarEvent) {
    const escape = (value: string) => value.replace(/\\/g, "\\\\").replace(/\r?\n/g, "\\n").replace(/,/g, "\\,").replace(/;/g, "\\;");
    const stamp = (value?: string) => dayjs.utc(value).format("YYYYMMDD[T]HHmmss[Z]");
    const dateStamp = (value: string) => dayjs.utc(value.slice(0, 10)).format("YYYYMMDD");
    const start = event.allDay ? `;VALUE=DATE:${dateStamp(event.startsAt)}` : `:${stamp(event.startsAt)}`;
    const end = event.allDay ? `;VALUE=DATE:${dateStamp(event.endsAt)}` : `:${stamp(event.endsAt)}`;
    const lines = ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//SuperiorTeams//Calendar//", "CALSCALE:GREGORIAN", "BEGIN:VEVENT", `UID:${escape(event.id)}`, `DTSTAMP:${stamp()}`, `DTSTART${start}`, `DTEND${end}`, `SUMMARY:${escape(event.title)}`];
    if (event.description) lines.push(`DESCRIPTION:${escape(event.description)}`);
    if (event.location) lines.push(`LOCATION:${escape(event.location)}`);
    if (event.joinUrl) lines.push(`URL:${escape(event.joinUrl)}`);
    if (event.categories.length) lines.push(`CATEGORIES:${event.categories.map(escape).join(",")}`);
    lines.push(`CLASS:${event.sensitivity === "private" ? "PRIVATE" : event.sensitivity === "confidential" ? "CONFIDENTIAL" : "PUBLIC"}`, "END:VEVENT", "END:VCALENDAR");
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([lines.join("\r\n") + "\r\n"], { type: "text/calendar;charset=utf-8" }));
    link.download = `${event.title.replace(/[^\p{L}\p{N}._-]+/gu, "-").slice(0, 80) || "evento"}.ics`;
    link.click();
    window.setTimeout(() => URL.revokeObjectURL(link.href), 1000);
    setContextEvent(null);
  }

  async function respond(response: CalendarResponse, comment: string, sendEmail: boolean, responseEventId?: string) {
    if (!selectedEvent || responsePending) return;
    setResponsePending(true);
    setJoinIssue("");
    try {
      await respondToCalendarEvent(responseEventId ?? selectedEvent.id, response, comment, sendEmail);
      const responseStatus = response === "accept" ? "accepted" : response === "decline" ? "declined" : "tentativelyAccepted";
      setCalendar((current) => current ? {
        ...current,
        data: { ...current.data, events: current.data.events.map((event) => event.id === selectedEvent.id ? { ...event, response: responseStatus } : event) },
      } : current);
      setSelected((current) => current?.id === selectedEvent.id ? { ...current, response: responseStatus } : current);
      reload();
    } catch (error) {
      setJoinIssue(calendarIssue(error, t("calendar-screen.issueRespond")));
    } finally {
      setResponsePending(false);
    }
  }

  async function confirmDeleteEvent() {
    if (!cancelTarget || cancelPending) return;
    setCancelPending(true);
    setCancelIssue("");
    try {
      await deleteCalendarEvent(cancelTarget.id);
      setCalendar((current) => current ? {
        ...current,
        data: { ...current.data, events: current.data.events.filter((event) => event.id !== cancelTarget.id) },
      } : current);
      setCreated((current) => current?.id === cancelTarget.id ? null : current);
      setSelected((current) => current?.id === cancelTarget.id ? null : current);
      setCancelTarget(null);
    } catch (error) {
      setCancelIssue(calendarIssue(error, t("calendar-screen.issueDelete")));
    } finally {
      setCancelPending(false);
    }
  }

  const selectedEnd = addDays(selectedDay, 1, timeZone).valueOf();
  const dayEvents = eventRanges
    .filter(({ start, end }) => start.valueOf() < selectedEnd && end.valueOf() > selectedDay.valueOf())
    .sort((a, b) => compareCalendarEventStart(a.event, b.event));

  return (
    <section className="flex h-full min-h-0 w-full flex-col bg-surface-1" aria-label={t("calendar-screen.calendar")} onContextMenu={(e) => {
      const target = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-calendar-event-id]") : null;
      const event = target && events.find((item) => item.id === target.dataset.calendarEventId);
      if (!event) return;
      e.preventDefault();
      closeSelected();
      setContextEvent({ event, x: e.clientX, y: e.clientY });
    }}>
      <header className="z-10 flex min-h-[58px] shrink-0 flex-wrap items-center gap-2 border-b border-line bg-surface-1 px-4 py-2 shadow-sm max-[900px]:gap-1.5 max-[680px]:min-h-[88px]">
        <div className="mr-2 flex items-center gap-2 text-brand-bright">
          <CalendarMonthRegular fontSize={21} aria-hidden="true" />
          <h1 className="m-0 whitespace-nowrap text-[17px] font-semibold tracking-tight text-app-text">{t("calendar-screen.calendar")}</h1>
        </div>
        <div className="flex items-center rounded-lg border border-line bg-surface-1 p-0.5">
          <button type="button" className="h-8 cursor-pointer rounded-md px-3 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={navigateToToday}>{t("calendar-screen.today")}</button>
          <span className="mx-0.5 h-4 w-px bg-line" aria-hidden="true" />
          <button type="button" className="grid h-8 w-8 cursor-pointer place-items-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={t("calendar-screen.previousPeriod")} onClick={() => navigatePeriod(-1)}><ChevronLeftRegular fontSize={17} /></button>
          <button type="button" className="grid h-8 w-8 cursor-pointer place-items-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={t("calendar-screen.nextPeriod")} onClick={() => navigatePeriod(1)}><ChevronRightRegular fontSize={17} /></button>
        </div>
        <h2 className="m-0 min-w-0 truncate px-1 text-sm font-semibold text-app-text max-[680px]:order-5 max-[680px]:w-full">{periodTitle}</h2>
        <div className="flex-1" />
        <div className="flex items-center rounded-lg border border-line bg-surface-1 p-0.5" role="group" aria-label={t("calendar-screen.view")}>
          {([["week", t("calendar-screen.week")], ["month", t("calendar-screen.month")], ["day", t("calendar-screen.day")]] as const).map(([value, label]) => <button key={value} type="button" aria-pressed={view === value} onClick={() => setView(value)} className={`h-7 rounded-md px-2.5 text-[11px] font-medium transition-colors focus-visible:outline-2 focus-visible:outline-brand-bright ${view === value ? "bg-surface-3 text-app-text" : "text-muted hover:bg-surface-3 hover:text-app-text"}`}>{label}</button>)}
        </div>
        <button type="button" className="grid h-8 w-8 cursor-pointer place-items-center rounded-lg text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-50" aria-label={t("calendar-screen.refresh")} title={t("calendar-screen.refresh")} disabled={pending} onClick={reload}><ArrowClockwiseRegular fontSize={15} className={pending ? "animate-spin" : ""} /></button>
        <button type="button" className="inline-flex h-8 cursor-pointer items-center gap-2 rounded-lg px-3 text-xs font-medium text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-60 max-[680px]:w-8 max-[680px]:justify-center max-[680px]:px-0" aria-label={t("calendar-screen.startNow")} title={t("calendar-screen.startNow")} disabled={quickMeetingPending} onClick={() => void startMeetingNow()}>
          <VideoRegular fontSize={16} className={quickMeetingPending ? "animate-pulse" : ""} /><span className="max-[680px]:hidden">{t("calendar-screen.startNow")}</span>
        </button>
        <button type="button" className="inline-flex h-8 cursor-pointer items-center gap-2 rounded-lg border border-brand bg-brand px-3 text-xs font-semibold text-text-on-accent transition-colors hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright max-[680px]:w-8 max-[680px]:justify-center max-[680px]:px-0" aria-label={t("calendar-screen.newMeeting")} onClick={() => setScheduling(true)}>
          <AddRegular fontSize={16} /><span className="max-[680px]:hidden">{t("calendar-screen.newMeeting")}</span>
        </button>
      </header>
      {((issue && !result) || pending || result?.truncated) && (
        <div className={`flex min-h-8 shrink-0 items-center gap-2 border-b border-line px-4 text-xs ${issue ? "bg-danger-subtle text-danger" : "bg-surface-2 text-muted"}`} role={issue ? "alert" : "status"}>
          {pending && !issue && <ArrowClockwiseRegular fontSize={13} className="animate-spin" aria-hidden="true" />}
          {(issue && !result) || (pending ? (result ? t("calendar-screen.updating") : t("calendar-screen.loadingEvents")) : t("calendar-screen.truncated"))}
        </div>
      )}
      <div className={`grid min-h-0 flex-1 overflow-hidden bg-surface-1 ${view === "week" ? "grid-cols-1" : "grid-cols-[minmax(0,1fr)_260px] max-[1100px]:grid-cols-[minmax(0,1fr)_240px] max-[900px]:grid-cols-1"}`}>
        {view === "month" ? <MonthGrid days={days} ranges={eventRanges} selectedDay={selectedDay} selectedEventId={selectedEvent?.id} onSelect={select} onSelectDay={navigateToDate} /> : <WeekGrid days={days} ranges={eventRanges} onSelect={select} selectedEventId={selectedEvent?.id} selectedDay={selectedDay} onSelectDay={navigateToDate} showAllDayRow={view === "day"} />}
        {view !== "week" && <aside className="flex min-h-0 flex-col gap-4 overflow-y-auto border-l border-line bg-surface-1 p-4 max-[900px]:hidden" aria-label={t("calendar-screen.dayAgenda")}>
          <MiniMonth days={days} selectedDay={selectedDay} onSelect={navigateToDate} highlightDays={false} />
          <section className="flex flex-col gap-2" aria-labelledby="selected-day-heading">
            <header className="flex items-end justify-between gap-2">
              <div className="min-w-0">
            <p className="m-0 text-[10px] font-semibold uppercase tracking-[0.12em] text-muted">{t("calendar-screen.dayAgenda")}</p>
                <h3 id="selected-day-heading" className="mt-1 truncate text-[15px] font-semibold capitalize text-app-text">{formatDate(selectedDay, { weekday: "long", day: "numeric", month: "long" })}</h3>
              </div>
              <span className="shrink-0 rounded-full bg-surface-3 px-2 py-1 text-[10px] font-medium text-brand-bright">{dayEvents.length} {dayEvents.length === 1 ? t("calendar-screen.event") : t("calendar-screen.events")}</span>
            </header>
            {pending && dayEvents.length === 0 ? <p className="m-0 rounded-lg border border-line bg-surface-1 p-3 text-xs text-muted">{result ? t("calendar-screen.updating") : t("calendar-screen.loadingDay")}</p> : issue && !result ? <p className="m-0 rounded-lg border border-danger-border bg-danger-subtle p-3 text-xs text-danger">{t("calendar-screen.loadError")}</p> : dayEvents.length ? (
              <ul className="m-0 flex list-none flex-col gap-2 p-0">
                {dayEvents.map(({ event, start, end }) => { const appearance = calendarEventAppearance(event, locale); return <li key={event.id}>
                  <button type="button" data-calendar-event-id={event.id} aria-pressed={selectedEvent?.id === event.id} onClick={(e) => select(event, e.currentTarget)} className={`group flex w-full cursor-pointer items-start gap-2.5 rounded-lg border border-line p-3 text-left transition-colors hover:border-line hover:brightness-105 focus-visible:outline-2 focus-visible:outline-brand-bright ${appearance.fill} ${event.cancelled ? "opacity-60" : ""} ${selectedEvent?.id === event.id ? "ring-2 ring-brand-bright" : ""}`}>
                    {!event.allDay && appearance.pill && <span className={`mt-0.5 h-9 w-1 shrink-0 rounded-full ${appearance.pill}`} aria-hidden="true" />}
                    <span className="min-w-0 flex-1">
                      <span className={`block truncate text-[13px] font-semibold ${appearance.text} ${event.cancelled ? "line-through" : ""}`}>{event.title}</span>
                      <span className="mt-1 flex items-center gap-1 text-[11px] text-muted"><ClockRegular fontSize={12} />{event.allDay ? t("calendar-screen.allDay") : `${clockTime(start)} – ${clockTime(end)}`}</span>
                      {event.location && <span className="mt-1 flex items-center gap-1 truncate text-[10px] text-muted"><LocationRegular fontSize={11} />{event.location}</span>}
                    </span>
                    <ArrowUpRightRegular fontSize={13} className="mt-0.5 shrink-0 text-muted opacity-0 transition-opacity group-hover:opacity-100" aria-hidden="true" />
                  </button>
                </li>; })}
              </ul>
            ) : <div className="rounded-lg border border-dashed border-line bg-surface-1 p-4 text-center">
              <CalendarMonthRegular fontSize={20} className="mx-auto mb-2 text-muted" aria-hidden="true" />
              <p className="m-0 text-xs font-medium text-app-text">{t("calendar-screen.emptyDay")}</p>
              <p className="mb-0 mt-1 text-[11px] text-muted">{t("calendar-screen.emptyDayHelp")}</p>
            </div>}
          </section>
          <section className="border-t border-line pt-3" aria-labelledby="up-next-heading">
            <h3 id="up-next-heading" className="m-0 text-[10px] font-semibold uppercase tracking-[0.12em] text-muted">{t("calendar-screen.upcoming")}</h3>
            {nextEvents.length ? <ul className="mt-2 flex list-none flex-col gap-1 p-0">
              {nextEvents.map(({ event, start }) => { const appearance = calendarEventAppearance(event, locale); return <li key={event.id}>
                <button type="button" data-calendar-event-id={event.id} aria-pressed={selectedEvent?.id === event.id} className={`flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-2 text-left text-xs transition-colors hover:brightness-110 focus-visible:outline-2 focus-visible:outline-brand-bright ${appearance.fill} ${appearance.text} ${selectedEvent?.id === event.id ? "ring-1 ring-brand-bright" : ""}`} onClick={(e) => { navigateToDate(start); select(event, e.currentTarget); }}>
                  {appearance.pill && <span className={`h-4 w-1 shrink-0 rounded-full ${appearance.pill}`} aria-hidden="true" />}
                  <span className="min-w-0 flex-1 truncate">{event.title}</span>
                  <span className="shrink-0 text-[10px] text-muted">{event.allDay ? t("calendar-screen.allDay") : clockTime(start)}</span>
                </button>
              </li>; })}
            </ul> : <p className="mb-0 mt-2 text-xs text-muted">{t("calendar-screen.noUpcoming", { period: view === "month" ? t("calendar-screen.monthPeriod") : view === "day" ? t("calendar-screen.dayPeriod") : t("calendar-screen.weekPeriod") })}</p>}
          </section>
        </aside>}
      </div>
      {(scheduling || editingEvent) && (
        <ScheduleMeetingDialog
          key={editingEvent?.id ?? "new-event"}
          week={week}
          event={editingEvent ?? undefined}
          onClose={() => { setScheduling(false); setEditingEvent(null); }}
          onSaved={editingEvent ? meetingUpdated : meetingCreated}
        />
      )}
      {selectedEvent && !transcriptJoinUrl && !attendanceJoinUrl && <CalendarEventPopover
        event={selectedEvent}
        anchor={selectedAnchor}
        busy={responsePending}
        issue={joinIssue}
        onClose={closeSelected}
        onJoin={(url) => void joinMeeting(url, selectedEvent.title)}
        onOpenChat={onOpenChat}
        onTranscript={setTranscriptJoinUrl}
        onAttendance={setAttendanceJoinUrl}
        onEdit={() => { setEditingEvent(selectedEvent); closeSelected(); }}
        onDelete={() => { setCancelIssue(""); setCancelTarget(selectedEvent); closeSelected(); }}
        onRespond={(response, comment, sendEmail, eventId) => void respond(response, comment, sendEmail, eventId)}
      />}
      {transcriptJoinUrl && <CalendarTranscriptDialog joinUrl={transcriptJoinUrl} onClose={() => setTranscriptJoinUrl(null)} />}
      {attendanceJoinUrl && <CalendarAttendanceDialog joinUrl={attendanceJoinUrl} onClose={() => setAttendanceJoinUrl(null)} />}
      {contextEvent && <CalendarEventContextMenu
        event={contextEvent.event} x={contextEvent.x} y={contextEvent.y} categories={categories} categoriesLoading={categoriesLoading}
        onClose={() => setContextEvent(null)} onPrint={() => printEvent(contextEvent.event)}
        onOpen={() => { const item = contextEvent.event; setContextEvent(null); select(item); }}
        onJoin={() => { const event = contextEvent.event; setContextEvent(null); if (event.joinUrl) void joinMeeting(event.joinUrl, event.title); }}
        onForward={(recipients, comment) => forwardCalendarEvent({ eventId: contextEvent.event.id, recipients, comment })}
        onShowAs={(showAs) => updatePersonalFields({ showAs })}
        onCategorize={(names) => updatePersonalFields({ categories: names })}
        onPrivate={(value) => updatePersonalFields({ sensitivity: value ? "private" : "normal" })}
        onDuplicate={duplicateEvent} onSaveIcs={() => saveEventIcs(contextEvent.event)}
        onDelete={(eventId) => { const item = { ...contextEvent.event, id: eventId }; setContextEvent(null); setCancelIssue(""); setCancelTarget(item); }}
      />}
      {cancelTarget && (
        <CalendarDialog title={t("calendar-screen.deleteTitle")} busy={cancelPending} onClose={() => setCancelTarget(null)}>
          <div className="grid gap-4 p-4">
            <p className="text-sm leading-6 text-app-text">
              {t("calendar-screen.deleteBody", { arg1: cancelTarget.title })}
            </p>
            <p className="rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs leading-5 text-warning">
              {t("calendar-screen.irreversible")}
            </p>
            {cancelIssue && <p className="text-sm text-danger" role="alert">{cancelIssue}</p>}
            <footer className="flex flex-wrap justify-end gap-2">
              <button
                type="button"
                className="inline-flex min-h-9 items-center justify-center rounded-md border border-line bg-surface-2 px-3 text-sm font-medium text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60"
                onClick={() => setCancelTarget(null)}
                disabled={cancelPending}
              >{t("calendar-screen.keepEvent")}</button>
              <button
                type="button"
                className="inline-flex min-h-9 items-center justify-center gap-2 rounded-md border border-danger/30 bg-danger px-3 text-sm font-semibold text-text-on-accent transition-colors hover:bg-danger/90 disabled:cursor-wait disabled:opacity-60"
                onClick={() => void confirmDeleteEvent()}
                disabled={cancelPending}
              >
                {cancelPending ? <ArrowClockwiseRegular fontSize={14} className="animate-spin" /> : <DeleteRegular fontSize={14} />}
                {cancelPending ? t("calendar-screen.deleting") : t("calendar-screen.deleteEvent")}
              </button>
            </footer>
          </div>
        </CalendarDialog>
      )}
      {quickMeetingOpen && createPortal(
        <QuickMeetingStartDialog
          title={quickMeetingTitle}
          meeting={quickMeeting}
          pendingAction={quickMeetingAction}
          copied={quickMeetingCopied}
          issue={quickMeetingIssue}
          onTitleChange={(title) => {
            setQuickMeetingTitle(title);
            setQuickMeeting(null);
            setQuickMeetingCopied(false);
            setQuickMeetingIssue("");
          }}
          onStart={() => void createQuickMeeting("start")}
          onGetLink={() => void createQuickMeeting("link")}
          onCopyLink={() => void copyQuickMeetingLink()}
          onClose={() => { if (!quickMeetingPending) setQuickMeetingOpen(false); }}
        />,
        document.body,
      )}
    </section>
  );
}

function formatDateRange(start: Dayjs, end: Dayjs, formatDate: ReturnType<typeof useLocale>["formatDate"], formatNumber: ReturnType<typeof useLocale>["formatNumber"]) {
  const dateOptions = { day: "numeric", month: "short", year: "numeric" } as const;
  if (start.valueOf() >= end.valueOf()) return formatDate(start, dateOptions);
  if (start.year() === end.year() && start.month() === end.month()) {
    return `${formatNumber(start.date())}–${formatDate(end, dateOptions)}`;
  }
  return `${formatDate(start, dateOptions)} – ${formatDate(end, dateOptions)}`;
}

function titleCaseFirst(value: string, locale: ReturnType<typeof useLocale>["locale"]) {
  return value.charAt(0).toLocaleUpperCase(locale) + value.slice(1);
}

function QuickMeetingStartDialog({
  title,
  meeting,
  pendingAction,
  copied,
  issue,
  onTitleChange,
  onStart,
  onGetLink,
  onCopyLink,
  onClose,
}: {
  title: string;
  meeting: InstantMeeting | null;
  pendingAction: "start" | "link" | null;
  copied: boolean;
  issue: string;
  onTitleChange: (title: string) => void;
  onStart: () => void;
  onGetLink: () => void;
  onCopyLink: () => void;
  onClose: () => void;
}) {
  const { t } = useLocale();
  const dialogRef = useRef<HTMLDialogElement>(null);

  const pending = pendingAction !== null;

  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    const previousFocus = document.activeElement;
    dialog?.showModal();
    return () => {
      dialog?.close();
      if (previousFocus instanceof HTMLElement && previousFocus.isConnected) previousFocus.focus();
    };
  }, []);

  return (
    <dialog
      ref={dialogRef}
      className="fixed [inset:0] [width:min(600px,_calc(100vw_-_32px))] [max-height:calc(100dvh_-_32px)] [margin:auto] overflow-auto [border:1px_solid_var(--line)] [border-radius:9px] bg-[#292929] p-0 text-app-text shadow-2xl shadow-black/45 motion-safe:animate-[quick-meeting-enter_180ms_cubic-bezier(0.2,0.8,0.2,1)_both] motion-reduce:animate-none"
      aria-labelledby="quick-meeting-title"
      aria-busy={pending}
      onCancel={(event) => {
        event.preventDefault();
        if (!pending) onClose();
      }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !pending) onClose();
      }}
    >
      <section className="px-5 pb-6 pt-5 sm:px-[25px] sm:pb-[34px] sm:pt-[21px]">
        <header className="flex min-h-8 items-center gap-3">
          <h2 id="quick-meeting-title" className="m-0 min-w-0 flex-1 text-[20px] font-semibold leading-tight tracking-tight text-app-text">
            {t("meeting.quickMeetingTitle")}
          </h2>
          <button
            type="button"
            aria-label={t("meeting.quickMeetingClose")}
            disabled={pending}
            onClick={onClose}
            className="grid size-8 shrink-0 cursor-pointer place-items-center rounded-md border border-line bg-transparent text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-app-text disabled:cursor-wait disabled:opacity-50"
          >
            <DismissRegular fontSize={18} aria-hidden="true" />
          </button>
        </header>

        <div className="mt-6 sm:mt-6">
          <label htmlFor="quick-meeting-name" className="mb-1.5 block text-sm font-normal leading-5 text-app-text">
            {t("meeting.quickMeetingName")}
          </label>
          <input
            id="quick-meeting-name"
            type="text"
            autoFocus
            maxLength={120}
            value={title}
            disabled={pending}
            onChange={(event) => onTitleChange(event.target.value)}
            className="h-8 w-full rounded-[4px] border border-[#686868] bg-[#292929] px-2 text-sm text-app-text outline-none transition-[border-color,box-shadow] placeholder:text-muted focus:border-app-text focus-visible:ring-1 focus-visible:ring-app-text disabled:opacity-70"
          />
        </div>

        {meeting && (
          <div className="mt-2 flex min-w-0 flex-wrap items-center gap-2 rounded-md border border-line bg-surface-1 px-2 py-1.5">
            <LinkRegular fontSize={14} className="shrink-0 text-muted" aria-hidden="true" />
            <span className="min-w-0 flex-1 break-all text-xs text-muted">{meeting.joinUrl}</span>
            <button type="button" onClick={onCopyLink} className="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1.5 rounded border border-line px-2 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright">
              {copied ? <CheckmarkRegular fontSize={13} className="text-good" /> : <ClipboardRegular fontSize={13} />}
              {copied ? t("meeting.quickMeetingLinkCopied") : t("meeting.quickMeetingCopyLink")}
            </button>
          </div>
        )}

        {pending && (
          <p className="mt-2 flex items-center gap-2 text-xs text-muted" role="status">
            <SpinnerIosRegular fontSize={14} className="animate-spin text-brand-bright" aria-hidden="true" />
            {t("meeting.quickMeetingPreparing")}
          </p>
        )}
        {issue && <p role="alert" className="mb-0 mt-2 rounded border border-danger-border bg-danger-subtle px-2 py-1.5 text-xs leading-4 text-danger">{issue}</p>}

        <footer className="mt-5 flex flex-col justify-end gap-2 min-[700px]:flex-row min-[700px]:gap-2">
          <button
            type="button"
            disabled={pending || !title.trim()}
            onClick={onStart}
            className="inline-flex h-8 w-full cursor-pointer items-center justify-center gap-1.5 rounded-md border border-brand bg-brand px-2 text-sm font-semibold text-text-on-accent transition-colors hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-60 min-[700px]:w-[160px]"
          >
            {pendingAction === "start" ? <SpinnerIosRegular fontSize={16} className="animate-spin" /> : <VideoRegular fontSize={16} />}
            {t("meeting.quickMeetingStart")}
          </button>
          <button
            type="button"
            disabled={pending || !title.trim()}
            onClick={onGetLink}
            className="inline-flex h-8 w-full cursor-pointer items-center justify-center gap-1.5 rounded-md border border-[#686868] bg-transparent px-2 text-sm font-semibold text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-60 min-[700px]:w-[min(100%,_266px)]"
          >
            {pendingAction === "link" ? <SpinnerIosRegular fontSize={16} className="animate-spin" /> : <LinkRegular fontSize={18} />}
            {t("meeting.quickMeetingGetLink")}
          </button>
        </footer>
      </section>
    </dialog>
  );
}
