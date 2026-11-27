import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { CalendarClock, Check, ChevronDown, Clock3, Expand, Link2, MapPin, MessageSquare, MoreHorizontal, RefreshCw, Send, Video, X } from "lucide-react";
import { calendarIssue, clockTime, loadCalendarEventAttendees, type CalendarAttendee, type CalendarEvent, type CalendarResponse } from "./calendar";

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
  const panelRef = useRef<HTMLElement>(null);
  const [position, setPosition] = useState({ top: 16, left: 16, ready: false });
  const [attendees, setAttendees] = useState<CalendarAttendee[]>([]);
  const [attendeeIssue, setAttendeeIssue] = useState("");
  const [attendeesLoading, setAttendeesLoading] = useState(false);
  const [comment, setComment] = useState("");
  const [sendEmail, setSendEmail] = useState(true);
  const [joinMenuOpen, setJoinMenuOpen] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  const [copyNotice, setCopyNotice] = useState("");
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
      (error: unknown) => { if (active) setAttendeeIssue(calendarIssue(error, "Não foi possível carregar os participantes.")); },
    ).finally(() => { if (active) setAttendeesLoading(false); });
    return () => { active = false; };
  }, [event.id]);

  const start = new Date(event.startsAt);
  const end = new Date(event.endsAt);
  const accepted = attendees.filter((attendee) => attendee.response === "accepted").length;
  const declined = attendees.filter((attendee) => attendee.response === "declined").length;
  const noResponse = attendees.filter((attendee) => !attendee.response || attendee.response === "notResponded" || attendee.response === "none").length;
  const canRespond = !event.isOrganizer && !event.cancelled && ["accepted", "tentativelyAccepted", "declined", "notResponded"].includes(event.response ?? "");
  const joinUrl = !event.cancelled ? event.joinUrl : null;

  async function copyJoinLink() {
    if (!joinUrl) return;
    try {
      await navigator.clipboard.writeText(joinUrl);
      setCopyNotice("Link copiado");
    } catch {
      setCopyNotice("Não foi possível copiar o link neste dispositivo.");
    }
  }

  return (
    <>
      <section
        ref={panelRef}
        role="dialog"
        aria-label={`Detalhes de ${event.title}`}
        aria-busy={busy || attendeesLoading}
        className={`fixed z-[81] flex max-h-[calc(100dvh-24px)] flex-col overflow-hidden rounded-xl border border-line bg-surface-1 text-app-text shadow-2xl transition-[opacity,transform,width] duration-150 ease-out motion-reduce:transition-none ${expanded ? "w-[min(560px,calc(100vw-24px))]" : "w-[min(400px,calc(100vw-24px))]"}`}
        style={{ top: position.top, left: position.left, opacity: position.ready ? 1 : 0, transform: position.ready ? "translateY(0) scale(1)" : "translateY(4px) scale(0.99)" }}
      >
        <div className="h-1 shrink-0 bg-brand-bright" />
        <div className="min-h-0 overflow-y-auto">
          <header className="flex items-start gap-3 px-5 pb-4 pt-4">
            <h2 className="m-0 min-w-0 flex-1 text-[19px] font-semibold leading-6 text-app-text">{event.title}</h2>
            <button type="button" aria-expanded={expanded} className="grid h-8 w-8 shrink-0 cursor-pointer place-items-center rounded-md text-muted hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={expanded ? "Reduzir detalhes" : "Expandir detalhes"} title={expanded ? "Reduzir" : "Expandir"} onClick={() => setExpanded((value) => !value)}><Expand size={17} /></button>
          </header>

          {(joinUrl || event.threadId || copyNotice) && <div className="flex gap-2 px-4 pb-3">
            {joinUrl && <div className="relative flex w-fit">
              <button type="button" className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-l-md border border-line bg-surface-1 px-3 text-xs font-medium text-app-text hover:bg-surface-3 disabled:cursor-not-allowed disabled:opacity-60" onClick={() => onJoin(joinUrl)}><Video size={15} /> Ingressar</button>
              <button type="button" aria-label="Opções de ingresso" aria-expanded={joinMenuOpen} className="grid h-9 w-8 cursor-pointer place-items-center rounded-r-md border border-l-0 border-line bg-surface-1 text-muted hover:bg-surface-3" onClick={() => setJoinMenuOpen((open) => !open)}><ChevronDown size={14} /></button>
              {joinMenuOpen && <div className="absolute left-0 top-full z-10 mt-1 w-64 rounded-md border border-line bg-surface-3 p-1 shadow-xl"><button type="button" className="flex w-full cursor-pointer items-center gap-2 rounded px-3 py-2 text-left text-xs hover:bg-surface-2" onClick={() => { onJoin(joinUrl); setJoinMenuOpen(false); }}><Video size={15} className="text-brand-bright" />Participar da reunião do Teams</button><button type="button" className="flex w-full cursor-pointer items-center gap-2 rounded px-3 py-2 text-left text-xs hover:bg-surface-2" onClick={() => { void copyJoinLink(); setJoinMenuOpen(false); }}><Link2 size={15} className="text-brand-bright" />Copiar link de adesão</button></div>}
            </div>}
            {event.threadId && <button type="button" className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-md border border-line bg-surface-1 px-3 text-xs font-medium text-app-text hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={() => onOpenChat(event.threadId!)}><MessageSquare size={15} /> Chat</button>}
            {copyNotice && !joinUrl && <span className="text-xs text-muted">{copyNotice}</span>}
            {copyNotice && joinUrl && <span className="sr-only" role="status">{copyNotice}</span>}
          </div>}

          <div className="mx-5 border-t border-line" />
          <DetailRow icon={<Clock3 size={17} />}>
            <div className="min-w-0 py-3 text-[13px] text-app-text">
              <p className="m-0 capitalize">{event.allDay ? `${new Intl.DateTimeFormat("pt-BR", { weekday: "short", day: "numeric", month: "short", year: "2-digit" }).format(start)} · Dia todo` : `${new Intl.DateTimeFormat("pt-BR", { weekday: "short", day: "numeric", month: "short", year: "2-digit" }).format(start)} ${clockTime.format(start)} – ${clockTime.format(end)}`}</p>
              {event.isRecurring && <span className="mt-1 inline-flex items-center gap-1 text-muted"><RefreshCw size={12} /> Série</span>}
            </div>
          </DetailRow>
          <div className="mx-5 border-t border-line" />

          <DetailRow icon={<MapPin size={17} />}>
            <p className="m-0 py-3 text-[13px] text-app-text">{event.location || (joinUrl ? "Reunião do Microsoft Teams" : "Local não informado")}</p>
          </DetailRow>
          <div className="mx-5 border-t border-line" />

          <DetailRow icon={<MessageSquare size={17} />}>
            <div className="min-w-0 py-3">
              <p className="m-0 text-[13px] text-app-text">{event.isOrganizer ? "Você organizou esta reunião." : `${event.organizerName || "Organizador da reunião"} convidou você.`}</p>
              {attendeesLoading ? <p className="mb-0 mt-1 text-xs text-muted">Carregando respostas…</p> : attendeeIssue ? <p className="mb-0 mt-1 text-xs text-muted">{attendeeIssue}</p> : attendees.length > 0 && <p className="mb-0 mt-1 text-xs text-muted">{accepted} aceitaram{declined ? `, ${declined} recusaram` : ""}{noResponse ? `, não respondeu ${noResponse}` : ""}</p>}
            </div>
          </DetailRow>

          {attendees.length > 0 && <div className="mx-5 border-t border-line py-2">
            <details>
              <summary className="cursor-pointer text-xs font-medium text-brand-bright">Ver participantes ({attendees.length})</summary>
              <ul className="m-0 mt-2 flex max-h-28 list-none flex-col gap-1 overflow-y-auto p-0 text-xs text-muted">
                {attendees.slice(0, expanded ? attendees.length : 20).map((attendee, index) => <li key={`${attendee.email ?? attendee.name ?? "participante"}-${index}`} className="flex justify-between gap-2"><span className="truncate">{attendee.name || attendee.email || "Participante"}</span><span className="shrink-0">{responseLabel(attendee.response)}</span></li>)}
              </ul>
            </details>
          </div>}

          <div className="mx-5 border-t border-line" />
          <DetailRow icon={<CalendarClock size={17} />}>
            <div className="min-w-0 py-3 text-[13px] text-muted">
              <p className={`m-0 whitespace-pre-wrap ${expanded ? "" : "line-clamp-4"}`}>{event.description || "Nenhuma descrição foi fornecida para este evento."}</p>
            </div>
          </DetailRow>

          {canRespond && <>
            <div className="mx-5 border-t border-line" />
            <div className="px-5 py-3">
              {event.isRecurring && <label className="mb-2 flex items-center justify-between gap-3 text-xs text-muted">Responder para
                <select value={replyScope} onChange={(e) => setReplyScope(e.target.value as "occurrence" | "series")} className="h-8 cursor-pointer rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright">
                  <option value="occurrence">Esta ocorrência</option>
                  {event.seriesMasterId && <option value="series">Série inteira</option>}
                </select>
              </label>}
              <label className="flex cursor-pointer items-center gap-2 text-xs text-app-text"><input type="checkbox" checked={sendEmail} onChange={(e) => setSendEmail(e.target.checked)} className="accent-brand" /> Enviar resposta ao organizador por e-mail</label>
              <label className="sr-only" htmlFor="calendar-response-comment">Adicionar uma mensagem (opcional)</label>
              <input id="calendar-response-comment" maxLength={500} value={comment} onChange={(e) => setComment(e.target.value)} placeholder="Adicionar uma mensagem (opcional)" className="mt-2 h-9 w-full rounded-md border border-line bg-surface-1 px-2.5 text-xs text-app-text placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" />
              <footer className="mt-3 flex flex-wrap items-center gap-2">
                <button type="button" disabled={busy} className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-md border border-line bg-surface-1 px-3 text-xs font-medium text-app-text hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60" onClick={() => onRespond("accept", comment, sendEmail, replyScope === "series" && event.seriesMasterId ? event.seriesMasterId : event.id)}><Check size={15} className="text-good" /> Aceitar</button>
                <button type="button" disabled={busy} className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-md border border-line bg-surface-1 px-3 text-xs font-medium text-app-text hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60" onClick={() => onRespond("decline", comment, sendEmail, replyScope === "series" && event.seriesMasterId ? event.seriesMasterId : event.id)}><X size={15} className="text-danger" /> Recusar</button>
                <div className="relative ml-auto">
                  <button type="button" aria-label="Mais opções de resposta" className="grid h-9 w-9 cursor-pointer place-items-center rounded-md border border-line bg-surface-1 text-muted hover:bg-surface-3" onClick={() => setMoreOpen((open) => !open)}><MoreHorizontal size={17} /></button>
                  {moreOpen && <div className="absolute bottom-full right-0 z-10 mb-1 w-48 rounded-md border border-line bg-surface-3 p-1 shadow-xl">
                    <button type="button" disabled={busy} className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs hover:bg-surface-2 disabled:cursor-wait" onClick={() => { onRespond("tentativelyAccept", comment, sendEmail, replyScope === "series" && event.seriesMasterId ? event.seriesMasterId : event.id); setMoreOpen(false); }}><Send size={13} className="mr-2 inline" /> Talvez</button>
                    {joinUrl && <button type="button" className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs hover:bg-surface-2" onClick={() => { onTranscript(joinUrl); setMoreOpen(false); }}>Ver transcrições</button>}
                    {joinUrl && <button type="button" className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs hover:bg-surface-2" onClick={() => { onAttendance(joinUrl); setMoreOpen(false); }}>Ver presença</button>}
                    {event.isOrganizer && <button type="button" className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs hover:bg-surface-2" onClick={() => { onEdit(); setMoreOpen(false); }}>Editar evento</button>}
                    {event.isOrganizer && <button type="button" className="w-full cursor-pointer rounded px-3 py-2 text-left text-xs text-danger hover:bg-surface-2" onClick={() => { onDelete(); setMoreOpen(false); }}>Excluir do calendário</button>}
                  </div>}
                </div>
              </footer>
            </div>
          </>}
          {(issue || copyNotice) && <p role={issue ? "alert" : "status"} className="m-0 px-5 pb-3 text-xs text-danger">{issue || copyNotice}</p>}
        </div>
      </section>
    </>
  );
}

function DetailRow({ icon, children }: { icon: ReactNode; children: ReactNode }) {
  return <div className="grid grid-cols-[28px_minmax(0,1fr)] items-start gap-2 px-5"><span className="mt-3 flex justify-center text-muted" aria-hidden="true">{icon}</span>{children}</div>;
}

function responseLabel(response: string | null) {
  if (response === "accepted") return "Aceitou";
  if (response === "declined") return "Recusou";
  if (response === "tentativelyAccepted") return "Talvez";
  return "Sem resposta";
}
