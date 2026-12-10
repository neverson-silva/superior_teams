import { useLocale } from "../../i18n/LocaleProvider";
import {
  AddRegular,
  ArrowClockwiseRegular,
  CheckmarkRegular,
  DeleteRegular,
  DismissRegular,
  OpenRegular,
  SpinnerIosRegular,
  WindowHeaderHorizontalRegular,
} from "@fluentui/react-icons";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { teamsIssue, type AuthIssue } from "../teams/teams";
import { addChatWebsiteTab, listChatTabs, openChatTab, removeChatTab, type ChatTab } from "./chat-tabs";

export function ChatTabs({ chatId, addRequest = 0 }: { chatId: string; addRequest?: number }) {
  const { t } = useLocale();

  const [tabs, setTabs] = useState<ChatTab[]>([]);
  const [issue, setIssue] = useState<AuthIssue | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [openingId, setOpeningId] = useState<string | null>(null);
  const [confirmRemoveId, setConfirmRemoveId] = useState<string | null>(null);
  const [removingId, setRemovingId] = useState<string | null>(null);
  const [isAddOpen, setIsAddOpen] = useState(false);
  const [isAdding, setIsAdding] = useState(false);
  const [websiteName, setWebsiteName] = useState("");
  const [websiteUrl, setWebsiteUrl] = useState("");
  const tabNameRef = useRef<HTMLInputElement>(null);
  const requestId = useRef(0);
  const activeChatId = useRef(chatId);
  activeChatId.current = chatId;

  const load = useCallback(async () => {
    const id = ++requestId.current;
    setIsLoading(true);
    setIssue(null);
    try {
      const result = await listChatTabs(chatId);
      if (requestId.current === id) setTabs(result);
    } catch (error) {
      if (requestId.current === id) setIssue(teamsIssue(error, t("chat-tabs.loadError")));
    } finally {
      if (requestId.current === id) setIsLoading(false);
    }
  }, [chatId, t("chat-tabs.loadError")]);

  useEffect(() => {
    setTabs([]);
    setConfirmRemoveId(null);
    setIsAddOpen(false);
    setIsAdding(false);
    setRemovingId(null);
    setOpeningId(null);
    setWebsiteName("");
    setWebsiteUrl("");
    void load();
    return () => { requestId.current += 1; };
  }, [load]);

  useEffect(() => {
    if (addRequest > 0) {
      setIsAddOpen(true);
      tabNameRef.current?.focus();
    }
  }, [addRequest, chatId]);

  useEffect(() => {
    if (isAddOpen) tabNameRef.current?.focus();
  }, [isAddOpen]);

  const openTab = async (tab: ChatTab) => {
    if (!tab.webUrl || openingId || removingId) return;
    const targetChatId = chatId;
    setOpeningId(tab.id);
    setIssue(null);
    try {
      await openChatTab(tab.webUrl);
    } catch (error) {
      if (activeChatId.current === targetChatId) setIssue(teamsIssue(error, t("chat-tabs.openError")));
    } finally {
      if (activeChatId.current === targetChatId) setOpeningId(null);
    }
  };

  const removeTab = async (tab: ChatTab) => {
    if (confirmRemoveId !== tab.id) {
      setConfirmRemoveId(tab.id);
      return;
    }
    const targetChatId = chatId;
    setRemovingId(tab.id);
    setIssue(null);
    try {
      await removeChatTab(targetChatId, tab.id);
      if (activeChatId.current !== targetChatId) return;
      setTabs((current) => current.filter((item) => item.id !== tab.id));
      setConfirmRemoveId(null);
    } catch (error) {
      if (activeChatId.current === targetChatId) setIssue(teamsIssue(error, t("chat-tabs.removeError")));
    } finally {
      if (activeChatId.current === targetChatId) setRemovingId(null);
    }
  };

  const createWebsiteTab = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (isAdding) return;
    const targetChatId = chatId;
    setIsAdding(true);
    setIssue(null);
    try {
      const tab = await addChatWebsiteTab(targetChatId, websiteName, websiteUrl);
      if (activeChatId.current !== targetChatId) return;
      setTabs((current) => current.some((item) => item.id === tab.id) ? current : [...current, tab]);
      setWebsiteName("");
      setWebsiteUrl("");
      setIsAddOpen(false);
    } catch (error) {
      if (activeChatId.current === targetChatId) {
        const failure = teamsIssue(error, t("chat-tabs.addSiteError"));
        await load();
        if (activeChatId.current === targetChatId) setIssue(failure);
      }
    } finally {
      if (activeChatId.current === targetChatId) setIsAdding(false);
    }
  };

  return (
    <section className="flex min-h-0 flex-1 flex-col" aria-label={t("chat-tabs.section")}>
      <header className="flex min-h-12 shrink-0 items-center justify-between gap-3 border-b border-line px-4">
        <div className="flex min-w-0 items-center gap-2 text-xs text-app-text"><WindowHeaderHorizontalRegular fontSize={15} className="shrink-0 text-brand-bright" /><h3 className="m-0 truncate font-semibold">{t("chat-tabs.section")}</h3></div>
        <div className="flex shrink-0 items-center gap-1">
          <button type="button" className="inline-flex min-h-8 cursor-pointer items-center gap-1.5 rounded-md border border-line px-2 text-xs text-app-text transition-colors hover:bg-surface-2 disabled:cursor-not-allowed disabled:opacity-50" aria-expanded={isAddOpen} onClick={() => setIsAddOpen((open) => !open)} disabled={isAdding}><AddRegular fontSize={14} />{t("chat-tabs.addSite")}</button>
          <button type="button" className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:opacity-50" aria-label={t("chat-tabs.refresh")} title={t("chat-tabs.refresh")} onClick={() => void load()} disabled={isLoading || isAdding}>
            <ArrowClockwiseRegular fontSize={14} className={isLoading ? "animate-spin" : ""} />
          </button>
        </div>
      </header>
      {issue && <div className="mx-4 mt-3 flex items-center justify-between gap-3 rounded-lg border border-danger-border bg-danger-subtle px-3 py-2 text-xs text-danger-text" role="alert"><span>{issue.message}</span><button type="button" className="shrink-0 rounded px-2 py-1 font-medium hover:bg-surface-2" onClick={() => void load()}>{t("chat-tabs.retry")}</button></div>}
      {confirmRemoveId && <div className="mx-4 mt-3 rounded-lg border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning" role="status">{t("chat-tabs.confirmUnpin")} {tabs.find((tab) => tab.id === confirmRemoveId)?.displayName ?? t("chat-tabs.thisTab")}. {t("chat-tabs.unpinWarning")}</div>}
      {isAddOpen && <form className="mx-4 mt-3 grid gap-2 rounded-lg border border-line bg-surface-0 p-3 sm:grid-cols-[minmax(8rem,0.7fr)_minmax(12rem,1.3fr)_auto] sm:items-end" onSubmit={(event) => void createWebsiteTab(event)}>
        <label className="grid gap-1 text-[10px] font-medium text-muted">{t("chat-tabs.tabName")}<input ref={tabNameRef} className="min-h-9 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" value={websiteName} onChange={(event) => setWebsiteName(event.target.value)} maxLength={50} required disabled={isAdding} placeholder={t("chat-tabs.example")} /></label>
        <label className="grid gap-1 text-[10px] font-medium text-muted">{t("chat-tabs.siteAddress")}<input className="min-h-9 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" type="url" value={websiteUrl} onChange={(event) => setWebsiteUrl(event.target.value)} required disabled={isAdding} placeholder="https://example.com" /></label>
        <div className="flex items-center gap-2 sm:justify-end"><button type="button" className="min-h-9 rounded-md border border-line px-3 text-xs text-muted transition-colors hover:bg-surface-2 disabled:opacity-50" disabled={isAdding} onClick={() => setIsAddOpen(false)}>{t("chat-tabs.cancel")}</button><button type="submit" className="inline-flex min-h-9 items-center justify-center gap-1.5 rounded-md border border-brand bg-brand px-3 text-xs font-semibold text-text-on-accent disabled:opacity-50" disabled={isAdding || !websiteName.trim() || !websiteUrl.trim()}>{isAdding ? <SpinnerIosRegular fontSize={13} className="animate-spin" /> : <AddRegular fontSize={13} />}{isAdding ? t("chat-tabs.adding") : t("chat-tabs.addTab")}</button></div>
        <p className="m-0 text-[10px] text-muted sm:col-span-3">{t("chat-tabs.websiteInstall")}</p>
      </form>}
      <div className="min-h-0 flex-1 overflow-auto p-4">
        {isLoading ? <div className="flex items-center justify-center gap-2 py-8 text-xs text-muted" role="status"><SpinnerIosRegular fontSize={15} className="animate-spin" />{t("chat-tabs.loading")}</div>
          : tabs.length === 0 ? <div className="mx-auto flex max-w-md flex-col items-center gap-2 py-10 text-center text-xs text-muted"><WindowHeaderHorizontalRegular fontSize={24} className="text-muted-2" /><p className="m-0 font-medium text-app-text">{t("chat-tabs.emptyTitle")}</p><p className="m-0">{t("chat-tabs.emptyHelp")}</p></div>
            : <ul className="m-0 grid list-none grid-cols-1 gap-3 p-0 md:grid-cols-2 xl:grid-cols-3">
              {tabs.map((tab) => <li key={tab.id} className="flex min-w-0 items-center gap-3 rounded-xl border border-line bg-surface-0 p-3">
                <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-surface-2 text-brand-bright"><WindowHeaderHorizontalRegular fontSize={17} /></span>
                <div className="min-w-0 flex-1"><p className="m-0 truncate text-xs font-semibold text-app-text">{tab.displayName}</p><p className="m-0 truncate pt-1 text-[10px] text-muted">{tab.appName ?? t("chat-tabs.teamsApp")}</p></div>
                <button type="button" className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:cursor-not-allowed disabled:opacity-40" aria-label={t("chat-tabs.openInTeams", { arg1: tab.displayName })} title={t("chat-tabs.openInTeams", { arg1: tab.displayName })} disabled={!tab.webUrl || openingId !== null || removingId !== null} onClick={() => void openTab(tab)}>
                  {openingId === tab.id ? <SpinnerIosRegular fontSize={14} className="animate-spin" /> : <OpenRegular fontSize={14} />}
                </button>
                {confirmRemoveId === tab.id ? <div className="flex shrink-0 items-center gap-1" role="group" aria-label={t("chat-tabs.confirmUnpinFor", { arg1: tab.displayName })}>
                  <span className="sr-only">{t("chat-tabs.meetingUnpinHelp")}</span>
                  <button type="button" className="inline-flex size-8 items-center justify-center rounded-md text-danger-text transition-colors hover:bg-danger-subtle disabled:opacity-50" aria-label={t("chat-tabs.confirmUnpinFor", { arg1: tab.displayName })} title={t("chat-tabs.confirmTitle")} disabled={removingId !== null} onClick={() => void removeTab(tab)}>
                    {removingId === tab.id ? <SpinnerIosRegular fontSize={14} className="animate-spin" /> : <CheckmarkRegular fontSize={14} />}
                  </button>
                  <button type="button" className="inline-flex size-8 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:opacity-50" aria-label={t("chat-tabs.cancelTitle")} title={t("chat-tabs.cancel")} disabled={removingId !== null} onClick={() => setConfirmRemoveId(null)}><DismissRegular fontSize={14} /></button>
                </div> : <button type="button" className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-danger-subtle hover:text-danger-text disabled:cursor-not-allowed disabled:opacity-40" aria-label={t("chat-tabs.unpin", { arg1: tab.displayName })} title={t("chat-tabs.unpinTitle")} disabled={removingId !== null || openingId !== null} onClick={() => void removeTab(tab)}><DeleteRegular fontSize={14} /></button>}
              </li>)}
            </ul>}
      </div>
    </section>
  );
}
