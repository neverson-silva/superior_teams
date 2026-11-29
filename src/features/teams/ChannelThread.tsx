import { useLocale } from "../../i18n/LocaleProvider";
import { channelMediaId } from "../../lib/message-media";
import { MessageContentView } from "../chat/MessageContentView";
import { useUserProfileHoverTarget } from "../chat/UserProfileHoverCard";
import {
  ChatEmptyRegular,
  DeleteRegular,
  EditRegular,
  ErrorCircleRegular,
  FlagRegular,
  MentionRegular,
  SendRegular,
  SpinnerIosRegular,
} from "@fluentui/react-icons";
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent, type MouseEvent } from "react";

import { formatDate as formatLocalizedDate } from "../../i18n/format";
import type { AuthIssue } from "../../stores/auth.store";
import type { MessagePriorityPolicy } from "../../lib/use-message-priority-policy";
import type { MessageChangeKind } from "../chat/MessageChangeDialog";
import { MessageReactionList, MessageReactionPicker } from "../../components/MessageReactions";
import { fetchChannelMembers, type ChannelMention, type ChannelMessage, type ChannelMessageImportance, type ChannelReply, type Team, type TeamMember } from "./teams";

function moveMentions(text: string, nextText: string, mentions: ChannelMention[]) {
  let prefix = 0;
  while (prefix < text.length && prefix < nextText.length && text.charCodeAt(prefix) === nextText.charCodeAt(prefix)) prefix++;
  let suffix = 0;
  while (suffix < text.length - prefix && suffix < nextText.length - prefix && text.charCodeAt(text.length - suffix - 1) === nextText.charCodeAt(nextText.length - suffix - 1)) suffix++;
  const oldEnd = text.length - suffix;
  const delta = nextText.length - text.length;
  return mentions.flatMap((mention) => {
    const end = mention.start + mention.length;
    if (oldEnd <= mention.start) return [{ ...mention, start: mention.start + delta }];
    if (prefix >= end) return [mention];
    return [];
  });
}

export function ChannelThread({
  root,
  team,
  priorityPolicy,
  readOnly,
  replies,
  hasOlder,
  isLoading,
  isLoadingOlder,
  isSending,
  issue,
  sendIssue,
  draft,
  onDraftChange,
  onClose,
  onRetry,
  onLoadOlder,
  onSend,
  isChangingReaction,
  onChangeReaction,
  isChangingMessage,
  onChangeReply,
}: {
  root: ChannelMessage;
  team: Team | undefined;
  priorityPolicy: MessagePriorityPolicy;
  readOnly: boolean;
  replies: ChannelReply[];
  hasOlder: boolean;
  isLoading: boolean;
  isLoadingOlder: boolean;
  isSending: boolean;
  issue: AuthIssue | null;
  sendIssue: AuthIssue | null;
  draft: string;
  onDraftChange: (draft: string) => void;
  onClose: () => void;
  onRetry: () => void;
  onLoadOlder: () => Promise<void>;
  onSend: (event: FormEvent<HTMLFormElement>, mentions: ChannelMention[], importance: ChannelMessageImportance) => void;
  isChangingReaction: boolean;
  onChangeReaction: (replyId: string, reactionType: string, remove: boolean) => void;
  isChangingMessage: boolean;
  onChangeReply: (reply: ChannelReply, kind: MessageChangeKind) => void;
}) {
  const { t, locale } = useLocale();

  const loadOlderKeepingAnchor = async (event: MouseEvent<HTMLButtonElement>) => {
    const scroller = event.currentTarget.closest<HTMLElement>("[data-thread-replies]");
    const scrollerTop = scroller?.getBoundingClientRect().top ?? 0;
    const firstVisible = scroller ? [...scroller.querySelectorAll<HTMLElement>("[data-thread-reply-id]")]
      .find((element) => element.getBoundingClientRect().bottom > scrollerTop) : undefined;
    const anchorId = firstVisible?.dataset.threadReplyId;
    const oldAnchorTop = firstVisible?.getBoundingClientRect().top ?? 0;
    await onLoadOlder();
    requestAnimationFrame(() => {
      if (!scroller || !anchorId) return;
      const anchor = [...scroller.querySelectorAll<HTMLElement>("[data-thread-reply-id]")]
        .find((element) => element.dataset.threadReplyId === anchorId);
      if (anchor) scroller.scrollTop += anchor.getBoundingClientRect().top - oldAnchorTop;
    });
  };

  const [mentions, setMentions] = useState<ChannelMention[]>([]);
  const [importance, setImportance] = useState<ChannelMessageImportance>("normal");
  const [mentionQuery, setMentionQuery] = useState<{ start: number; end: number; query: string } | null>(null);
  const [mentionMembers, setMentionMembers] = useState<TeamMember[] | null>(null);
  const [mentionIssue, setMentionIssue] = useState("");
  const [activeMentionIndex, setActiveMentionIndex] = useState(0);
  const replyInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setMentions([]);
    setImportance("normal");
    setMentionQuery(null);
    setMentionMembers(null);
    setMentionIssue("");
  }, [root.id]);

  useEffect(() => {
    if (draft.length === 0) {
      setMentions([]);
      setMentionQuery(null);
      setImportance("normal");
    }
  }, [draft]);

  useEffect(() => {
    if (!mentionQuery) return;
    let active = true;
    setMentionIssue("");
    void fetchChannelMembers(root.teamId, root.channelId).then((page) => {
      if (active) setMentionMembers(page.items);
    }).catch(() => {
      if (active) setMentionIssue(t("channel-conversation.loadingMembersError"));
    });
    return () => { active = false; };
  }, [mentionQuery !== null, root.teamId, root.channelId, locale]);

  const candidates = mentionQuery && mentionMembers
    ? [
      ...mentionMembers.flatMap((member) => member.userId && member.displayName.trim() ? [{ kind: "user" as const, userId: member.userId, displayName: member.displayName.trim() }] : [])
      .filter((member, index, all) => all.findIndex((item) => item.userId.toLowerCase() === member.userId.toLowerCase()) === index)
      .filter((member) => member.displayName.toLocaleLowerCase().includes(mentionQuery.query.toLocaleLowerCase())),
      ...(team?.displayName.toLocaleLowerCase().includes(mentionQuery.query.toLocaleLowerCase()) ? [{ kind: "team" as const, userId: team.id, displayName: team.displayName }] : []),
    ].slice(0, 8)
    : [];

  const updateReplyDraft = (value: string, caret: number) => {
    setMentions((current) => moveMentions(draft, value, current));
    const match = /(^|[\s([{])@([^\s@]*)$/u.exec(value.slice(0, caret));
    setMentionQuery(match ? { start: caret - match[2].length - 1, end: caret, query: match[2] } : null);
    setActiveMentionIndex(0);
    onDraftChange(value);
  };

  const chooseMention = (candidate: { kind: "user" | "team"; userId: string; displayName: string }) => {
    if (!mentionQuery) return;
    const inserted = `@${candidate.displayName}`;
    const next = draft.slice(0, mentionQuery.start) + inserted + " " + draft.slice(mentionQuery.end);
    setMentions((current) => [...moveMentions(draft, next, current), { start: mentionQuery.start, length: inserted.length, kind: candidate.kind, userId: candidate.userId, displayName: candidate.displayName }].sort((a, b) => a.start - b.start));
    onDraftChange(next);
    setMentionQuery(null);
    requestAnimationFrame(() => {
      const caret = mentionQuery.start + inserted.length + 1;
      replyInputRef.current?.focus();
      replyInputRef.current?.setSelectionRange(caret, caret);
    });
  };

  const handleReplyKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (!mentionQuery) return;
    if (event.key === "ArrowDown" && candidates.length) { event.preventDefault(); setActiveMentionIndex((index) => (index + 1) % candidates.length); }
    else if (event.key === "ArrowUp" && candidates.length) { event.preventDefault(); setActiveMentionIndex((index) => (index + candidates.length - 1) % candidates.length); }
    else if (event.key === "Enter" && candidates[activeMentionIndex]) { event.preventDefault(); chooseMention(candidates[activeMentionIndex]); }
    else if (event.key === "Escape") { event.preventDefault(); setMentionQuery(null); }
  };

  const submitReply = (event: FormEvent<HTMLFormElement>) => onSend(event, mentions, importance);

  return (
    <section className="mt-[5px] flex max-h-[310px] w-[min(100%,620px)] flex-col overflow-hidden rounded-lg border border-line bg-surface-2 text-left" aria-label={`${t("channel-conversation.replies")}: ${root.senderName}`}>
      <header className="flex min-h-[31px] basis-[31px] shrink-0 items-center justify-between border-b border-line px-[9px] text-[10px] text-muted">
        <span className="inline-flex items-center gap-1.5"><ChatEmptyRegular fontSize={13} /> {t("channel-conversation.replies")}</span>
        <button type="button" className="grid size-[23px] place-items-center rounded-[5px] text-[17px] text-muted hover:bg-surface-3 hover:text-app-text" onClick={onClose} aria-label={t("channel-conversation.closeReplies")}>×</button>
      </header>
      <div className="min-h-0 flex-1 overflow-auto px-[9px] py-[7px] [scrollbar-color:var(--color-surface-3)_transparent] [scrollbar-width:thin]" data-thread-replies>
        {hasOlder && replies.length > 0 && (
          <button type="button" className="mb-[7px] ml-[29px] inline-flex min-h-6 items-center gap-[5px] rounded-xl border border-line bg-surface-1 px-[7px] text-[9px] text-muted disabled:cursor-progress" onClick={loadOlderKeepingAnchor} disabled={isLoadingOlder}>
            {isLoadingOlder && <SpinnerIosRegular fontSize={12} className="animate-spin" />}
            {isLoadingOlder ? t("channel-conversation.loadingReplies") : t("channel-conversation.loadOlderReplies")}
          </button>
        )}
        {isLoading && replies.length === 0 ? (
          <div className="flex min-h-[35px] items-center justify-center gap-[7px] text-center text-[10px] text-muted"><SpinnerIosRegular fontSize={14} className="animate-spin" /> {t("channel-conversation.loadingReplies")}</div>
        ) : issue && replies.length === 0 ? (
          <div className="flex min-h-[35px] items-center justify-center gap-[7px] text-center text-[10px] text-danger" role="alert"><ErrorCircleRegular fontSize={13} /><span className="min-w-0">{issue.message}</span><button type="button" className="shrink-0 whitespace-nowrap text-[9px] text-brand-bright hover:underline" onClick={onRetry}>{t("channel-conversation.retry")}</button></div>
        ) : replies.length === 0 ? (
          <div className="flex min-h-[35px] items-center justify-center gap-[7px] text-center text-[10px] text-muted">{t("channel-conversation.noReplies")}</div>
        ) : (
          <ol className="m-0 flex list-none flex-col gap-2 p-0">
            {replies.map((reply) => (
              <ChannelReplyRow
                key={reply.id}
                reply={reply}
                parentMessageId={root.id}
                readOnly={readOnly}
                isChangingReaction={isChangingReaction}
                onChangeReaction={(reactionType, remove) => onChangeReaction(reply.id, reactionType, remove)}
                isChangingMessage={isChangingMessage}
                onChange={(kind) => onChangeReply(reply, kind)}
              />
            ))}
          </ol>
        )}
        {issue && replies.length > 0 && <div className="mt-[5px] ml-[29px] text-[9px] text-danger" role="status">{issue.message}</div>}
      </div>
      {readOnly ? <p className="m-0 px-2 pb-2 text-center text-[9px] text-muted" role="status">{t("channel-conversation.archivedReplies")}</p> : <form className="relative mx-[7px] mb-[7px] flex min-h-9 basis-9 items-center gap-[5px] rounded-[7px] border border-line bg-surface-1 pl-[7px] pr-1" onSubmit={submitReply}>
        {sendIssue && <div className="absolute bottom-[calc(100%+3px)] left-1 right-1 truncate text-[9px] text-danger" role="alert">{sendIssue.message}</div>}
        {mentionIssue && <div className="absolute bottom-[calc(100%+3px)] left-1 right-1 truncate text-[9px] text-warning" role="status">{mentionIssue}</div>}
        <input
          ref={replyInputRef}
          className="h-[30px] min-w-0 flex-1 bg-transparent text-[10px] text-app-text outline-none placeholder:text-muted"
          value={draft}
          onChange={(event) => updateReplyDraft(event.target.value, event.currentTarget.selectionStart ?? event.currentTarget.value.length)}
          onKeyDown={handleReplyKeyDown}
          onKeyUp={(event) => {
            const caret = event.currentTarget.selectionStart ?? event.currentTarget.value.length;
            const match = /(^|[\s([{])@([^\s@]*)$/u.exec(event.currentTarget.value.slice(0, caret));
            setMentionQuery(match ? { start: caret - match[2].length - 1, end: caret, query: match[2] } : null);
          }}
          maxLength={20_000}
          aria-autocomplete="list"
          aria-expanded={Boolean(mentionQuery)}
          aria-label={t("channel-conversation.writeReply")}
          placeholder={t("channel-conversation.replyPlaceholder")}
          disabled={isSending}
        />
        {mentionQuery && <div className="absolute bottom-full left-0 z-30 mb-2 max-h-44 w-[min(18rem,calc(100vw-2rem))] overflow-auto rounded-lg border border-line bg-surface-1 p-1 shadow-lg" role="listbox" aria-label={t("channel-conversation.replyMentionPeople")}>
          {!mentionMembers ? <p className="px-3 py-2 text-xs text-muted" role="status">{t("channel-conversation.loadingMembers")}</p>
            : candidates.length ? candidates.map((candidate, index) => <button key={`${candidate.kind}-${candidate.userId}`} type="button" role="option" aria-selected={index === activeMentionIndex} className={`flex min-h-8 w-full items-center justify-between gap-1.5 rounded-md px-2.5 text-left text-[10px] text-app-text ${index === activeMentionIndex ? "bg-surface-3" : "hover:bg-surface-2"}`} onMouseDown={(event) => event.preventDefault()} onClick={() => chooseMention(candidate)}><span className="inline-flex items-center gap-1.5"><MentionRegular fontSize={12} className="text-brand-bright" />{candidate.displayName}</span>{candidate.kind === "team" && <span className="text-[9px] text-muted">{t("channel-conversation.team")}</span>}</button>)
              : <p className="px-3 py-2 text-xs text-muted" role="status">{mentionIssue || t("channel-conversation.noMatch")}</p>}
        </div>}
        <button type="button" className={`grid size-7 shrink-0 place-items-center rounded-md border-0 bg-transparent transition-colors hover:bg-surface-3 ${importance === "urgent" ? "text-danger" : importance === "high" ? "text-warning" : "text-muted hover:text-app-text"}`} onClick={() => setImportance((value) => value === "normal" ? "high" : value === "high" ? "urgent" : "normal")} aria-label={priorityPolicy === "denied" ? t("channel-conversation.priorityDisabled") : t("channel-conversation.priorityNext", { priority: importance === "normal" ? t("channel-conversation.normal") : importance === "high" ? t("channel-conversation.important") : t("channel-conversation.urgent") })} aria-pressed={importance !== "normal"} title={priorityPolicy === "denied" ? t("channel-conversation.policyDisabled") : priorityPolicy === "loading" ? t("channel-conversation.checkingPolicy") : priorityPolicy === "unknown" ? t("channel-conversation.policyUnknown") : t("channel-conversation.priorityTitle", { priority: importance === "normal" ? t("channel-conversation.normalTitle") : importance === "high" ? t("channel-conversation.importantTitle") : t("channel-conversation.urgentTitle") })} disabled={isSending || priorityPolicy === "loading" || priorityPolicy === "denied"}><FlagRegular fontSize={13} /></button>
        <button type="submit" className="grid size-[25px] shrink-0 place-items-center rounded-[5px] bg-brand text-text-on-accent disabled:cursor-default disabled:opacity-45" aria-label={t("channel-conversation.sendReply")} disabled={!draft.trim() || isSending}>
          {isSending ? <SpinnerIosRegular fontSize={14} className="animate-spin" /> : <SendRegular fontSize={14} />}
        </button>
      </form>}
    </section>
  );
}

function ChannelReplyRow({
  reply,
  parentMessageId,
  readOnly,
  isChangingReaction,
  onChangeReaction,
  isChangingMessage,
  onChange,
}: {
  reply: ChannelReply;
  parentMessageId: string;
  readOnly: boolean;
  isChangingReaction: boolean;
  onChangeReaction: (reactionType: string, remove: boolean) => void;
  isChangingMessage: boolean;
  onChange: (kind: MessageChangeKind) => void;
}) {
  const { t, locale } = useLocale();

  const date = new Date(reply.createdAt);
  const time = Number.isNaN(date.getTime()) ? "" : formatLocalizedDate(date, { hour: "2-digit", minute: "2-digit" }, locale);
  const initials = reply.senderName.trim().split(/\s+/).filter(Boolean).slice(0, 2).map((part) => part[0]).join("").toUpperCase() || "T";
  const senderHoverProps = useUserProfileHoverTarget({ id: !reply.isMine && reply.deliveryState !== "system" ? reply.senderId : null, displayName: reply.senderName });

  return (
    <li className={`flex items-start gap-[7px] ${reply.isMine ? "justify-end" : ""}`} data-thread-reply-id={reply.id}>
      {!reply.isMine && <span {...senderHoverProps} className={`grid size-[22px] shrink-0 place-items-center rounded-full bg-channel-thread-avatar-background text-[7px] font-semibold text-text-on-accent ${reply.senderId ? "cursor-pointer" : ""}`} aria-hidden="true">{initials}</span>}
      <article className={`flex min-w-0 max-w-[88%] flex-col items-start ${reply.isMine ? "items-end" : ""}`}>
        <div className="mb-0.5 flex items-baseline gap-[7px] text-[9px] text-muted">
          <b {...senderHoverProps} className={`max-w-[min(46vw,300px)] truncate text-[9px] font-semibold text-app-text ${reply.senderId && !reply.isMine ? "cursor-pointer" : ""}`}>{reply.isMine ? t("channel-conversation.userYou") : reply.senderName}</b><time className="shrink-0 whitespace-nowrap text-[9px] text-muted" dateTime={reply.createdAt}>{time}</time>
          {!readOnly && reply.isMine && reply.deliveryState === "sent" && <span className="ml-auto inline-flex items-center gap-1">
            <button
              type="button"
              className="inline-flex size-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text disabled:opacity-50"
              aria-label={t("channel-conversation.editReply")}
              title={t("channel-conversation.editTitle")}
              disabled={isChangingMessage}
              onClick={() => onChange("edit")}
            ><EditRegular fontSize={12} /></button>
            <button
              type="button"
              className="inline-flex size-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-danger/10 hover:text-danger disabled:opacity-50"
              aria-label={t("channel-conversation.deleteReply")}
              title={t("channel-conversation.deleteTitle")}
              disabled={isChangingMessage}
              onClick={() => onChange("delete")}
            ><DeleteRegular fontSize={13} /></button>
          </span>}
        </div>
        <div className={`max-w-full whitespace-pre-wrap break-words rounded-[6px_9px_9px] border border-line bg-message-incoming px-2 py-1.5 text-[11px] leading-[1.4] text-app-text ${reply.isMine ? "rounded-[9px_6px_9px_9px] border-brand-border bg-message-outgoing text-message-outgoing-text" : ""} ${reply.deliveryState === "system" ? "bg-transparent text-muted" : ""}`}>{reply.isUrgent ? <span className="mb-1 inline-flex items-center gap-1 text-[9px] font-semibold text-danger" aria-label={t("channel-conversation.urgentReply")}><ErrorCircleRegular fontSize={10} />{t("channel-conversation.urgent")}</span> : reply.isImportant && <span className="mb-1 inline-flex items-center gap-1 text-[9px] font-semibold text-warning" aria-label={t("channel-conversation.importantReply")}><FlagRegular fontSize={10} />{t("channel-conversation.important")}</span>}{reply.content?.blocks.length
          ? <MessageContentView chatId={channelMediaId(reply.teamId, reply.channelId, reply.parentMessageId)} messageId={reply.id} content={reply.content} fallback={reply.body} isMine={reply.isMine} />
          : reply.body || t("channel-conversation.noText")}</div>
        {reply.deliveryState === "sent" && (
          <div className="mt-[3px] flex min-h-[23px] items-center gap-[3px]">
            {!readOnly && <MessageReactionPicker disabled={isChangingReaction} onReact={(reactionType) => onChangeReaction(reactionType, false)} />}
            <MessageReactionList reactions={reply.reactions} teamId={reply.teamId} channelId={reply.channelId} messageId={reply.id} parentMessageId={parentMessageId} disabled={readOnly || isChangingReaction} onReact={onChangeReaction} />
          </div>
        )}
      </article>
    </li>
  );
}
