import { useLocale } from "../../i18n/LocaleProvider";
import { channelMediaId } from "../../lib/message-media";
import { MessageContentView } from "../chat/MessageContentView";
import {
  ArrowClockwiseRegular,
  AttachRegular,
  DeleteRegular,
  DocumentMultipleRegular,
  DocumentRegular,
  EditRegular,
  ErrorCircleRegular,
  FlagRegular,
  NumberSymbolRegular,
  OpenRegular,
  PeopleRegular,
  SendRegular,
  SpinnerIosRegular,
  WindowHeaderHorizontalRegular,
} from "@fluentui/react-icons";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useRef, useState, type FormEvent, type ReactNode, type KeyboardEvent } from "react";
import { formatDate as formatLocalizedDate } from "../../i18n/format";

import type { AuthIssue } from "../../stores/auth.store";
import { useMessagePriorityPolicy } from "../../lib/use-message-priority-policy";
import type { MessageChangeKind } from "../chat/MessageChangeDialog";
import { MessageReactionList, MessageReactionPicker } from "../../components/MessageReactions";
import { ChannelThread } from "./ChannelThread";
import { ChannelFiles } from "./ChannelFiles";
import { ChannelTabs } from "./ChannelTabs";
import { useUserProfileHoverTarget } from "../chat/UserProfileHoverCard";
import { fetchChannelMembers, openChannelFile, teamsIssue, type ChannelMention, type ChannelMessage, type ChannelMessageImportance, type ChannelReply, type Team, type TeamChannel } from "./teams";

function moveChannelMentions(text: string, nextText: string, mentions: ChannelMention[]) {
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

export function ChannelConversation({
  team,
  channel,
  readOnly,
  messages,
  highlightMessageId,
  hasOlderMessages,
  isLoading,
  isLoadingOlder,
  isSending,
  issue,
  sendIssue,
  draft,
  activeThreadId,
  threadReplies,
  hasOlderThreadReplies,
  isLoadingThread,
  isLoadingOlderThread,
  isSendingThreadReply,
  threadIssue,
  threadSendIssue,
  threadDraft,
  isChangingChannelReaction,
  isChangingMessage,
  reactionIssue,
  onDraftChange,
  onThreadDraftChange,
  onRefresh,
  onShowMembers,
  onLoadOlder,
  onSend,
  onSendAttachment,
  onToggleThread,
  onRetryThread,
  onLoadOlderThread,
  onSendThreadReply,
  onChangeMessageReaction,
  onChangeReplyReaction,
  onChangeMessage,
  onChangeReply,
}: {
  team: Team | undefined;
  channel: TeamChannel | undefined;
  readOnly: boolean;
  messages: ChannelMessage[];
  highlightMessageId: string;
  hasOlderMessages: boolean;
  isLoading: boolean;
  isLoadingOlder: boolean;
  isSending: boolean;
  issue: AuthIssue | null;
  sendIssue: AuthIssue | null;
  draft: string;
  activeThreadId: string | null;
  threadReplies: ChannelReply[];
  hasOlderThreadReplies: boolean;
  isLoadingThread: boolean;
  isLoadingOlderThread: boolean;
  isSendingThreadReply: boolean;
  threadIssue: AuthIssue | null;
  threadSendIssue: AuthIssue | null;
  threadDraft: string;
  isChangingChannelReaction: boolean;
  isChangingMessage: boolean;
  reactionIssue: AuthIssue | null;
  onDraftChange: (draft: string) => void;
  onThreadDraftChange: (draft: string) => void;
  onRefresh: () => void;
  onShowMembers: () => void;
  onLoadOlder: () => Promise<void>;
  onSend: (event: FormEvent<HTMLFormElement>, mentions: ChannelMention[], importance: ChannelMessageImportance) => void;
  onSendAttachment: (path: string, name: string, mentions: ChannelMention[], importance: ChannelMessageImportance) => Promise<void>;
  onToggleThread: (messageId: string) => void;
  onRetryThread: (messageId: string) => void;
  onLoadOlderThread: () => Promise<void>;
  onSendThreadReply: (event: FormEvent<HTMLFormElement>, mentions: ChannelMention[], importance: ChannelMessageImportance) => void;
  onChangeMessageReaction: (messageId: string, reactionType: string, remove: boolean) => void;
  onChangeReplyReaction: (parentMessageId: string, replyId: string, reactionType: string, remove: boolean) => void;
  onChangeMessage: (message: ChannelMessage, kind: MessageChangeKind) => void;
  onChangeReply: (reply: ChannelReply, kind: MessageChangeKind) => void;
}) {
  const { t } = useLocale();
  const [activeView, setActiveView] = useState<"messages" | "files" | "apps">("messages");
  const [isSendingAttachment, setIsSendingAttachment] = useState(false);
  const [importance, setImportance] = useState<ChannelMessageImportance>("normal");
  const priorityPolicy = useMessagePriorityPolicy(Boolean(channel) && !readOnly);
  const [attachmentIssue, setAttachmentIssue] = useState<string | null>(null);
  const [mentions, setMentions] = useState<ChannelMention[]>([]);
  const [mentionQuery, setMentionQuery] = useState<{ start: number; end: number; query: string } | null>(null);
  const [mentionMembers, setMentionMembers] = useState<{ channelId: string; members: import("./teams").TeamMember[] } | null>(null);
  const [mentionIssue, setMentionIssue] = useState("");
  const [activeMentionIndex, setActiveMentionIndex] = useState(0);
  const messageInputRef = useRef<HTMLInputElement>(null);
  const streamRef = useRef<HTMLDivElement>(null);
  const initialLoad = useRef(true);
  const previousChannelId = useRef<string | undefined>(undefined);
  const lastMessage = messages[messages.length - 1];

  useEffect(() => {
    setMentions([]);
    setImportance("normal");
    setMentionQuery(null);
    setMentionMembers(null);
    setMentionIssue("");
  }, [channel?.id]);

  useEffect(() => {
    if (draft.length === 0) {
      setMentions([]);
      setMentionQuery(null);
      setImportance("normal");
    }
  }, [draft]);

  useEffect(() => {
    if (!mentionQuery || !channel) return;
    let active = true;
    setMentionIssue("");
    void fetchChannelMembers(channel.teamId, channel.id).then((page) => {
      if (active) setMentionMembers({ channelId: channel.id, members: page.items });
    }).catch(() => {
      if (active) setMentionIssue(t("channel-conversation.loadingMembersError"));
    });
    return () => { active = false; };
  }, [mentionQuery !== null, channel?.id, channel?.teamId, t("channel-conversation.loadingMembersError")]);

  const mentionCandidates = mentionQuery && mentionMembers && mentionMembers.channelId === channel?.id
    ? [
      ...mentionMembers.members.flatMap((member) => member.userId && member.displayName.trim() ? [{ kind: "user" as const, userId: member.userId, displayName: member.displayName.trim() }] : [])
      .filter((member, index, all) => all.findIndex((item) => item.userId.toLowerCase() === member.userId.toLowerCase()) === index)
      .filter((member) => member.displayName.toLocaleLowerCase().includes(mentionQuery.query.toLocaleLowerCase())),
      ...(team?.displayName.toLocaleLowerCase().includes(mentionQuery.query.toLocaleLowerCase()) ? [{ kind: "team" as const, userId: team.id, displayName: team.displayName }] : []),
    ].slice(0, 8)
    : [];

  const updateDraftWithMention = (value: string, caret: number) => {
    setMentions((current) => moveChannelMentions(draft, value, current));
    const match = /(^|[\s([{])@([^\s@]*)$/u.exec(value.slice(0, caret));
    setMentionQuery(match ? { start: caret - match[2].length - 1, end: caret, query: match[2] } : null);
    setActiveMentionIndex(0);
    onDraftChange(value);
  };

  const chooseMention = (candidate: { kind: "user" | "team"; userId: string; displayName: string }) => {
    if (!mentionQuery) return;
    const inserted = `@${candidate.displayName}`;
    const next = draft.slice(0, mentionQuery.start) + inserted + " " + draft.slice(mentionQuery.end);
    setMentions((current) => [...moveChannelMentions(draft, next, current), { start: mentionQuery.start, length: inserted.length, kind: candidate.kind, userId: candidate.userId, displayName: candidate.displayName }].sort((a, b) => a.start - b.start));
    onDraftChange(next);
    setMentionQuery(null);
    requestAnimationFrame(() => {
      const caret = mentionQuery.start + inserted.length + 1;
      messageInputRef.current?.focus();
      messageInputRef.current?.setSelectionRange(caret, caret);
    });
  };

  const handleMessageKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (!mentionQuery) return;
    if (event.key === "ArrowDown" && mentionCandidates.length) { event.preventDefault(); setActiveMentionIndex((i) => (i + 1) % mentionCandidates.length); }
    else if (event.key === "ArrowUp" && mentionCandidates.length) { event.preventDefault(); setActiveMentionIndex((i) => (i + mentionCandidates.length - 1) % mentionCandidates.length); }
    else if (event.key === "Enter" && mentionCandidates[activeMentionIndex]) { event.preventDefault(); chooseMention(mentionCandidates[activeMentionIndex]); }
    else if (event.key === "Escape") { event.preventDefault(); setMentionQuery(null); }
  };

  const submitMessage = (event: FormEvent<HTMLFormElement>) => onSend(event, mentions, importance);

  const chooseAttachment = async () => {
    if (!channel || isSending || isSendingAttachment) return;
    setAttachmentIssue(null);
    setIsSendingAttachment(true);
    try {
      const selectedPath = await openFileDialog({ multiple: false, directory: false });
      if (typeof selectedPath !== "string") return;
      const name = selectedPath.split(/[\\/]/).pop() ?? "";
      await onSendAttachment(selectedPath, name, mentions, importance);
    } catch (error) {
      setAttachmentIssue(teamsIssue(error, t("channel-conversation.selectOrSendError")).message);
    } finally {
      setIsSendingAttachment(false);
    }
  };

  useEffect(() => {
    setActiveView("messages");
  }, [channel?.id]);

  useEffect(() => {
    if (previousChannelId.current !== channel?.id) {
      previousChannelId.current = channel?.id;
      initialLoad.current = true;
    }
    if (!isLoading && initialLoad.current && messages.length > 0) {
      streamRef.current?.scrollTo({ top: streamRef.current.scrollHeight });
      initialLoad.current = false;
    }
    if (!isLoading && !initialLoad.current && lastMessage?.isMine) {
      streamRef.current?.scrollTo({ top: streamRef.current.scrollHeight, behavior: "smooth" });
    }
    if (messages.length === 0 && !isLoading) initialLoad.current = true;
  }, [channel?.id, isLoading, messages.length, lastMessage?.id, lastMessage?.isMine]);

  useEffect(() => {
    if (!highlightMessageId || isLoading) return;
    const frame = requestAnimationFrame(() => {
      const row = [...(streamRef.current?.querySelectorAll<HTMLElement>("[data-channel-message-id]") ?? [])]
        .find((element) => element.dataset.channelMessageId === highlightMessageId);
      row?.scrollIntoView({ behavior: "smooth", block: "center" });
    });
    return () => cancelAnimationFrame(frame);
  }, [channel?.id, highlightMessageId, isLoading, messages.length]);

  return (
    <section className="flex min-w-0 min-h-0 flex-col bg-surface-1" aria-label={t("channel-conversation.section")}>
      <header className="flex min-h-[66px] basis-[66px] shrink-0 items-center gap-[11px] border-b border-line px-4 max-[680px]:min-h-[58px] max-[680px]:basis-[58px] max-[680px]:gap-[7px] max-[680px]:px-2">
        <span className="grid size-[37px] shrink-0 place-items-center rounded-full bg-brand text-text-on-accent max-[680px]:size-[29px]"><NumberSymbolRegular fontSize={17} /></span>
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <h2 className="m-0 truncate text-[13px] font-semibold">{channel?.displayName ?? t("channel-conversation.selectChannel")}</h2>
          <span className="truncate text-[10px] text-muted">{team?.displayName ?? ""}{channel && channel.membershipType !== "standard" ? ` · ${channel.membershipType === "private" ? t("channel-conversation.private") : t("channel-conversation.shared")}` : ""}{channel?.isArchived ? ` · ${t("channel-conversation.archived")}` : team?.isArchived ? ` · ${t("channel-conversation.teamArchived")}` : ""}</span>
        </div>
        <nav className="flex shrink-0 items-center gap-1 self-stretch" aria-label={t("channel-conversation.content")}>
          <button type="button" className={`relative inline-flex items-center px-2 text-[11px] font-medium transition-colors hover:text-app-text ${activeView === "messages" ? "text-brand-bright after:absolute after:inset-x-1 after:bottom-0 after:h-0.5 after:rounded-full after:bg-brand" : "text-muted"}`} aria-pressed={activeView === "messages"} onClick={() => setActiveView("messages")}>{t("channel-conversation.messages")}</button>
          <button type="button" className={`relative inline-flex items-center gap-1 px-2 text-[11px] font-medium transition-colors hover:text-app-text ${activeView === "files" ? "text-brand-bright after:absolute after:inset-x-1 after:bottom-0 after:h-0.5 after:rounded-full after:bg-brand" : "text-muted"}`} aria-pressed={activeView === "files"} onClick={() => setActiveView("files")}><DocumentMultipleRegular fontSize={13} />{t("channel-conversation.files")}</button>
          <button type="button" className={`relative inline-flex items-center gap-1 px-2 text-[11px] font-medium transition-colors hover:text-app-text ${activeView === "apps" ? "text-brand-bright after:absolute after:inset-x-1 after:bottom-0 after:h-0.5 after:rounded-full after:bg-brand" : "text-muted"}`} aria-pressed={activeView === "apps"} onClick={() => setActiveView("apps")}><WindowHeaderHorizontalRegular fontSize={13} />{t("channel-conversation.apps")}</button>
        </nav>
        <button type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text shrink-0" aria-label={t("channel-conversation.members")} title={t("channel-conversation.members")} onClick={onShowMembers} disabled={!channel}>
          <PeopleRegular fontSize={15} />
        </button>
        {activeView === "messages" && (
          <button type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text shrink-0" aria-label={t("channel-conversation.refresh")} title={t("channel-conversation.refresh")} onClick={onRefresh} disabled={!channel || isLoading}>
            <ArrowClockwiseRegular fontSize={15} className={isLoading ? "animate-spin" : ""} />
          </button>
        )}
      </header>
      {activeView === "files" ? (
        channel ? <ChannelFiles teamId={channel.teamId} channelId={channel.id} /> : <div className="flex flex-1 items-center justify-center text-xs text-muted">{t("channel-conversation.selectFiles")}</div>
      ) : activeView === "apps" ? (
        channel ? <ChannelTabs teamId={channel.teamId} channelId={channel.id} /> : <div className="flex flex-1 items-center justify-center text-xs text-muted">{t("channel-conversation.selectApps")}</div>
      ) : <>
      <div className="flex min-h-0 flex-1 flex-col overflow-auto px-[18px] py-[14px] [scrollbar-color:var(--color-surface-3)_transparent] [scrollbar-width:thin] max-[680px]:px-2" ref={streamRef}>
        {hasOlderMessages && messages.length > 0 && (
          <button type="button" className="mb-[13px] inline-flex min-h-[30px] shrink-0 self-center items-center gap-1.5 rounded-[15px] border border-line bg-surface-2 px-2.5 text-[10px] text-muted transition-colors hover:border-brand hover:text-app-text disabled:cursor-progress" onClick={async () => {
            const stream = streamRef.current;
            const streamTop = stream?.getBoundingClientRect().top ?? 0;
            const firstVisible = stream ? [...stream.querySelectorAll<HTMLElement>("[data-channel-message-id]")]
              .find((element) => element.getBoundingClientRect().bottom > streamTop) : undefined;
            const anchorId = firstVisible?.dataset.channelMessageId;
            const oldAnchorTop = firstVisible?.getBoundingClientRect().top ?? 0;
            await onLoadOlder();
            requestAnimationFrame(() => {
              if (!stream || !anchorId) return;
              const anchor = [...stream.querySelectorAll<HTMLElement>("[data-channel-message-id]")]
                .find((element) => element.dataset.channelMessageId === anchorId);
              if (anchor) stream.scrollTop += anchor.getBoundingClientRect().top - oldAnchorTop;
            });
          }} disabled={isLoadingOlder}>
            {isLoadingOlder ? <SpinnerIosRegular fontSize={14} className="animate-spin" /> : null}
            {isLoadingOlder ? t("channel-conversation.loadingOlder") : t("channel-conversation.loadOlder")}
          </button>
        )}
        {isLoading && messages.length === 0 ? (
          <div className="flex min-h-[180px] flex-1 flex-col items-center justify-center gap-[9px] text-center text-[11px] text-muted [&_svg]:text-brand-bright"><SpinnerIosRegular fontSize={19} className="animate-spin" /><span>{t("channel-conversation.loading")}</span></div>
        ) : issue && messages.length === 0 ? (
          <div className="m-auto flex max-w-[460px] shrink-0 items-center gap-[9px] rounded-lg border border-danger/35 p-3.5 text-[11px] text-danger" role="alert"><ErrorCircleRegular fontSize={17} /><span className="flex-1">{issue.message}</span><button type="button" className="shrink-0 text-[10px] text-brand-bright hover:underline" onClick={onRefresh}>{t("channel-conversation.retry")}</button></div>
        ) : !channel ? (
          <div className="flex min-h-[180px] flex-1 flex-col items-center justify-center gap-[9px] text-center text-[11px] text-muted [&_svg]:text-brand-bright"><NumberSymbolRegular fontSize={20} /><span>{t("channel-conversation.choose")}</span></div>
        ) : messages.length === 0 ? (
          <div className="flex min-h-[180px] flex-1 flex-col items-center justify-center gap-[9px] text-center text-[11px] text-muted [&_svg]:text-brand-bright"><NumberSymbolRegular fontSize={20} /><span>{t("channel-conversation.empty")}</span></div>
        ) : (
          <ol className="mx-auto my-0 flex w-full max-w-[980px] list-none flex-col gap-[13px] p-0">
            {messages.map((message) => (
              <ChannelMessageRow
                key={message.id}
                message={message}
                isSearchTarget={message.id === highlightMessageId}
                readOnly={readOnly}
                threadOpen={activeThreadId === message.id}
                onToggleThread={onToggleThread}
                isChangingReaction={isChangingChannelReaction}
                onChangeReaction={(reactionType, remove) => onChangeMessageReaction(message.id, reactionType, remove)}
                isChangingMessage={isChangingMessage}
                onChange={(kind) => onChangeMessage(message, kind)}
              >
                {activeThreadId === message.id && (
                  <ChannelThread
                    root={message}
                    team={team}
                    priorityPolicy={priorityPolicy}
                    readOnly={readOnly}
                    replies={threadReplies}
                    hasOlder={hasOlderThreadReplies}
                    isLoading={isLoadingThread}
                    isLoadingOlder={isLoadingOlderThread}
                    isSending={isSendingThreadReply}
                    issue={threadIssue}
                    sendIssue={threadSendIssue}
                    draft={threadDraft}
                    onDraftChange={onThreadDraftChange}
                    onClose={() => onToggleThread(message.id)}
                    onRetry={() => onRetryThread(message.id)}
                    onLoadOlder={onLoadOlderThread}
                    onSend={onSendThreadReply}
                    isChangingReaction={isChangingChannelReaction}
                    onChangeReaction={(replyId, reactionType, remove) => onChangeReplyReaction(message.id, replyId, reactionType, remove)}
                    isChangingMessage={isChangingMessage}
                    onChangeReply={onChangeReply}
                  />
                )}
              </ChannelMessageRow>
            ))}
          </ol>
        )}
        {issue && messages.length > 0 && <div className="mt-2 self-center text-[10px] text-muted" role="status">{issue.message}</div>}
      </div>
      {reactionIssue && <div className="mb-1 self-center text-[10px] text-danger" role="alert">{reactionIssue.message}</div>}
      {readOnly ? <div className="mx-[15px] mb-6 rounded-lg border border-line bg-surface-2 px-3 py-2 text-center text-[11px] text-muted max-[680px]:mx-[5px] max-[680px]:mb-[10px]" role="status">{team?.isArchived ? t("channel-conversation.teamArchived") : t("channel-conversation.archived")}. {t("channel-conversation.archivedReadOnly")}</div> : <form className="relative mx-[15px] mb-6 flex min-h-14 basis-14 items-center gap-[7px] rounded-lg border border-line bg-composer-bg px-2 max-[680px]:mx-[5px] max-[680px]:mb-[10px] max-[680px]:min-h-12 max-[680px]:basis-12 max-[680px]:px-1" onSubmit={submitMessage}>
        {sendIssue && <div className="absolute bottom-[calc(100%+4px)] left-0 right-0 truncate text-[10px] text-danger" role="alert">{sendIssue.message}</div>}
        {attachmentIssue && <div className="absolute bottom-[calc(100%+4px)] left-0 right-0 truncate text-[10px] text-danger" role="alert">{attachmentIssue}</div>}
        {mentionIssue && <div className="absolute bottom-[calc(100%+4px)] left-0 right-0 truncate text-[10px] text-warning" role="status">{mentionIssue}</div>}
        <input
          ref={messageInputRef}
          className="h-12 min-w-0 flex-1 bg-transparent px-[7px] text-xs text-app-text outline-none placeholder:text-muted max-[680px]:h-10 max-[680px]:px-[3px] max-[680px]:text-[10px]"
          value={draft}
          onChange={(event) => updateDraftWithMention(event.target.value, event.currentTarget.selectionStart ?? event.currentTarget.value.length)}
          onKeyDown={handleMessageKeyDown}
          onKeyUp={(event) => {
            const caret = event.currentTarget.selectionStart ?? event.currentTarget.value.length;
            const match = /(^|[\s([{])@([^\s@]*)$/u.exec(event.currentTarget.value.slice(0, caret));
            setMentionQuery(match ? { start: caret - match[2].length - 1, end: caret, query: match[2] } : null);
          }}
          maxLength={20_000}
          aria-autocomplete="list"
          aria-expanded={Boolean(mentionQuery)}
          aria-label={t("channel-conversation.write", { channel: channel?.displayName ?? "" })}
          placeholder={channel ? t("channel-conversation.messageIn", { channel: channel.displayName }) : t("channel-conversation.chooseToWrite")}
          disabled={!channel || isSending}
        />
        {mentionQuery && <div className="absolute bottom-full left-0 z-30 mb-2 max-h-52 w-[min(20rem,calc(100vw-2rem))] overflow-auto rounded-lg border border-line bg-surface-1 p-1 shadow-lg" role="listbox" aria-label={t("channel-conversation.mentionPeople")}>
          {mentionMembers?.channelId !== channel?.id ? <p className="px-3 py-2 text-xs text-muted" role="status">{t("channel-conversation.loadingMembers")}</p>
            : mentionCandidates.length ? mentionCandidates.map((candidate, index) => <button key={`${candidate.kind}-${candidate.userId}`} type="button" role="option" aria-selected={index === activeMentionIndex} className={`flex min-h-9 w-full items-center justify-between rounded-md px-2.5 text-left text-xs text-app-text ${index === activeMentionIndex ? "bg-surface-3" : "hover:bg-surface-2"}`} onMouseDown={(event) => event.preventDefault()} onClick={() => chooseMention(candidate)}><span>{candidate.displayName}</span>{candidate.kind === "team" && <span className="text-[10px] text-muted">{t("channel-conversation.team")}</span>}</button>)
              : <p className="px-3 py-2 text-xs text-muted" role="status">{mentionIssue || t("channel-conversation.noMatch")}</p>}
        </div>}
        <button type="button" className={`grid size-8 shrink-0 place-items-center rounded-md border-0 bg-transparent transition-colors hover:bg-surface-3 ${importance === "urgent" ? "text-danger" : importance === "high" ? "text-warning" : "text-muted hover:text-app-text"}`} onClick={() => setImportance((value) => value === "normal" ? "high" : value === "high" ? "urgent" : "normal")} aria-label={priorityPolicy === "denied" ? t("channel-conversation.priorityDisabled") : t("channel-conversation.priorityNext", { priority: importance === "normal" ? t("channel-conversation.normal") : importance === "high" ? t("channel-conversation.important") : t("channel-conversation.urgent") })} aria-pressed={importance !== "normal"} title={priorityPolicy === "denied" ? t("channel-conversation.policyDisabled") : priorityPolicy === "loading" ? t("channel-conversation.checkingPolicy") : priorityPolicy === "unknown" ? t("channel-conversation.policyUnknown") : t("channel-conversation.priorityTitle", { priority: importance === "normal" ? t("channel-conversation.normalTitle") : importance === "high" ? t("channel-conversation.importantTitle") : t("channel-conversation.urgentTitle") })} disabled={!channel || isSending || priorityPolicy === "loading" || priorityPolicy === "denied"}>
          <FlagRegular fontSize={15} />
        </button>
        <button type="button" className="grid size-8 shrink-0 place-items-center rounded-md border-0 bg-transparent text-muted transition-colors hover:bg-surface-3 hover:text-app-text disabled:cursor-wait disabled:opacity-50" onClick={() => void chooseAttachment()} disabled={!channel || isSending || isSendingAttachment} aria-label={t("channel-conversation.attach")} title={t("channel-conversation.attachTitle")}>
          {isSendingAttachment ? <SpinnerIosRegular fontSize={15} className="animate-spin" /> : <AttachRegular fontSize={15} />}
        </button>
        <button type="submit" className="grid size-8 cursor-pointer place-items-center rounded-[7px] border-0 bg-brand text-text-on-accent transition-colors hover:bg-brand-hover disabled:cursor-default disabled:opacity-50" disabled={!channel || !draft.trim() || isSending} aria-label={t("channel-conversation.send")}>
          {isSending ? <SpinnerIosRegular fontSize={16} className="animate-spin" /> : <SendRegular fontSize={16} />}
        </button>
      </form>}
      </>}
    </section>
  );
}

function ChannelMessageRow({
  message,
  isSearchTarget,
  readOnly,
  threadOpen,
  isChangingReaction,
  onToggleThread,
  onChangeReaction,
  isChangingMessage,
  onChange,
  children,
}: {
  message: ChannelMessage;
  isSearchTarget: boolean;
  readOnly: boolean;
  threadOpen: boolean;
  isChangingReaction: boolean;
  onToggleThread: (messageId: string) => void;
  onChangeReaction: (reactionType: string, remove: boolean) => void;
  isChangingMessage: boolean;
  onChange: (kind: MessageChangeKind) => void;
  children?: ReactNode;
}) {
  const { t, locale } = useLocale();

  const date = new Date(message.createdAt);
  const time = Number.isNaN(date.getTime()) ? "" : formatLocalizedDate(date, { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" }, locale);
  const initials = message.senderName.trim().split(/\s+/).filter(Boolean).slice(0, 2).map((part) => part[0]).join("").toUpperCase() || "T";
  const senderHoverProps = useUserProfileHoverTarget({ id: !message.isMine && message.deliveryState !== "system" ? message.senderId : null, displayName: message.senderName });
  const [attachmentIssue, setAttachmentIssue] = useState<string | null>(null);

  const openAttachment = async (webUrl: string) => {
    setAttachmentIssue(null);
    try {
      await openChannelFile(webUrl);
    } catch (error) {
      setAttachmentIssue(teamsIssue(error, t("channel-conversation.attachmentError")).message);
    }
  };

  return (
    <li className={`flex items-start gap-[9px] rounded-md ${message.isMine ? "justify-end" : ""} ${isSearchTarget ? "outline outline-2 outline-offset-2 outline-brand-bright" : ""}`} data-channel-message-id={message.id}>
      {!message.isMine && <span {...senderHoverProps} className={`grid size-[34px] shrink-0 place-items-center rounded-full bg-channel-message-avatar-background text-[10px] font-semibold text-text-on-accent max-[680px]:size-[27px] max-[680px]:text-[8px] ${message.senderId ? "cursor-pointer" : ""}`} aria-hidden="true">{initials}</span>}
      <article className={`flex min-w-0 max-w-[min(84%,620px)] flex-col items-start ${threadOpen ? "w-[min(100%,680px)] max-w-[min(92%,680px)]" : ""} ${message.isMine ? "items-end" : ""}`}>
        <div className="mb-1 flex w-full items-baseline gap-[9px] text-[10px] text-muted max-[680px]:gap-1">
          <b {...senderHoverProps} className={`max-w-[min(52vw,420px)] truncate text-[11px] font-semibold text-app-text max-[680px]:text-[9px] ${message.senderId && !message.isMine ? "cursor-pointer" : ""}`}>{message.isMine ? t("channel-conversation.yourName") : message.senderName}</b><time className="shrink-0 whitespace-nowrap text-[10px] text-muted max-[680px]:text-[8px]" dateTime={message.createdAt}>{time}</time>
          {!readOnly && message.isMine && message.deliveryState === "sent" && <span className="ml-auto inline-flex items-center gap-1">
            <button
              type="button"
              className="inline-flex size-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text disabled:opacity-50"
              aria-label={t("channel-conversation.edit")}
              title={t("channel-conversation.editTitle")}
              disabled={isChangingMessage}
              onClick={() => onChange("edit")}
            ><EditRegular fontSize={13} /></button>
            <button
              type="button"
              className="inline-flex size-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-danger/10 hover:text-danger disabled:opacity-50"
              aria-label={t("channel-conversation.delete")}
              title={t("channel-conversation.deleteTitle")}
              disabled={isChangingMessage}
              onClick={() => onChange("delete")}
            ><DeleteRegular fontSize={14} /></button>
          </span>}
        </div>
        <div className={`max-w-full whitespace-pre-wrap break-words rounded-[7px_12px_12px] border border-line bg-message-incoming px-3 py-[9px] text-[13px] leading-[1.5] text-app-text max-[680px]:px-2 max-[680px]:py-[7px] max-[680px]:text-[11px] ${message.isMine ? "rounded-[12px_7px_12px_12px] border-accent-light bg-message-outgoing text-message-outgoing-text" : ""} ${message.deliveryState === "system" ? "bg-transparent text-muted" : ""}`}>{message.isUrgent ? <span className="mb-1 inline-flex items-center gap-1 text-[10px] font-semibold text-danger" aria-label={t("channel-conversation.urgentMessage")}><ErrorCircleRegular fontSize={12} />{t("channel-conversation.urgentTitle")}</span> : message.isImportant && <span className="mb-1 inline-flex items-center gap-1 text-[10px] font-semibold text-warning" aria-label={t("channel-conversation.importantMessage")}><FlagRegular fontSize={12} />{t("channel-conversation.importantTitle")}</span>}{message.content?.blocks.length
          ? <MessageContentView chatId={channelMediaId(message.teamId, message.channelId)} messageId={message.id} content={message.content} fallback={message.body} isMine={message.isMine} />
          : message.body || (message.attachments.length === 0 ? t("channel-conversation.noText") : "")}
          {message.attachments.length > 0 && <ul className="m-0 mt-1 flex list-none flex-col gap-1 p-0">
            {message.attachments.map((attachment) => <li key={attachment.id}>
              <button type="button" className="flex min-h-10 max-w-full items-center gap-2 rounded-md border border-line bg-surface-2 px-2.5 text-left text-xs text-app-text transition-colors hover:bg-surface-3 disabled:cursor-not-allowed disabled:opacity-60" onClick={() => attachment.webUrl && void openAttachment(attachment.webUrl)} disabled={!attachment.webUrl} title={attachment.webUrl ? t("channel-conversation.openAttachment", { name: attachment.name }) : t("channel-conversation.sharepointUnavailable")}>
                <DocumentRegular fontSize={15} className="shrink-0 text-brand-bright" />
                <span className="max-w-[min(60vw,340px)] truncate">{attachment.name}</span>
                {attachment.webUrl && <OpenRegular fontSize={12} className="shrink-0 text-muted" />}
              </button>
            </li>)}
          </ul>}
        </div>
        {attachmentIssue && <div className="mt-1 text-[10px] text-danger" role="alert">{attachmentIssue}</div>}
        {message.deliveryState === "sent" && (
          <div className="mt-[3px] flex min-h-[23px] items-center gap-[3px]">
            {!readOnly && <MessageReactionPicker disabled={isChangingReaction} onReact={(reactionType) => onChangeReaction(reactionType, false)} />}
            <MessageReactionList reactions={message.reactions} teamId={message.teamId} channelId={message.channelId} messageId={message.id} disabled={readOnly || isChangingReaction} onReact={onChangeReaction} />
          </div>
        )}
        <button
          type="button"
          className={`mt-0.5 min-h-[22px] bg-transparent px-[3px] text-[10px] text-muted hover:text-brand-bright ${threadOpen ? "text-brand-bright" : ""}`}
          aria-expanded={threadOpen}
          aria-label={`${threadOpen ? t("channel-conversation.close") : t("channel-conversation.responseTo")} mensagem de ${message.senderName}`}
          onClick={() => onToggleThread(message.id)}
        >
          <span>{threadOpen ? t("channel-conversation.closeReplies") : t("channel-conversation.reply")}</span>
        </button>
        {children}
      </article>
    </li>
  );
}

