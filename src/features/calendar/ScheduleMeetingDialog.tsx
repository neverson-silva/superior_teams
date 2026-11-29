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
      setAvailabilityIssue("Informe convidados e um intervalo válido para consultar a disponibilidade.");
      setAvailability(null);
      return;
    }
    setAvailabilityPending(true);
    setAvailabilityIssue("");
    setAvailability(null);
    try {
      setAvailability(await loadCalendarAvailability(availabilityAddresses, startDate.toISOString(), endDate.toISOString()));
    } catch (error) {
      setAvailabilityIssue(calendarIssue(error, "Não foi possível consultar a disponibilidade dos convidados."));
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
        ? "Confira os horários. O fim precisa ser posterior ao início."
        : "Confira os horários. O fim precisa ser posterior ao início e estar no futuro.");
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
      setIssue(calendarIssue(error, "Não foi possível agendar a reunião."));
    } finally {
      saving.current = false;
      setPending(false);
    }
  }

  return (
    <CalendarDialog title={editingEvent ? "Editar evento" : "Nova reunião"} onClose={onClose} busy={pending}>
      <form className="grid gap-4 p-[17px]" onSubmit={(event) => void submit(event)}>
        <label className={`${chatUiStyles.dialogs.field} block`}>
          <span>Título</span>
          <input className={chatUiStyles.dialogs.input} value={title} onChange={(event) => setTitle(event.target.value)} maxLength={250} required disabled={pending} />
        </label>
        <label className={chatUiStyles.dialogs.field}>
          <span>Início</span>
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
          <span>Fim</span>
          <input className={chatUiStyles.dialogs.input} type="datetime-local" value={end} onChange={(event) => { setEnd(event.target.value); setAvailability(null); }} required disabled={pending} />
        </label>
        <label className={chatUiStyles.dialogs.field}>
          <span>Lembrete</span>
          <select className={chatUiStyles.dialogs.input} value={reminder ?? "off"} onChange={(event) => setReminder(event.target.value === "off" ? null : Number(event.target.value))} disabled={pending}>
            <option value="off">Desativado</option>
            {[...new Set([0, 5, 10, 15, 30, 60, ...(editingEvent?.reminderMinutesBeforeStart != null ? [editingEvent.reminderMinutesBeforeStart] : [])])].sort((a, b) => a - b).map((minutes) => <option key={minutes} value={minutes}>{minutes === 0 ? "No horário" : `${minutes} min antes${!([0, 5, 10, 15, 30, 60].includes(minutes)) ? " (atual)" : ""}`}</option>)}
          </select>
        </label>
        {editingEvent ? (
          <p className="text-xs leading-5 text-muted">Os participantes e os dados da reunião do Teams serão mantidos. As alterações podem enviar atualizações aos convidados.</p>
        ) : (
          <label className={chatUiStyles.dialogs.field}>
            <span>Convidados (opcional)</span>
            <textarea className={chatUiStyles.dialogs.textarea} value={guests} onChange={(event) => { setGuests(event.target.value); setAvailability(null); }} placeholder="Separe os e-mails por vírgula ou linha" rows={2} disabled={pending} />
            <span className="mt-1 block text-xs text-muted">Disponibilidade sob demanda para até 10 convidados; a consulta não envia nem salva a reunião.</span>
            {availabilityAddresses.length > 10 && <span className="mt-1 block text-xs text-warning">Reduza a lista a 10 convidados para consultar a disponibilidade.</span>}
            <button type="button" className="mt-2 inline-flex min-h-8 items-center justify-center self-start rounded-md border border-line bg-surface-1 px-2.5 text-xs font-medium text-app-text hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={() => void checkAvailability()} disabled={pending || availabilityPending || !availabilityAddresses.length || availabilityAddresses.length > 10}>
              {availabilityPending ? "Consultando…" : "Ver disponibilidade"}
            </button>
            {availabilityIssue && <span className="mt-1 block text-xs text-danger" role="alert">{availabilityIssue}</span>}
            {availability && <ul className="mt-2 flex max-h-36 flex-col gap-1 overflow-y-auto text-xs" aria-live="polite">
              {availability.schedules.map((schedule) => <li key={schedule.email} className="flex items-start justify-between gap-2 rounded-md bg-surface-1 px-2 py-1.5">
                <span className="min-w-0 break-all">{schedule.email}</span>
                <span className="shrink-0 text-right text-muted">{schedule.conflicts.length === 0 ? "Sem conflitos" : schedule.conflicts.map((conflict) => {
                  const startTime = new Intl.DateTimeFormat("pt-BR", { hour: "2-digit", minute: "2-digit" }).format(new Date(conflict.startsAt));
                  const endTime = new Intl.DateTimeFormat("pt-BR", { hour: "2-digit", minute: "2-digit" }).format(new Date(conflict.endsAt));
                  const status = conflict.status === "busy" ? "ocupado" : conflict.status === "tentative" ? "provisório" : conflict.status === "oof" ? "ausente" : conflict.status;
                  return `${status} ${startTime}–${endTime}`;
                }).join(", ")}</span>
              </li>)}
            </ul>}
          </label>
        )}
        {issue && <p className={chatUiStyles.dialogs.error} role="alert">{issue}</p>}
        <footer className={chatUiStyles.dialogs.actions}>
          <button type="button" className={chatUiStyles.dialogs.cancel} onClick={onClose} disabled={pending}>Cancelar</button>
          <button type="submit" className="inline-flex min-h-[34px] items-center justify-center gap-2 whitespace-nowrap rounded-[7px] border border-brand bg-brand px-3 font-semibold text-text-on-accent transition-colors hover:border-brand-hover hover:bg-brand-hover active:bg-brand-pressed" disabled={pending || !title.trim()}>
            {pending ? (editingEvent ? "Salvando…" : "Agendando…") : editingEvent ? "Salvar alterações" : guests.trim() ? "Agendar e enviar convites" : "Agendar reunião"}
          </button>
        </footer>
      </form>
    </CalendarDialog>
  );
}
