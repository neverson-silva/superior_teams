import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useMemo, useState } from "react";
import { DismissRegular, SearchRegular, SendRegular } from "@fluentui/react-icons";
import type { Message } from "./ChatScreen";
import { ConversationAvatar } from "./ConversationAvatar";
import { isGroupConversation, type Conversation } from "./chat-types";


export function MessageForwardDialog({ chats, message, onClose, onForward }: {
  chats: Conversation[];
  message: Message;
  onClose: () => void;
  onForward: (targetChatId: string, message: Message) => Promise<boolean>;
}) {
  const { t } = useLocale();

  const [query, setQuery] = useState("");
  const [targetChatId, setTargetChatId] = useState("");
  const [sending, setSending] = useState(false);
  const [issue, setIssue] = useState("");
  const visibleChats = useMemo(() => chats
    .filter((chat) => chat.title.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()))
    .slice(0, 100), [chats, query]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !sending) onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose, sending]);

  const submit = async () => {
    if (!targetChatId || sending) return;
    setSending(true);
    setIssue("");
    try {
      if (await onForward(targetChatId, message)) onClose();
      else setIssue(t("message-actions.forwardFailed"));
    } catch {
      setIssue(t("message-actions.forwardFailed"));
    } finally {
      setSending(false);
    }
  };

  return <div className="fixed inset-0 z-[1300] grid place-items-center bg-black/55 p-4" onMouseDown={(event) => {
    if (event.target === event.currentTarget && !sending) onClose();
  }}>
    <section className="flex max-h-[min(620px,calc(100dvh-32px))] w-[min(480px,calc(100vw-32px))] flex-col overflow-hidden rounded-xl border border-line bg-surface-1 text-app-text shadow-2xl animate-profile-menu-enter motion-reduce:animate-none" role="dialog" aria-modal="true" aria-labelledby="forward-message-title">
      <header className="flex items-center justify-between border-b border-line px-5 py-4">
        <h2 id="forward-message-title" className="m-0 text-base font-semibold">{t("message-actions.forwardTitle")}</h2>
        <button type="button" className="inline-flex size-8 cursor-pointer items-center justify-center rounded-md text-muted hover:bg-surface-3 hover:text-app-text" aria-label={t("message-actions.forwardCancel")} onClick={onClose} disabled={sending}><DismissRegular fontSize={17} /></button>
      </header>
      <div className="border-b border-line p-4">
        <div className="flex items-center gap-3 rounded-md bg-surface-2 px-3 py-2.5">
          <span className="min-w-0 flex-1 truncate text-sm text-app-text">{message.body || message.senderName}</span>
        </div>
        <label className="mt-4 flex h-10 items-center gap-2 rounded-md border border-line bg-surface-2 px-3 focus-within:border-brand-bright">
          <SearchRegular fontSize={16} className="shrink-0 text-muted" aria-hidden="true" />
          <input className="min-w-0 flex-1 bg-transparent text-sm text-app-text outline-none placeholder:text-muted" value={query} onChange={(event) => setQuery(event.target.value)} placeholder={t("message-actions.forwardSearch")} autoFocus />
        </label>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto p-2" role="listbox" aria-label={t("message-actions.forwardChoose")}>
        {visibleChats.map((chat) => {
          const selected = targetChatId === chat.id;
          const group = isGroupConversation(chat);
          return <button key={chat.id} type="button" role="option" aria-selected={selected} className={`flex w-full cursor-pointer items-center gap-3 rounded-md px-3 py-2.5 text-left transition-colors hover:bg-surface-2 ${selected ? "bg-brand-wash" : ""}`} onClick={() => setTargetChatId(chat.id)}>
            <ConversationAvatar
              chatId={chat.id}
              initials={initialsFor(chat.title)}
              color={colorFor(chat.id)}
              size="md"
              group={group}
              meeting={chat.chatType === "meeting"}
              members={chat.avatarMembers}
              hasCustomAvatar={chat.hasCustomAvatar}
              avatarPhotoRef={chat.avatarPhotoRef}
            />
            <span className="min-w-0 flex-1 truncate text-sm font-medium">{chat.title}</span>
            {selected && <span className="size-2 rounded-full bg-brand-bright" aria-hidden="true" />}
          </button>;
        })}
        {visibleChats.length === 0 && <p className="px-3 py-8 text-center text-sm text-muted">{t("message-actions.noChats")}</p>}
      </div>
      {issue && <p className="m-0 border-t border-danger/30 bg-danger/10 px-4 py-2 text-sm text-danger" role="alert">{issue}</p>}
      <footer className="flex justify-end gap-2 border-t border-line px-4 py-3">
        <button type="button" className="h-9 cursor-pointer rounded-md border border-line px-3 text-sm text-app-text hover:bg-surface-2 disabled:opacity-50" onClick={onClose} disabled={sending}>{t("message-actions.forwardCancel")}</button>
        <button type="button" className="inline-flex h-9 cursor-pointer items-center gap-2 rounded-md bg-brand px-3.5 text-sm font-medium text-on-brand hover:bg-brand-bright disabled:cursor-not-allowed disabled:opacity-50" onClick={() => void submit()} disabled={!targetChatId || sending}>
          <SendRegular fontSize={14} aria-hidden="true" />{sending ? t("message-actions.forwardSending") : t("message-actions.forwardSend")}
        </button>
      </footer>
    </section>
  </div>;
}

function initialsFor(name: string) {
  const words = name.trim().split(/\s+/).filter(Boolean);
  return words.length > 1 ? `${words[0][0]}${words[words.length - 1][0] ?? ""}`.toUpperCase() : (words[0] ?? "ST").slice(0, 2).toUpperCase();
}

function colorFor(id: string) {
  const colors = ["var(--avatar-violet)", "var(--avatar-teal)", "var(--avatar-coral)", "var(--avatar-blue)", "var(--avatar-amber)", "var(--avatar-purple)"];
  let hash = 0;
  for (const character of id) hash = (hash * 31 + character.charCodeAt(0)) | 0;
  return colors[Math.abs(hash) % colors.length];
}
