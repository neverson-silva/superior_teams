import { useLocale } from "../../i18n/LocaleProvider";
import { formatMessage } from "../../i18n/format";
import {
  ArrowClockwiseRegular,
  CheckmarkRegular,
  DismissRegular,
  MailAllReadRegular,
  MentionRegular,
  SpinnerIosRegular,
} from "@fluentui/react-icons";
import { useEffect } from "react";
import { formatDate } from "../../i18n/format";

export type Mention = {
  activityId: string;
  messageId: string;
  kind: "personal" | "channel" | "team";
  threadId: string;
  sourceMessageId: string | null;
  senderName: string;
  preview: string;
  threadTopic: string | null;
  timestampMs: number;
  isRead: boolean;
};

type MentionsDialogProps = {
  items: Mention[];
  isLoading: boolean;
  issue: string | null;
  isMarkingAllRead: boolean;
  markingMessageId: string | null;
  openingMessageId: string | null;
  onClose: () => void;
  onRetry: () => void;
  onMarkRead: (mention: Mention) => void;
  onMarkAllRead: () => void;
  onOpenConversation: (mention: Mention) => void;
};

function formatMentionTime(timestampMs: number, locale: ReturnType<typeof useLocale>["locale"]) {
  const date = new Date(timestampMs);
  if (!Number.isFinite(timestampMs) || Number.isNaN(date.getTime())) return formatMessage("message-dialog.unavailableDate");
  return formatDate(date, { dateStyle: "medium", timeStyle: "short" }, locale);
}

function mentionDateTime(timestampMs: number) {
  const date = new Date(timestampMs);
  return Number.isFinite(timestampMs) && !Number.isNaN(date.getTime()) ? date.toISOString() : undefined;
}

function canOpenChatMention(mention: Mention) {
  return mention.kind === "personal" && !mention.threadId.endsWith("@thread.tacv2");
}

function canOpenChannelMention(mention: Mention) {
  return (mention.kind === "channel" || mention.kind === "team")
    && mention.threadId.startsWith("19:")
    && mention.threadId.endsWith("@thread.tacv2");
}

export function MentionsDialog({
  items,
  isLoading,
  issue,
  isMarkingAllRead,
  markingMessageId,
  openingMessageId,
  onClose,
  onRetry,
  onMarkRead,
  onMarkAllRead,
  onOpenConversation,
}: MentionsDialogProps) {
  const { t, locale } = useLocale();

  useEffect(() => {
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => window.removeEventListener("keydown", closeOnEscape);
  }, [onClose]);

  const unreadCount = items.reduce((count, item) => count + Number(!item.isRead), 0);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-overlay-modal p-4"
      role="presentation"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <section
        className="flex max-h-[min(84vh,52rem)] w-full max-w-3xl flex-col overflow-hidden rounded-xl border border-line bg-surface-1 shadow-2xl"
        role="dialog"
        aria-modal="true"
        aria-labelledby="mentions-title"
      >
        <header className="flex shrink-0 items-center justify-between gap-4 border-b border-line px-5 py-4">
          <div className="flex min-w-0 items-center gap-3">
            <MentionRegular className="shrink-0 text-brand-bright" fontSize={19} aria-hidden="true" />
            <div className="min-w-0">
              <h2 id="mentions-title" className="truncate text-base font-semibold text-app-text">{t("message-dialog.mentionsTitle")}</h2>
              <p className="text-xs text-muted">{t("message-dialog.mentionsDescription")}</p>
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <button
              className="inline-flex min-h-8 items-center gap-1.5 rounded-md border border-line bg-surface-2 px-2.5 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 disabled:cursor-not-allowed disabled:opacity-50"
              type="button"
              onClick={onMarkAllRead}
              disabled={unreadCount === 0 || isMarkingAllRead || isLoading}
            >{isMarkingAllRead
              ? <SpinnerIosRegular className="animate-spin" fontSize={13} />
              : <MailAllReadRegular fontSize={13} />}{isMarkingAllRead ? t("message-dialog.updating") : t("message-dialog.markAllRead")}</button>
            <button
              className="inline-flex h-9 w-9 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright"
              type="button"
              aria-label={t("message-dialog.closeMentions")}
              onClick={onClose}
            ><DismissRegular fontSize={17} /></button>
          </div>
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
            <div className="flex min-h-48 flex-col items-center justify-center gap-3 text-sm text-muted" role="status">
              <SpinnerIosRegular className="animate-spin text-brand-bright" fontSize={22} />
              <span>{t("message-dialog.loadingMentions")}</span>
            </div>
          )}
          {!isLoading && !issue && items.length === 0 && (
            <div className="flex min-h-48 flex-col items-center justify-center gap-2 text-center">
              <CheckmarkRegular className="text-good" fontSize={24} aria-hidden="true" />
              <b className="text-sm font-semibold text-app-text">{t("message-dialog.noMentions")}</b>
              <span className="max-w-sm text-sm text-muted">{t("message-dialog.noMentionsHint")}</span>
            </div>
          )}
          <ul className="flex flex-col gap-2">
            {items.map((mention) => {
              const isMarking = markingMessageId === mention.messageId;
              const isOpening = openingMessageId === mention.messageId;
              const canOpenChat = canOpenChatMention(mention);
              const canOpenChannel = canOpenChannelMention(mention);
              return (
                <li key={mention.messageId}>
                  <article className={`rounded-lg border p-4 ${mention.isRead ? "border-line bg-mention-card" : "border-brand-bright/40 bg-mention-card"}`}>
                    <div className="flex items-start justify-between gap-3">
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                          <b className="truncate text-sm font-semibold text-app-text">{mention.senderName || t("message-dialog.notification")}</b>
                          <span className="rounded-full bg-surface-3 px-2 py-0.5 text-[10px] font-medium text-muted">{mention.kind === "personal" ? t("message-dialog.personalMention") : mention.kind === "channel" ? t("message-dialog.channelMention") : t("message-dialog.teamMention")}</span>
                          {!mention.isRead && <span className="size-2 rounded-full bg-brand-bright" role="img" aria-label={t("message-dialog.unread")} />}
                        </div>
                        {mention.threadTopic && <p className="mt-1 truncate text-xs text-muted">{mention.threadTopic}</p>}
                      </div>
                      <time className="shrink-0 pt-0.5 text-xs text-muted" dateTime={mentionDateTime(mention.timestampMs)}>{formatMentionTime(mention.timestampMs, locale)}</time>
                    </div>
                    <p className="mt-3 whitespace-pre-wrap break-words text-sm leading-6 text-app-text">{mention.preview || t("message-dialog.previewUnavailable")}</p>
                    <div className="mt-3 flex flex-wrap justify-end gap-2">
                      {!mention.isRead && <button
                        className="inline-flex min-h-8 items-center gap-1.5 rounded-md border border-line bg-surface-1 px-2.5 text-xs font-medium text-muted transition-colors hover:bg-surface-3 hover:text-app-text disabled:cursor-wait disabled:opacity-60"
                        type="button"
                        onClick={() => onMarkRead(mention)}
                        disabled={isMarking}
                      >{isMarking ? <SpinnerIosRegular className="animate-spin" fontSize={13} /> : <CheckmarkRegular fontSize={13} />}{isMarking ? t("message-dialog.updating") : t("message-dialog.markRead")}</button>}
                      <button
                        className="inline-flex min-h-8 items-center gap-1.5 rounded-md border border-line bg-surface-1 px-2.5 text-xs font-semibold text-app-text transition-colors hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60"
                        type="button"
                        onClick={() => onOpenConversation(mention)}
                        disabled={isOpening || (!canOpenChat && !canOpenChannel)}
                        title={canOpenChat ? t("message-dialog.openRelatedConversation") : canOpenChannel ? t("message-dialog.openMentionChannel") : t("message-dialog.noNavigableMention")}
                      >{isOpening && <SpinnerIosRegular className="animate-spin" fontSize={13} />}{isOpening ? t("message-dialog.opening") : canOpenChat ? t("message-dialog.openConversation") : canOpenChannel ? t("message-dialog.openChannel") : t("message-dialog.unavailableLocation")}</button>
                    </div>
                  </article>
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
