import { useLocale } from "../../i18n/LocaleProvider";
import type { MessageId } from "../../i18n/messages";
import { useRef, useState, type FormEvent } from "react";
import { CalendarDialog } from "./CalendarDialog";
import { calendarIssue, loadCalendarAvailability, localDateTime, scheduleMeeting, updateCalendarEvent, type CalendarAvailability, type CalendarEvent } from "./calendar";
import { chatUiStyles } from "../chat/chat-ui-styles";

const HALF_HOUR_MS = 30 * 60_000;

export function ScheduleMeetingDialog({ week, event: editingEvent, onClose, onSaved }: {
  week: Date;
  event?: CalendarEvent;
  onClose: () => void;
  onSaved: (event: CalendarEvent) => void;
}) {
  const { t, formatTime } = useLocale();

  const [start, setStart] = useState(() => {
    if (editingEvent) return localDateTime(new Date(editingEvent.startsAt));
    const nextHalfHour = new Date(Math.ceil(Date.now() / HALF_HOUR_MS) * HALF_HOUR_MS);
    const weekMorning = new Date(week.getTime());
    weekMorning.setHours(9);
    return localDateTime(new Date(Math.max(nextHalfHour.getTime(), weekMorning.getTime())));
  });
  const [end, setEnd] = useState(() => editingEvent
    ? localDateTime(new Date(editingEvent.endsAt))
    : localDateTime(new Date(new Date(start).getTime() + HALF_HOUR_MS)));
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

  async function checkAvailability() {
    const startDate = new Date(start);
    const endDate = new Date(end);
    if (!availabilityAddresses.length || !Number.isFinite(startDate.getTime()) || !Number.isFinite(endDate.getTime()) || endDate <= startDate) {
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
    const startDate = new Date(start);
    const endDate = new Date(end);
    if (!Number.isFinite(startDate.getTime()) || !Number.isFinite(endDate.getTime()) ||
        localDateTime(startDate) !== start || localDateTime(endDate) !== end ||
        endDate <= startDate || (!editingEvent && endDate.getTime() <= Date.now())) {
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
          <input className={chatUiStyles.dialogs.input} type="datetime-local" value={start} onChange={(event) => {
            const value = event.target.value;
            setStart(value);
            setAvailability(null);
            const date = new Date(value);
            if (Number.isFinite(date.getTime()) && date >= new Date(end)) {
              setEnd(localDateTime(new Date(date.getTime() + HALF_HOUR_MS)));
            }
          }} required disabled={pending} />
        </label>
        <label className={chatUiStyles.dialogs.field}>
          <span>{t("schedule-meeting.end")}</span>
          <input className={chatUiStyles.dialogs.input} type="datetime-local" value={end} onChange={(event) => { setEnd(event.target.value); setAvailability(null); }} required disabled={pending} />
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
                  const startTime = formatTime(conflict.startsAt, { hour: "2-digit", minute: "2-digit" });
                  const endTime = formatTime(conflict.endsAt, { hour: "2-digit", minute: "2-digit" });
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
