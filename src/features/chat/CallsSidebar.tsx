import { useLocale } from "../../i18n/LocaleProvider";
import { formatMessage } from "../../i18n/format";
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  ArrowClockwiseRegular,
  CalendarMonthRegular,
  CallInboundRegular,
  CallMissedRegular,
  CallOutboundRegular,
  CallRegular,
  ChevronRightRegular,
  ClockRegular,
  DismissRegular,
  VideoRegular,
} from "@fluentui/react-icons";
import { readAppError } from "../../lib/app-error";
import { isReauthenticationIssue, useAuthStore } from "../../stores/auth.store";
import { addDays, calendarIssue, eventDayBounds, loadCalendarRange, type CalendarEvent } from "../calendar/calendar";
import { openMeetingPrejoinWindow } from "../meeting/meeting";

import type { Conversation } from "./chat-types";
import { formatDate, formatNumber } from "../../i18n/format";

type CallHistoryEntry = {
  id: string;
  startedAt: string;
  durationSeconds: number | null;
  direction: "incoming" | "outgoing";
  outcome: "accepted" | "missed" | "declined";
  isMeeting: boolean;
  peerId: string | null;
  peerName: string | null;
  threadId: string | null;
};

type CallFilter = "all" | "meetings" | "missed";
type SidebarTab = "calls" | "agenda";

export function CallsSidebar({
  ready,
  open,
  chats,
  onOpenChat,
  onClose,
  onNavigate,
}: {
  ready: boolean;
  open: boolean;
  chats: Pick<Conversation, "id" | "avatarMembers">[];
  onOpenChat: (chatId: string) => void;
  onClose: () => void;
  onNavigate: () => void;
}) {
  const { t, locale } = useLocale();

  const [tab, setTab] = useState<SidebarTab>("calls");
  const [filter, setFilter] = useState<CallFilter>("all");
  const [calls, setCalls] = useState<CallHistoryEntry[]>([]);
  const [callsLoading, setCallsLoading] = useState(false);
  const [callsIssue, setCallsIssue] = useState("");
  const [callsAttempt, setCallsAttempt] = useState(0);
  const [agenda, setAgenda] = useState<{ dayKey: string; events: CalendarEvent[] } | null>(null);
  const [agendaLoading, setAgendaLoading] = useState(false);
  const [agendaIssue, setAgendaIssue] = useState("");
  const [agendaAttempt, setAgendaAttempt] = useState(0);
  const agendaRequest = useRef(0);
  const [openingEventId, setOpeningEventId] = useState<string | null>(null);
  const [openingIssue, setOpeningIssue] = useState("");

  const today = new Date();
  const dayKey = `${today.getFullYear()}-${today.getMonth()}-${today.getDate()}`;
  const callsFiltered = useMemo(() => calls.filter((call) => {
    if (filter === "meetings") return call.isMeeting;
    if (filter === "missed") return call.direction === "incoming" && call.outcome === "missed";
    return true;
  }), [calls, filter]);
  const peerNames = useMemo(() => {
    const names = new Map<string, string>();
    for (const chat of chats) {
      for (const member of chat.avatarMembers) {
        const id = member.userId.trim().replace(/^8:orgid:/i, "").toLocaleLowerCase();
        const name = member.displayName?.trim();
        if (id && name && !names.has(id)) names.set(id, name);
      }
    }
    return names;
  }, [chats]);

  const loadCalls = useCallback(async () => {
    setCallsLoading(true);
    setCallsIssue("");
    try {
      setCalls(await invoke<CallHistoryEntry[]>("list_call_history"));
    } catch (error) {
      const issue = readAppError(error, t("calls.callLoadError"));
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      setCallsIssue(issue.message);
    } finally {
      setCallsLoading(false);
    }
  }, [t("calls.callLoadError")]);

  useEffect(() => {
    if (ready) void loadCalls();
  }, [callsAttempt, loadCalls, ready]);

  useEffect(() => {
    if (!open || tab !== "agenda") return;
    let active = true;
    const requestId = ++agendaRequest.current;
    const now = new Date();
    const start = new Date(now.getFullYear(), now.getMonth(), now.getDate());
    const end = addDays(start, 1);
    setAgendaLoading(true);
    setAgendaIssue("");
    void loadCalendarRange(start, end).then((result) => {
      if (active && agendaRequest.current === requestId) {
        setAgenda({ dayKey, events: result.events.filter((event) => !event.cancelled) });
      }
    }, (error: unknown) => {
      if (active && agendaRequest.current === requestId) {
        setAgendaIssue(calendarIssue(error, t("calls.agendaLoadError")));
      }
    }).finally(() => {
      if (active && agendaRequest.current === requestId) setAgendaLoading(false);
    });
    return () => {
      active = false;
      if (agendaRequest.current === requestId) agendaRequest.current += 1;
    };
  }, [agendaAttempt, t("calls.agendaLoadError"), dayKey, open, tab]);

  const todaysEvents = agenda?.dayKey === dayKey ? agenda.events : [];
  const missedCount = calls.filter((call) => call.direction === "incoming" && call.outcome === "missed").length;
  const meetingCount = calls.filter((call) => call.isMeeting).length;
  const callDuration = calls.reduce((total, call) => total + (call.durationSeconds ?? 0), 0);

  const joinEvent = async (event: CalendarEvent) => {
    if (!event.joinUrl) return;
    setOpeningIssue("");
    setOpeningEventId(event.id);
    try {
      await openMeetingPrejoinWindow(event.title, event.joinUrl);
    } catch (error) {
      setOpeningIssue(calendarIssue(error, t("calls.openingMeetingError")));
    } finally {
      setOpeningEventId(null);
    }
  };

  return (
    <aside
      className={`call-history-pane flex min-w-0 [min-height:0] [flex-direction:column] overflow-hidden border-l border-line bg-surface-1 transition-[opacity,translate] duration-300 ease-in-out motion-reduce:transition-none max-[1250px]:absolute max-[1250px]:right-0 max-[1250px]:top-0 max-[1250px]:bottom-0 max-[1250px]:z-30 max-[1250px]:w-[min(360px,88vw)] max-[1250px]:shadow-xl ${open ? "translate-x-0 opacity-100" : "pointer-events-none translate-x-2 opacity-0"}`}
      aria-label={t("calls.pane")}
      aria-hidden={!open}
      inert={!open}
    >
      <header className="flex h-14 shrink-0 items-center gap-2.5 border-b border-line px-3">
        <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-brand-wash text-brand-bright"><CallRegular fontSize={16} /></span>
        <h2 className="min-w-0 flex-1 truncate text-sm font-semibold text-app-text">{t("calls.calls")}</h2>
        <button className="inline-flex size-8 items-center justify-center rounded-lg text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand" type="button" aria-label={t("calls.refreshCalls")} title={t("calls.refreshCalls")} disabled={callsLoading} onClick={() => setCallsAttempt((value) => value + 1)}>
          <ArrowClockwiseRegular fontSize={15} className={callsLoading ? "animate-spin" : ""} />
        </button>
        <button className="inline-flex size-8 items-center justify-center rounded-lg text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand" type="button" aria-label={t("calls.closePane")} onClick={onClose}><DismissRegular fontSize={17} /></button>
      </header>

      <div className="flex h-12 shrink-0 border-b border-line" role="tablist" aria-label={t("calls.panelContent")}>
        <button type="button" role="tab" aria-selected={tab === "calls"} onClick={() => setTab("calls")} className={`relative flex flex-1 items-center justify-center gap-2 text-xs font-semibold transition-colors focus-visible:outline-2 focus-visible:outline-inset focus-visible:outline-brand ${tab === "calls" ? "text-brand-bright after:absolute after:inset-x-4 after:bottom-0 after:h-0.5 after:bg-brand" : "text-muted hover:text-app-text"}`}><CallRegular fontSize={15} /> {t("calls.calls")}{calls.length > 0 && <span className="text-[10px] opacity-75">({calls.length})</span>}</button>
        <button type="button" role="tab" aria-selected={tab === "agenda"} onClick={() => setTab("agenda")} className={`relative flex flex-1 items-center justify-center gap-2 text-xs font-semibold transition-colors focus-visible:outline-2 focus-visible:outline-inset focus-visible:outline-brand ${tab === "agenda" ? "text-brand-bright after:absolute after:inset-x-4 after:bottom-0 after:h-0.5 after:bg-brand" : "text-muted hover:text-app-text"}`}><CalendarMonthRegular fontSize={15} /> {t("calls.todayAgenda")}</button>
      </div>

      {tab === "calls" ? (
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3 [scrollbar-width:thin] [scrollbar-color:var(--surface-3)_transparent]" role="tabpanel" aria-label={t("calls.calls")}>
          <section className="shrink-0 rounded-xl border border-line bg-surface-2 p-3.5">
            <div className="mb-3 flex items-center gap-3">
              <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-brand-wash text-brand-bright"><VideoRegular fontSize={19} /></span>
              <div className="min-w-0 flex-1"><h3 className="text-sm font-semibold text-app-text">{t("meeting.meetingTitle")}</h3><p className="mt-0.5 text-xs leading-5 text-muted">{t("meeting.calendarOnly")}</p></div>
            </div>
            <button className="inline-flex min-h-10 w-full cursor-pointer items-center justify-center gap-2 rounded-lg border border-brand bg-brand px-3 text-sm font-semibold text-text-on-accent transition-colors hover:border-brand-hover hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-brand" type="button" onClick={onNavigate}><CalendarMonthRegular fontSize={16} />{t("meeting.openCalendar")}<ChevronRightRegular fontSize={15} /></button>
          </section>

          <section className="shrink-0 rounded-xl border border-line bg-surface-2 p-3">
            <div className="flex items-center gap-2.5"><span className="grid size-8 place-items-center rounded-lg bg-brand-wash text-brand-bright"><ClockRegular fontSize={16} /></span><div className="min-w-0 flex-1"><p className="text-xs font-semibold text-app-text">{t("calls.callTime")}</p><p className="mt-0.5 text-[10px] text-muted">{t("calls.recentRecords", { arg1: calls.length })}</p></div><strong className="rounded-md border border-line bg-surface-1 px-2 py-1.5 text-xs font-medium text-brand-bright">{formatDuration(callDuration, locale)}</strong></div>
          </section>

          <div className="flex items-center justify-between gap-2 px-0.5 pt-1"><h3 className="text-xs font-semibold text-app-text">{t("calls.recentCalls")}</h3><span className="text-[10px] text-muted">{callsLoading ? t("calls.syncing") : t("calls.callSource")}</span></div>
          <div className="flex flex-wrap gap-1.5" aria-label={t("calls.filterCalls")}>
            <FilterButton active={filter === "all"} onClick={() => setFilter("all")}>{t("calls.all")} {calls.length}</FilterButton>
            <FilterButton active={filter === "meetings"} onClick={() => setFilter("meetings")}>{t("calls.meetings")} {meetingCount}</FilterButton>
            <FilterButton active={filter === "missed"} onClick={() => setFilter("missed")}>{t("calls.missed")} {missedCount}</FilterButton>
          </div>
          {callsIssue && <div className="flex items-center justify-between gap-2 rounded-lg border border-warning/30 bg-warning/10 p-3 text-xs text-warning" role="alert"><span>{callsIssue}</span><button type="button" className="shrink-0 underline underline-offset-2" onClick={() => setCallsAttempt((value) => value + 1)}>{t("calls.retry")}</button></div>}
          {callsLoading && calls.length === 0 && <p className="rounded-lg px-1 py-3 text-xs text-muted" role="status">{t("calls.loadingCalls")}</p>}
          {!callsLoading && !callsIssue && callsFiltered.length === 0 && <p className="rounded-lg px-1 py-3 text-xs text-muted">{calls.length ? t("calls.noCallsCategory") : t("calls.noCalls")}</p>}
          <div className="flex flex-col gap-2 pb-1">
            {callsFiltered.map((call) => {
              const canOpenChat = Boolean(call.threadId && chats.some((chat) => chat.id === call.threadId));
              const peerId = call.peerId?.trim().replace(/^8:orgid:/i, "").toLocaleLowerCase();
              const peerName = call.peerName?.trim() || (peerId ? peerNames.get(peerId) : undefined) || null;
              return <CallCard key={call.id} call={{ ...call, peerName }} canOpenChat={canOpenChat} locale={locale} onOpenChat={() => call.threadId && onOpenChat(call.threadId)} />;
            })}
          </div>
          <button type="button" className="inline-flex min-h-10 shrink-0 items-center justify-center gap-2 rounded-lg border border-line bg-surface-2 px-3 text-xs font-semibold text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand" onClick={onNavigate}><CalendarMonthRegular fontSize={15} className="text-brand-bright" /> {t("calls.scheduleNext")}</button>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3 [scrollbar-width:thin] [scrollbar-color:var(--surface-3)_transparent]" role="tabpanel" aria-label={t("calls.agendaLabel")}>
          <section className="rounded-xl border border-line bg-surface-2 p-3.5">
            <div className="flex items-start gap-3"><span className="grid size-10 shrink-0 place-items-center rounded-xl bg-brand-wash text-brand-bright"><CalendarMonthRegular fontSize={20} /></span><div className="min-w-0 flex-1"><h3 className="text-sm font-semibold text-app-text">{t("calls.today")}</h3><p className="mt-1 text-xs capitalize text-muted">{formatDate(today, { weekday: "long", day: "numeric", month: "long" }, locale)}</p></div><button type="button" aria-label={t("calls.refreshCalls")} title={t("calls.refreshCalls")} onClick={() => setAgendaAttempt((value) => value + 1)} disabled={agendaLoading} className="grid size-8 shrink-0 place-items-center rounded-lg text-muted transition-colors hover:bg-surface-3 hover:text-app-text disabled:opacity-50"><ArrowClockwiseRegular fontSize={14} className={agendaLoading ? "animate-spin" : ""} /></button></div>
          </section>
          {agendaIssue && <div className="flex flex-col gap-2 rounded-lg border border-warning/30 bg-warning/10 p-3 text-xs text-warning" role="alert"><span>{agendaIssue}</span><button type="button" className="self-start underline underline-offset-2" onClick={() => setAgendaAttempt((value) => value + 1)}>{t("calls.agendaRetry")}</button></div>}
          {agendaLoading && todaysEvents.length === 0 && <p className="rounded-lg px-1 py-3 text-xs text-muted" role="status">{t("calls.loadingAgenda")}</p>}
          {!agendaLoading && !agendaIssue && todaysEvents.length === 0 && <div className="rounded-xl border border-dashed border-line bg-surface-2 px-4 py-8 text-center"><span className="mx-auto mb-3 grid size-11 place-items-center rounded-full bg-surface-3 text-muted"><CalendarMonthRegular fontSize={20} /></span><p className="text-sm font-medium text-app-text">{t("calls.noMeetingToday")}</p><p className="mt-1 text-xs leading-5 text-muted">{t("calls.calendarEventsAppear")}</p></div>}
          {todaysEvents.length > 0 && <div className="flex flex-col gap-2">{todaysEvents.map((event) => <AgendaCard key={event.id} event={event} opening={openingEventId === event.id} locale={locale} onJoin={() => void joinEvent(event)} />)}</div>}
          {openingIssue && <p className="rounded-lg border border-warning/30 bg-warning/10 p-3 text-xs text-warning" role="alert">{openingIssue}</p>}
          {agenda?.dayKey === dayKey && agenda.events.length > 0 && agenda.events.some((event) => event.joinUrl) && <p className="text-[10px] leading-4 text-muted">{t("calls.openEventHint")}</p>}
          <button type="button" className="mt-auto inline-flex min-h-10 shrink-0 items-center justify-center gap-2 rounded-lg border border-line bg-surface-2 px-3 text-xs font-semibold text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand" onClick={onNavigate}><CalendarMonthRegular fontSize={15} className="text-brand-bright" /> {t("calls.fullCalendar")} <ChevronRightRegular fontSize={14} /></button>
        </div>
      )}
    </aside>
  );
}

function FilterButton({ active, onClick, children }: { active: boolean; onClick: () => void; children: ReactNode }) {
  return <button type="button" onClick={onClick} aria-pressed={active} className={`min-h-7 rounded-full border px-2.5 text-[10px] transition-colors focus-visible:outline-2 focus-visible:outline-brand ${active ? "border-brand bg-brand-wash text-brand-bright" : "border-line bg-surface-1 text-muted hover:bg-surface-2 hover:text-app-text"}`}>{children}</button>;
}

function CallCard({ call, canOpenChat, locale, onOpenChat }: { call: CallHistoryEntry; canOpenChat: boolean; locale: ReturnType<typeof useLocale>["locale"]; onOpenChat: () => void }) {
  const { t } = useLocale();

  const missed = call.direction === "incoming" && call.outcome === "missed";
  const Icon = missed ? CallMissedRegular : call.direction === "incoming" ? CallInboundRegular : CallOutboundRegular;
  const title = call.peerName || (call.isMeeting ? t("calls.teamsMeeting") : t("calls.contactUnknown"));
  const outcome = missed ? t("calls.missed") : call.outcome === "missed" ? t("calls.unanswered") : call.outcome === "declined" ? t("calls.declined") : t("calls.completed");
  return <article className="flex min-w-0 items-start gap-2.5 rounded-xl border border-line bg-surface-2 p-2.5">
    <span className={`grid size-9 shrink-0 place-items-center rounded-lg ${missed ? "bg-danger-subtle text-danger" : "bg-brand-wash text-brand-bright"}`}><Icon fontSize={16} /></span>
    <div className="min-w-0 flex-1"><div className="flex min-w-0 items-start justify-between gap-2"><b className="truncate text-xs font-semibold text-app-text" title={title}>{title}</b><time className="shrink-0 text-[10px] text-muted">{formatCallDate(call.startedAt, locale)}</time></div><p className="mt-1 truncate text-[10px] text-muted">{call.direction === "incoming" ? t("calls.received") : t("calls.placed")} · {call.durationSeconds === null ? outcome : formatDuration(call.durationSeconds, locale)}{call.isMeeting ? ` · ${t("calls.meeting")}` : ""}</p>{canOpenChat && <button type="button" onClick={onOpenChat} className="mt-2 inline-flex items-center gap-1 text-[10px] font-medium text-brand-bright hover:underline focus-visible:outline-2 focus-visible:outline-brand">{t("calls.openConversation")} <ChevronRightRegular fontSize={12} /></button>}</div>
  </article>;
}

function AgendaCard({ event, opening, locale, onJoin }: { event: CalendarEvent; opening: boolean; locale: ReturnType<typeof useLocale>["locale"]; onJoin: () => void }) {
  const { t } = useLocale();

  const [startsAt, endsAt] = eventDayBounds(event);
  const time = event.allDay ? t("calls.allDay") : `${clock(startsAt, locale)} – ${clock(endsAt, locale)}`;
  const past = endsAt.getTime() <= Date.now();
  return <article className="rounded-xl border border-line bg-surface-2 p-3">
    <div className="flex items-start gap-2.5"><span className="grid size-8 shrink-0 place-items-center rounded-lg bg-brand-wash text-brand-bright"><VideoRegular fontSize={15} /></span><div className="min-w-0 flex-1"><h3 className="break-words text-xs font-semibold leading-5 text-app-text">{event.title || t("calls.meetingUntitled")}</h3><p className="mt-1 flex items-center gap-1.5 text-[10px] text-muted"><ClockRegular fontSize={12} />{time}{past ? ` · ${t("calls.ended")}` : ""}</p>{event.location && <p className="mt-1 truncate text-[10px] text-muted">{event.location}</p>}</div></div>
    {event.joinUrl && !past && <button type="button" onClick={onJoin} disabled={opening} className="mt-3 inline-flex min-h-8 w-full items-center justify-center gap-1.5 rounded-lg border border-brand bg-brand px-2 text-[11px] font-semibold text-text-on-accent transition-colors hover:bg-brand-hover disabled:opacity-50">{opening ? <ArrowClockwiseRegular fontSize={13} className="animate-spin" /> : <VideoRegular fontSize={13} />}{t("calls.joinMeeting")}</button>}
    {!event.joinUrl && !past && <p className="mt-2 text-[10px] text-muted">{t("calls.joinLinkUnavailable")}</p>}
  </article>;
}

function formatCallDate(value: string, locale: ReturnType<typeof useLocale>["locale"]) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  const sameDay = date.toDateString() === new Date().toDateString();
  return formatDate(date, sameDay ? { hour: "2-digit", minute: "2-digit" } : { day: "2-digit", month: "2-digit" }, locale);
}

function formatDuration(seconds: number, locale: ReturnType<typeof useLocale>["locale"]) {

  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  if (hours > 0) return `${hours} ${formatMessage("calls.hour")} ${formatNumber(minutes, { minimumIntegerDigits: 2 }, locale)} ${formatMessage("calls.minute")}`;
  if (minutes > 0) return `${minutes} ${formatMessage("calls.minute")}`;
  return `${seconds} ${formatMessage("calls.second")}`;
}

function clock(date: Date, locale: ReturnType<typeof useLocale>["locale"]) {
  return formatDate(date, { hour: "2-digit", minute: "2-digit" }, locale);
}
