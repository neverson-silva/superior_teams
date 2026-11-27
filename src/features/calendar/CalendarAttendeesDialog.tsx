import { useEffect, useRef, useState } from "react";
import { RefreshCw, Users } from "lucide-react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { CalendarDialog } from "./CalendarDialog";
import { calendarIssue, loadCalendarEventAttendees, type CalendarEventAttendees } from "./calendar";

const attendeeTypeLabel: Record<string, string> = {
  required: "Obrigatório",
  optional: "Opcional",
  resource: "Recurso",
};

const attendeeResponseLabel: Record<string, string> = {
  accepted: "Aceitou",
  declined: "Recusou",
  tentativelyaccepted: "Talvez",
  notresponded: "Sem resposta",
  organizer: "Organizador",
  none: "Sem resposta",
};

export function CalendarAttendeesDialog({ eventId, onClose }: { eventId: string; onClose: () => void }) {
  const [result, setResult] = useState<CalendarEventAttendees | null>(null);
  const [issue, setIssue] = useState("");
  const [loading, setLoading] = useState(true);
  const attendees = result?.attendees ?? [];
  const listRef = useRef<HTMLUListElement>(null);
  const virtualizer = useVirtualizer({
    count: attendees.length,
    getScrollElement: () => listRef.current,
    estimateSize: () => 54,
    overscan: 4,
  });

  useEffect(() => {
    let active = true;
    void loadCalendarEventAttendees(eventId).then(
      (attendees) => { if (active) setResult(attendees); },
      (error: unknown) => { if (active) setIssue(calendarIssue(error, "Não foi possível carregar os participantes.")); },
    ).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [eventId]);

  return (
    <CalendarDialog title="Participantes" busy={loading} onClose={onClose}>
      <div className="grid gap-3 p-4">
        {loading && <p className="flex items-center gap-2 text-sm text-muted" role="status"><RefreshCw size={15} className="animate-spin" /> Carregando participantes…</p>}
        {issue && <p className="text-sm text-danger" role="alert">{issue}</p>}
        {!loading && !issue && result?.hiddenByEvent && <p className="text-sm text-muted">A lista de participantes está restrita por este evento.</p>}
        {!loading && !issue && result && !result.hiddenByEvent && result.attendees.length === 0 && <p className="text-sm text-muted">Este evento não tem participantes registrados.</p>}
        {result && !result.hiddenByEvent && attendees.length > 0 && (
          <ul ref={listRef} className="relative max-h-[min(58vh,_520px)] overflow-auto" aria-label="Participantes do evento" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((virtualItem) => {
              const attendee = attendees[virtualItem.index];
              const index = virtualItem.index;
              const title = attendee.name?.trim() || attendee.email?.trim() || "Participante";
              const response = attendee.response?.trim().toLocaleLowerCase();
              const type = attendee.attendeeType?.trim().toLocaleLowerCase();
              return (
                <li key={`${attendee.email ?? title}:${index}`} ref={virtualizer.measureElement} data-index={virtualItem.index} className="absolute left-0 top-0 flex min-h-12 w-full items-center gap-3 rounded-md px-2 py-1.5 hover:bg-surface-2" style={{ transform: `translateY(${virtualItem.start}px)` }}>
                  <span className="grid size-8 shrink-0 place-items-center rounded-full bg-surface-2 text-muted"><Users size={15} /></span>
                  <span className="grid min-w-0 flex-1 gap-0.5">
                    <span className="truncate text-sm text-app-text">{title}</span>
                    {attendee.email && attendee.name && <span className="truncate text-xs text-muted">{attendee.email}</span>}
                  </span>
                  <span className="shrink-0 text-right text-[11px] text-muted">
                    {type && attendeeTypeLabel[type] ? <span className="block">{attendeeTypeLabel[type]}</span> : null}
                    {response && attendeeResponseLabel[response] ? <span className="block">{attendeeResponseLabel[response]}</span> : null}
                  </span>
                </li>
              );
            })}
          </ul>
        )}
        {result?.truncated && <p className="text-xs text-muted">Exibindo os primeiros 500 participantes.</p>}
      </div>
    </CalendarDialog>
  );
}
