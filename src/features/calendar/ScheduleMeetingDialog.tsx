import { useLocale } from "../../i18n/LocaleProvider";
import type { MessageId } from "../../i18n/messages";
import { useRef, useState, type FormEvent } from "react";
import type { Dayjs } from "dayjs";
import { accountDate, accountWallTime, dayjs } from "../../lib/date-time";
import { CalendarDialog } from "./CalendarDialog";
import { calendarIssue, loadCalendarAvailability, localDateKey, localDateTime, scheduleMeeting, updateCalendarEvent, type CalendarAvailability, type CalendarEvent } from "./calendar";
import { chatUiStyles } from "../chat/chat-ui-styles";

const HALF_HOUR_MS = 30 * 60_000;
const dateFormat = "YYYY-MM-DD";

type MeetingDateInput = { value: string; instant?: number };

function timedInput(instant: Dayjs): MeetingDateInput {
  return { value: localDateTime(instant), instant: instant.valueOf() };
}

function initialMeetingTimes(week: Dayjs, timeZone: string, event?: CalendarEvent): { start: MeetingDateInput; end: MeetingDateInput } {
  if (event?.allDay) {
    return { start: { value: event.startsAt.slice(0, 10) }, end: { value: event.endsAt.slice(0, 10) } };
  }
  if (event) {
    return { start: timedInput(accountDate(event.startsAt, timeZone)), end: timedInput(accountDate(event.endsAt, timeZone)) };
  }
  const now = accountDate(undefined, timeZone);
  const elapsed = (now.minute() % 30) * 60_000 + now.second() * 1_000 + now.millisecond();
  const nextHalfHour = now.valueOf() + (HALF_HOUR_MS - elapsed) % HALF_HOUR_MS;
  const weekMorning = accountWallTime(`${localDateKey(week)}T09:00`, timeZone);
  const start = Math.max(nextHalfHour, weekMorning.valueOf());
  return {
    start: timedInput(accountDate(start, timeZone)),
    end: timedInput(accountDate(start + HALF_HOUR_MS, timeZone)),
  };
}

export function ScheduleMeetingDialog({ week, event: editingEvent, onClose, onSaved }: {
  week: Dayjs;
  event?: CalendarEvent;
  onClose: () => void;
  onSaved: (event: CalendarEvent) => void;
}) {
  const { t, timeZone, formatTime } = useLocale();

  // Keep an open draft bound to the zone in which its wall times were entered.
  const [formZone] = useState(timeZone);
  const [initialTimes] = useState(() => initialMeetingTimes(week, formZone, editingEvent));
  const [start, setStart] = useState(initialTimes.start);
  const [end, setEnd] = useState(initialTimes.end);
  const allDay = editingEvent?.allDay ?? false;
  const inputType = allDay ? "date" : "datetime-local";
  const [title, setTitle] = useState(editingEvent?.title ?? "");
  const [reminder, setReminder] = useState<number | null>(editingEvent?.reminderMinutesBeforeStart ?? 15);
  const [guests, setGuests] = useState("");
  const [pending, setPending] = useState(false);
  const [issue, setIssue] = useState("");
  const [availability, setAvailability] = useState<CalendarAvailability | null>(null);
  const [availabilityPending, setAvailabilityPending] = useState(false);
  const [availabilityIssue, setAvailabilityIssue] = useState("");
  const saving = useRef(false);
  const lastTransaction = useRef<{ key: string; id: string } | null>(null);

  const availabilityAddresses = [...new Set(guests.split(/[,;\n]+/).map((value) => value.trim()).filter(Boolean))];

  function parseInput({ value, instant }: MeetingDateInput) {
    if (allDay) return dayjs.utc(value, dateFormat, true);
    // Keep original and generated instants distinct during a repeated clock hour.
    if (instant !== undefined) return dayjs.utc(instant);
    const parsed = accountWallTime(value, formZone);
    return parsed.isValid() && localDateTime(parsed) === value ? parsed : dayjs(NaN);
  }

  async function checkAvailability() {
    const startDate = parseInput(start);
    const endDate = parseInput(end);
    if (!availabilityAddresses.length || !(endDate.valueOf() > startDate.valueOf())) {
      setAvailabilityIssue(t("schedule-meeting.availabilityValidation"));
      setAvailability(null);
      return;
    }
    setAvailabilityPending(true);
    setAvailabilityIssue("");
    setAvailability(null);
    try {
      setAvailability(await loadCalendarAvailability(availabilityAddresses, startDate.toISOString(), endDate.toISOString()));
    } catch (error) {
      setAvailabilityIssue(calendarIssue(error, t("schedule-meeting.availabilityError")));
    } finally {
      setAvailabilityPending(false);
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (saving.current) return;
    const startDate = parseInput(start);
    const endDate = parseInput(end);
    if (!(endDate.valueOf() > startDate.valueOf()) || (!editingEvent && endDate.valueOf() <= dayjs.utc().valueOf())) {
      setIssue(editingEvent
        ? t("schedule-meeting.invalidEdit")
        : t("schedule-meeting.invalidNew"));
      return;
    }
    const attendees = guests.split(/[,;\n]+/).map((value) => value.trim()).filter(Boolean);
    const draft = { title: title.trim(), startsAt: startDate.toISOString(), endsAt: endDate.toISOString(), attendees, reminderMinutesBeforeStart: reminder };
    if (!editingEvent) {
      const key = JSON.stringify(draft);
      if (lastTransaction.current?.key !== key) {
        lastTransaction.current = { key, id: crypto.randomUUID() };
      }
    }
    saving.current = true;
    setPending(true);
    setIssue("");
    try {
      const saved = editingEvent
        ? await updateCalendarEvent({ id: editingEvent.id, title: draft.title, startsAt: draft.startsAt, endsAt: draft.endsAt, reminderMinutesBeforeStart: draft.reminderMinutesBeforeStart })
        : await scheduleMeeting({ ...draft, transactionId: lastTransaction.current!.id });
      onSaved(saved);
    } catch (error) {
      setIssue(calendarIssue(error, t("schedule-meeting.scheduleError")));
    } finally {
      saving.current = false;
      setPending(false);
    }
  }

  return (
    <CalendarDialog title={editingEvent ? t("schedule-meeting.edit") : t("schedule-meeting.create")} onClose={onClose} busy={pending}>
      <form className="grid gap-4 p-[17px]" onSubmit={(event) => void submit(event)}>
        <label className={`${chatUiStyles.dialogs.field} block`}>
          <span>{t("schedule-meeting.title")}</span>
          <input className={chatUiStyles.dialogs.input} value={title} onChange={(event) => setTitle(event.target.value)} maxLength={250} required disabled={pending} />
        </label>
        <label className={chatUiStyles.dialogs.field}>
          <span>{t("schedule-meeting.start")}</span>
          <input className={chatUiStyles.dialogs.input} type={inputType} title={allDay ? undefined : formZone} value={start.value} onChange={(event) => {
            const value = event.target.value;
            const input = value === initialTimes.start.value ? initialTimes.start : { value };
            setStart(input);
            setAvailability(null);
            const date = parseInput(input);
            const previousEnd = parseInput(end);
            if (date.isValid() && !(previousEnd.valueOf() > date.valueOf())) {
              setEnd(allDay
                ? { value: date.add(1, "day").format(dateFormat) }
                : timedInput(accountDate(date.valueOf() + HALF_HOUR_MS, formZone)));
            }
          }} required disabled={pending} />
        </label>
        <label className={chatUiStyles.dialogs.field}>
          <span>{t("schedule-meeting.end")}</span>
          <input className={chatUiStyles.dialogs.input} type={inputType} title={allDay ? undefined : formZone} value={end.value} onChange={(event) => {
            const value = event.target.value;
            setEnd(value === initialTimes.end.value ? initialTimes.end : { value });
            setAvailability(null);
          }} required disabled={pending} />
        </label>
        <label className={chatUiStyles.dialogs.field}>
          <span>{t("schedule-meeting.reminder")}</span>
          <select className={chatUiStyles.dialogs.input} value={reminder ?? "off"} onChange={(event) => setReminder(event.target.value === "off" ? null : Number(event.target.value))} disabled={pending}>
            <option value="off">{t("schedule-meeting.off")}</option>
            {[...new Set([0, 5, 10, 15, 30, 60, ...(editingEvent?.reminderMinutesBeforeStart != null ? [editingEvent.reminderMinutesBeforeStart] : [])])].sort((a, b) => a - b).map((minutes) => <option key={minutes} value={minutes}>{minutes === 0 ? t("schedule-meeting.atTime") : `${minutes} ${t("schedule-meeting.before")}${!([0, 5, 10, 15, 30, 60].includes(minutes)) ? t("schedule-meeting.current") : ""}`}</option>)}
          </select>
        </label>
        {editingEvent ? (
          <p className="text-xs leading-5 text-muted">{t("schedule-meeting.keepAttendees")}</p>
        ) : (
          <label className={chatUiStyles.dialogs.field}>
            <span>{t("schedule-meeting.guests")}</span>
            <textarea className={chatUiStyles.dialogs.textarea} value={guests} onChange={(event) => { setGuests(event.target.value); setAvailability(null); }} placeholder={t("schedule-meeting.guestsPlaceholder")} rows={2} disabled={pending} />
            <span className="mt-1 block text-xs text-muted">{t("schedule-meeting.availabilityNote")}</span>
            {availabilityAddresses.length > 10 && <span className="mt-1 block text-xs text-warning">{t("schedule-meeting.reduceGuests")}</span>}
            <button type="button" className="mt-2 inline-flex min-h-8 items-center justify-center self-start rounded-md border border-line bg-surface-1 px-2.5 text-xs font-medium text-app-text hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={() => void checkAvailability()} disabled={pending || availabilityPending || !availabilityAddresses.length || availabilityAddresses.length > 10}>
              {availabilityPending ? t("schedule-meeting.checking") : t("schedule-meeting.availability")}
            </button>
            {availabilityIssue && <span className="mt-1 block text-xs text-danger" role="alert">{availabilityIssue}</span>}
            {availability && <ul className="mt-2 flex max-h-36 flex-col gap-1 overflow-y-auto text-xs" aria-live="polite">
              {availability.schedules.map((schedule) => <li key={schedule.email} className="flex items-start justify-between gap-2 rounded-md bg-surface-1 px-2 py-1.5">
                <span className="min-w-0 break-all">{schedule.email}</span>
                <span className="shrink-0 text-right text-muted">{schedule.conflicts.length === 0 ? t("schedule-meeting.noConflicts") : schedule.conflicts.map((conflict) => {
                  const startTime = formatTime(conflict.startsAt, { hour: "2-digit", minute: "2-digit", timeZone: formZone });
                  const endTime = formatTime(conflict.endsAt, { hour: "2-digit", minute: "2-digit", timeZone: formZone });
                  const statusIds: Record<string, MessageId> = {
                    busy: "schedule-meeting.status.busy",
                    tentative: "schedule-meeting.status.tentative",
                    oof: "schedule-meeting.status.outOfOffice",
                  };
                  const statusId = statusIds[conflict.status];
                  const status = statusId ? t(statusId) : conflict.status;
                  return `${status} ${startTime}–${endTime}`;
                }).join(", ")}</span>
              </li>)}
            </ul>}
          </label>
        )}
        {issue && <p className={chatUiStyles.dialogs.error} role="alert">{issue}</p>}
        <footer className={chatUiStyles.dialogs.actions}>
          <button type="button" className={chatUiStyles.dialogs.cancel} onClick={onClose} disabled={pending}>{t("schedule-meeting.cancel")}</button>
          <button type="submit" className="inline-flex min-h-[34px] items-center justify-center gap-2 whitespace-nowrap rounded-[7px] border border-brand bg-brand px-3 font-semibold text-text-on-accent transition-colors hover:border-brand-hover hover:bg-brand-hover active:bg-brand-pressed" disabled={pending || !title.trim()}>
            {pending ? (editingEvent ? t("schedule-meeting.saving") : t("schedule-meeting.scheduling")) : editingEvent ? t("schedule-meeting.save") : guests.trim() ? t("schedule-meeting.scheduleAndInvite") : t("schedule-meeting.schedule")}
          </button>
        </footer>
      </form>
    </CalendarDialog>
  );
}
