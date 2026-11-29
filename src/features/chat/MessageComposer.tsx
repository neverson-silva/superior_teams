import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useLayoutEffect, useRef, useState, type ClipboardEvent, type FormEvent, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  AddRegular,
  AttachRegular,
  CodeRegular,
  DeleteRegular,
  DismissRegular,
  DocumentRegular,
  EmojiRegular,
  FlagRegular,
  HighlightRegular,
  ImageAddRegular,
  LinkRegular,
  MentionRegular,
  SendRegular,
  SpinnerIosRegular,
  TextBoldRegular,
  TextBulletListRegular,
  TextEditStyleRegular,
  TextFontRegular,
  TextFontSizeRegular,
  TextItalicRegular,
  TextNumberListLtrRegular,
  TextQuoteRegular,
  TextStrikethroughRegular,
  TextUnderlineRegular,
} from "@fluentui/react-icons";
import { useMessagePriorityPolicy } from "../../lib/use-message-priority-policy";
import type { ChatMember } from "./ChatMembersDialog";
import { chatUiStyles } from "./chat-ui-styles";
import { canSubmitWithEnter, clipboardComposerImages, composerImageAccept, isSupportedComposerImage } from "./message-composer-policy";

import { formatFileSize } from "../../i18n/format";
import { readAppError } from "../../lib/app-error";

export type OutgoingMention = { start: number; length: number; userId: string };
export type MessageReplyQuote = { messageId: string; senderName: string; time: string; preview: string };

export type OutgoingBlock =
  | { kind: "text"; text: string; mentions?: OutgoingMention[] }
  | { kind: "code"; language: string; code: string }
  | { kind: "image"; name: string; base64: string; mimeType: string }
  | { kind: "file"; path: string; name: string }
  | ({ kind: "quote" } & MessageReplyQuote);

const LANGUAGES = ["typescript", "javascript", "json", "sql", "python", "go", "rust", "java", "csharp", "html", "css", "bash", "plaintext"];
const MAX_IMAGE_BYTES = 8 * 1024 * 1024;
const MAX_PRIMARY_TEXT_HEIGHT = 160;
const COMMON_EMOJI = ["😀", "😂", "😍", "👍", "❤️", "🎉", "🙏", "🤔"];

type MentionQuery = { chatId: string; start: number; end: number; query: string };
type MentionCandidate = { userId: string; displayName: string };

function findMentionQuery(text: string, caret: number, chatId: string | null): MentionQuery | null {
  if (!chatId) return null;
  const beforeCaret = text.slice(0, caret);
  const match = /(^|[\s([{])@([^\s@]*)$/u.exec(beforeCaret);
  if (!match) return null;
  return { chatId, start: caret - match[2].length - 1, end: caret, query: match[2] };
}

function moveMentionRanges(text: string, nextText: string, mentions: OutgoingMention[]) {
  let prefix = 0;
  while (prefix < text.length && prefix < nextText.length && text.charCodeAt(prefix) === nextText.charCodeAt(prefix)) prefix += 1;
  let suffix = 0;
  while (suffix < text.length - prefix && suffix < nextText.length - prefix &&
    text.charCodeAt(text.length - suffix - 1) === nextText.charCodeAt(nextText.length - suffix - 1)) suffix += 1;
  const oldEnd = text.length - suffix;
  const delta = nextText.length - text.length;
  return mentions.flatMap((mention) => {
    const end = mention.start + mention.length;
    if (oldEnd <= mention.start) return [{ ...mention, start: mention.start + delta }];
    if (prefix >= end) return [mention];
    return [];
  });
}

function readBase64(file: File, fileReadError: string) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error(fileReadError));
    reader.onload = () => resolve(String(reader.result).split(",", 2)[1] ?? "");
    reader.readAsDataURL(file);
  });
}

function fitCompactTextArea(textarea: HTMLTextAreaElement) {
  textarea.style.height = "auto";
  textarea.style.overflowY = "hidden";
  textarea.style.height = `${Math.min(textarea.scrollHeight, MAX_PRIMARY_TEXT_HEIGHT)}px`;
  textarea.style.overflowY = "";
}

function isSendableBlock(block: OutgoingBlock) {
  return block.kind === "image" || block.kind === "file"
    || (block.kind === "text" && Boolean(block.text.trim()))
    || (block.kind === "code" && Boolean(block.code));
}

export function MessageComposer({
  enabled,
  chatId,
  placeholder,
  onSend,
  onFormattingChange,
  replyQuote,
  onClearReplyQuote,
}: {
  enabled: boolean;
  chatId: string | null;
  placeholder: string;
  onSend: (blocks: OutgoingBlock[], isImportant: boolean) => Promise<boolean>;
  onFormattingChange?: (open: boolean) => void;
  replyQuote?: MessageReplyQuote | null;
  onClearReplyQuote?: () => void;
}) {
  const { t, locale } = useLocale();
  const [blocks, setBlocks] = useState<OutgoingBlock[]>([{ kind: "text", text: "" }]);
  const [isImportant, setIsImportant] = useState(false);
  const priorityPolicy = useMessagePriorityPolicy(enabled);
  const [issue, setIssue] = useState("");
  const [formattingOpen, setFormattingOpen] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  const [emojiOpen, setEmojiOpen] = useState(false);
  const [attachmentPending, setAttachmentPending] = useState(false);
  const [mentionQuery, setMentionQuery] = useState<MentionQuery | null>(null);
  const [mentionRoster, setMentionRoster] = useState<{ chatId: string; members: ChatMember[] } | null>(null);
  const [mentionRosterIssue, setMentionRosterIssue] = useState("");
  const [loadingMentionRoster, setLoadingMentionRoster] = useState(false);
  const [activeMentionIndex, setActiveMentionIndex] = useState(0);
  const imageInput = useRef<HTMLInputElement>(null);
  const primaryTextRef = useRef<HTMLTextAreaElement>(null);
  const submitLockRef = useRef(false);
  const attachmentRequestRef = useRef<symbol | null>(null);
  const rosterRequest = useRef(0);
  const previousChatId = useRef(chatId);
  const clearReplyQuoteRef = useRef(onClearReplyQuote);
  clearReplyQuoteRef.current = onClearReplyQuote;
  const hasFiles = blocks.some((block) => block.kind === "file");
  const primaryTextIndex = Math.max(0, blocks.findIndex((block) => block.kind === "text"));
  const primaryText = blocks[primaryTextIndex];
  const primaryTextValue = primaryText?.kind === "text" ? primaryText.text : "";

  const updateBlock = (index: number, next: OutgoingBlock) => setBlocks((current) => current.map((block, i) => i === index ? next : block));
  const removeBlock = (index: number) => setBlocks((current) => current.filter((_, i) => i !== index));

  useEffect(() => {
    if (previousChatId.current === chatId) return;
    previousChatId.current = chatId;
    attachmentRequestRef.current = null;
    setAttachmentPending(false);
    setIsImportant(false);
    setMentionQuery(null);
    setMentionRoster(null);
    setMentionRosterIssue("");
    clearReplyQuoteRef.current?.();
    setBlocks((current) => current.map((block) => block.kind === "text" && block.mentions?.length
      ? { ...block, mentions: [] }
      : block));
  }, [chatId]);

  useLayoutEffect(() => {
    const textarea = primaryTextRef.current;
    if (!textarea) return;
    if (formattingOpen) textarea.style.height = "";
    else fitCompactTextArea(textarea);
  }, [formattingOpen, primaryTextValue]);

  useLayoutEffect(() => {
    const textarea = primaryTextRef.current;
    if (!textarea || formattingOpen || typeof ResizeObserver === "undefined") return;
    let width = textarea.getBoundingClientRect().width;
    const observer = new ResizeObserver(() => {
      const currentWidth = textarea.getBoundingClientRect().width;
      if (width === currentWidth) return;
      width = currentWidth;
      fitCompactTextArea(textarea);
    });
    observer.observe(textarea);
    return () => observer.disconnect();
  }, [formattingOpen]);

  const queryChatId = mentionQuery?.chatId === chatId && !hasFiles ? chatId : null;
  useEffect(() => {
    if (!mentionQuery || !queryChatId) return;
    if (mentionRoster?.chatId === queryChatId) return;
    let active = true;
    const request = ++rosterRequest.current;
    setLoadingMentionRoster(true);
    setMentionRosterIssue("");
    void invoke<ChatMember[]>("get_chat_members", { chatId: queryChatId }).then(
      (members) => {
        if (active && request === rosterRequest.current) setMentionRoster({ chatId: queryChatId, members });
      },
      () => {
        if (active && request === rosterRequest.current) setMentionRosterIssue(t("message-composer.loadPeopleError"));
      },
    ).finally(() => {
      if (active && request === rosterRequest.current) setLoadingMentionRoster(false);
    });
    return () => { active = false; };
  }, [mentionQuery !== null && queryChatId !== null, queryChatId, mentionRoster?.chatId, t("message-composer.loadPeopleError")]);

  const mentionCandidates: MentionCandidate[] = mentionRoster?.chatId === queryChatId && mentionQuery
    ? mentionRoster.members.flatMap((member) => {
      const userId = member.userId?.trim();
      const displayName = member.displayName?.trim();
      return userId && displayName ? [{ userId, displayName }] : [];
    }).filter((member, index, all) => all.findIndex((item) => item.userId.toLowerCase() === member.userId.toLowerCase()) === index)
      .filter((member) => member.displayName.toLocaleLowerCase().includes(mentionQuery.query.toLocaleLowerCase()))
      .slice(0, 8)
    : [];

  function updatePrimaryText(text: string, caret: number) {
    if (primaryText?.kind !== "text") return;
    updateBlock(primaryTextIndex, {
      ...primaryText,
      text,
      mentions: moveMentionRanges(primaryText.text, text, primaryText.mentions ?? []),
    });
    setMentionQuery(findMentionQuery(text, caret, chatId));
    setActiveMentionIndex(0);
  }

  function chooseMention(candidate: MentionCandidate) {
    if (primaryText?.kind !== "text" || !mentionQuery || mentionQuery.chatId !== chatId) return;
    const inserted = `@${candidate.displayName}`;
    const text = primaryText.text.slice(0, mentionQuery.start) + inserted + " " + primaryText.text.slice(mentionQuery.end);
    const mentions = moveMentionRanges(primaryText.text, text, primaryText.mentions ?? []);
    mentions.push({ start: mentionQuery.start, length: inserted.length, userId: candidate.userId });
    updateBlock(primaryTextIndex, { ...primaryText, text, mentions: mentions.sort((a, b) => a.start - b.start) });
    setMentionQuery(null);
    setActiveMentionIndex(0);
    setIssue("");
    requestAnimationFrame(() => {
      const caret = mentionQuery.start + inserted.length + 1;
      primaryTextRef.current?.focus();
      primaryTextRef.current?.setSelectionRange(caret, caret);
    });
  }

  function handlePrimaryTextKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key !== "Enter") {
      if (!mentionQuery || mentionQuery.chatId !== chatId || hasFiles) return;
      if (event.key === "ArrowDown" && mentionCandidates.length) {
        event.preventDefault();
        setActiveMentionIndex((index) => (index + 1) % mentionCandidates.length);
      } else if (event.key === "ArrowUp" && mentionCandidates.length) {
        event.preventDefault();
        setActiveMentionIndex((index) => (index + mentionCandidates.length - 1) % mentionCandidates.length);
      } else if (event.key === "Escape") {
        event.preventDefault();
        setMentionQuery(null);
      }
      return;
    }

    // Let IME confirm its current composition. Shift+Enter is the only
    // keyboard path that inserts a line break; plain Enter submits the form.
    if (!canSubmitWithEnter(event.shiftKey, event.nativeEvent.isComposing, event.keyCode)) return;
    if (mentionQuery?.chatId === chatId && !hasFiles && mentionCandidates[activeMentionIndex]) {
      event.preventDefault();
      chooseMention(mentionCandidates[activeMentionIndex]);
      return;
    }
    event.preventDefault();
    event.currentTarget.form?.requestSubmit();
  }

  const addTextBlock = () => {
    setBlocks((current) => [...current, { kind: "text", text: "" }]);
    setMoreOpen(false);
  };

  const addCodeBlock = () => {
    setBlocks((current) => [...current, { kind: "code", language: "typescript", code: "" }]);
    setMoreOpen(false);
  };

  function startAttachment() {
    const request = Symbol();
    attachmentRequestRef.current = request;
    setAttachmentPending(true);
    return request;
  }

  function finishAttachment(request: symbol) {
    if (attachmentRequestRef.current !== request) return;
    attachmentRequestRef.current = null;
    setAttachmentPending(false);
  }

  const addImages = async (files: File[]) => {
    if (!enabled || !files.length || attachmentRequestRef.current || submitLockRef.current) return;
    setIssue("");
    if (blocks.some((block) => block.kind === "file")) {
      setIssue(t("message-composer.separateMedia"));
      return;
    }
    if (files.some((file) => !isSupportedComposerImage(file) || file.size > MAX_IMAGE_BYTES)) {
      setIssue(t("message-composer.imageTypes"));
      return;
    }
    const currentBytes = blocks.reduce((sum, block) => sum + (block.kind === "image" ? Math.floor(block.base64.length * 0.75) : 0), 0);
    if (currentBytes + files.reduce((sum, file) => sum + file.size, 0) > MAX_IMAGE_BYTES) {
      setIssue(t("message-composer.attachmentLimit"));
      return;
    }
    const request = startAttachment();
    try {
      const images = await Promise.all(files.map(async (file) => ({
        kind: "image" as const,
        name: file.name,
        mimeType: file.type,
        base64: await readBase64(file, t("message-composer.fileReadError", { name: file.name })),
      })));
      if (attachmentRequestRef.current !== request) return;
      setBlocks((current) => [...current, ...images]);
      setFormattingOpen(true);
    } catch (error) {
      if (attachmentRequestRef.current === request) setIssue(readAppError(error, t("message-composer.readImageError")).message);
    } finally {
      finishAttachment(request);
    }
  };

  function handlePrimaryTextPaste(event: ClipboardEvent<HTMLTextAreaElement>) {
    const images = clipboardComposerImages(event.clipboardData);
    if (!images.length) return;
    event.preventDefault();
    void addImages(images);
  }

  const addFiles = async () => {
    if (!enabled || attachmentRequestRef.current || submitLockRef.current) return;
    if (primaryText?.kind === "text" && primaryText.mentions?.length) {
      setIssue(t("message-composer.separateMentions"));
      return;
    }
    if (blocks.some((block) => block.kind === "image")) {
      setIssue(t("message-composer.separateFiles"));
      return;
    }
    setIssue("");
    const request = startAttachment();
    try {
      const selection = await open({ multiple: true, directory: false, title: t("message-composer.attachFiles") });
      const paths = typeof selection === "string" ? [selection] : selection ?? [];
      if (attachmentRequestRef.current !== request || !paths.length) return;
      const files = paths.map((path) => {
        const segments = path.split(/[\\/]/).filter(Boolean);
        return { kind: "file" as const, path, name: segments[segments.length - 1] ?? t("message-composer.file") };
      });
      setBlocks((current) => [...current, ...files]);
      setFormattingOpen(true);
    } catch (error) {
      if (attachmentRequestRef.current === request) setIssue(readAppError(error, t("message-composer.openFilesError")).message);
    } finally {
      finishAttachment(request);
    }
  };

  const insertEmoji = (emoji: string) => {
    if (primaryText?.kind === "text") updateBlock(primaryTextIndex, { ...primaryText, text: `${primaryText.text}${emoji}` });
    setEmojiOpen(false);
  };

  const toggleFormatting = () => {
    const nextOpen = !formattingOpen;
    onFormattingChange?.(nextOpen);
    setFormattingOpen(nextOpen);
    setMoreOpen(false);
    setEmojiOpen(false);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const payload = blocks.filter(isSendableBlock);
    if (replyQuote) payload.unshift({ kind: "quote", ...replyQuote });
    if (!enabled || submitLockRef.current || attachmentRequestRef.current || !payload.length) return;
    submitLockRef.current = true;
    setIssue("");
    try {
      if (await onSend(payload, isImportant)) {
        setBlocks([{ kind: "text", text: "" }]);
        setIsImportant(false);
        setFormattingOpen(false);
        setMoreOpen(false);
        setEmojiOpen(false);
        clearReplyQuoteRef.current?.();
      }
    } finally {
      submitLockRef.current = false;
    }
  };

  const actionButton = chatUiStyles.composer.actionButton;
  const formatToolButton = chatUiStyles.composer.formatButton;

  return (
    <form className={chatUiStyles.composer.form} onSubmit={submit}>
      {replyQuote && <div className="mx-2 mt-2 flex min-w-0 items-start gap-2 rounded-md border-l-2 border-brand-bright bg-surface-2 px-2.5 py-1.5" aria-label={t("message-actions.replyTo", { arg1: replyQuote.senderName })}>
        <TextQuoteRegular fontSize={14} className="mt-0.5 shrink-0 text-muted" aria-hidden="true" />
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-2 text-[11px] text-muted"><span className="truncate font-medium text-app-text">{replyQuote.senderName}</span><span className="shrink-0">{replyQuote.time}</span></div>
          <p className="m-0 truncate text-xs text-muted">{replyQuote.preview}</p>
        </div>
        <button className="inline-flex size-6 shrink-0 cursor-pointer items-center justify-center rounded text-muted hover:bg-surface-3 hover:text-app-text" type="button" aria-label={t("message-actions.cancelReply")} onClick={onClearReplyQuote}><DismissRegular fontSize={13} /></button>
      </div>}
      {formattingOpen && <div className="flex min-h-10 flex-wrap items-center gap-0.5 border-b border-line px-2 py-1">
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.bold")} title={t("message-composer.bold")}><TextBoldRegular fontSize={15} /></button>
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.italic")} title={t("message-composer.italic")}><TextItalicRegular fontSize={15} /></button>
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.underline")} title={t("message-composer.underline")}><TextUnderlineRegular fontSize={15} /></button>
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.strike")} title={t("message-composer.strike")}><TextStrikethroughRegular fontSize={15} /></button>
        <span className="mx-1 h-5 w-px bg-line" aria-hidden="true" />
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.bulleted")} title={t("message-composer.bulleted")}><TextBulletListRegular fontSize={16} /></button>
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.numbered")} title={t("message-composer.numbered")}><TextNumberListLtrRegular fontSize={16} /></button>
        <span className="mx-1 h-5 w-px bg-line" aria-hidden="true" />
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.highlight")} title={t("message-composer.highlight")}><HighlightRegular fontSize={15} /></button>
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.textColor")} title={t("message-composer.textColor")}><TextFontRegular fontSize={15} /></button>
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.textSize")} title={t("message-composer.textSize")}><TextFontSizeRegular fontSize={16} /></button>
        <span className="mx-1 h-5 w-px bg-line" aria-hidden="true" />
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.quote")} title={t("message-composer.quote")}><TextQuoteRegular fontSize={15} /></button>
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.insertLink")} title={t("message-composer.insertLink")}><LinkRegular fontSize={15} /></button>
        <button className={formatToolButton} type="button" disabled aria-label={t("message-composer.moreFormatting")} title={t("message-composer.moreTools")}><AddRegular fontSize={16} /></button>
        <button className={`${formatToolButton} ml-auto`} type="button" aria-label={t("message-composer.clear")} title={t("message-composer.clear")} disabled={!enabled || attachmentPending} onClick={() => { setBlocks([{ kind: "text", text: "" }]); setFormattingOpen(false); setIssue(""); }}><DeleteRegular fontSize={15} /></button>
      </div>}

      {blocks.some((_, index) => index !== primaryTextIndex) && <div className="max-h-40 space-y-2 overflow-y-auto border-b border-line p-2">
        {blocks.map((block, index) => index === primaryTextIndex ? null : <div className="group flex min-w-0 items-start gap-2" key={`${block.kind}-${index}`}>
          {block.kind === "text" ? <textarea
            className="min-h-10 max-h-28 min-w-0 flex-1 resize-y bg-transparent px-2 py-2 text-sm leading-5 text-app-text outline-none placeholder:text-muted"
            value={block.text} onChange={(event) => updateBlock(index, { ...block, text: event.target.value })}
            disabled={!enabled} placeholder={t("message-composer.additionalText")}
            rows={Math.min(3, Math.max(1, block.text.split("\n").length))}
          /> : block.kind === "quote" ? <div className="min-w-0 flex-1 rounded-md border-l-2 border-brand-bright bg-surface-1 px-3 py-2 text-xs text-muted">
            <div className="truncate font-medium text-app-text">{block.senderName} · {block.time}</div>
            <div className="line-clamp-2 whitespace-pre-wrap">{block.preview}</div>
          </div> : block.kind === "code" ? <div className="min-w-0 flex-1 overflow-hidden rounded-md border border-line bg-surface-1">
            <div className="flex items-center justify-between border-b border-line px-2 py-1">
              <label className="flex items-center gap-2 text-xs text-muted"><CodeRegular fontSize={14} />
                <select className="rounded bg-surface-1 text-app-text outline-none" aria-label={t("message-composer.codeLanguage")} value={block.language} onChange={(event) => updateBlock(index, { ...block, language: event.target.value })}>
                  {LANGUAGES.map((language) => <option key={language} value={language}>{language}</option>)}
                </select>
              </label>
              <span className="text-[10px] text-muted">{t("message-composer.code")}</span>
            </div>
            <textarea className="min-h-28 w-full resize-y overflow-x-auto whitespace-pre bg-transparent p-3 font-mono text-xs leading-5 text-app-text outline-none placeholder:text-muted" spellCheck={false} value={block.code} onChange={(event) => updateBlock(index, { ...block, code: event.target.value })} disabled={!enabled} placeholder={t("message-composer.enterCode")} aria-label={t("message-composer.codeContent")} />
          </div> : block.kind === "image" ? <div className="flex min-w-0 flex-1 items-center gap-3 rounded-md border border-line bg-surface-1 p-2 text-xs text-muted"><img src={`data:${block.mimeType};base64,${block.base64}`} alt={`${t("message-composer.preview")}: ${block.name}`} className="h-auto max-h-16 w-auto max-w-24 rounded object-contain" /><span className="truncate">{block.name}</span><span className="ml-auto shrink-0">{formatFileSize(block.base64.length * 0.75, locale)}</span></div> : <div className="flex min-w-0 flex-1 items-center gap-3 rounded-md border border-line bg-surface-1 p-2 text-xs text-muted"><DocumentRegular fontSize={18} className="shrink-0" /><span className="truncate">{block.name}</span><span className="ml-auto shrink-0">{t("message-composer.file")}</span></div>}
          <button className="mt-1 inline-flex h-7 w-7 shrink-0 items-center justify-center rounded text-muted transition-colors hover:bg-surface-3 hover:text-app-text" type="button" aria-label={t("message-composer.removeBlock")} onClick={() => removeBlock(index)}><DeleteRegular fontSize={14} /></button>
        </div>)}
      </div>}

      <div className={`flex min-w-0 flex-col ${formattingOpen ? "flex-1" : "@min-[20rem]/composer:flex-row @min-[20rem]/composer:items-end"}`}>
        {primaryText?.kind === "text" && <textarea
          ref={primaryTextRef}
          data-message-composer-textarea="true"
          className={formattingOpen ? chatUiStyles.composer.expandedTextArea : chatUiStyles.composer.compactTextArea}
          value={primaryText.text} onChange={(event) => updatePrimaryText(event.target.value, event.currentTarget.selectionStart)}
          onKeyDown={handlePrimaryTextKeyDown}
          onPaste={handlePrimaryTextPaste}
          onKeyUp={(event) => setMentionQuery(findMentionQuery(event.currentTarget.value, event.currentTarget.selectionStart, chatId))}
          onClick={(event) => setMentionQuery(findMentionQuery(event.currentTarget.value, event.currentTarget.selectionStart, chatId))}
          aria-autocomplete="list"
          aria-expanded={Boolean(mentionQuery && mentionQuery.chatId === chatId && !hasFiles)}
          aria-controls={mentionQuery && mentionQuery.chatId === chatId && !hasFiles ? "chat-mention-options" : undefined}
          aria-activedescendant={mentionCandidates[activeMentionIndex] ? `chat-mention-option-${activeMentionIndex}` : undefined}
          disabled={!enabled} placeholder={placeholder} aria-label={t("message-composer.messageText")}
          rows={formattingOpen ? Math.min(6, Math.max(3, primaryText.text.split("\n").length)) : 1}
        />}

        <div className="relative flex min-h-9 shrink-0 items-center justify-end gap-0.5 px-1.5">
          <button className={actionButton} type="button" aria-label={t(formattingOpen ? "message-composer.hideFormatting" : "message-composer.showFormatting")} title={t(formattingOpen ? "message-composer.hideFormatting" : "message-composer.showFormatting")} aria-pressed={formattingOpen} disabled={!enabled} onClick={toggleFormatting}>
            <TextEditStyleRegular fontSize={17} aria-hidden="true" className={formattingOpen ? "text-brand-bright" : undefined} />
          </button>
          <button className={actionButton} type="button" aria-label={t("message-composer.emoji")} title={t("message-composer.emoji")} aria-expanded={emojiOpen} disabled={!enabled} onClick={() => { setEmojiOpen((open) => !open); setMoreOpen(false); }}><EmojiRegular fontSize={17} /></button>
          <button className={actionButton} type="button" aria-label={t("message-composer.addFile")} title={t("message-composer.addFile")} disabled={!enabled || attachmentPending} onClick={() => void addFiles()}><AttachRegular fontSize={17} /></button>
          <button className={actionButton} type="button" aria-label={t("message-composer.moreOptions")} title={t("message-composer.moreOptions")} aria-expanded={moreOpen} disabled={!enabled} onClick={() => { setMoreOpen((open) => !open); setEmojiOpen(false); }}><AddRegular fontSize={17} /></button>
          <span className="mx-0.5 h-5 w-px bg-line" aria-hidden="true" />
          <button className={chatUiStyles.composer.sendButton} type="submit" aria-label={t("message-composer.send")} title={t("message-composer.send")} disabled={!enabled || attachmentPending || submitLockRef.current || (!replyQuote && !blocks.some(isSendableBlock))}><SendRegular fontSize={17} /></button>

          {emojiOpen && <div className="absolute bottom-full right-2 z-20 mb-2 grid grid-cols-4 gap-1 rounded-lg border border-line bg-surface-1 p-2 shadow-lg @min-[24rem]/composer:grid-cols-8" aria-label={t("message-composer.chooseEmoji")}>{COMMON_EMOJI.map((emoji) => <button className="inline-flex size-8 cursor-pointer items-center justify-center rounded hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright" type="button" key={emoji} aria-label={t("message-composer.insertEmoji", { emoji })} onClick={() => insertEmoji(emoji)}>{emoji}</button>)}</div>}
          {moreOpen && <div className="absolute bottom-full right-2 z-20 mb-2 flex min-w-44 flex-col rounded-lg border border-line bg-surface-1 p-1 shadow-lg" role="menu" aria-label={t("message-composer.moreMessageOptions")}>
            <button className="inline-flex h-9 items-center gap-2 rounded-md px-2 text-left text-xs text-app-text hover:bg-surface-3" role="menuitem" type="button" disabled={!enabled} onClick={addCodeBlock}><CodeRegular fontSize={15} /> {t("message-composer.addCode")}</button>
            <button className="inline-flex h-9 items-center gap-2 rounded-md px-2 text-left text-xs text-app-text hover:bg-surface-3" role="menuitem" type="button" disabled={!enabled} onClick={addTextBlock}><TextFontRegular fontSize={14} /> {t("message-composer.addText")}</button>
            <button className="inline-flex h-9 items-center gap-2 rounded-md px-2 text-left text-xs text-app-text hover:bg-surface-3" role="menuitem" type="button" disabled={!enabled || attachmentPending} onClick={() => imageInput.current?.click()}><ImageAddRegular fontSize={15} /> {t("message-composer.images")}</button>
            <button className="inline-flex h-9 items-center gap-2 rounded-md px-2 text-left text-xs text-app-text hover:bg-surface-3" role="menuitem" type="button" disabled={!enabled || attachmentPending} onClick={() => void addFiles()}><AttachRegular fontSize={15} /> {t("message-composer.addFile")}</button>
            <button className="inline-flex h-9 items-center gap-2 rounded-md px-2 text-left text-xs text-app-text hover:bg-surface-3" role="menuitem" type="button" aria-pressed={isImportant} disabled={!enabled || priorityPolicy === "loading" || priorityPolicy === "denied"} onClick={() => setIsImportant((value) => !value)}><FlagRegular fontSize={15} /> {isImportant ? t("message-composer.removeImportance") : t("message-composer.markImportant")}</button>
          </div>}
        </div>
      </div>
      {mentionQuery && mentionQuery.chatId === chatId && !hasFiles && <div className="absolute bottom-full left-2 z-30 mb-2 w-[min(20rem,calc(100vw-2rem))] overflow-hidden rounded-lg border border-line bg-surface-1 p-1 shadow-lg" role="listbox" id="chat-mention-options" aria-label={t("message-composer.mentionParticipants")}>
        {loadingMentionRoster ? <p className="flex items-center gap-2 px-3 py-2 text-xs text-muted" role="status"><SpinnerIosRegular fontSize={14} className="animate-spin" />{t("message-composer.loadingParticipants")}</p>
          : mentionRosterIssue ? <p className="px-3 py-2 text-xs text-warning" role="status">{mentionRosterIssue}</p>
            : mentionCandidates.length ? mentionCandidates.map((candidate, index) => <button
              key={candidate.userId}
              id={`chat-mention-option-${index}`}
              type="button"
              role="option"
              aria-selected={index === activeMentionIndex}
              className={`flex min-h-9 w-full items-center gap-2 rounded-md px-2.5 text-left text-xs text-app-text ${index === activeMentionIndex ? "bg-surface-3" : "hover:bg-surface-2"}`}
              onMouseDown={(event) => event.preventDefault()}
              onMouseMove={() => setActiveMentionIndex(index)}
              onClick={() => chooseMention(candidate)}
            ><MentionRegular fontSize={14} className="shrink-0 text-brand-bright" /><span className="truncate">{candidate.displayName}</span></button>)
              : <p className="px-3 py-2 text-xs text-muted" role="status">{t("message-composer.noMatchingParticipants")}</p>}
      </div>}
      {issue && <p className="px-3 pb-2 text-xs text-warning" role="alert">{issue}</p>}
      <input ref={imageInput} className="hidden" type="file" accept={composerImageAccept} multiple onChange={(event) => {
        const files = Array.from(event.currentTarget.files ?? []);
        event.currentTarget.value = "";
        void addImages(files);
      }} />
    </form>
  );
}
