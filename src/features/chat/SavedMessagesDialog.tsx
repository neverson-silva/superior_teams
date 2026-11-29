import { useLocale } from "../../i18n/LocaleProvider";
import { formatMessage } from "../../i18n/format";
import { ArrowClockwiseRegular, BookmarkRegular, DismissRegular, SpinnerIosRegular } from "@fluentui/react-icons";
import { useEffect } from "react";
import { formatDate } from "../../i18n/format";

export type SavedMessage = {
  conversationId: string;
  messageId: string;
  rootId: string;
  authorId: string | null;
  authorName: string | null;
  preview: string;
  savedAt: string;
  topic: string | null;
};

type SavedMessagesDialogProps = {
  items: SavedMessage[];
  isLoading: boolean;
  issue: string | null;
  pendingMessageKey: string | null;
  onClose: () => void;
  onRetry: () => void;
  onRemove: (message: SavedMessage) => void;
};

function formatSavedAt(value: string, locale: ReturnType<typeof useLocale>["locale"]) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return formatMessage("message-dialog.unavailableDate");
  return formatDate(date, {
    dateStyle: "medium",
    timeStyle: "short",
  }, locale);
}

export function SavedMessagesDialog({
  items,
  isLoading,
  issue,
  pendingMessageKey,
  onClose,
  onRetry,
  onRemove,
}: SavedMessagesDialogProps) {
  const { t, locale } = useLocale();

  useEffect(() => {
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => window.removeEventListener("keydown", closeOnEscape);
  }, [onClose]);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-overlay-modal p-4"
      role="presentation"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <section
        className="flex max-h-[min(80vh,48rem)] w-full max-w-2xl flex-col overflow-hidden rounded-xl border border-line bg-surface-1 shadow-2xl"
        role="dialog"
        aria-modal="true"
        aria-labelledby="saved-messages-title"
      >
        <header className="flex shrink-0 items-center justify-between gap-4 border-b border-line px-5 py-4">
          <div className="flex min-w-0 items-center gap-3">
            <BookmarkRegular className="shrink-0 text-brand-bright" fontSize={19} aria-hidden="true" />
            <div className="min-w-0">
              <h2 id="saved-messages-title" className="truncate text-base font-semibold text-app-text">{t("message-dialog.savedTitle")}</h2>
              <p className="text-xs text-muted">{t("message-dialog.savedDescription")}</p>
            </div>
          </div>
          <button
            className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright"
            type="button"
            aria-label={t("message-dialog.closeSaved")}
            onClick={onClose}
          ><DismissRegular fontSize={17} /></button>
        </header>

        {issue && (
          <div className="flex items-center justify-between gap-3 border-b border-warning/30 bg-warning/10 px-5 py-3 text-sm text-warning" role="alert">
            <span className="min-w-0">{issue}</span>
            <button
              className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-warning/30 bg-surface-1 px-2.5 py-1.5 text-xs font-medium text-app-text transition-colors hover:bg-surface-2 disabled:opacity-60"
              type="button"
              onClick={onRetry}
              disabled={isLoading}
            ><ArrowClockwiseRegular className={isLoading ? "animate-spin" : ""} fontSize={13} /> {t("message-dialog.retry")}</button>
          </div>
        )}

        <div className="min-h-0 flex-1 overflow-y-auto p-4" aria-live="polite">
          {isLoading && items.length === 0 && (
            <div className="flex min-h-40 flex-col items-center justify-center gap-3 text-sm text-muted" role="status">
              <SpinnerIosRegular className="animate-spin text-brand-bright" fontSize={22} />
              <span>{t("message-dialog.loadingSaved")}</span>
            </div>
          )}
          {!isLoading && !issue && items.length === 0 && (
            <div className="flex min-h-40 flex-col items-center justify-center gap-2 text-center">
              <BookmarkRegular className="text-muted" fontSize={24} aria-hidden="true" />
              <b className="text-sm font-semibold text-app-text">{t("message-dialog.noneSaved")}</b>
              <span className="max-w-sm text-sm text-muted">{t("message-dialog.noneSavedHint")}</span>
            </div>
          )}
          <ul className="flex flex-col gap-2">
            {items.map((item) => {
              const pending = pendingMessageKey === `${item.conversationId}\u0000${item.messageId}`;
              return (
                <li key={`${item.conversationId}:${item.messageId}`} className="rounded-lg border border-line bg-surface-2 p-4">
                <div className="mb-2 flex items-start justify-between gap-3">
                  <div className="min-w-0">
                    <p className="truncate text-sm font-semibold text-app-text">{item.authorName || t("message-dialog.teamsMessage")}</p>
                    {item.topic && <p className="mt-0.5 truncate text-xs text-muted">{item.topic}</p>}
                  </div>
                  <time className="shrink-0 pt-0.5 text-xs text-muted" dateTime={item.savedAt}>{formatSavedAt(item.savedAt, locale)}</time>
                </div>
                <p className="whitespace-pre-wrap break-words text-sm leading-6 text-app-text">{item.preview || t("message-dialog.previewUnavailable")}</p>
                <div className="mt-3 flex justify-end">
                  <button
                    className="inline-flex min-h-8 items-center gap-1.5 rounded-md border border-line bg-surface-1 px-2.5 text-xs font-medium text-muted transition-colors hover:bg-surface-3 hover:text-app-text disabled:cursor-wait disabled:opacity-60"
                    type="button"
                    onClick={() => onRemove(item)}
                    disabled={pending}
                  >{pending
                    ? <SpinnerIosRegular className="animate-spin" fontSize={13} />
                    : <BookmarkRegular fontSize={13} />}{pending ? t("message-dialog.removing") : t("message-dialog.removeSaved")}</button>
                </div>
                </li>
              );
            })}
          </ul>
          {isLoading && items.length > 0 && <p className="py-3 text-center text-xs text-muted" role="status">{t("message-dialog.updatingList")}</p>}
        </div>
      </section>
    </div>
  );
}
