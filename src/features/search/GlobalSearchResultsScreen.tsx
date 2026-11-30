import { useLocale } from "../../i18n/LocaleProvider";
import type { MessageId } from "../../i18n/messages";
import { invoke } from "@tauri-apps/api/core";
import {
  ArrowLeftRegular,
  CalendarMonthRegular,
  ChatRegular,
  NumberSymbolRegular,
  PeopleRegular,
  SearchRegular,
  SpinnerIosRegular,
} from "@fluentui/react-icons";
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

import { accountDayBoundary, dayjs } from "../../lib/date-time";

type RemoteMessagePage = {
  items: Array<{ messageId: string; chatId: string; summary: string; senderName: string; createdAt: string | null }>;
  nextOffset: number | null;
};
type DirectoryPerson = { id: string; displayName: string | null; mail: string | null; userPrincipalName: string | null };

const RESULT_DAY_FORMAT = { day: "2-digit", month: "short" } as const;
const RESULT_DATE_FORMAT = { ...RESULT_DAY_FORMAT, hour: "2-digit", minute: "2-digit" } as const;

function dayBoundary(value: string, inclusiveEnd: boolean, timeZone: string) {
  const boundary = accountDayBoundary(value, inclusiveEnd, timeZone);
  return boundary.isValid() ? boundary.toISOString() : null;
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
    const leftTime = left.createdAt ? dayjs.utc(left.createdAt).valueOf() : 0;
    const rightTime = right.createdAt ? dayjs.utc(right.createdAt).valueOf() : 0;
    return rightTime - leftTime;
  });
}

function channelIdFromHistoryId(id: string) {
  const parts = id.replace(/^channel:/, "");
  const separator = parts.indexOf(":");
  return separator < 0 ? "" : parts.slice(separator + 1);
}

function categoryResultLabel(category: GlobalSearchCategory) {
  return category === "groups" ? "search.categories.groups" as const : `search.categories.${category}` as const;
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
  const { t, locale, formatDate, timeZone } = useLocale();
  const [category, setCategory] = useState<GlobalSearchCategory>(initialCategory);
  const [senderFilter, setSenderFilter] = useState("");
  const [fromDate, setFromDate] = useState("");
  const [toDate, setToDate] = useState("");
  const after = dayBoundary(fromDate, false, timeZone);
  const before = dayBoundary(toDate, true, timeZone);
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
        after,
        before,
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
      if (failure?.status === "rejected") setLocalIssue(t("search.global.localIssue"));
      setLocalLoading(false);
    });
    return () => { active = false; };
  }, [after, before, category, t("search.global.localIssue"), query, senderFilter]);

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
          if (active && request === remoteRequestId.current) setRemoteIssue(t("search.global.remoteIssue"));
        }));
    }
    if (needsPeople) {
      tasks.push(invoke<DirectoryPerson[]>("search_directory_people", { query: normalized })
        .then((items) => {
          if (!active || request !== remoteRequestId.current) return;
          setPeople(items.flatMap((item) => item.displayName ? [{ id: item.id, displayName: item.displayName }] : []));
        })
        .catch(() => {
          if (active && request === remoteRequestId.current) setRemoteIssue((current) => current || t("search.global.directoryIssue"));
        }));
    }
    void Promise.allSettled(tasks).then(() => {
      if (active && request === remoteRequestId.current) setRemoteLoading(false);
    });
    return () => { active = false; };
  }, [category, t("search.global.directoryIssue"), t("search.global.remoteIssue"), query]);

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
    const from = after ? dayjs.utc(after).valueOf() : Number.NEGATIVE_INFINITY;
    const to = before ? dayjs.utc(before).valueOf() : Number.POSITIVE_INFINITY;
    const sender = senderFilter.trim().toLocaleLowerCase();
    return merged.filter((item) => {
      const time = item.createdAt ? dayjs.utc(item.createdAt).valueOf() : 0;
      return (!sender || item.senderName.toLocaleLowerCase().includes(sender)) && time >= from && time < to;
    });
  }, [after, before, localMessages, remoteMessages, senderFilter]);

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
      const localRequest = localRequestId.current;
      setLocalLoading(true);
      tasks.push(invoke<GlobalSearchMessage[]>("search_global_cached_messages", {
        query: query.trim(), category: category === "all" ? "all" : category,
        offset, limit: limit + 1, sender: senderFilter.trim() || null,
        after, before, chatId: null,
      }).then((items) => {
        if (request !== remoteRequestId.current || localRequest !== localRequestId.current) return;
        setLocalMessages((current) => mergeMessages(current, items.slice(0, limit)));
        setLocalNextOffset(items.length > limit ? offset + limit : null);
      }).catch(() => {
        if (request === remoteRequestId.current && localRequest === localRequestId.current) setLocalIssue(t("search.global.localMoreIssue"));
      }).finally(() => { if (request === remoteRequestId.current && localRequest === localRequestId.current) setLocalLoading(false); }));
    }
    if (nextOffset !== null && (category === "all" || category === "messages")) {
      setRemoteLoading(true);
      tasks.push(invoke<RemoteMessagePage>("search_chat_messages", { query: query.trim(), offset: nextOffset })
        .then((page) => {
          if (request !== remoteRequestId.current) return;
          setRemoteMessages((current) => mergeMessages(current, page.items.map((item) => ({ ...item, chatTitle: "", chatType: "" }))));
          setNextOffset(page.nextOffset);
        }).catch(() => {
        if (request === remoteRequestId.current) setRemoteIssue(t("search.global.remoteMoreIssue"));
        }).finally(() => { if (request === remoteRequestId.current) setRemoteLoading(false); }));
    }
    await Promise.allSettled(tasks);
  };

  const channelItems = visibleConversations.filter((item) => item.chatType === "channel");
  const chatItems = visibleConversations.filter((item) => item.chatType !== "channel");
  const count = visiblePeople.length + visibleMessages.length + channelItems.length + chatItems.length + visibleMeetings.length;

  return (
    <section className="global-search-results flex h-full min-h-0 flex-col overflow-hidden bg-app-bg text-app-text" aria-label={t("search.global.ariaResults")}>
      <header className="flex shrink-0 items-center gap-3 border-b border-line bg-surface-1 px-5 py-3">
        <button className="inline-flex size-8 cursor-pointer items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-app-text" type="button" onClick={onBack} aria-label={t("search.global.back")}><ArrowLeftRegular fontSize={18} /></button>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2 text-xs text-muted"><SearchRegular fontSize={13} /> {t("search.global.results")}</div>
          <h1 className="mt-1 truncate text-base font-semibold">{query}</h1>
        </div>
          <span className="hidden text-xs text-muted sm:inline">{t(`search.categories.${category}` as MessageId)}</span>
      </header>

      <nav className="flex shrink-0 gap-1 overflow-x-auto border-b border-line px-5 py-2" aria-label={t("search.global.searchCategories")}>
        {globalSearchCategories.map((item) => (
          <button key={item.id} type="button" aria-pressed={category === item.id} onClick={() => setCategory(item.id)}
            className={`min-h-8 shrink-0 cursor-pointer rounded-full px-3 text-xs transition-colors ${category === item.id ? "bg-search-category-selected text-text-on-accent" : "bg-surface-2 text-muted hover:bg-surface-3 hover:text-app-text"}`}>
            {t(`search.categories.${item.id}` as MessageId)}
          </button>
        ))}
      </nav>

      {(category === "all" || category === "messages") && (
        <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-line-soft px-5 py-2.5 text-xs">
          <span className="text-muted">{t("search.global.filterBy")}</span>
          <label className="flex items-center gap-2 rounded-md border border-line bg-surface-1 px-2 py-1.5 text-muted">
            {t("search.global.sender")} <input className="w-36 bg-transparent text-app-text outline-none placeholder:text-muted-2" value={senderFilter} onChange={(event) => setSenderFilter(event.target.value)} placeholder={t("search.global.anyone")} aria-label={t("search.global.sender")} />
          </label>
          <label className="flex items-center gap-2 rounded-md border border-line bg-surface-1 px-2 py-1 text-muted">{t("search.global.from")} <input className="bg-transparent text-app-text outline-none" type="date" value={fromDate} onChange={(event) => setFromDate(event.target.value)} aria-label={t("search.global.startDate")} /></label>
          <label className="flex items-center gap-2 rounded-md border border-line bg-surface-1 px-2 py-1 text-muted">{t("search.global.to")} <input className="bg-transparent text-app-text outline-none" type="date" value={toDate} onChange={(event) => setToDate(event.target.value)} aria-label={t("search.global.endDate")} /></label>
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
        {(localLoading || remoteLoading) && count === 0 && <div className="flex items-center gap-2 py-5 text-sm text-muted" role="status"><SpinnerIosRegular className="animate-spin" fontSize={16} /> {t("search.global.loading")}</div>}
        {localIssue && <p className="mb-3 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning" role="status">{localIssue}</p>}
        {remoteIssue && <p className="mb-3 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning" role="status">{remoteIssue}</p>}

        {visiblePeople.length > 0 && <section className="mb-6" aria-label={t("search.global.people")}>
          <h2 className="mb-2 text-sm font-semibold">{t("search.global.people")}</h2>
          <div className="flex flex-wrap gap-2">
            {visiblePeople.map((person) => <UserProfileHoverTarget key={person.id} person={person}>{(hoverProps) => <button {...hoverProps} type="button" onClick={() => onOpenPerson(person)} className="flex w-[min(260px,100%)] cursor-pointer items-center gap-3 rounded-lg border border-line bg-surface-1 p-2.5 text-left transition-colors hover:bg-surface-2">
              <span className="relative grid size-10 shrink-0 place-items-center overflow-hidden rounded-full bg-surface-3 text-xs font-semibold"><ProfilePhoto userId={person.id} displayName={person.displayName} /></span>
              <span className="min-w-0"><span className="block truncate text-sm font-medium">{person.displayName}</span><span className="block truncate text-xs text-muted">{t("search.global.directoryPerson")}</span></span>
            </button>}</UserProfileHoverTarget>)}
          </div>
        </section>}

        {visibleMessages.length > 0 && <section className="mb-6" aria-label={t("search.global.messages")}>
          <h2 className="mb-2 text-sm font-semibold">{t("search.global.messages")}</h2>
          <div className="flex flex-col gap-2">
            {visibleMessages.map((item) => <button key={`${item.chatId}:${item.messageId}`} type="button" onClick={() => onOpenConversation(item.chatId, item.messageId)} className="flex cursor-pointer flex-col gap-2 rounded-lg border border-line bg-surface-1 px-4 py-3 text-left transition-colors hover:bg-surface-2">
              <span className="flex min-w-0 items-center justify-between gap-3 border-b border-line-soft pb-2 text-xs text-muted"><span className="truncate">{item.chatTitle || t("search.global.foundConversation")}</span><time className="shrink-0">{item.createdAt && formatDate(item.createdAt, RESULT_DATE_FORMAT)}</time></span>
              <span className="flex gap-3"><span className="grid size-8 shrink-0 place-items-center rounded-full bg-surface-3 text-xs font-semibold text-muted">{item.senderName.split(/\s+/).slice(0, 2).map((part) => part[0]).join("").toLocaleUpperCase()}</span><span className="min-w-0"><span className="mb-1 block text-xs text-muted">{item.senderName}</span><span className="line-clamp-2 text-sm leading-5">{highlight(item.summary || t("search.global.noMessagePreview"), query)}</span></span></span>
            </button>)}
          </div>
          {(nextOffset !== null && (category === "all" || category === "messages") || localNextOffset !== null) && <button className="mt-3 min-h-9 cursor-pointer rounded-md border border-line px-3 text-sm text-brand-bright hover:bg-surface-2 disabled:cursor-not-allowed disabled:opacity-50" type="button" onClick={() => void loadMore()} disabled={remoteLoading || localLoading}>{remoteLoading || localLoading ? t("search.global.loadingMore") : t("search.global.loadMore")}</button>}
        </section>}

        {channelItems.length > 0 && <section className="mb-6" aria-label={t("search.categories.channels")}>
          <h2 className="mb-2 text-sm font-semibold">{t("search.categories.channels")}</h2>
          <div className="grid gap-2 sm:grid-cols-2 xl:grid-cols-3">{channelItems.map((item) => <button key={item.id} type="button" onClick={() => { const id = channelIdFromHistoryId(item.id); if (id) onOpenChannel(id); }} className="flex cursor-pointer items-center gap-3 rounded-lg border border-line bg-surface-1 p-3 text-left hover:bg-surface-2"><NumberSymbolRegular fontSize={18} className="shrink-0 text-muted" /><span className="min-w-0"><span className="block truncate text-sm font-medium">{item.title}</span><span className="block truncate text-xs text-muted">{t("search.global.channel")}</span></span></button>)}</div>
        </section>}

        {chatItems.length > 0 && <section className="mb-6" aria-label={category === "meetings" ? t("search.global.meetingChats") : t("search.global.groupChats")}>
          <h2 className="mb-2 text-sm font-semibold">{category === "meetings" ? t("search.global.meetingChats") : t("search.global.groupChats")}</h2>
          <div className="grid gap-2 sm:grid-cols-2 xl:grid-cols-3">{chatItems.map((item) => <button key={item.id} type="button" onClick={() => onOpenConversation(item.id)} className="flex cursor-pointer items-center gap-3 rounded-lg border border-line bg-surface-1 p-3 text-left hover:bg-surface-2"><PeopleRegular fontSize={18} className="shrink-0 text-muted" /><span className="min-w-0"><span className="block truncate text-sm font-medium">{item.title}</span><span className="block truncate text-xs text-muted">{item.preview}</span></span></button>)}</div>
        </section>}

        {visibleMeetings.length > 0 && <section className="mb-6" aria-label={t("search.categories.meetings")}>
          <h2 className="mb-2 text-sm font-semibold">{t("search.categories.meetings")}</h2>
          <div className="flex flex-col gap-2">{visibleMeetings.map((item) => <button key={item.id} type="button" onClick={() => onOpenCalendarEvent(item)} className="flex cursor-pointer items-center gap-3 rounded-lg border border-line bg-surface-1 px-4 py-3 text-left hover:bg-surface-2"><CalendarMonthRegular fontSize={18} className="shrink-0 text-muted" /><span className="min-w-0 flex-1"><span className="block truncate text-sm font-medium">{item.title}</span><span className="block truncate text-xs text-muted">{formatDate(item.allDay ? item.startsAt.slice(0, 10) : item.startsAt, item.allDay ? RESULT_DAY_FORMAT : RESULT_DATE_FORMAT)}{item.location ? ` · ${item.location}` : ""}</span></span></button>)}</div>
        </section>}

        {!localLoading && !remoteLoading && !count && !localIssue && !remoteIssue && <div className="flex min-h-36 flex-col items-center justify-center text-center text-sm text-muted"><SearchRegular fontSize={24} className="mb-2 opacity-50" /><p>{t("search.global.noResults", { category: t(categoryResultLabel(category)).toLocaleLowerCase(locale) })}</p><p className="mt-1 text-xs">{t("search.global.localScope")}</p></div>}
        {count > 0 && <p className="pb-4 text-xs text-muted">{t("search.global.sourceNote")}</p>}
      </div>
      <footer className="flex shrink-0 items-center gap-2 border-t border-line bg-surface-1 px-5 py-2.5 text-xs text-muted"><ChatRegular fontSize={14} /> {t("search.global.footer")}</footer>
    </section>
  );
}
