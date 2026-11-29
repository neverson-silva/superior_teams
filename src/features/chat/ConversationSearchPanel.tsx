import { useLocale } from "../../i18n/LocaleProvider";
import { formatMessage } from "../../i18n/format";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type KeyboardEvent, type UIEvent } from "react";
import {
  ArrowDownRegular,
  AttachRegular,
  CalendarMonthRegular,
  ChevronDownRegular,
  DismissRegular,
  MentionRegular,
  SearchRegular,
  SpinnerIosRegular,
} from "@fluentui/react-icons";
import { readAppError } from "../../lib/app-error";
import { formatDate } from "../../i18n/format";

export type ConversationSearchResult = {
  messageId: string;
  chatId: string;
  summary: string;
  senderName: string;
  createdAt: string;
  isMine: boolean;
};

type SearchPage = {
  items: ConversationSearchResult[];
  nextOffset: number | null;
  hasMoreHistory: boolean;
};

type SearchFilters = { sender: string; after: string; before: string; attachmentsOnly: boolean; mentionsOnly: boolean };
const emptyFilters: SearchFilters = { sender: "", after: "", before: "", attachmentsOnly: false, mentionsOnly: false };

function searchDateBoundary(value: string, endOfDay = false) {
  if (!value) return "";
  const [year, month, day] = value.split("-").map(Number);
  if (![year, month, day].every(Number.isFinite)) return "";
  // Date inputs are calendar days in the user's local timezone. Send UTC
  // instants for local midnight, using the next midnight for an inclusive
  // "Até" date so the entire selected day is included.
  const boundary = new Date(year, month - 1, day + (endOfDay ? 1 : 0));
  return Number.isNaN(boundary.getTime()) ? "" : boundary.toISOString();
}

function toApiFilters(filters: SearchFilters) {
  return {
    sender: filters.sender.trim() || null,
    after: searchDateBoundary(filters.after) || null,
    before: searchDateBoundary(filters.before, true) || null,
    attachmentsOnly: filters.attachmentsOnly,
    mentionsOnly: filters.mentionsOnly,
  };
}

type Props = {
  chatId: string;
  onClose: () => void;
  onSelect: (result: ConversationSearchResult, isCurrent: () => boolean) => Promise<void>;
};

function formatResultDate(value: string, locale: ReturnType<typeof useLocale>["locale"]) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return formatDate(date, { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" }, locale);
}

function groupResultsByMonth(items: ConversationSearchResult[], locale: ReturnType<typeof useLocale>["locale"]) {
  const groups: Array<{ key: string; label: string; items: ConversationSearchResult[] }> = [];
  const byKey = new Map<string, (typeof groups)[number]>();
  for (const item of items) {
    const date = new Date(item.createdAt);
    const key = Number.isNaN(date.getTime()) ? "unknown" : `${date.getFullYear()}-${date.getMonth()}`;
    let group = byKey.get(key);
    if (!group) {
      group = {
        key,
        label: key === "unknown"
          ? formatMessage("search.conversation.unknownDate")
          : formatDate(date, { month: "long", year: "numeric" }, locale),
        items: [],
      };
      byKey.set(key, group);
      groups.push(group);
    }
    group.items.push(item);
  }
  return groups;
}

function HighlightedSummary({ text, term }: { text: string; term: string }) {
  const normalized = term.trim();
  if (!normalized) return <>{text}</>;
  const escaped = normalized.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const pieces = text.split(new RegExp(`(${escaped})`, "ig"));
  return <>{pieces.map((piece, index) => piece.toLowerCase() === normalized.toLowerCase()
    ? <mark key={index} className="rounded-sm bg-warning/25 text-app-text">{piece}</mark>
    : <span key={index}>{piece}</span>)}</>;
}

export function ConversationSearchPanel({ chatId, onClose, onSelect }: Props) {
  const { t, locale } = useLocale();
  const [term, setTerm] = useState("");
  const [items, setItems] = useState<ConversationSearchResult[]>([]);
  const [nextOffset, setNextOffset] = useState<number | null>(null);
  const [hasMoreHistory, setHasMoreHistory] = useState(false);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState("");
  const [executedTerm, setExecutedTerm] = useState("");
  const [openingMessageId, setOpeningMessageId] = useState<string | null>(null);
  const [selectedResultId, setSelectedResultId] = useState<string | null>(null);
  const [navigationError, setNavigationError] = useState("");
  const [filters, setFilters] = useState<SearchFilters>(emptyFilters);
  const inputRef = useRef<HTMLInputElement>(null);
  const resultsScrollRef = useRef<HTMLDivElement>(null);
  const resultButtonRefs = useRef(new Map<string, HTMLButtonElement>());
  const requestId = useRef(0);
  const selectionId = useRef(0);
  const termRef = useRef(term);
  termRef.current = term;
  const filtersKey = JSON.stringify(filters);
  const filtersRef = useRef(filters);
  filtersRef.current = filters;
  const loadMoreLockRef = useRef(false);
  const loadMoreRequestId = useRef(0);
  const loadMoreRef = useRef<() => Promise<void>>(async () => {});

  useEffect(() => {
    inputRef.current?.focus();
    return () => {
      requestId.current += 1;
      selectionId.current += 1;
    };
  }, []);

  useEffect(() => {
    const normalized = term.trim();
    const activeFilters = filters;
    const request = ++requestId.current;
    loadMoreRequestId.current += 1;
    loadMoreLockRef.current = false;
    selectionId.current += 1;
    setItems([]);
    setNextOffset(null);
    setHasMoreHistory(false);
    setExecutedTerm("");
    setLoading(false);
    setLoadingMore(false);
    setOpeningMessageId(null);
    setSelectedResultId(null);
    setError("");
    setNavigationError("");
    if (normalized.length < 2) {
      return;
    }

    setLoading(true);
    const timer = window.setTimeout(() => {
      void invoke<SearchPage>("search_conversation_messages", { chatId, query: normalized, offset: 0, filters: toApiFilters(activeFilters) })
        .then((page) => {
          if (request !== requestId.current || termRef.current.trim() !== normalized || JSON.stringify(filtersRef.current) !== JSON.stringify(activeFilters)) return;
          setItems(page.items);
          setNextOffset(page.nextOffset);
          setHasMoreHistory(page.hasMoreHistory);
          setExecutedTerm(normalized);
        })
        .catch((reason: unknown) => {
          if (request !== requestId.current || termRef.current.trim() !== normalized || JSON.stringify(filtersRef.current) !== JSON.stringify(activeFilters)) return;
          setItems([]);
          setNextOffset(null);
          setError(readAppError(reason, t("search.conversation.searchError")).message);
          setExecutedTerm(normalized);
        })
        .finally(() => {
          if (request === requestId.current) setLoading(false);
        });
    }, 240);
    return () => window.clearTimeout(timer);
  }, [chatId, term, filtersKey]);

  const loadMore = async () => {
    if (nextOffset === null || loadMoreLockRef.current || executedTerm !== term.trim()) return;
    const offset = nextOffset;
    const normalized = term.trim();
    const request = requestId.current;
    const pageRequest = ++loadMoreRequestId.current;
    const activeFilters = filtersRef.current;
    const isCurrentPage = () => request === requestId.current
      && pageRequest === loadMoreRequestId.current
      && termRef.current.trim() === normalized
      && JSON.stringify(filtersRef.current) === JSON.stringify(activeFilters);
    loadMoreLockRef.current = true;
    setLoadingMore(true);
    try {
      const page = await invoke<SearchPage>("search_conversation_messages", { chatId, query: normalized, offset, filters: toApiFilters(activeFilters) });
      if (!isCurrentPage()) return;
      setItems((current) => {
        const known = new Set(current.map((item) => item.messageId));
        const appended = page.items.filter((item) => {
          if (known.has(item.messageId)) return false;
          known.add(item.messageId);
          return true;
        });
        return [...current, ...appended];
      });
      setNextOffset(page.nextOffset);
      setHasMoreHistory(page.hasMoreHistory);
    } catch (reason) {
      if (isCurrentPage()) setError(readAppError(reason, t("search.conversation.searchError")).message);
    } finally {
      if (pageRequest === loadMoreRequestId.current) {
        loadMoreLockRef.current = false;
        if (isCurrentPage()) setLoadingMore(false);
      }
    }
  };
  loadMoreRef.current = loadMore;

  const handleResultsScroll = (event: UIEvent<HTMLDivElement>) => {
    const element = event.currentTarget;
    const nearEnd = element.scrollTop + element.clientHeight >= element.scrollHeight - 96;
    // Page only after the user has reached the end of a non-empty result set.
    // Empty searches retain an explicit button to avoid silently scanning every page.
    if (nearEnd && items.length > 0 && nextOffset !== null && !loadingMore) {
      void loadMoreRef.current();
    }
  };

  const selectResult = async (result: ConversationSearchResult) => {
    if (executedTerm !== term.trim()) return;
    const searchRequest = requestId.current;
    const selectionRequest = ++selectionId.current;
    const isCurrent = () => searchRequest === requestId.current && selectionRequest === selectionId.current;
    setNavigationError("");
    setSelectedResultId(result.messageId);
    setOpeningMessageId(result.messageId);
    try {
      await onSelect(result, isCurrent);
    } catch (reason) {
      if (isCurrent()) setNavigationError(readAppError(reason, t("search.conversation.openError")).message);
    } finally {
      if (isCurrent()) setOpeningMessageId(null);
    }
  };

  const changeTerm = (value: string) => {
    requestId.current += 1;
    selectionId.current += 1;
    loadMoreRequestId.current += 1;
    loadMoreLockRef.current = false;
    setItems([]);
    setNextOffset(null);
    setHasMoreHistory(false);
    setExecutedTerm("");
    setLoading(false);
    setLoadingMore(false);
    setOpeningMessageId(null);
    setSelectedResultId(null);
    setNavigationError("");
    setError("");
    setTerm(value);
  };

  const changeFilters = (update: (current: SearchFilters) => SearchFilters) => {
    requestId.current += 1;
    selectionId.current += 1;
    loadMoreRequestId.current += 1;
    loadMoreLockRef.current = false;
    setItems([]);
    setNextOffset(null);
    setHasMoreHistory(false);
    setExecutedTerm("");
    setLoading(false);
    setLoadingMore(false);
    setOpeningMessageId(null);
    setSelectedResultId(null);
    setNavigationError("");
    setError("");
    setFilters(update);
  };

  const closeOnEscape = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key === "Escape") {
      if (selectedResultId && resultButtonRefs.current.has(selectedResultId)) {
        event.preventDefault();
        event.stopPropagation();
        resultButtonRefs.current.get(selectedResultId)?.focus();
        setSelectedResultId(null);
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      onClose();
    } else if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "f") {
      event.preventDefault();
      inputRef.current?.focus();
    } else if (event.key === "Enter" && document.activeElement === inputRef.current && items[0]) {
      event.preventDefault();
      void selectResult(items[0]);
    }
  };

  return <aside
    className="absolute bottom-0 right-0 top-14 z-30 flex w-[min(420px,100%)] min-w-0 flex-col border-l border-line bg-surface-1 text-app-text shadow-lg animate-profile-submenu-enter [transform-origin:right_center] motion-reduce:animate-none"
    aria-label={t("search.conversation.aria")}
    onKeyDown={closeOnEscape}
  >
    <div className="flex min-h-14 shrink-0 items-center gap-2 border-b border-line px-3">
      <label className="flex h-9 min-w-0 flex-1 items-center gap-2 rounded-md border border-line bg-surface-2 px-2.5 focus-within:border-brand-bright">
        <SearchRegular fontSize={16} className="shrink-0 text-muted" />
        <input
          ref={inputRef}
          value={term}
          onChange={(event) => changeTerm(event.target.value)}
          placeholder={t("search.conversation.placeholder")}
          aria-label={t("search.conversation.aria")}
          className="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-app-text outline-none placeholder:text-muted"
        />
        {term && <button type="button" className="grid size-6 shrink-0 cursor-pointer place-items-center rounded text-muted hover:bg-surface-3 hover:text-app-text" aria-label={t("search.conversation.clear")} onClick={() => { changeTerm(""); inputRef.current?.focus(); }}><DismissRegular fontSize={14} /></button>}
      </label>
      <button type="button" className="grid size-8 shrink-0 cursor-pointer place-items-center rounded-md text-muted hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={t("search.conversation.close")} title={t("search.conversation.closeTitle")} onClick={onClose}><DismissRegular fontSize={17} /></button>
    </div>
    <div className="flex shrink-0 flex-wrap items-center gap-1.5 border-b border-line px-3 py-2">
      <button type="button" aria-pressed={filters.attachmentsOnly} onClick={() => changeFilters((current) => ({ ...current, attachmentsOnly: !current.attachmentsOnly }))} className={`inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-full border px-2.5 text-[11px] focus-visible:outline-2 focus-visible:outline-brand-bright ${filters.attachmentsOnly ? "border-brand bg-brand/15 text-app-text" : "border-line bg-transparent text-muted hover:bg-surface-2"}`}><AttachRegular fontSize={13} /> {t("search.conversation.attachments")}</button>
      <button type="button" aria-pressed={filters.mentionsOnly} onClick={() => changeFilters((current) => ({ ...current, mentionsOnly: !current.mentionsOnly }))} className={`inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-full border px-2.5 text-[11px] focus-visible:outline-2 focus-visible:outline-brand-bright ${filters.mentionsOnly ? "border-brand bg-brand/15 text-app-text" : "border-line bg-transparent text-muted hover:bg-surface-2"}`}><MentionRegular fontSize={13} /> {t("search.conversation.mentions")}</button>
      <details className="group relative">
        <summary className="flex h-7 cursor-pointer list-none items-center gap-1 rounded-full border border-line px-2.5 text-[11px] text-muted hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand-bright"><CalendarMonthRegular fontSize={13} /> {t("search.conversation.date")} <ChevronDownRegular fontSize={12} /></summary>
        <div className="absolute left-0 top-full z-40 mt-1 grid w-52 gap-2 rounded-lg border border-line bg-surface-1 p-3 shadow-lg">
          <label className="grid gap-1 text-[11px] text-muted">{t("search.conversation.from")}<input type="date" value={filters.after} onChange={(event) => changeFilters((current) => ({ ...current, after: event.target.value }))} className="h-8 min-w-0 rounded border border-line bg-surface-2 px-2 text-[12px] text-app-text" /></label>
          <label className="grid gap-1 text-[11px] text-muted">{t("search.conversation.to")}<input type="date" value={filters.before} onChange={(event) => changeFilters((current) => ({ ...current, before: event.target.value }))} className="h-8 min-w-0 rounded border border-line bg-surface-2 px-2 text-[12px] text-app-text" /></label>
        </div>
      </details>
      <label className="ml-auto flex h-7 min-w-24 max-w-36 items-center gap-1 rounded-full border border-line px-2 text-[11px] text-muted" title={t("search.conversation.senderFilter")}><span>{t("search.conversation.from")}</span><input value={filters.sender} onChange={(event) => changeFilters((current) => ({ ...current, sender: event.target.value }))} placeholder={t("search.conversation.person")} aria-label={t("search.conversation.senderFilter")} className="min-w-0 flex-1 border-0 bg-transparent text-[11px] text-app-text outline-none placeholder:text-muted" /></label>
    </div>
    <div ref={resultsScrollRef} className="min-h-0 flex-1 overflow-y-auto p-2.5" aria-live="polite" onScroll={handleResultsScroll}>
      {navigationError && <div className="mx-2 mb-2 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-[12px] text-warning" role="alert">{navigationError}</div>}
      {term.trim().length < 2 ? <div className="px-3 py-5 text-[13px] leading-5 text-muted">{t("search.conversation.prompt")}</div>
        : loading ? <div className="flex items-center gap-2 px-3 py-5 text-[13px] text-muted"><SpinnerIosRegular fontSize={15} className="animate-spin" /> {t("search.conversation.searching")}</div>
          : error ? <div className="px-3 py-5 text-[13px] text-warning" role="alert">{error}</div>
            : items.length === 0 && executedTerm && nextOffset === null ? <div className="px-3 py-5 text-[13px] text-muted">{t("search.conversation.noResults", { term: executedTerm })}</div>
              : items.length > 0 || nextOffset !== null ? <>
                {items.length > 0 && <div className="flex items-center justify-between px-3 pb-2 pt-1 text-[11px] font-semibold uppercase tracking-wide text-muted"><span>{t("search.conversation.messages")}</span><span>{items.length}{hasMoreHistory ? "+" : ""}</span></div>}
                {items.length > 0 && <div className="grid gap-3">
                  {groupResultsByMonth(items, locale).map((group) => <section key={group.key} aria-label={group.label}>
                    <h3 className="sticky top-0 z-10 mb-1 bg-surface-1 px-3 py-1 text-[11px] font-semibold capitalize text-muted">{group.label}</h3>
                    <ul className="m-0 list-none space-y-1 p-0">
                      {group.items.map((item) => <li key={item.messageId}>
                        <button ref={(element) => { if (element) resultButtonRefs.current.set(item.messageId, element); else resultButtonRefs.current.delete(item.messageId); }} type="button" className={`group w-full cursor-pointer rounded-md border px-3 py-2 text-left transition-colors hover:border-line hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-70 ${selectedResultId === item.messageId ? "border-line bg-surface-2" : "border-transparent bg-transparent"}`} disabled={openingMessageId !== null} onClick={() => void selectResult(item)}>
                          <span className="mb-1 flex min-w-0 items-center justify-between gap-3 text-[11px] text-muted"><span className="truncate font-medium text-app-text">{item.isMine ? t("search.conversation.you") : item.senderName}</span><time className="shrink-0">{formatResultDate(item.createdAt, locale)}</time></span>
                          <span className="block line-clamp-2 break-words text-[12px] leading-4 text-muted group-hover:text-app-text"><HighlightedSummary text={item.summary} term={executedTerm} /></span>
                          {openingMessageId === item.messageId && <span className="mt-1 flex items-center gap-1.5 text-[11px] text-muted"><SpinnerIosRegular fontSize={12} className="animate-spin" /> {t("search.conversation.opening")}</span>}
                        </button>
                      </li>)}
                    </ul>
                  </section>)}
                </div>}
                {nextOffset !== null && <button type="button" className="mt-2 flex min-h-8 w-full cursor-pointer items-center justify-center gap-2 rounded-md border border-line bg-surface-2 px-3 text-[12px] text-app-text hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright" disabled={loadingMore} onClick={() => void loadMore()}>{loadingMore ? <SpinnerIosRegular fontSize={14} className="animate-spin" /> : <ArrowDownRegular fontSize={14} />} {items.length ? t("search.conversation.loadMore") : t("search.conversation.older")}</button>}
                {hasMoreHistory && <p className="px-3 pb-1 pt-2 text-[11px] leading-4 text-muted">{t("search.conversation.historyNote")}</p>}
              </> : null}
    </div>
  </aside>;
}
