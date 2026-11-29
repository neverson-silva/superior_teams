import { invoke } from "@tauri-apps/api/core";
import { ArrowLeft, CalendarDays, Hash, LoaderCircle, MessageSquareText, Search, Users } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { ProfilePhoto } from "../../components/ProfilePhoto";
import { UserProfileHoverTarget } from "../chat/UserProfileHoverCard";
import type {
  GlobalSearchBootstrap,
  GlobalSearchCalendarEvent,
  GlobalSearchCategory,
  GlobalSearchConversation,
  GlobalSearchMessage,
  GlobalSearchPerson,
} from "./search-types";
import { globalSearchCategories } from "./search-types";

type RemoteMessagePage = {
  items: Array<{ messageId: string; chatId: string; summary: string; senderName: string; createdAt: string | null }>;
  nextOffset: number | null;
};
type DirectoryPerson = { id: string; displayName: string | null; mail: string | null; userPrincipalName: string | null };

function dayBoundary(value: string, inclusiveEnd = false) {
  if (!value) return null;
  const [year, month, day] = value.split("-").map(Number);
  if (![year, month, day].every(Number.isFinite)) return null;
  const localMidnight = new Date(year, month - 1, day + (inclusiveEnd ? 1 : 0));
  return Number.isNaN(localMidnight.getTime()) ? null : localMidnight.toISOString();
}

function formatDate(value: string | null | undefined) {
  if (!value) return "";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  return new Intl.DateTimeFormat("pt-BR", { day: "2-digit", month: "short", hour: "2-digit", minute: "2-digit" }).format(date);
}

function highlight(text: string, query: string) {
  const terms = query.trim().split(/\s+/).filter(Boolean).sort((a, b) => b.length - a.length);
  if (!terms.length) return text;
  const escaped = terms.map((term) => term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const expression = new RegExp(`(${escaped.join("|")})`, "ig");
  return text.split(expression).map((part, index) => terms.some((term) => part.toLocaleLowerCase() === term.toLocaleLowerCase())
    ? <mark key={index} className="rounded-[2px] bg-warning/25 text-app-text">{part}</mark>
    : <span key={index}>{part}</span>);
}

function mergeMessages(...groups: GlobalSearchMessage[][]) {
  const byKey = new Map<string, GlobalSearchMessage>();
  for (const item of groups.flat()) {
    const key = `${item.chatId}\u0000${item.messageId}`;
    const current = byKey.get(key);
    byKey.set(key, current ? { ...item, chatTitle: item.chatTitle || current.chatTitle, chatType: item.chatType || current.chatType } : item);
  }
  return [...byKey.values()].sort((left, right) => {
    const leftTime = left.createdAt ? new Date(left.createdAt).getTime() : 0;
    const rightTime = right.createdAt ? new Date(right.createdAt).getTime() : 0;
    return rightTime - leftTime;
  });
}

function channelIdFromHistoryId(id: string) {
  const parts = id.replace(/^channel:/, "");
  const separator = parts.indexOf(":");
  return separator < 0 ? "" : parts.slice(separator + 1);
}

function categoryResultLabel(category: GlobalSearchCategory) {
  return globalSearchCategories.find((item) => item.id === category)?.label ?? "Todas";
}

export function GlobalSearchResultsScreen({
  query,
  initialCategory,
  bootstrap,
  onBack,
  onOpenConversation,
  onOpenPerson,
  onOpenChannel,
  onOpenCalendarEvent,
}: {
  query: string;
  initialCategory: GlobalSearchCategory;
  bootstrap: GlobalSearchBootstrap | null;
  onBack: () => void;
  onOpenConversation: (chatId: string, messageId?: string) => void;
  onOpenPerson: (person: GlobalSearchPerson) => void;
  onOpenChannel: (channelId: string) => void;
  onOpenCalendarEvent: (event: GlobalSearchCalendarEvent) => void;
}) {
  const [category, setCategory] = useState<GlobalSearchCategory>(initialCategory);
  const [senderFilter, setSenderFilter] = useState("");
  const [fromDate, setFromDate] = useState("");
  const [toDate, setToDate] = useState("");
  const [localMessages, setLocalMessages] = useState<GlobalSearchMessage[]>([]);
  const [remoteMessages, setRemoteMessages] = useState<GlobalSearchMessage[]>([]);
  const [people, setPeople] = useState<GlobalSearchPerson[]>([]);
  const [conversations, setConversations] = useState<GlobalSearchConversation[]>([]);
  const [meetings, setMeetings] = useState<GlobalSearchCalendarEvent[]>([]);
  const [loadedBootstrap, setLoadedBootstrap] = useState<GlobalSearchBootstrap | null>(bootstrap);
  const [localLoading, setLocalLoading] = useState(false);
  const [remoteLoading, setRemoteLoading] = useState(false);
  const [localIssue, setLocalIssue] = useState("");
  const [remoteIssue, setRemoteIssue] = useState("");
  const [nextOffset, setNextOffset] = useState<number | null>(null);
  const [localNextOffset, setLocalNextOffset] = useState<number | null>(null);
  const localRequestId = useRef(0);
  const remoteRequestId = useRef(0);
  const limit = 30;

  useEffect(() => {
    setLoadedBootstrap(bootstrap);
  }, [bootstrap]);

  useEffect(() => {
    if (loadedBootstrap) return;
    let active = true;
    void invoke<GlobalSearchBootstrap>("get_global_search_bootstrap")
      .then((value) => { if (active) setLoadedBootstrap(value); })
      .catch(() => {});
    return () => { active = false; };
  }, [loadedBootstrap]);

  useEffect(() => {
    const request = ++localRequestId.current;
    let active = true;
    const normalized = query.trim();
    setLocalMessages([]);
    setLocalNextOffset(null);
    setConversations([]);
    setMeetings([]);
    setLocalIssue("");
    if (!normalized) {
      setLocalLoading(false);
      return () => { active = false; };
    }
    setLocalLoading(true);
    const tasks: Promise<void>[] = [];
    if (["all", "messages", "files", "images"].includes(category)) {
      tasks.push(invoke<GlobalSearchMessage[]>("search_global_cached_messages", {
        query: normalized,
        category: category === "all" ? "all" : category,
        offset: 0,
        limit: limit + 1,
        sender: senderFilter.trim() || null,
        after: dayBoundary(fromDate),
        before: dayBoundary(toDate, true),
        chatId: null,
      }).then((items) => {
        if (active && request === localRequestId.current) {
          setLocalMessages(items.slice(0, limit));
          setLocalNextOffset(items.length > limit ? limit : null);
        }
      }));
    }
    const conversationCategories = category === "all"
      ? ["chats", "channels", "meetings"]
      : category === "groups" ? ["groups"]
        : category === "channels" ? ["channels"]
          : category === "meetings" ? ["meetings"] : [];
    for (const conversationCategory of conversationCategories) {
      tasks.push(invoke<GlobalSearchConversation[]>("search_global_cached_conversations", {
        query: normalized, category: conversationCategory, limit: 30,
      }).then((items) => {
        if (active && request === localRequestId.current) {
          setConversations((current) => {
            const byId = new Map(current.map((item) => [item.id, item]));
            for (const item of items) byId.set(item.id, item);
            return [...byId.values()];
          });
        }
      }));
    }
    if (category === "all" || category === "meetings") {
      tasks.push(invoke<GlobalSearchCalendarEvent[]>("search_global_cached_calendar", { query: normalized, limit: 30 })
        .then((items) => { if (active && request === localRequestId.current) setMeetings(items); }));
    }
    void Promise.allSettled(tasks).then((results) => {
      if (!active || request !== localRequestId.current) return;
      const failure = results.find((item) => item.status === "rejected");
      if (failure?.status === "rejected") setLocalIssue("Parte do histórico local não pôde ser pesquisada.");
      setLocalLoading(false);
    });
    return () => { active = false; };
  }, [category, fromDate, query, senderFilter, toDate]);

  useEffect(() => {
    const request = ++remoteRequestId.current;
    let active = true;
    setRemoteMessages([]);
    setPeople([]);
    setNextOffset(null);
    setRemoteLoading(false);
    setRemoteIssue("");
    const normalized = query.trim();
    if (normalized.length < 2) {
      setRemoteLoading(false);
      return () => { active = false; };
    }
    const needsMessages = category === "all" || category === "messages";
    const needsPeople = category === "all" || category === "people";
    const tasks: Promise<void>[] = [];
    if (needsMessages) {
      setRemoteLoading(true);
      tasks.push(invoke<RemoteMessagePage>("search_chat_messages", { query: normalized, offset: 0 })
        .then((page) => {
          if (!active || request !== remoteRequestId.current) return;
          setRemoteMessages(page.items.map((item) => ({ ...item, chatTitle: "", chatType: "" })));
          setNextOffset(page.nextOffset);
        })
        .catch(() => {
          if (active && request === remoteRequestId.current) setRemoteIssue("A busca remota de mensagens não respondeu. Os resultados locais continuam disponíveis.");
        }));
    }
    if (needsPeople) {
      tasks.push(invoke<DirectoryPerson[]>("search_directory_people", { query: normalized })
        .then((items) => {
          if (!active || request !== remoteRequestId.current) return;
          setPeople(items.flatMap((item) => item.displayName ? [{ id: item.id, displayName: item.displayName }] : []));
        })
        .catch(() => {
          if (active && request === remoteRequestId.current) setRemoteIssue((current) => current || "O diretório de pessoas não pôde ser pesquisado; pessoas do cache local permanecem disponíveis.");
        }));
    }
    void Promise.allSettled(tasks).then(() => {
      if (active && request === remoteRequestId.current) setRemoteLoading(false);
    });
    return () => { active = false; };
  }, [category, query]);

  const cachedPeople = useMemo(() => (loadedBootstrap?.people ?? []).filter((person) =>
    person.displayName.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()),
  ), [loadedBootstrap?.people, query]);
  const displayedPeople = useMemo(() => {
    const byId = new Map<string, GlobalSearchPerson>();
    for (const person of [...cachedPeople, ...people]) byId.set(person.id.toLocaleLowerCase(), person);
    return [...byId.values()];
  }, [cachedPeople, people]);
  const displayedMessages = useMemo(() => {
    const merged = mergeMessages(localMessages, remoteMessages);
    const from = fromDate ? new Date(dayBoundary(fromDate) ?? 0).getTime() : Number.NEGATIVE_INFINITY;
    const to = toDate ? new Date(dayBoundary(toDate, true) ?? 0).getTime() : Number.POSITIVE_INFINITY;
    const sender = senderFilter.trim().toLocaleLowerCase();
    return merged.filter((item) => {
      const time = item.createdAt ? new Date(item.createdAt).getTime() : 0;
      return (!sender || item.senderName.toLocaleLowerCase().includes(sender)) && time >= from && time < to;
    });
  }, [fromDate, localMessages, remoteMessages, senderFilter, toDate]);

  const displayedConversations = conversations.filter((item) => item.title.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()));
  const filteredMeetings = meetings.filter((item) => item.title.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()));
  const visibleMessages = category === "all" || category === "messages"
    ? displayedMessages
    : category === "files" ? displayedMessages.filter((item) => item.hasFiles)
      : category === "images" ? displayedMessages.filter((item) => item.hasImages) : [];
  const visiblePeople = category === "all" || category === "people" ? displayedPeople : [];
  const visibleConversations = category === "all" || category === "groups" || category === "channels" || category === "meetings"
    ? displayedConversations : [];
  const visibleMeetings = category === "all" || category === "meetings" ? filteredMeetings : [];

  const loadMore = async () => {
    if (remoteLoading || localLoading) return;
    const request = remoteRequestId.current;
    const tasks: Promise<unknown>[] = [];
    const canLoadLocal = localNextOffset !== null && ["all", "messages", "files", "images"].includes(category);
    if (canLoadLocal) {
      const offset = localNextOffset;
      setLocalLoading(true);
      tasks.push(invoke<GlobalSearchMessage[]>("search_global_cached_messages", {
        query: query.trim(), category: category === "all" ? "all" : category,
        offset, limit: limit + 1, sender: senderFilter.trim() || null,
        after: dayBoundary(fromDate), before: dayBoundary(toDate, true), chatId: null,
      }).then((items) => {
        if (request !== remoteRequestId.current) return;
        setLocalMessages((current) => mergeMessages(current, items.slice(0, limit)));
        setLocalNextOffset(items.length > limit ? offset + limit : null);
      }).catch(() => {
        if (request === remoteRequestId.current) setLocalIssue("Não foi possível carregar mais mensagens do histórico local.");
      }).finally(() => { if (request === remoteRequestId.current) setLocalLoading(false); }));
    }
    if (nextOffset !== null && (category === "all" || category === "messages")) {
      setRemoteLoading(true);
      tasks.push(invoke<RemoteMessagePage>("search_chat_messages", { query: query.trim(), offset: nextOffset })
        .then((page) => {
          if (request !== remoteRequestId.current) return;
          setRemoteMessages((current) => mergeMessages(current, page.items.map((item) => ({ ...item, chatTitle: "", chatType: "" }))));
          setNextOffset(page.nextOffset);
        }).catch(() => {
          if (request === remoteRequestId.current) setRemoteIssue("Não foi possível carregar mais mensagens do Teams.");
        }).finally(() => { if (request === remoteRequestId.current) setRemoteLoading(false); }));
    }
    await Promise.allSettled(tasks);
  };

  const channelItems = visibleConversations.filter((item) => item.chatType === "channel");
  const chatItems = visibleConversations.filter((item) => item.chatType !== "channel");
  const count = visiblePeople.length + visibleMessages.length + channelItems.length + chatItems.length + visibleMeetings.length;

  return (
    <section className="global-search-results flex h-full min-h-0 flex-col overflow-hidden bg-app-bg text-app-text" aria-label="Resultados da pesquisa">
      <header className="flex shrink-0 items-center gap-3 border-b border-line bg-surface-1 px-5 py-3">
        <button className="inline-flex size-8 cursor-pointer items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-app-text" type="button" onClick={onBack} aria-label="Voltar"><ArrowLeft size={18} /></button>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2 text-xs text-muted"><Search size={13} /> Resultados da pesquisa</div>
          <h1 className="mt-1 truncate text-base font-semibold">{query}</h1>
        </div>
        <span className="hidden text-xs text-muted sm:inline">{categoryResultLabel(category)}</span>
      </header>

      <nav className="flex shrink-0 gap-1 overflow-x-auto border-b border-line px-5 py-2" aria-label="Categorias da pesquisa">
        {globalSearchCategories.map((item) => (
          <button key={item.id} type="button" aria-pressed={category === item.id} onClick={() => setCategory(item.id)}
            className={`min-h-8 shrink-0 cursor-pointer rounded-full px-3 text-xs transition-colors ${category === item.id ? "bg-search-category-selected text-text-on-accent" : "bg-surface-2 text-muted hover:bg-surface-3 hover:text-app-text"}`}>
            {item.label}
          </button>
        ))}
      </nav>

      {(category === "all" || category === "messages") && (
        <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-line-soft px-5 py-2.5 text-xs">
          <span className="text-muted">Filtrar por</span>
          <label className="flex items-center gap-2 rounded-md border border-line bg-surface-1 px-2 py-1.5 text-muted">
            Remetente <input className="w-36 bg-transparent text-app-text outline-none placeholder:text-muted-2" value={senderFilter} onChange={(event) => setSenderFilter(event.target.value)} placeholder="Qualquer pessoa" aria-label="Filtrar por remetente" />
          </label>
          <label className="flex items-center gap-2 rounded-md border border-line bg-surface-1 px-2 py-1 text-muted">De <input className="bg-transparent text-app-text outline-none" type="date" value={fromDate} onChange={(event) => setFromDate(event.target.value)} aria-label="Data inicial" /></label>
          <label className="flex items-center gap-2 rounded-md border border-line bg-surface-1 px-2 py-1 text-muted">Até <input className="bg-transparent text-app-text outline-none" type="date" value={toDate} onChange={(event) => setToDate(event.target.value)} aria-label="Data final" /></label>
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
        {(localLoading || remoteLoading) && count === 0 && <div className="flex items-center gap-2 py-5 text-sm text-muted" role="status"><LoaderCircle className="animate-spin" size={16} /> Pesquisando em mensagens, conversas e pessoas…</div>}
        {localIssue && <p className="mb-3 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning" role="status">{localIssue}</p>}
        {remoteIssue && <p className="mb-3 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning" role="status">{remoteIssue}</p>}

        {visiblePeople.length > 0 && <section className="mb-6" aria-label="Pessoas">
          <h2 className="mb-2 text-sm font-semibold">Pessoas</h2>
          <div className="flex flex-wrap gap-2">
            {visiblePeople.map((person) => <UserProfileHoverTarget key={person.id} person={person}>{(hoverProps) => <button {...hoverProps} type="button" onClick={() => onOpenPerson(person)} className="flex w-[min(260px,100%)] cursor-pointer items-center gap-3 rounded-lg border border-line bg-surface-1 p-2.5 text-left transition-colors hover:bg-surface-2">
              <span className="relative grid size-10 shrink-0 place-items-center overflow-hidden rounded-full bg-surface-3 text-xs font-semibold"><ProfilePhoto userId={person.id} displayName={person.displayName} /></span>
              <span className="min-w-0"><span className="block truncate text-sm font-medium">{person.displayName}</span><span className="block truncate text-xs text-muted">Pessoa do diretório</span></span>
            </button>}</UserProfileHoverTarget>)}
          </div>
        </section>}

        {visibleMessages.length > 0 && <section className="mb-6" aria-label="Mensagens">
          <h2 className="mb-2 text-sm font-semibold">Mensagens</h2>
          <div className="flex flex-col gap-2">
            {visibleMessages.map((item) => <button key={`${item.chatId}:${item.messageId}`} type="button" onClick={() => onOpenConversation(item.chatId, item.messageId)} className="flex cursor-pointer flex-col gap-2 rounded-lg border border-line bg-surface-1 px-4 py-3 text-left transition-colors hover:bg-surface-2">
              <span className="flex min-w-0 items-center justify-between gap-3 border-b border-line-soft pb-2 text-xs text-muted"><span className="truncate">{item.chatTitle || "Conversa encontrada"}</span><time className="shrink-0">{formatDate(item.createdAt)}</time></span>
              <span className="flex gap-3"><span className="grid size-8 shrink-0 place-items-center rounded-full bg-surface-3 text-xs font-semibold text-muted">{item.senderName.split(/\s+/).slice(0, 2).map((part) => part[0]).join("").toLocaleUpperCase()}</span><span className="min-w-0"><span className="mb-1 block text-xs text-muted">{item.senderName}</span><span className="line-clamp-2 text-sm leading-5">{highlight(item.summary || "Mensagem sem prévia disponível.", query)}</span></span></span>
            </button>)}
          </div>
          {(nextOffset !== null && (category === "all" || category === "messages") || localNextOffset !== null) && <button className="mt-3 min-h-9 cursor-pointer rounded-md border border-line px-3 text-sm text-brand-bright hover:bg-surface-2 disabled:cursor-not-allowed disabled:opacity-50" type="button" onClick={() => void loadMore()} disabled={remoteLoading || localLoading}>{remoteLoading || localLoading ? "Carregando…" : "Carregar mais mensagens"}</button>}
        </section>}

        {channelItems.length > 0 && <section className="mb-6" aria-label="Canais">
          <h2 className="mb-2 text-sm font-semibold">Canais</h2>
          <div className="grid gap-2 sm:grid-cols-2 xl:grid-cols-3">{channelItems.map((item) => <button key={item.id} type="button" onClick={() => { const id = channelIdFromHistoryId(item.id); if (id) onOpenChannel(id); }} className="flex cursor-pointer items-center gap-3 rounded-lg border border-line bg-surface-1 p-3 text-left hover:bg-surface-2"><Hash size={18} className="shrink-0 text-muted" /><span className="min-w-0"><span className="block truncate text-sm font-medium">{item.title}</span><span className="block truncate text-xs text-muted">Canal</span></span></button>)}</div>
        </section>}

        {chatItems.length > 0 && <section className="mb-6" aria-label={category === "meetings" ? "Conversas de reunião" : "Chats em grupo"}>
          <h2 className="mb-2 text-sm font-semibold">{category === "meetings" ? "Conversas de reunião" : "Chats em grupo"}</h2>
          <div className="grid gap-2 sm:grid-cols-2 xl:grid-cols-3">{chatItems.map((item) => <button key={item.id} type="button" onClick={() => onOpenConversation(item.id)} className="flex cursor-pointer items-center gap-3 rounded-lg border border-line bg-surface-1 p-3 text-left hover:bg-surface-2"><Users size={18} className="shrink-0 text-muted" /><span className="min-w-0"><span className="block truncate text-sm font-medium">{item.title}</span><span className="block truncate text-xs text-muted">{item.preview}</span></span></button>)}</div>
        </section>}

        {visibleMeetings.length > 0 && <section className="mb-6" aria-label="Reuniões">
          <h2 className="mb-2 text-sm font-semibold">Reuniões</h2>
          <div className="flex flex-col gap-2">{visibleMeetings.map((item) => <button key={item.id} type="button" onClick={() => onOpenCalendarEvent(item)} className="flex cursor-pointer items-center gap-3 rounded-lg border border-line bg-surface-1 px-4 py-3 text-left hover:bg-surface-2"><CalendarDays size={18} className="shrink-0 text-muted" /><span className="min-w-0 flex-1"><span className="block truncate text-sm font-medium">{item.title}</span><span className="block truncate text-xs text-muted">{formatDate(item.startsAt)}{item.location ? ` · ${item.location}` : ""}</span></span></button>)}</div>
        </section>}

        {!localLoading && !remoteLoading && !count && !localIssue && !remoteIssue && <div className="flex min-h-36 flex-col items-center justify-center text-center text-sm text-muted"><Search size={24} className="mb-2 opacity-50" /><p>Nenhum resultado em {categoryResultLabel(category).toLocaleLowerCase()} no conteúdo disponível.</p><p className="mt-1 text-xs">O histórico local só inclui conversas e mensagens já sincronizadas neste dispositivo.</p></div>}
        {count > 0 && <p className="pb-4 text-xs text-muted">Os resultados locais vêm do índice SQLite desta conta. Mensagens remotas e pessoas vêm dos endpoints Graph já usados pelo app.</p>}
      </div>
      <footer className="flex shrink-0 items-center gap-2 border-t border-line bg-surface-1 px-5 py-2.5 text-xs text-muted"><MessageSquareText size={14} /> Pesquisa integrada ao histórico local e aos recursos Graph disponíveis.</footer>
    </section>
  );
}
