import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  CalendarDays, Camera, Check, ChevronRight, Clock3, Copy, Mic, MicOff, Phone, PhoneIncoming,
  PhoneMissed, PhoneOutgoing, RefreshCw, Video, VideoOff, X,
} from "lucide-react";
import { readAppError } from "../../lib/app-error";
import { isReauthenticationIssue, useAuthStore } from "../../stores/auth.store";
import { addDays, calendarIssue, eventDayBounds, loadCalendarRange, openMeeting, type CalendarEvent } from "../calendar/calendar";
import type { Conversation } from "./chat-types";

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
  canStartMeeting,
  meetingPending,
  meetingLink,
  onStartMeeting,
  onOpenChat,
  onClose,
  onNavigate,
}: {
  ready: boolean;
  open: boolean;
  chats: Pick<Conversation, "id" | "avatarMembers">[];
  canStartMeeting: boolean;
  meetingPending: boolean;
  meetingLink: string | null;
  onStartMeeting: () => void;
  onOpenChat: (chatId: string) => void;
  onClose: () => void;
  onNavigate: () => void;
}) {
  const [tab, setTab] = useState<SidebarTab>("calls");
  const [filter, setFilter] = useState<CallFilter>("all");
  const [calls, setCalls] = useState<CallHistoryEntry[]>([]);
  const [callsLoading, setCallsLoading] = useState(false);
  const [callsIssue, setCallsIssue] = useState("");
  const [callsAttempt, setCallsAttempt] = useState(0);
  const [cameraPreviewEnabled, setCameraPreviewEnabled] = useState(true);
  const [micMuted, setMicMuted] = useState(false);
  const [agenda, setAgenda] = useState<{ dayKey: string; events: CalendarEvent[] } | null>(null);
  const [agendaLoading, setAgendaLoading] = useState(false);
  const [agendaIssue, setAgendaIssue] = useState("");
  const [agendaAttempt, setAgendaAttempt] = useState(0);
  const agendaRequest = useRef(0);
  const [openingEventId, setOpeningEventId] = useState<string | null>(null);
  const [openingIssue, setOpeningIssue] = useState("");
  const [copyIssue, setCopyIssue] = useState("");
  const [copied, setCopied] = useState(false);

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
      const issue = readAppError(error, "Não foi possível carregar o histórico de chamadas.");
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      setCallsIssue(issue.message);
    } finally {
      setCallsLoading(false);
    }
  }, []);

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
        setAgendaIssue(calendarIssue(error, "Não foi possível carregar a agenda de hoje."));
      }
    }).finally(() => {
      if (active && agendaRequest.current === requestId) setAgendaLoading(false);
    });
    return () => {
      active = false;
      if (agendaRequest.current === requestId) agendaRequest.current += 1;
    };
  }, [agendaAttempt, dayKey, open, tab]);

  const todaysEvents = agenda?.dayKey === dayKey ? agenda.events : [];
  const missedCount = calls.filter((call) => call.direction === "incoming" && call.outcome === "missed").length;
  const meetingCount = calls.filter((call) => call.isMeeting).length;
  const callDuration = calls.reduce((total, call) => total + (call.durationSeconds ?? 0), 0);

  const copyMeetingLink = async () => {
    if (!meetingLink) return;
    setCopyIssue("");
    setCopied(false);
    try {
      await navigator.clipboard.writeText(meetingLink);
      setCopied(true);
    } catch {
      setCopyIssue("Não foi possível copiar o link nesta janela.");
    }
  };

  const joinEvent = async (event: CalendarEvent) => {
    if (!event.joinUrl) return;
    setOpeningIssue("");
    setOpeningEventId(event.id);
    try {
      await openMeeting(event.joinUrl);
    } catch (error) {
      setOpeningIssue(calendarIssue(error, "Não foi possível abrir a reunião."));
    } finally {
      setOpeningEventId(null);
    }
  };

  return (
    <aside
      className={`call-history-pane flex min-w-0 [min-height:0] [flex-direction:column] overflow-hidden border-l border-line bg-surface-1 transition-[opacity,translate] duration-300 ease-in-out motion-reduce:transition-none max-[1250px]:absolute max-[1250px]:right-0 max-[1250px]:top-0 max-[1250px]:bottom-0 max-[1250px]:z-30 max-[1250px]:w-[min(360px,88vw)] max-[1250px]:shadow-xl ${open ? "translate-x-0 opacity-100" : "pointer-events-none translate-x-2 opacity-0"}`}
      aria-label="Painel de chamadas e agenda"
      aria-hidden={!open}
      inert={!open}
    >
      <header className="flex h-14 shrink-0 items-center gap-2.5 border-b border-line px-3">
        <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-brand-wash text-brand-bright"><Phone size={16} /></span>
        <h2 className="min-w-0 flex-1 truncate text-sm font-semibold text-app-text">Chamadas</h2>
        <button className="inline-flex size-8 items-center justify-center rounded-lg text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand" type="button" aria-label="Atualizar chamadas" title="Atualizar chamadas" disabled={callsLoading} onClick={() => setCallsAttempt((value) => value + 1)}>
          <RefreshCw size={15} className={callsLoading ? "animate-spin" : ""} />
        </button>
        <button className="inline-flex size-8 items-center justify-center rounded-lg text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand" type="button" aria-label="Fechar painel" onClick={onClose}><X size={17} /></button>
      </header>

      <div className="flex h-12 shrink-0 border-b border-line" role="tablist" aria-label="Conteúdo do painel de chamadas">
        <button type="button" role="tab" aria-selected={tab === "calls"} onClick={() => setTab("calls")} className={`relative flex flex-1 items-center justify-center gap-2 text-xs font-semibold transition-colors focus-visible:outline-2 focus-visible:outline-inset focus-visible:outline-brand ${tab === "calls" ? "text-brand-bright after:absolute after:inset-x-4 after:bottom-0 after:h-0.5 after:bg-brand" : "text-muted hover:text-app-text"}`}><Phone size={15} /> Chamadas{calls.length > 0 && <span className="text-[10px] opacity-75">({calls.length})</span>}</button>
        <button type="button" role="tab" aria-selected={tab === "agenda"} onClick={() => setTab("agenda")} className={`relative flex flex-1 items-center justify-center gap-2 text-xs font-semibold transition-colors focus-visible:outline-2 focus-visible:outline-inset focus-visible:outline-brand ${tab === "agenda" ? "text-brand-bright after:absolute after:inset-x-4 after:bottom-0 after:h-0.5 after:bg-brand" : "text-muted hover:text-app-text"}`}><CalendarDays size={15} /> Agenda do dia</button>
      </div>

      {tab === "calls" ? (
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3 [scrollbar-width:thin] [scrollbar-color:var(--surface-3)_transparent]" role="tabpanel" aria-label="Chamadas">
          <section className="shrink-0 rounded-xl border border-line bg-surface-2 p-3.5">
            <div className="mb-3 flex items-center gap-3">
              <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-brand-wash text-brand-bright"><Video size={19} /></span>
              <div className="min-w-0 flex-1"><h3 className="text-sm font-semibold text-app-text">Chamada direta</h3><p className="mt-0.5 text-xs leading-5 text-muted">Ligue para as pessoas desta conversa pelo Teams.</p></div>
            </div>
            <div className="flex gap-2">
              <button className="inline-flex min-h-10 min-w-0 flex-1 items-center justify-center gap-2 rounded-lg border border-brand bg-brand px-3 text-sm font-semibold text-text-on-accent transition-colors hover:border-brand-hover hover:bg-brand-hover active:bg-brand-pressed disabled:cursor-not-allowed disabled:opacity-50" type="button" disabled={!canStartMeeting || meetingPending} onClick={onStartMeeting}><Video size={16} />{meetingPending ? "Preparando…" : "Iniciar chamada"}</button>
              <button className="inline-flex min-h-10 items-center justify-center gap-1.5 rounded-lg border border-line bg-surface-1 px-2.5 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand disabled:cursor-not-allowed disabled:opacity-50" type="button" disabled={!meetingLink || meetingPending} onClick={() => void copyMeetingLink()} title={meetingLink ? "Copiar link da chamada" : "Inicie uma chamada para obter o link"}>{copied ? <Check size={14} className="text-good" /> : <Copy size={14} />}<span>{copied ? "Copiado" : "Link"}</span></button>
            </div>
            {copyIssue && <p className="mt-2 text-[10px] text-warning" role="status">{copyIssue}</p>}
            {!canStartMeeting && <p className="mt-2 text-center text-[11px] text-muted">Abra uma conversa para iniciar uma chamada.</p>}
          </section>

          <section className="shrink-0 overflow-hidden rounded-xl border border-line bg-surface-2">
            <div className="flex items-center gap-2.5 border-b border-line px-3 py-2.5"><span className="grid size-8 place-items-center rounded-lg bg-surface-3 text-brand-bright"><Camera size={16} /></span><div className="min-w-0 flex-1"><h3 className="text-xs font-semibold text-app-text">Prévia da câmera</h3><p className="text-[10px] text-muted">Demonstração visual · sem acesso ao dispositivo</p></div><span className="rounded-full border border-line bg-surface-1 px-2 py-1 text-[9px] font-medium text-muted">SIMULADA</span></div>
            <div className="relative mx-3 mt-3 flex aspect-video items-center justify-center overflow-hidden rounded-lg border border-line bg-surface-0">
              <div aria-hidden="true" className="absolute inset-0 bg-linear-to-br from-brand-wash via-surface-0 to-surface-2 opacity-80" />
              <div className="relative flex -translate-y-3 flex-col items-center gap-2 text-muted">
                <span className={`grid size-16 place-items-center rounded-full border-2 ${cameraPreviewEnabled ? "border-brand bg-brand-wash text-brand-bright" : "border-line bg-surface-2 text-muted"}`}><span className="text-xl font-semibold">{cameraPreviewEnabled ? "NB" : <VideoOff size={22} />}</span></span>
                <span className="rounded-full border border-line bg-surface-1/90 px-2.5 py-1 text-[10px] text-app-text">Sua prévia</span>
              </div>
              <span className="absolute left-2 top-2 inline-flex items-center gap-1.5 rounded-md border border-line bg-surface-0/90 px-2 py-1 text-[10px] text-app-text"><span className={`size-1.5 rounded-full ${cameraPreviewEnabled ? "bg-good" : "bg-muted"}`} />{cameraPreviewEnabled ? "Vídeo ativo" : "Vídeo desativado"}</span>
              <div className="absolute inset-x-2 bottom-2 flex items-center justify-between gap-2">
                <div className="flex items-center gap-1 rounded-lg border border-line bg-surface-0/90 p-1">
                  <button type="button" onClick={() => setCameraPreviewEnabled((enabled) => !enabled)} aria-label={cameraPreviewEnabled ? "Desativar prévia simulada da câmera" : "Ativar prévia simulada da câmera"} aria-pressed={cameraPreviewEnabled} className={`grid size-8 place-items-center rounded-md transition-colors focus-visible:outline-2 focus-visible:outline-brand ${cameraPreviewEnabled ? "bg-brand text-text-on-accent" : "text-muted hover:bg-surface-2"}`}><Video size={15} /></button>
                  <button type="button" onClick={() => setMicMuted((muted) => !muted)} aria-label={micMuted ? "Ativar microfone simulado" : "Silenciar microfone simulado"} aria-pressed={micMuted} className={`grid size-8 place-items-center rounded-md transition-colors focus-visible:outline-2 focus-visible:outline-brand ${micMuted ? "bg-danger-subtle text-danger" : "text-muted hover:bg-surface-2"}`}>{micMuted ? <MicOff size={15} /> : <Mic size={15} />}</button>
                </div>
                <span className="max-w-[55%] truncate rounded-md border border-line bg-surface-0/90 px-2 py-2 text-[10px] text-muted">Câmera simulada</span>
              </div>
            </div>
            <p className="px-3 pb-3 pt-2 text-[10px] leading-4 text-muted">Os botões alteram somente esta demonstração; nenhum áudio ou vídeo é capturado.</p>
          </section>

          <section className="shrink-0 rounded-xl border border-line bg-surface-2 p-3">
            <div className="flex items-center gap-2.5"><span className="grid size-8 place-items-center rounded-lg bg-brand-wash text-brand-bright"><Clock3 size={16} /></span><div className="min-w-0 flex-1"><p className="text-xs font-semibold text-app-text">Tempo em chamadas</p><p className="mt-0.5 text-[10px] text-muted">{calls.length} registros recentes</p></div><strong className="rounded-md border border-line bg-surface-1 px-2 py-1.5 text-xs font-medium text-brand-bright">{formatDuration(callDuration)}</strong></div>
          </section>

          <div className="flex items-center justify-between gap-2 px-0.5 pt-1"><h3 className="text-xs font-semibold text-app-text">Chamadas recentes</h3><span className="text-[10px] text-muted">{callsLoading ? "Sincronizando…" : "Teams"}</span></div>
          <div className="flex flex-wrap gap-1.5" aria-label="Filtrar chamadas">
            <FilterButton active={filter === "all"} onClick={() => setFilter("all")}>Todas {calls.length}</FilterButton>
            <FilterButton active={filter === "meetings"} onClick={() => setFilter("meetings")}>Reuniões {meetingCount}</FilterButton>
            <FilterButton active={filter === "missed"} onClick={() => setFilter("missed")}>Perdidas {missedCount}</FilterButton>
          </div>
          {callsIssue && <div className="flex items-center justify-between gap-2 rounded-lg border border-warning/30 bg-warning/10 p-3 text-xs text-warning" role="alert"><span>{callsIssue}</span><button type="button" className="shrink-0 underline underline-offset-2" onClick={() => setCallsAttempt((value) => value + 1)}>Tentar</button></div>}
          {callsLoading && calls.length === 0 && <p className="rounded-lg px-1 py-3 text-xs text-muted" role="status">Carregando chamadas do Teams…</p>}
          {!callsLoading && !callsIssue && callsFiltered.length === 0 && <p className="rounded-lg px-1 py-3 text-xs text-muted">{calls.length ? "Nenhuma chamada nesta categoria." : "O Teams não retornou chamadas."}</p>}
          <div className="flex flex-col gap-2 pb-1">
            {callsFiltered.map((call) => {
              const canOpenChat = Boolean(call.threadId && chats.some((chat) => chat.id === call.threadId));
              const peerId = call.peerId?.trim().replace(/^8:orgid:/i, "").toLocaleLowerCase();
              const peerName = call.peerName?.trim() || (peerId ? peerNames.get(peerId) : undefined) || null;
              return <CallCard key={call.id} call={{ ...call, peerName }} canOpenChat={canOpenChat} onOpenChat={() => call.threadId && onOpenChat(call.threadId)} />;
            })}
          </div>
          <button type="button" className="inline-flex min-h-10 shrink-0 items-center justify-center gap-2 rounded-lg border border-line bg-surface-2 px-3 text-xs font-semibold text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand" onClick={onNavigate}><CalendarDays size={15} className="text-brand-bright" /> Programar próxima chamada</button>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3 [scrollbar-width:thin] [scrollbar-color:var(--surface-3)_transparent]" role="tabpanel" aria-label="Agenda do dia">
          <section className="rounded-xl border border-line bg-surface-2 p-3.5">
            <div className="flex items-start gap-3"><span className="grid size-10 shrink-0 place-items-center rounded-xl bg-brand-wash text-brand-bright"><CalendarDays size={20} /></span><div className="min-w-0 flex-1"><h3 className="text-sm font-semibold text-app-text">Agenda de hoje</h3><p className="mt-1 text-xs capitalize text-muted">{new Intl.DateTimeFormat("pt-BR", { weekday: "long", day: "numeric", month: "long" }).format(today)}</p></div><button type="button" aria-label="Atualizar agenda" title="Atualizar agenda" onClick={() => setAgendaAttempt((value) => value + 1)} disabled={agendaLoading} className="grid size-8 shrink-0 place-items-center rounded-lg text-muted transition-colors hover:bg-surface-3 hover:text-app-text disabled:opacity-50"><RefreshCw size={14} className={agendaLoading ? "animate-spin" : ""} /></button></div>
          </section>
          {agendaIssue && <div className="flex flex-col gap-2 rounded-lg border border-warning/30 bg-warning/10 p-3 text-xs text-warning" role="alert"><span>{agendaIssue}</span><button type="button" className="self-start underline underline-offset-2" onClick={() => setAgendaAttempt((value) => value + 1)}>Tentar novamente</button></div>}
          {agendaLoading && todaysEvents.length === 0 && <p className="rounded-lg px-1 py-3 text-xs text-muted" role="status">Carregando agenda do Microsoft 365…</p>}
          {!agendaLoading && !agendaIssue && todaysEvents.length === 0 && <div className="rounded-xl border border-dashed border-line bg-surface-2 px-4 py-8 text-center"><span className="mx-auto mb-3 grid size-11 place-items-center rounded-full bg-surface-3 text-muted"><CalendarDays size={20} /></span><p className="text-sm font-medium text-app-text">Nenhuma reunião hoje</p><p className="mt-1 text-xs leading-5 text-muted">Os eventos do seu calendário aparecerão aqui.</p></div>}
          {todaysEvents.length > 0 && <div className="flex flex-col gap-2">{todaysEvents.map((event) => <AgendaCard key={event.id} event={event} opening={openingEventId === event.id} onJoin={() => void joinEvent(event)} />)}</div>}
          {openingIssue && <p className="rounded-lg border border-warning/30 bg-warning/10 p-3 text-xs text-warning" role="alert">{openingIssue}</p>}
          {agenda?.dayKey === dayKey && agenda.events.length > 0 && agenda.events.some((event) => event.joinUrl) && <p className="text-[10px] leading-4 text-muted">Abra uma reunião pelo botão de entrada no cartão do evento.</p>}
          <button type="button" className="mt-auto inline-flex min-h-10 shrink-0 items-center justify-center gap-2 rounded-lg border border-line bg-surface-2 px-3 text-xs font-semibold text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand" onClick={onNavigate}><CalendarDays size={15} className="text-brand-bright" /> Abrir calendário completo <ChevronRight size={14} /></button>
        </div>
      )}
    </aside>
  );
}

function FilterButton({ active, onClick, children }: { active: boolean; onClick: () => void; children: ReactNode }) {
  return <button type="button" onClick={onClick} aria-pressed={active} className={`min-h-7 rounded-full border px-2.5 text-[10px] transition-colors focus-visible:outline-2 focus-visible:outline-brand ${active ? "border-brand bg-brand-wash text-brand-bright" : "border-line bg-surface-1 text-muted hover:bg-surface-2 hover:text-app-text"}`}>{children}</button>;
}

function CallCard({ call, canOpenChat, onOpenChat }: { call: CallHistoryEntry; canOpenChat: boolean; onOpenChat: () => void }) {
  const missed = call.direction === "incoming" && call.outcome === "missed";
  const Icon = missed ? PhoneMissed : call.direction === "incoming" ? PhoneIncoming : PhoneOutgoing;
  const title = call.peerName || (call.isMeeting ? "Reunião do Teams" : "Contato sem identificação");
  const outcome = missed ? "Não atendida" : call.outcome === "missed" ? "Sem resposta" : call.outcome === "declined" ? "Recusada" : "Concluída";
  return <article className="flex min-w-0 items-start gap-2.5 rounded-xl border border-line bg-surface-2 p-2.5">
    <span className={`grid size-9 shrink-0 place-items-center rounded-lg ${missed ? "bg-danger-subtle text-danger" : "bg-brand-wash text-brand-bright"}`}><Icon size={16} /></span>
    <div className="min-w-0 flex-1"><div className="flex min-w-0 items-start justify-between gap-2"><b className="truncate text-xs font-semibold text-app-text" title={title}>{title}</b><time className="shrink-0 text-[10px] text-muted">{formatCallDate(call.startedAt)}</time></div><p className="mt-1 truncate text-[10px] text-muted">{call.direction === "incoming" ? "Recebida" : "Efetuada"} · {call.durationSeconds === null ? outcome : formatDuration(call.durationSeconds)}{call.isMeeting ? " · Reunião" : ""}</p>{canOpenChat && <button type="button" onClick={onOpenChat} className="mt-2 inline-flex items-center gap-1 text-[10px] font-medium text-brand-bright hover:underline focus-visible:outline-2 focus-visible:outline-brand">Abrir conversa <ChevronRight size={12} /></button>}</div>
  </article>;
}

function AgendaCard({ event, opening, onJoin }: { event: CalendarEvent; opening: boolean; onJoin: () => void }) {
  const [startsAt, endsAt] = eventDayBounds(event);
  const time = event.allDay ? "Dia todo" : `${clock(startsAt)} – ${clock(endsAt)}`;
  const past = endsAt.getTime() <= Date.now();
  return <article className="rounded-xl border border-line bg-surface-2 p-3">
    <div className="flex items-start gap-2.5"><span className="grid size-8 shrink-0 place-items-center rounded-lg bg-brand-wash text-brand-bright"><Video size={15} /></span><div className="min-w-0 flex-1"><h3 className="break-words text-xs font-semibold leading-5 text-app-text">{event.title || "Reunião sem título"}</h3><p className="mt-1 flex items-center gap-1.5 text-[10px] text-muted"><Clock3 size={12} />{time}{past ? " · Encerrada" : ""}</p>{event.location && <p className="mt-1 truncate text-[10px] text-muted">{event.location}</p>}</div></div>
    {event.joinUrl && !past && <button type="button" onClick={onJoin} disabled={opening} className="mt-3 inline-flex min-h-8 w-full items-center justify-center gap-1.5 rounded-lg border border-brand bg-brand px-2 text-[11px] font-semibold text-text-on-accent transition-colors hover:bg-brand-hover disabled:opacity-50">{opening ? <RefreshCw size={13} className="animate-spin" /> : <Video size={13} />}Entrar na reunião</button>}
    {!event.joinUrl && !past && <p className="mt-2 text-[10px] text-muted">Link de reunião indisponível neste evento.</p>}
  </article>;
}

function formatCallDate(value: string) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  const sameDay = date.toDateString() === new Date().toDateString();
  return new Intl.DateTimeFormat("pt-BR", sameDay ? { hour: "2-digit", minute: "2-digit" } : { day: "2-digit", month: "2-digit" }).format(date);
}

function formatDuration(seconds: number) {
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  if (hours > 0) return `${hours}h ${minutes.toString().padStart(2, "0")}m`;
  if (minutes > 0) return `${minutes} min`;
  return `${seconds} s`;
}

function clock(date: Date) {
  return new Intl.DateTimeFormat("pt-BR", { hour: "2-digit", minute: "2-digit" }).format(date);
}
