import { useLocale } from "../../i18n/LocaleProvider";
import type { MessageId } from "../../i18n/messages";
import { invoke } from "@tauri-apps/api/core";
import { createPortal } from "react-dom";
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import {
  CalendarMonthRegular,
  ChatRegular,
  ChevronRightRegular,
  ClockRegular,
  DismissRegular,
  DocumentTextRegular,
  MentionRegular,
  NumberSymbolRegular,
  PeopleRegular,
  SearchRegular,
  SpinnerIosRegular,
  ThumbDislikeRegular,
  ThumbLikeRegular,
} from "@fluentui/react-icons";
import { ProfilePhoto } from "../../components/ProfilePhoto";
import { UserProfileHoverTarget } from "../chat/UserProfileHoverCard";
import type { GlobalSearchBootstrap, GlobalSearchCalendarEvent, GlobalSearchCategory, GlobalSearchConversation, GlobalSearchMessage, GlobalSearchPerson } from "./search-types";
import { flyoutSearchCategories } from "./search-types";
import { formatDate as formatLocalizedDate } from "../../i18n/format";

type AuthStatus = "checking" | "authenticated" | "needs-attention" | "anonymous";
type RemoteMessagePage = { items: Array<{ messageId: string; chatId: string; summary: string; senderName: string; createdAt: string | null }>; nextOffset: number | null };
type DirectoryPerson = { id: string; displayName: string | null };
type FlyoutPosition = { top: number; left: number; width: number; maxHeight: number };

function dateLabel(value: string | null | undefined, locale: ReturnType<typeof useLocale>["locale"]) {
  if (!value) return "";
  return formatLocalizedDate(value, { day: "2-digit", month: "2-digit" }, locale);
}

function clampPosition(searchBox: HTMLElement | null): FlyoutPosition {
  const margin = 8;
  const viewportWidth = window.innerWidth;
  const viewportHeight = window.innerHeight;
  const bounds = searchBox?.getBoundingClientRect();
  const width = Math.min(viewportWidth - margin * 2, bounds?.width ?? 640);
  const left = bounds ? Math.max(margin, Math.min(bounds.left, viewportWidth - width - margin)) : margin;
  const top = bounds ? Math.min(bounds.bottom, viewportHeight - 240) : 48;
  return { top, left, width, maxHeight: Math.max(220, viewportHeight - top - margin) };
}

function categoryToLocal(category: GlobalSearchCategory) {
  if (category === "images" || category === "files") return category;
  return "messages";
}

export function MessageSearch({
  authStatus,
  onOpenConversation,
  onOpenPerson,
  onOpenChannel,
  onOpenCalendarEvent,
  onShowResults,
}: {
  authStatus: AuthStatus;
  onOpenConversation: (chatId: string, messageId?: string) => void;
  onOpenPerson: (person: GlobalSearchPerson) => void;
  onOpenChannel: (channelId: string) => void;
  onOpenCalendarEvent: (event: GlobalSearchCalendarEvent) => void;
  onShowResults: (query: string, category: GlobalSearchCategory) => void;
}) {
  const { t, locale } = useLocale();
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<GlobalSearchCategory>("messages");
  const [bootstrap, setBootstrap] = useState<GlobalSearchBootstrap | null>(null);
  const [messages, setMessages] = useState<GlobalSearchMessage[]>([]);
  const [people, setPeople] = useState<GlobalSearchPerson[]>([]);
  const [conversations, setConversations] = useState<GlobalSearchConversation[]>([]);
  const [meetings, setMeetings] = useState<GlobalSearchCalendarEvent[]>([]);
  const [nextOffset, setNextOffset] = useState<number | null>(null);
  const [isOpen, setIsOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [issue, setIssue] = useState("");
  const [position, setPosition] = useState<FlyoutPosition>({ top: 48, left: 8, width: 640, maxHeight: 600 });
  const requestId = useRef(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const searchBoxRef = useRef<HTMLFormElement>(null);
  const panelRef = useRef<HTMLElement>(null);
  const wrapperRef = useRef<HTMLDivElement>(null);
  const historyRef = useRef<string[]>([]);

  const refreshBootstrap = useCallback(async () => {
    if (authStatus !== "authenticated") return;
    try {
      const value = await invoke<GlobalSearchBootstrap>("get_global_search_bootstrap");
      setBootstrap(value);
      historyRef.current = value.recentSearches;
    } catch {
      // The flyout can still search Graph and SQLite without its suggestions.
    }
  }, [authStatus]);

  const show = useCallback(() => {
    setPosition(clampPosition(searchBoxRef.current));
    setIsOpen(true);
    if (!bootstrap) void refreshBootstrap();
  }, [bootstrap, refreshBootstrap]);

  const close = useCallback(() => {
    requestId.current += 1;
    setLoading(false);
    setIsOpen(false);
  }, []);

  const recordSearch = useCallback(async (value: string) => {
    const normalized = value.trim();
    if (!normalized || authStatus !== "authenticated") return;
    try {
      await invoke("record_global_search", { query: normalized });
      const recent = [normalized, ...historyRef.current.filter((item) => item.toLocaleLowerCase() !== normalized.toLocaleLowerCase())].slice(0, 6);
      historyRef.current = recent;
      setBootstrap((current) => current ? { ...current, recentSearches: recent } : { people: [], recentSearches: recent, recentConversations: [] });
    } catch {
      // Search remains usable if the local history write fails.
    }
  }, [authStatus]);

  useEffect(() => {
    const reposition = () => { if (isOpen) setPosition(clampPosition(searchBoxRef.current)); };
    const outside = (event: PointerEvent) => {
      if (!(event.target instanceof Node)) return;
      if (wrapperRef.current?.contains(event.target) || panelRef.current?.contains(event.target)) return;
      close();
    };
    const shortcut = (event: globalThis.KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLocaleLowerCase() === "e") {
        event.preventDefault();
        inputRef.current?.focus();
        show();
      }
    };
    document.addEventListener("pointerdown", outside);
    window.addEventListener("resize", reposition);
    window.addEventListener("scroll", reposition, true);
    window.addEventListener("keydown", shortcut);
    return () => {
      requestId.current += 1;
      document.removeEventListener("pointerdown", outside);
      window.removeEventListener("resize", reposition);
      window.removeEventListener("scroll", reposition, true);
      window.removeEventListener("keydown", shortcut);
    };
  }, [close, isOpen, show]);

  useEffect(() => {
    if (authStatus !== "authenticated") {
      setBootstrap(null);
      setMessages([]);
      setPeople([]);
      setConversations([]);
      setMeetings([]);
      return;
    }
    if (isOpen && !bootstrap) void refreshBootstrap();
  }, [authStatus, bootstrap, isOpen, refreshBootstrap]);

  useEffect(() => {
    if (!isOpen || !query.trim() || authStatus !== "authenticated") {
      setMessages([]);
      setPeople([]);
      setConversations([]);
      setMeetings([]);
      setNextOffset(null);
      setIssue("");
      setLoading(false);
      return;
    }
    const normalized = query.trim();
    const currentRequest = ++requestId.current;
    let active = true;
    setMessages([]);
    setPeople([]);
    setConversations([]);
    setMeetings([]);
    setNextOffset(null);
    setIssue("");
    setLoading(true);
    const timer = window.setTimeout(() => {
      const tasks: Promise<void>[] = [];
      if (["messages", "files", "images"].includes(category)) {
        tasks.push(invoke<GlobalSearchMessage[]>("search_global_cached_messages", {
          query: normalized, category: categoryToLocal(category), offset: 0, limit: 8,
          sender: null, after: null, before: null, chatId: null,
        }).then((items) => { if (active && currentRequest === requestId.current) setMessages(items); })
          .catch(() => { if (active && currentRequest === requestId.current) setIssue(t("search.flyout.localIssue")); }));
      }
      if (["channels", "groups", "meetings"].includes(category)) {
        const localCategory = category === "channels" ? "channels" : category === "groups" ? "groups" : "meetings";
        tasks.push(invoke<GlobalSearchConversation[]>("search_global_cached_conversations", { query: normalized, category: localCategory, limit: 8 })
          .then((items) => { if (active && currentRequest === requestId.current) setConversations(items); })
          .catch(() => { if (active && currentRequest === requestId.current) setIssue(t("search.flyout.cacheIssue")); }));
      }
      if (category === "meetings") {
        tasks.push(invoke<GlobalSearchCalendarEvent[]>("search_global_cached_calendar", { query: normalized, limit: 8 })
          .then((items) => { if (active && currentRequest === requestId.current) setMeetings(items); }).catch(() => {}));
      }
      const canSearchPeople = normalized.length >= 2 && category !== "files" && category !== "images";
      if (canSearchPeople) {
        tasks.push(invoke<DirectoryPerson[]>("search_directory_people", { query: normalized })
          .then((items) => { if (active && currentRequest === requestId.current) setPeople(items.flatMap((person) => person.displayName ? [{ id: person.id, displayName: person.displayName }] : [])); })
          .catch(() => { if (active && currentRequest === requestId.current) setIssue((current) => current || t("search.flyout.directoryIssue")); }));
      }
      if (normalized.length >= 2 && category === "messages") {
        tasks.push(invoke<RemoteMessagePage>("search_chat_messages", { query: normalized, offset: 0 })
          .then((page) => {
            if (active && currentRequest === requestId.current) {
              setMessages((current) => {
                const byKey = new Map(current.map((item) => [`${item.chatId}:${item.messageId}`, item]));
                for (const item of page.items) {
                  const key = `${item.chatId}:${item.messageId}`;
                  byKey.set(key, { ...item, chatTitle: "", chatType: "" });
                }
                return [...byKey.values()].slice(0, 8);
              });
              setNextOffset(page.nextOffset);
            }
          })
          .catch(() => { if (active && currentRequest === requestId.current) setIssue((current) => current || t("search.flyout.remoteIssue")); }));
      }
      if (!tasks.length) { setLoading(false); return; }
      void Promise.allSettled(tasks).then(() => {
        if (active && currentRequest === requestId.current) setLoading(false);
      });
    }, 180);
    return () => { active = false; window.clearTimeout(timer); };
  }, [authStatus, category, t("search.flyout.cacheIssue"), t("search.flyout.directoryIssue"), t("search.flyout.localIssue"), t("search.flyout.remoteIssue"), isOpen, query]);

  const cachedPeople = useMemo(() => {
    const normalized = query.trim().toLocaleLowerCase();
    if (!normalized || category === "files" || category === "images") return bootstrap?.people ?? [];
    return (bootstrap?.people ?? []).filter((person) => person.displayName.toLocaleLowerCase().includes(normalized));
  }, [bootstrap?.people, category, query]);
  const displayedPeople = useMemo(() => {
    const peopleById = new Map<string, GlobalSearchPerson>();
    for (const person of [...cachedPeople, ...people]) peopleById.set(person.id.toLocaleLowerCase(), person);
    return [...peopleById.values()].slice(0, 7);
  }, [cachedPeople, people]);
  const items = useMemo(() => {
    const normalized = query.trim().toLocaleLowerCase();
    return messages.filter((item) => category === "messages" || (category === "files" ? item.hasFiles : item.hasImages))
      .filter((item) => !normalized || item.summary.toLocaleLowerCase().includes(normalized) || item.senderName.toLocaleLowerCase().includes(normalized))
      .slice(0, 8);
  }, [category, messages, query]);
  const recentQueries = bootstrap?.recentSearches ?? historyRef.current;
  const recentConversations = bootstrap?.recentConversations ?? [];
  const emptyQuery = !query.trim();
  const hasTypedResults = displayedPeople.length + items.length + conversations.length + meetings.length > 0;

  const runSearch = (value = query, selectedCategory = category) => {
    const normalized = value.trim();
    if (!normalized) return;
    void recordSearch(normalized);
    close();
    onShowResults(normalized, selectedCategory);
  };

  const openCachedConversation = (item: GlobalSearchConversation) => {
    close();
    if (item.chatType === "channel" && item.id.startsWith("channel:")) {
      const raw = item.id.slice("channel:".length);
      const separator = raw.indexOf(":");
      if (separator >= 0 && raw.slice(separator + 1)) onOpenChannel(raw.slice(separator + 1));
      return;
    }
    onOpenConversation(item.id);
  };

  const chooseRecentQuery = (value: string) => {
    setQuery(value);
    setCategory("messages");
    void recordSearch(value);
    onShowResults(value, "messages");
    close();
  };

  const removeRecentQuery = async (value: string) => {
    try { await invoke("remove_global_search_history", { query: value }); } catch { /* Keep local UI useful on cache failure. */ }
    const recent = recentQueries.filter((item) => item.toLocaleLowerCase() !== value.toLocaleLowerCase());
    historyRef.current = recent;
    setBootstrap((current) => current ? { ...current, recentSearches: recent } : null);
  };

  const clearRecentQueries = async () => {
    try { await invoke("clear_global_search_history"); } catch { /* The panel still clears its in-memory view. */ }
    historyRef.current = [];
    setBootstrap((current) => current ? { ...current, recentSearches: [] } : null);
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") { event.preventDefault(); close(); return; }
    if (event.key === "ArrowDown") {
      const first = panelRef.current?.querySelector<HTMLElement>("[data-search-option]");
      if (first) { event.preventDefault(); first.focus(); }
    }
  };

  const onOptionKeyDown = (event: ReactKeyboardEvent<HTMLElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const options = Array.from(panelRef.current?.querySelectorAll<HTMLElement>("[data-search-option]") ?? []);
      const index = options.indexOf(event.currentTarget as HTMLElement);
      const next = options[index + (event.key === "ArrowDown" ? 1 : -1)];
      event.preventDefault();
      if (next) next.focus(); else if (event.key === "ArrowUp") inputRef.current?.focus();
    } else if (event.key === "Escape") { event.preventDefault(); close(); inputRef.current?.focus(); }
  };

  const optionProps = { "data-search-option": true, onKeyDown: onOptionKeyDown };
  const panel = isOpen && typeof document !== "undefined" ? createPortal(
    <section ref={panelRef} id="teams-global-search-flyout" role="dialog" aria-label={t("search.flyout.aria")} className="fixed z-[1200] flex flex-col overflow-hidden rounded-b-lg border border-divider bg-search-surface text-app-text shadow-2xl" style={{ top: position.top, left: position.left, width: position.width, maxHeight: position.maxHeight }}>
      <div className="shrink-0 border-b border-line px-3 pb-2 pt-2">
        <div className="flex flex-wrap gap-1.5" role="tablist" aria-label={t("search.flyout.categoryTabs")}>
          {flyoutSearchCategories.map((item) => <button key={item.id} type="button" role="tab" aria-selected={category === item.id} onClick={() => setCategory(item.id)} className={`min-h-7 cursor-pointer rounded-full px-2.5 text-xs transition-colors ${category === item.id ? "bg-search-category-selected text-text-on-accent" : "bg-surface-2 text-app-text hover:bg-surface-3"}`}>{t(`search.categories.${item.id}` as MessageId)}</button>)}
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto p-2.5">
        {emptyQuery ? <>
          <div className="mt-3 px-2 text-xs text-muted">{t("search.flyout.people")}</div>
          <div className="mt-2 grid grid-cols-7 gap-1">
            {cachedPeople.slice(0, 7).map((person) => <UserProfileHoverTarget key={person.id} person={person}>{(hoverProps) => <button type="button" {...hoverProps} {...optionProps} onClick={() => { void recordSearch(query); close(); onOpenPerson(person); }} className="flex min-w-0 cursor-pointer flex-col items-center gap-1 rounded-md p-1 text-center hover:bg-surface-2">
              <span className="relative grid size-9 place-items-center overflow-hidden rounded-full bg-surface-3"><ProfilePhoto userId={person.id} displayName={person.displayName} /></span><span className="line-clamp-2 w-full text-[11px] leading-4">{person.displayName}</span>
            </button>}</UserProfileHoverTarget>)}
          </div>
          <div className="mt-3 flex items-center justify-between px-2 text-xs text-muted"><span>{t("search.flyout.recent")}</span>{recentQueries.length > 0 && <button type="button" onClick={() => void clearRecentQueries()} className="cursor-pointer text-brand-bright hover:underline">{t("search.flyout.clear")}</button>}</div>
          <div className="mt-1 flex flex-col">
            {recentQueries.map((item) => <div key={item} className="group flex items-center rounded-md hover:bg-surface-2">
              <button type="button" {...optionProps} onClick={() => chooseRecentQuery(item)} className="flex min-h-10 min-w-0 flex-1 cursor-pointer items-center gap-2.5 px-2.5 text-left text-sm"><span className="grid size-7 shrink-0 place-items-center rounded-full bg-surface-3 text-muted"><ClockRegular fontSize={14} /></span><span className="truncate">{item}</span></button>
              <button type="button" onClick={() => void removeRecentQuery(item)} aria-label={t("search.flyout.remove", { query: item })} title={t("search.flyout.removeTitle")} className="mr-1 grid size-7 shrink-0 cursor-pointer place-items-center rounded text-muted opacity-0 hover:bg-surface-3 hover:text-app-text group-hover:opacity-100 focus:opacity-100"><DismissRegular fontSize={13} /></button>
            </div>)}
            {!recentQueries.length && <p className="px-2.5 py-2 text-xs text-muted">{t("search.flyout.recentEmpty")}</p>}
          </div>
          <div className="mt-2 flex flex-col">
            {recentConversations.map((item) => <button key={item.id} type="button" {...optionProps} onClick={() => openCachedConversation(item)} className="flex min-h-10 cursor-pointer items-center gap-2.5 rounded-md px-2.5 text-left hover:bg-surface-2"><span className="grid size-7 shrink-0 place-items-center rounded-full bg-brand-bright/20 text-brand-bright"><PeopleRegular fontSize={14} /></span><span className="min-w-0 flex-1"><span className="block truncate text-sm">{item.title}</span><span className="block truncate text-xs text-muted">{item.preview}</span></span><span className="text-[11px] text-muted">{dateLabel(item.lastMessageAt, locale)}</span></button>)}
          </div>
        </> : <>
          {loading && !hasTypedResults && <p className="flex items-center gap-2 px-2.5 py-4 text-sm text-muted" role="status"><SpinnerIosRegular className="animate-spin" fontSize={15} /> {t("search.flyout.searching")}</p>}
          {issue && <p className="mx-1 my-2 rounded-md bg-warning/10 px-2.5 py-2 text-xs text-warning" role="status">{issue}</p>}
          {category === "messages" && displayedPeople.length > 0 && <section className="mb-2"><div className="px-2 py-1 text-xs text-muted">{t("search.flyout.people")}</div><div className="flex gap-1 overflow-x-auto">{displayedPeople.map((person) => <UserProfileHoverTarget key={person.id} person={person}>{(hoverProps) => <button type="button" {...hoverProps} {...optionProps} onClick={() => { void recordSearch(query); close(); onOpenPerson(person); }} className="flex w-[78px] shrink-0 cursor-pointer flex-col items-center gap-1 rounded-md p-1.5 hover:bg-surface-2"><span className="relative grid size-9 place-items-center overflow-hidden rounded-full bg-surface-3"><ProfilePhoto userId={person.id} displayName={person.displayName} /></span><span className="line-clamp-2 w-full text-center text-[11px] leading-4">{person.displayName}</span></button>}</UserProfileHoverTarget>)}</div></section>}
          {items.length > 0 && <section className="mb-2"><div className="px-2 py-1 text-xs text-muted">{category === "files" ? t("search.flyout.files") : category === "images" ? t("search.flyout.images") : t("search.flyout.messages")}</div><div className="flex flex-col">{items.map((item) => <button key={`${item.chatId}:${item.messageId}`} type="button" {...optionProps} onClick={() => { void recordSearch(query); close(); onOpenConversation(item.chatId, item.messageId); }} className="flex w-full cursor-pointer items-start gap-2.5 rounded-md px-2.5 py-2 text-left hover:bg-surface-2"><span className="mt-0.5 grid size-8 shrink-0 place-items-center rounded-full bg-surface-3 text-muted">{category === "files" ? <DocumentTextRegular fontSize={15} /> : category === "images" ? <MentionRegular fontSize={15} /> : <ChatRegular fontSize={15} />}</span><span className="min-w-0 flex-1"><span className="flex items-center justify-between gap-2 text-xs"><span className="truncate font-medium">{item.senderName}{item.chatTitle ? ` · ${item.chatTitle}` : ""}</span><time className="shrink-0 text-muted">{dateLabel(item.createdAt, locale)}</time></span><span className="mt-0.5 line-clamp-2 block text-sm text-muted">{item.summary}</span></span></button>)}</div></section>}
          {conversations.length > 0 && <section className="mb-2"><div className="px-2 py-1 text-xs text-muted">{category === "channels" ? t("search.flyout.channels") : category === "groups" ? t("search.flyout.groups") : t("search.flyout.conversations")}</div>{conversations.map((item) => <button key={item.id} type="button" {...optionProps} onClick={() => openCachedConversation(item)} className="flex min-h-10 w-full cursor-pointer items-center gap-2.5 rounded-md px-2.5 text-left hover:bg-surface-2"><span className="grid size-8 place-items-center rounded-full bg-surface-3 text-muted">{item.chatType === "channel" ? <NumberSymbolRegular fontSize={15} /> : <PeopleRegular fontSize={15} />}</span><span className="min-w-0 flex-1"><span className="block truncate text-sm">{item.title}</span><span className="block truncate text-xs text-muted">{item.preview}</span></span></button>)}</section>}
          {meetings.length > 0 && <section className="mb-2"><div className="px-2 py-1 text-xs text-muted">{t("search.categories.meetings")}</div>{meetings.map((item) => <button key={item.id} type="button" {...optionProps} onClick={() => { void recordSearch(query); close(); onOpenCalendarEvent(item); }} className="flex min-h-10 w-full cursor-pointer items-center gap-2.5 rounded-md px-2.5 text-left hover:bg-surface-2"><CalendarMonthRegular fontSize={16} className="text-muted" /><span className="min-w-0 flex-1 truncate text-sm">{item.title}</span><time className="text-xs text-muted">{dateLabel(item.startsAt, locale)}</time></button>)}</section>}
          {!loading && !hasTypedResults && !issue && <p className="px-2.5 py-4 text-sm text-muted">{t("search.flyout.noResults")}</p>}
          {nextOffset !== null && category === "messages" && <button type="button" {...optionProps} onClick={() => runSearch()} className="flex w-full cursor-pointer items-center justify-center gap-2 rounded-md px-3 py-2 text-xs text-brand-bright hover:bg-surface-2">{t("search.flyout.showAll")} <ChevronRightRegular fontSize={14} /></button>}
        </>}
      </div>
      {!emptyQuery && <button type="button" onClick={() => runSearch()} className="flex shrink-0 cursor-pointer items-center justify-center gap-1 border-t border-line px-3 py-2 text-xs text-brand-bright hover:bg-surface-2">{t("search.flyout.pressEnter")} <kbd className="rounded border border-line px-1">Enter</kbd> {t("search.flyout.toShowAll")}</button>}
      <footer className="flex shrink-0 items-center justify-end gap-2 border-t border-line-soft px-3 py-1.5 text-[11px] text-muted"><span>{t("search.flyout.feedback")}</span><button type="button" disabled title={t("search.flyout.feedbackUnavailable")} aria-label={t("search.flyout.positiveUnavailable")} className="cursor-not-allowed opacity-50"><ThumbLikeRegular fontSize={13} /></button><button type="button" disabled title={t("search.flyout.feedbackUnavailable")} aria-label={t("search.flyout.negativeUnavailable")} className="cursor-not-allowed opacity-50"><ThumbDislikeRegular fontSize={13} /></button></footer>
    </section>, document.body,
  ) : null;

  return <>
    <div ref={wrapperRef} className="relative w-[min(620px,calc(100vw-540px))] min-w-[320px] max-[900px]:w-[min(460px,calc(100vw-540px))] max-[900px]:min-w-[240px] max-[680px]:w-full max-[680px]:min-w-0">
      <form ref={searchBoxRef} className="m-0 flex h-8 w-full min-w-[320px] items-center gap-[10px] rounded-lg border border-divider bg-search-surface px-3 text-muted max-[900px]:min-w-[240px] max-[900px]:px-[9px] max-[680px]:ml-0 max-[680px]:w-full max-[680px]:min-w-0" role="search" onSubmit={(event) => { event.preventDefault(); runSearch(); }}>
        <SearchRegular fontSize={18} aria-hidden="true" />
        <input ref={inputRef} type="search" value={query} onChange={(event) => setQuery(event.target.value)} onFocus={show} onKeyDown={handleKeyDown} placeholder={t("search.flyout.search")} aria-label={t("search.flyout.search")} aria-expanded={isOpen} aria-controls="teams-global-search-flyout" className="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-app-text outline-none placeholder:text-muted" />
        <kbd className="text-[11px] text-muted-2 max-[680px]:hidden">⌘ E</kbd>
      </form>
    </div>
    {panel}
  </>;
}
