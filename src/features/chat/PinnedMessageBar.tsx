import { ArrowUpRightRegular, PinOffRegular, PinRegular, TextBulletListRegular } from "@fluentui/react-icons";
import { useLocale } from "../../i18n/LocaleProvider";
import { ChatHeaderActionMenu } from "./ChatHeaderActionMenu";
import type { Message } from "./ChatScreen";
import { formatMessagePreviewContent } from "./message-preview";

export function PinnedMessageBar({
  message, loading, canUnpin, onOpenMessage, onOpenList, onUnpin,
}: {
  message: Message | null;
  loading: boolean;
  canUnpin: boolean;
  onOpenMessage: () => void;
  onOpenList: () => void;
  onUnpin: () => void;
}) {
  const { t, formatDate } = useLocale();
  const author = message && (message.isMine
    ? t("message-dialog.currentUser")
    : message.senderName.trim() || t("chat-screen.unknownPerson"));
  const preview = message
    ? formatMessagePreviewContent(message, t) || t("message-dialog.messageNoText")
    : loading ? t("message-dialog.loadingPins") : t("message-dialog.messageUnavailable");
  const date = message && formatDate(message.createdAt, { day: "numeric", month: "numeric" });

  return <section
    aria-label={t("message-dialog.pinnedTitle")}
    className="relative z-20 flex min-h-10 shrink-0 items-center gap-1 border-b border-chat-pinned-border bg-chat-pinned-background px-3 py-1 text-chat-pinned-text"
  >
    <button
      type="button"
      className="flex min-h-8 min-w-0 flex-1 cursor-pointer items-center gap-2 rounded-md px-2 text-left text-xs transition-colors hover:bg-chat-menu-background focus-visible:outline-2 focus-visible:outline-brand-bright"
      onClick={onOpenMessage}
    >
      <PinRegular fontSize={14} className="shrink-0" aria-hidden="true" />
      <span className="sr-only">{t("message-dialog.openPinnedMessage")}</span>
      {author && <span className="max-w-[35%] shrink-0 truncate font-semibold" title={author}>{author}</span>}
      <span className="min-w-0 flex-1 truncate" title={preview}>{preview}</span>
      {date && message && <time dateTime={message.createdAt} title={formatDate(message.createdAt, { dateStyle: "full", timeStyle: "short" })} className="hidden shrink-0 @min-[500px]:inline">{date}</time>}
    </button>
    <ChatHeaderActionMenu neutralTrigger label={t("message-dialog.pinnedActions")} actions={[
      { icon: ArrowUpRightRegular, label: t("message-dialog.openPinnedMessage"), onSelect: onOpenMessage },
      { icon: TextBulletListRegular, label: t("message-dialog.pinnedTitle"), onSelect: onOpenList },
      ...(canUnpin ? [{ icon: PinOffRegular, label: t("message-actions.unpin"), onSelect: onUnpin }] : []),
    ]} />
  </section>;
}
