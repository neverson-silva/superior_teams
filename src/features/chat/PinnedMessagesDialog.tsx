import { useLocale } from "../../i18n/LocaleProvider";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { DismissRegular, PinRegular, SpinnerIosRegular } from "@fluentui/react-icons";

type PinnedMessage = {
  id: string;
  chatId: string;
  senderName: string;
  body: string;
  createdAt: string;
  isMine: boolean;
};

export function PinnedMessagesDialog({
  chatId,
  chatTitle,
  messageIds,
  isLoadingPins,
  pinsIssue,
  onRetryPins,
  onClose,
  onOpenMessage,
}: {
  chatId: string;
  chatTitle: string;
  messageIds: string[];
  isLoadingPins: boolean;
  pinsIssue: string;
  onRetryPins: () => void;
  onClose: () => void;
  onOpenMessage: (messageId: string) => void;
}) {
  const { t, formatDate } = useLocale();
  const closeButton = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    const trigger = document.activeElement;
    closeButton.current?.focus({ preventScroll: true });
    return () => {
      if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus({ preventScroll: true });
    };
  }, []);

  const [messages, setMessages] = useState<Record<string, PinnedMessage>>({});
  const [loadedCount, setLoadedCount] = useState(0);
  const [loading, setLoading] = useState(false);
  const [issue, setIssue] = useState("");
  const requestRef = useRef(0);
  const initialLoadStarted = useRef(false);
  const loadMore = useCallback(async () => {
    if (loading || loadedCount >= messageIds.length) return;
    const request = ++requestRef.current;
    const ids = messageIds.slice(loadedCount, loadedCount + 12);
    setLoading(true);
    setIssue("");
    try {
      const cached = await invoke<PinnedMessage[]>("get_messages_by_ids", { chatId, ids });
      const byId = new Map(cached.map((message) => [message.id, message]));
      const missingIds = ids.filter((id) => !byId.has(id));
      const remote = await Promise.allSettled(missingIds.map((messageId) =>
        invoke<PinnedMessage>("get_chat_message_by_id", { chatId, messageId }),
      ));
      if (request !== requestRef.current) return;
      for (const result of remote) {
        if (result.status === "fulfilled") byId.set(result.value.id, result.value);
      }
      setMessages((current) => ({ ...current, ...Object.fromEntries(byId) }));
      setLoadedCount((current) => Math.min(messageIds.length, current + ids.length));
      if (remote.some((result) => result.status === "rejected")) {
        setIssue(t("message-dialog.pinsLoadError"));
      }
    } catch {
      if (request === requestRef.current) setIssue(t("message-dialog.pinsGenericError"));
    } finally {
      if (request === requestRef.current) setLoading(false);
    }
  }, [chatId, t, loadedCount, loading, messageIds]);

  useEffect(() => {
    if (isLoadingPins || messageIds.length === 0 || initialLoadStarted.current) return;
    initialLoadStarted.current = true;
    void loadMore();
  }, [isLoadingPins, loadMore, messageIds.length]);

  const displayedIds = messageIds.slice(0, loadedCount);
  return <div className="fixed inset-0 z-50 flex items-center justify-center bg-overlay-image p-4" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
    <section className="flex max-h-[min(78vh,_720px)] w-full max-w-lg flex-col overflow-hidden rounded-xl border border-line bg-surface-1 shadow-lg" role="dialog" aria-modal="true" aria-labelledby="pinned-messages-title" onKeyDown={(event) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        onClose();
      }
      if (event.key === "Tab") {
        const buttons = event.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)");
        const first = buttons[0];
        const last = buttons[buttons.length - 1];
        if (event.shiftKey && document.activeElement === first) {
          event.preventDefault();
          last?.focus();
        } else if (!event.shiftKey && document.activeElement === last) {
          event.preventDefault();
          first?.focus();
        }
      }
    }}>
      <header className="flex items-center gap-3 border-b border-line px-4 py-3">
        <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-brand-wash text-brand-bright"><PinRegular fontSize={17} /></span>
        <div className="min-w-0 flex-1"><h2 id="pinned-messages-title" className="m-0 truncate text-sm font-semibold text-app-text">{t("message-dialog.pinnedTitle")}</h2><p className="m-0 mt-0.5 truncate text-xs text-muted">{chatTitle}</p></div>
        <button ref={closeButton} type="button" className="grid size-8 shrink-0 cursor-pointer place-items-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={t("message-dialog.closePinned")} onClick={onClose}><DismissRegular fontSize={16} /></button>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto p-3">
        {isLoadingPins && messageIds.length === 0 && <p className="m-0 flex items-center justify-center gap-2 py-8 text-xs text-muted" role="status"><SpinnerIosRegular fontSize={14} className="animate-spin" />{t("message-dialog.checkingPins")}</p>}
        {loading && loadedCount === 0 && <p className="m-0 flex items-center justify-center gap-2 py-8 text-xs text-muted" role="status"><SpinnerIosRegular fontSize={14} className="animate-spin" />{t("message-dialog.loadingPins")}</p>}
        {pinsIssue && <div className="mb-2 flex items-center justify-between gap-2 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning">
          <span role="alert">{pinsIssue}</span>
          <button type="button" className="shrink-0 cursor-pointer rounded px-2 py-1 underline focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={onRetryPins}>{t("chat-screen.retry")}</button>
        </div>}
        {displayedIds.map((messageId) => {
          const message = messages[messageId];
          return <button key={messageId} type="button" disabled={!message} onClick={() => onOpenMessage(messageId)} className="mb-2 block w-full cursor-pointer rounded-lg border border-line bg-surface-2 p-3 text-left transition-colors hover:border-chat-row-hover-border hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-default disabled:opacity-80">
            {message ? <><span className="flex items-center justify-between gap-3 text-xs"><strong className="min-w-0 truncate text-app-text">{message.isMine ? t("message-dialog.currentUser") : message.senderName}</strong><time dateTime={message.createdAt} className="shrink-0 text-muted">{formatDate(message.createdAt, { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" })}</time></span><span className="mt-1.5 line-clamp-3 block whitespace-pre-line break-words text-xs leading-5 text-muted">{message.body || t("message-dialog.messageNoText")}</span></> : <span className="text-xs text-muted">{t("message-dialog.messageUnavailable")}</span>}
          </button>;
        })}
        {issue && <p className="m-0 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning" role="alert">{issue}</p>}
        {!isLoadingPins && !pinsIssue && !messageIds.length && <p className="m-0 py-8 text-center text-xs text-muted">{t("message-dialog.noPins")}</p>}
      </div>
      {loadedCount < messageIds.length && <footer className="border-t border-line p-3"><button type="button" onClick={() => void loadMore()} disabled={loading} className="inline-flex min-h-9 w-full cursor-pointer items-center justify-center gap-2 rounded-md border border-line bg-surface-2 px-3 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-60">{loading && <SpinnerIosRegular fontSize={14} className="animate-spin" />}{loading ? t("message-dialog.loadingMore") : loadedCount === 0 ? t("message-dialog.retryPins") : t("message-dialog.loadMorePins")}</button></footer>}
    </section>
  </div>;
}
