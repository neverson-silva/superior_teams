import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import {
  ArrowClockwiseRegular,
  CalendarClockRegular,
  ChatEmptyRegular,
  CheckmarkRegular,
  ClockRegular,
  DismissRegular,
  LocationRegular,
  MaximizeRegular,
  MoreHorizontalRegular,
  SendRegular,
  VideoRegular,
} from "@fluentui/react-icons";
import { calendarIssue, eventDayBounds, loadCalendarEventAttendees, type CalendarAttendee, type CalendarEvent, type CalendarResponse } from "./calendar";
import type { MessageId } from "../../i18n/messages";


export function CalendarEventPopover({ event, anchor, busy, issue, onClose, onJoin, onOpenChat, onTranscript, onAttendance, onEdit, onDelete, onRespond }: {
  event: CalendarEvent;
  anchor: HTMLElement | null;
  busy: boolean;
  issue: string;
  onClose: (restoreFocus?: boolean) => void;
  onJoin: (url: string) => void;
  onOpenChat: (chatId: string) => void;
  onTranscript: (url: string) => void;
  onAttendance: (url: string) => void;
  onEdit: () => void;
  onDelete: () => void;
  onRespond: (response: CalendarResponse, comment: string, sendEmail: boolean, eventId: string) => void;
}) {
  const { t, locale, timeZone, formatDate, formatTime } = useLocale();
  const panelRef = useRef<HTMLElement>(null);
  const [position, setPosition] = useState({ top: 16, left: 16, ready: false });
  const [attendees, setAttendees] = useState<CalendarAttendee[]>([]);
  const [attendeeIssue, setAttendeeIssue] = useState("");
  const [attendeesLoading, setAttendeesLoading] = useState(false);
  const [comment, setComment] = useState("");
  const [sendEmail, setSendEmail] = useState(true);
  const [moreOpen, setMoreOpen] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [replyScope, setReplyScope] = useState<"occurrence" | "series">("occurrence");

  useEffect(() => setReplyScope("occurrence"), [event.id]);

  useLayoutEffect(() => {
    const update = () => {
      const panel = panelRef.current;
      if (!panel) return;
      const margin = 12;
      const width = Math.min(expanded ? 640 : 440, window.innerWidth - margin * 2);
      const height = Math.min(panel.scrollHeight, window.innerHeight - margin * 2);
      const rect = anchor?.getBoundingClientRect();
      let left = rect ? rect.right + 10 : (window.innerWidth - width) / 2;
      if (left + width > window.innerWidth - margin) left = rect ? rect.left - width - 10 : left;
      left = Math.max(margin, Math.min(left, window.innerWidth - width - margin));
      const top = rect ? Math.max(margin, Math.min(rect.top, window.innerHeight - height - margin)) : Math.max(margin, (window.innerHeight - height) / 2);
      setPosition({ top, left, ready: true });
    };
    update();
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    return () => {
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
    };
  }, [anchor, event.id, attendees.length, comment.length, expanded]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        onClose(true);
      }
    };
    const onPointer = (event: PointerEvent) => {
      if (event.target instanceof Node && !panelRef.current?.contains(event.target) && !anchor?.contains(event.target)) onClose();
    };
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("pointerdown", onPointer, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("pointerdown", onPointer, true);
    };
  }, [anchor, onClose]);

  useEffect(() => {
    let active = true;
    setAttendees([]);
    setAttendeeIssue("");
    setAttendeesLoading(true);
    void loadCalendarEventAttendees(event.id).then(
      (result) => { if (active) setAttendees(result.attendees); },
      (error: unknown) => { if (active) setAttendeeIssue(calendarIssue(error, t("calendar.eventPopover.attendeesLoadFailed"))); },
    ).finally(() => { if (active) setAttendeesLoading(false); });
    return () => { active = false; };
  }, [event.id, locale, t("calendar.eventPopover.attendeesLoadFailed")]);

  const [start, end] = eventDayBounds(event, timeZone);
  const dateLabel = formatDate(start, { weekday: "short", day: "numeric", month: "short", year: "2-digit" });
  const timeOptions = { hour: "2-digit", minute: "2-digit" } as const;
  const accepted = attendees.filter((attendee) => attendee.response === "accepted").length;
  const declined = attendees.filter((attendee) => attendee.response === "declined").length;
  const noResponse = attendees.filter((attendee) => !attendee.response || attendee.response === "notResponded" || attendee.response === "none").length;
  const canRespond = !event.isOrganizer && !event.cancelled && ["accepted", "tentativelyAccepted", "declined", "notResponded"].includes(event.response ?? "");
  const joinUrl = !event.cancelled ? event.joinUrl : null;

  return (
    <>
      <section
        ref={panelRef}
        role="dialog"
        aria-label={t("calendar.eventPopover.details", { title: event.title })}
        aria-busy={busy || attendeesLoading}
        className={`fixed z-[81] flex max-h-[calc(100dvh-24px)] flex-col overflow-hidden rounded-xl border border-line bg-surface-1 text-app-text shadow-2xl transition-[opacity,transform,width] duration-150 ease-out motion-reduce:transition-none ${expanded ? "w-[min(560px,calc(100vw-24px))]" : "w-[min(400px,calc(100vw-24px))]"}`}
        style={{ top: position.top, left: position.left, opacity: position.ready ? 1 : 0, transform: position.ready ? "translateY(0) scale(1)" : "translateY(4px) scale(0.99)" }}
      >
        <div className="h-1 shrink-0 bg-brand-bright" />
        <div className="min-h-0 overflow-y-auto">
          <header className="flex items-start gap-3 px-5 pb-4 pt-4">
            <h2 className="m-0 min-w-0 flex-1 text-[19px] font-semibold leading-6 text-app-text">{event.title}</h2>
            <button type="button" aria-expanded={expanded} className="grid h-8 w-8 shrink-0 cursor-pointer place-items-center rounded-md text-muted hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={expanded ? t("calendar.eventPopover.shrink") : t("calendar.eventPopover.expand")} title={expanded ? t("calendar.eventPopover.reduce") : t("calendar.eventPopover.expandShort")} onClick={() => setExpanded((value) => !value)}><MaximizeRegular fontSize={17} /></button>
          </header>

          {(joinUrl || event.threadId) && <div className="flex gap-2 px-4 pb-3">
            {joinUrl && <button type="button" className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-md border border-line bg-surface-1 px-3 text-xs font-medium text-app-text hover:bg-surface-3 disabled:cursor-not-allowed disabled:opacity-60" onClick={() => onJoin(joinUrl)}><VideoRegular fontSize={15} /> {t("calendar.eventPopover.join")}</button>}
            {event.threadId && <button type="button" className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-md border border-line bg-surface-1 px-3 text-xs font-medium text-app-text hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={() => onOpenChat(event.threadId!)}><ChatEmptyRegular fontSize={15} /> {t("calendar.eventPopover.chat")}</button>}
          </div>}

          <div className="mx-5 border-t border-line" />
          <DetailRow icon={<ClockRegular fontSize={17} />}>
            <div className="min-w-0 py-3 text-[13px] text-app-text">
              <p className="m-0 capitalize">{event.allDay ? `${dateLabel} · ${t("calendar.eventPopover.allDay")}` : `${dateLabel} ${formatTime(start, timeOptions)} – ${formatTime(end, timeOptions)}`}</p>
              {event.isRecurring && <span className="mt-1 inline-flex items-center gap-1 text-muted"><ArrowClockwiseRegular fontSize={12} /> {t("calendar.eventPopover.series")}</span>}
            </div>
          </DetailRow>
          <div className="mx-5 border-t border-line" />

          <DetailRow icon={<LocationRegular fontSize={17} />}>
            <p className="m-0 py-3 text-[13px] text-app-text">{event.location || (joinUrl ? t("calendar.eventPopover.teamsMeeting") : t("calendar.eventPopover.noLocation"))}</p>
          </DetailRow>
          <div className="mx-5 border-t border-line" />

          <DetailRow icon={<ChatEmptyRegular fontSize={17} />}>
            <div className="min-w-0 py-3">
              <p className="m-0 text-[13px] text-app-text">{event.isOrganizer ? t("calendar.eventPopover.organized") : `${event.organizerName || t("calendar.eventPopover.organizer")} ${t("calendar.eventPopover.invited")}`}</p>
              {attendeesLoading ? <p className="mb-0 mt-1 text-xs text-muted">{t("calendar.eventPopover.loading")}</p> : attendeeIssue ? <p className="mb-0 mt-1 text-xs text-muted">{attendeeIssue}</p> : attendees.length > 0 && <p className="mb-0 mt-1 text-xs text-muted">{accepted} {t("calendar.eventPopover.accepted")}{declined ? `, ${declined} ${t("calendar.eventPopover.declined")}` : ""}{noResponse ? `, ${t("calendar.eventPopover.noReply")} ${noResponse}` : ""}</p>}
            </div>
          </DetailRow>

          {attendees.length > 0 && <div className="mx-5 border-t border-line py-2">
            <details>
              <summary className="cursor-pointer text-xs font-medium text-brand-bright">{t("calendar.eventPopover.participants")} ({attendees.length})</summary>
              <ul className="m-0 mt-2 flex max-h-28 list-none flex-col gap-1 overflow-y-auto p-0 text-xs text-muted">
                {attendees.slice(0, expanded ? attendees.length : 20).map((attendee, index) => <li key={`${attendee.email ?? attendee.name ?? "participant"}-${index}`} className="flex justify-between gap-2"><span className="truncate">{attendee.name || attendee.email || t("calendar.eventPopover.attendeeFallback")}</span><span className="shrink-0">{responseLabel(attendee.response, t)}</span></li>)}
              </ul>
            </details>
          </div>}

          <div className="mx-5 border-t border-line" />
          <DetailRow icon={<CalendarClockRegular fontSize={17} />}>
            <div className="min-w-0 py-3 text-[13px] text-muted">
              <p className={`m-0 whitespace-pre-wrap ${expanded ? "" : "line-clamp-4"}`}>{event.description || t("calendar.eventPopover.description")}</p>
            </div>
          </DetailRow>

          {canRespond && <>
            <div className="mx-5 border-t border-line" />
            <div className="px-5 py-3">
              {event.isRecurring && <label className="mb-2 flex items-center justify-between gap-3 text-xs text-muted">{t("calendar.eventPopover.replyTo")}
                <select value={replyScope} onChange={(e) => setReplyScope(e.target.value as "occurrence" | "series")} className="h-8 cursor-pointer rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright">
                  <option value="occurrence">{t("calendar.eventPopover.occurrence")}</option>
                  {event.seriesMasterId && <option value="series">{t("calendar.eventPopover.wholeSeries")}</option>}
                </select>
              </label>}
              <label className="flex cursor-pointer items-center gap-2 text-xs text-app-text"><input type="checkbox" checked={sendEmail} onChange={(e) => setSendEmail(e.target.checked)} className="accent-brand" /> {t("calendar.eventPopover.sendEmail")}</label>
              <label className="sr-only" htmlFor="calendar-response-comment">{t("calendar.eventPopover.addMessage")}</label>
              <input id="calendar-response-comment" maxLength={500} value={comment} onChange={(e) => setComment(e.target.value)} placeholder={t("calendar.eventPopover.addMessage")} className="mt-2 h-9 w-full rounded-md border border-line bg-surface-1 px-2.5 text-xs text-app-text placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" />
              <footer className="mt-3 flex flex-wrap items-center gap-2">
                <button type="button" disabled={busy} className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-md border border-line bg-surface-1 px-3 text-xs font-medium text-app-text hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60" onClick={() => onRespond("accept", comment, sendEmail, replyScope === "series" && event.seriesMasterId ? event.seriesMasterId : event.id)}><CheckmarkRegular fontSize={15} className="text-good" /> {t("calendar.eventPopover.accept")}</button>
                <button type="button" disabled={busy} className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-md border border-line bg-surface-1 px-3 text-xs font-medium text-app-text hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60" onClick={() => onRespond("decline", comment, sendEmail, replyScope === "series" && event.seriesMasterId ? event.seriesMasterId : event.id)}><DismissRegular fontSize={15} className="text-danger" /> {t("calendar.eventPopover.decline")}</button>
                <div className="relative ml-auto">
                  <button type="button" aria-label={t("calendar.eventPopover.more")} className="grid h-9 w-9 cursor-pointer place-items-center rounded-md border border-line bg-surface-1 text-muted hover:bg-surface-3" onClick={() => setMoreOpen((open) => !open)}><MoreHorizontalRegular fontSize={17} /></button>
                  {moreOpen && <div className="absolute bottom-full right-0 z-10 mb-1 w-48 rounded-md border border-line bg-surface-3 p-1 shadow-xl">
                    <button type="button" disabled={busy} className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs hover:bg-surface-2 disabled:cursor-wait" onClick={() => { onRespond("tentativelyAccept", comment, sendEmail, replyScope === "series" && event.seriesMasterId ? event.seriesMasterId : event.id); setMoreOpen(false); }}><SendRegular fontSize={13} className="mr-2 inline" /> {t("calendar.eventPopover.maybe")}</button>
                    {joinUrl && <button type="button" className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs hover:bg-surface-2" onClick={() => { onTranscript(joinUrl); setMoreOpen(false); }}>{t("calendar.eventPopover.transcripts")}</button>}
                    {joinUrl && <button type="button" className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs hover:bg-surface-2" onClick={() => { onAttendance(joinUrl); setMoreOpen(false); }}>{t("calendar.eventPopover.attendance")}</button>}
                    {event.isOrganizer && <button type="button" className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs hover:bg-surface-2" onClick={() => { onEdit(); setMoreOpen(false); }}>{t("calendar.eventPopover.edit")}</button>}
                    {event.isOrganizer && <button type="button" className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs text-danger hover:bg-surface-2" onClick={() => { onDelete(); setMoreOpen(false); }}>{t("calendar.eventPopover.delete")}</button>}
                  </div>}
                </div>
              </footer>
            </div>
          </>}
          {issue && <p role="alert" className="m-0 px-5 pb-3 text-xs text-danger">{issue}</p>}
        </div>
      </section>
    </>
  );
}

function DetailRow({ icon, children }: { icon: ReactNode; children: ReactNode }) {
  return <div className="grid grid-cols-[28px_minmax(0,1fr)] items-start gap-2 px-5"><span className="mt-3 flex justify-center text-muted" aria-hidden="true">{icon}</span>{children}</div>;
}

function responseLabel(response: string | null, t: (id: MessageId) => string) {
  if (response === "accepted") return t("calendar.eventPopover.responseAccepted");
  if (response === "declined") return t("calendar.eventPopover.responseDeclined");
  if (response === "tentativelyAccepted") return t("calendar.eventPopover.responseMaybe");
  return t("calendar.eventPopover.responseNone");
}
