import { useLocale } from "../../i18n/LocaleProvider";
import { formatMessage } from "../../i18n/format";
import { Fragment, useEffect, useRef, useState, type ReactNode, type SyntheticEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  CheckmarkRegular,
  CopyRegular,
  DocumentRegular,
  OpenRegular,
  PauseRegular,
  PlayFilled,
} from "@fluentui/react-icons";
import { messageMediaUrl, recordMessageImageLoad, subscribeToMessageMedia } from "../../lib/message-media";
import { MessageImageViewer, type MessageImageOrigin, type MessageImageViewerItem } from "./MessageImageViewer";
import { chatUiStyles } from "./chat-ui-styles";
import { isTeamsStickerSource, messageImagePreviewSize } from "./message-media-layout";
import { normalizeMessageTextSpacing, trimMessageBoundaryBlankLines } from "./message-text-spacing";
import { useUserProfileHoverTarget } from "./UserProfileHoverCard";
import type { AppLocale } from "../../i18n/locale";

type ImageBlock = {
  kind: "image";
  source: { kind: "hosted"; id: string } | { kind: "teams" | "public"; url: string } | { kind: "unavailable" };
  alt: string;
  width: number | null;
  height: number | null;
};
type EmojiBlock = ImageBlock & { inlineEmoji: true };
type AttachmentImageBlock = ImageBlock & { inlineEmoji?: false };

export type MessageBlock =
  | { kind: "text"; text: string }
  | { kind: "link"; text: string; url: string }
  | { kind: "mention"; text: string; userId?: string | null }
  | { kind: "list"; ordered: boolean; start: number | null; reversed: boolean; items: { value: number | null; blocks: MessageBlock[] }[] }
  | { kind: "quote"; messageId: string; senderName: string | null; time: string | null; preview: string; media?: MessageBlock[] }
  | { kind: "code"; language: string; code: string }
  | EmojiBlock
  | AttachmentImageBlock;
export type MessageContent = { blocks: MessageBlock[]; attachments: unknown[]; mentions: unknown[]; meetingEvent?: { kind: string; detail?: Record<string, unknown> } | null };

export function MessageContentView({
  chatId,
  messageId,
  content,
  fallback,
  isMine = false,
  onOpenMentionProfile,
}: {
  chatId: string;
  messageId: string;
  content: MessageContent | null | undefined;
  fallback: string;
  isMine?: boolean;
  onOpenMentionProfile?: (userId: string, displayName: string) => void;
}) {
  const { locale, t, formatDate } = useLocale();
  const sourceBlocks = content?.blocks?.length ? content.blocks : [{ kind: "text" as const, text: fallback }];
  const normalizedBlocks = normalizeMessageBlocks(
    restorePlainTextParagraphSpacing(sourceBlocks, fallback),
    content?.attachments ?? [],
    formatDate,
  );
  const blocks = hydrateCachedMentionIds(normalizedBlocks, content?.mentions ?? []);
  const files = (content?.attachments ?? []).map((attachment) => readSharedFile(attachment, locale)).filter((file): file is SharedFile => file !== null);
  const visibleBlocks = blocks.filter((block) => block.kind !== "text" || block.text.trim().length > 0);
  const imageCount = visibleBlocks.filter((block) => block.kind === "image" && !block.inlineEmoji).length;
  const mediaOnly = imageCount > 0 && imageCount === visibleBlocks.length && files.length === 0;
  return <div className={mediaOnly ? "w-fit max-w-full" : "flex min-w-0 flex-col"}>
    {renderMessageBlocks(mediaOnly ? visibleBlocks : blocks, { chatId, messageId, isMine, locale, t, alignRightMedia: mediaOnly && isMine, onOpenMentionProfile })}
    {files.map((file, index) => <SharedFileCard file={file} key={`${file.name}-${index}`} />)}
  </div>;
}

/** Older cached rich-text blocks encoded every HTML paragraph as two newlines,
 * while the provider's plain-text body keeps normal paragraphs one newline
 * apart and reserves repeated newlines for actual empty paragraphs. Use that
 * body only when it is the same text with different newline runs. */
function restorePlainTextParagraphSpacing(blocks: MessageBlock[], fallback: string): MessageBlock[] {
  if (blocks.length !== 1 || blocks[0]?.kind !== "text") return blocks;
  const block = blocks[0];
  const sameTextIgnoringNewlineRuns = (value: string) => value.replace(/\n+/g, "\n");
  if (sameTextIgnoringNewlineRuns(block.text) !== sameTextIgnoringNewlineRuns(fallback)) return blocks;
  return [{ ...block, text: normalizeMessageTextSpacing(fallback) }];
}

type MentionIdentity = { id: string | null; text: string; order: number; native: boolean };

function mentionRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" ? value as Record<string, unknown> : null;
}

function mentionUserId(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const id = value.replace(/^8:orgid:/i, "").toLowerCase();
  return /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(id) && id !== "00000000-0000-0000-0000-000000000000" ? id : null;
}

function hydrateCachedMentionIds(blocks: MessageBlock[], rawMentions: unknown[]): MessageBlock[] {
  const mentions = rawMentions.flatMap((value, order): MentionIdentity[] => {
    const mention = mentionRecord(value);
    if (!mention) return [];
    const native = mention.itemid != null && !("mentioned" in mention);
    const user = mentionRecord(mentionRecord(mention.mentioned)?.user);
    const mri = mention.mri;
    const id = native
      ? (mention.mentionType === undefined || mention.mentionType === "person")
        && typeof mri === "string" && /^8:orgid:/i.test(mri) ? mentionUserId(mri) : null
      : mentionUserId(user?.id);
    const label = native ? mention.displayName : mention.mentionText;
    const text = typeof label === "string" ? label.replace(/^@/, "").trim() : "";
    if (!text) return [];
    const markerId = mention.id ?? mention.itemid;
    const parsedOrder = typeof markerId === "number" ? markerId : typeof markerId === "string" && /^\d+$/.test(markerId) ? Number(markerId) : order;
    return [{ id, text, order: parsedOrder, native }];
  }).sort((left, right) => left.order - right.order);

  if (!mentions.length) return blocks;
  const claimed = new Set<number>();
  const explicitIdentities = new Map<MessageBlock, MentionIdentity>();
  const claimMarkupMentions = (items: MessageBlock[]) => items.forEach((block) => {
    if (block.kind === "mention") {
      const candidates = mentions.flatMap((identity, index) => {
        if (claimed.has(index)) return [];
        const exact = sameMentionText(block.text, identity.text);
        // Cached ChatSvc blocks lost the itemid. Teams can display only the
        // first part of a name while keeping its full displayName in the sidecar.
        const label = block.text.replace(/^@/, "").trim();
        const shortened = label && identity.native && sameMentionText(label, identity.text.slice(0, label.length))
          && /^\s/u.test(identity.text.slice(label.length));
        return exact || shortened ? [{ identity, index }] : [];
      });
      const knownId = mentionUserId(block.userId);
      const match = knownId ? candidates.find(({ identity }) => identity.id === knownId) : candidates[0];
      if (match && (knownId || candidates.every(({ identity }) => identity.id === match.identity.id))) {
        claimed.add(match.index);
        explicitIdentities.set(block, match.identity);
      } else {
        // A sidecar that might belong to this marker must not bind to ordinary text.
        candidates.forEach(({ index }) => claimed.add(index));
      }
    }
    if (block.kind === "list") block.items.forEach((item) => claimMarkupMentions(item.blocks));
  });
  claimMarkupMentions(blocks);

  const hydrate = (items: MessageBlock[]): MessageBlock[] => items.flatMap((block) => {
    if (block.kind === "mention") {
      const identity = explicitIdentities.get(block);
      return identity?.id && !mentionUserId(block.userId) ? [{ ...block, userId: identity.id }] : [block];
    }
    if (block.kind === "list") return [{ ...block, items: block.items.map((item) => ({ ...item, blocks: hydrate(item.blocks) })) }];
    if (block.kind !== "text") return [block];
    return splitMetadataMentions(block.text, mentions, claimed);
  });
  return hydrate(blocks);
}

function sameMentionText(left: string, right: string) {
  return left.replace(/^@/, "").trim().localeCompare(right.replace(/^@/, "").trim(), undefined, { sensitivity: "accent" }) === 0;
}

/** Convert only provider-declared mentionText values; never infer identity from a name alone. */
function splitMetadataMentions(text: string, mentions: MentionIdentity[], claimed: Set<number>): MessageBlock[] {
  const result: MessageBlock[] = [];
  let cursor = 0;
  while (cursor < text.length) {
    let match: { index: number; identityIndex: number; identity: MentionIdentity } | null = null;
    for (let identityIndex = 0; identityIndex < mentions.length; identityIndex += 1) {
      if (claimed.has(identityIndex)) continue;
      const identity = mentions[identityIndex]!;
      if (identity.native || !identity.id || isEveryoneMention(identity.text)) continue;
      const index = text.indexOf(identity.text, cursor);
      if (index < 0 || !isMentionBoundary(text, index, identity.text.length)) continue;
      if (!match || index < match.index || (index === match.index && identity.order < match.identity.order)) {
        match = { index, identityIndex, identity };
      }
    }
    if (!match) break;
    if (match.index > cursor) result.push({ kind: "text", text: text.slice(cursor, match.index) });
    result.push({ kind: "mention", text: match.identity.text, userId: match.identity.id });
    claimed.add(match.identityIndex);
    cursor = match.index + match.identity.text.length;
  }
  if (cursor < text.length) result.push({ kind: "text", text: text.slice(cursor) });
  return result.length ? result : [{ kind: "text", text }];
}

function isMentionBoundary(text: string, index: number, length: number) {
  const before = index > 0 ? Array.from(text.slice(0, index)).pop() : undefined;
  const after = Array.from(text.slice(index + length))[0];
  const isWord = (character: string | undefined) => Boolean(character && /[\p{L}\p{N}_]/u.test(character));
  return !isWord(before) && !isWord(after);
}

function isEveryoneMention(text: string) {
  return /^@?everyone$/i.test(text.trim()) || /^@todos$/i.test(text.trim());
}

type InlineBlock = Extract<MessageBlock, { kind: "text" | "link" | "mention" }> | EmojiBlock;

function isInlineBlock(block: MessageBlock): block is InlineBlock {
  return block.kind === "text" || block.kind === "link" || block.kind === "mention"
    || (block.kind === "image" && block.inlineEmoji === true);
}

function renderMessageBlocks(blocks: MessageBlock[], context: { chatId: string; messageId: string; isMine: boolean; locale: AppLocale; t: (id: import("../../i18n/messages").MessageId) => string; alignRightMedia?: boolean; onOpenMentionProfile?: (userId: string, displayName: string) => void }) {
  const { chatId, messageId, isMine, onOpenMentionProfile } = context;
  const rendered: ReactNode[] = [];
  for (let index = 0; index < blocks.length;) {
    const block = blocks[index]!;
    const followsQuote = blocks[index - 1]?.kind === "quote";
    if (isInlineBlock(block)) {
      const start = index;
      const inline: InlineBlock[] = [block];
      index += 1;
      for (let next = blocks[index]; next && isInlineBlock(next); next = blocks[index]) {
        inline.push(next);
        index += 1;
      }
      rendered.push(<div className={`${chatUiStyles.messageTypography.content}${followsQuote ? " mt-2" : ""}`} key={start}>
        {inline.map((part, partIndex) => {
          if (part.kind === "image") return <InlineEmoji key={partIndex} chatId={chatId} messageId={messageId} block={part} />;
          if (part.kind === "link") return <MessageLink key={partIndex} text={part.text} url={part.url} isMine={isMine} />;
          if (part.kind === "mention") {
            const mentionClass = "inline p-0 align-baseline text-left text-chat-mention";
            const userId = isEveryoneMention(part.text) ? null : mentionUserId(part.userId);
            return userId && onOpenMentionProfile
              ? <MentionProfileLink key={partIndex} userId={userId} text={part.text} className={mentionClass} onOpen={onOpenMentionProfile} />
              : <span key={partIndex} className={mentionClass}>{part.text}</span>;
          }
          return <LinkifiedText key={partIndex} text={part.text} isMine={isMine} />;
        })}
      </div>);
      continue;
    }
    if (block.kind === "image") {
      const images: AttachmentImageBlock[] = [block];
      let next = index + 1;
      while (next < blocks.length) {
        const candidate = blocks[next]!;
        if (candidate.kind === "image" && !candidate.inlineEmoji) {
          images.push(candidate);
          next += 1;
        } else if (candidate.kind === "text" && !candidate.text.trim()) {
          const following = blocks[next + 1];
          if (following?.kind !== "image" || following.inlineEmoji) break;
          next += 1;
        } else {
          break;
        }
      }
      rendered.push(images.length > 1
        ? <div key={index} className={`my-0.5 flex min-w-0 max-w-full flex-wrap items-start gap-1 ${context.alignRightMedia ? "justify-end" : ""}`} role="group" aria-label={context.t("message-content.messageImages")}>
          {images.map((image, imageIndex) => <MessageImage key={`${imageIndex}:${imageSourceKey(image.source)}`} chatId={chatId} messageId={messageId} block={image} gallery={images} galleryIndex={imageIndex} layout="gallery" />)}
        </div>
        : <MessageImage key={`${index}:${imageSourceKey(block.source)}`} chatId={chatId} messageId={messageId} block={block} gallery={images} galleryIndex={0} layout="single" />);
      index = next;
      continue;
    }
    if (block.kind === "list") {
      const items = block.items.map((item, itemIndex) => <li key={itemIndex} value={item.value ?? undefined}>
        {renderMessageBlocks(item.blocks, context)}
      </li>);
      rendered.push(block.ordered
        ? <ol key={index} className="my-1 list-outside list-decimal pl-6" start={block.start ?? undefined} reversed={block.reversed}>{items}</ol>
        : <ul key={index} className="my-1 list-outside list-disc pl-5">{items}</ul>);
    } else if (block.kind === "quote") {
      rendered.push(<QuotedMessage key={index} senderName={block.senderName} time={block.time} preview={block.preview}>{block.media && renderMessageBlocks(block.media, context)}</QuotedMessage>);
    } else if (block.kind === "code") {
      rendered.push(<CodeBlock code={block.code} language={block.language} key={index} />);
    }
    index += 1;
  }
  return rendered;
}

function MentionProfileLink({ userId, text, className, onOpen }: {
  userId: string;
  text: string;
  className: string;
  onOpen: (userId: string, displayName: string) => void;
}) {
  const { t } = useLocale();
  const displayName = text.replace(/^@/, "");
  const hoverProps = useUserProfileHoverTarget({ id: userId, displayName });
  return <button {...hoverProps} type="button" className={`${className} cursor-pointer underline-offset-2 hover:underline focus-visible:rounded-sm focus-visible:outline-2 focus-visible:outline-brand-bright`} aria-haspopup="dialog" aria-label={t("message-content.mentionProfile", { name: displayName })} onClick={() => onOpen(userId, displayName)}>{text}</button>;
}

function MessageLink({ text, url, isMine }: { text: string; url: string; isMine: boolean }) {
  const { t } = useLocale();
  const [issue, setIssue] = useState("");

  const safeUrl = safeMessageUrl(url);
  const open = async () => {
    if (!safeUrl) return;
    setIssue("");
    try { await invoke("open_external_url", { url: safeUrl }); }
    catch { setIssue(t("message-content.openLinkFailed")); }
  };
  if (!safeUrl) return <span>{text}</span>;
  return <><a
    href={safeUrl}
    target="_blank"
    rel="noopener noreferrer"
    className={`underline underline-offset-2 [overflow-wrap:anywhere] focus-visible:rounded-sm focus-visible:outline-2 focus-visible:outline-brand-bright ${isMine ? "text-message-outgoing-link decoration-2 hover:text-message-outgoing-link" : "text-link hover:text-link"}`}
    onClick={(event) => { event.preventDefault(); void open(); }}
  >{renderLinkText(text)}</a>{issue && <span className="ml-2 text-[10px] text-danger" role="status">{issue}</span>}</>;
}

function LinkifiedText({ text, isMine }: { text: string; isMine: boolean }) {
  const segments = normalizeMessageTextSpacing(text).split(/(\n+)/);
  return <>{segments.map((segment, segmentIndex) => {
    if (segment.startsWith("\n")) {
      return segment.length === 1
        ? <br key={segmentIndex} />
        : <Fragment key={segmentIndex}>{Array.from({ length: segment.length - 1 }, (_, gapIndex) =>
          <span key={`${segmentIndex}-${gapIndex}`} className="block h-1" aria-hidden="true" />,
        )}</Fragment>;
    }
    const parts = splitMessageLinks(segment);
    return <span key={segmentIndex}>{parts.map((part, index) => part.url
      ? <MessageLink key={index} text={part.text} url={part.url} isMine={isMine} />
      : <span key={index}>{part.text}</span>)}</span>;
  })}</>;
}

function renderLinkText(text: string) {
  if (!/^(?:https?:\/\/|www\.)/i.test(text)) return text;
  const parts = text.split(/([/?&#=]+)/);
  return parts.flatMap((part, index) =>
    index % 2 === 1 && parts[index + 1] ? [part, <wbr key={index} />] : [part],
  );
}

function splitMessageLinks(text: string): Array<{ text: string; url?: string }> {
  const parts: Array<{ text: string; url?: string }> = [];
  const matcher = /(?:https?:\/\/|www\.)[^\s<>"']+/gi;
  let cursor = 0;
  for (const match of text.matchAll(matcher)) {
    const start = match.index ?? 0;
    const raw = match[0];
    let candidate = raw;
    while (/[.,!?;:]$/.test(candidate)) candidate = candidate.slice(0, -1);
    const url = safeMessageUrl(candidate);
    if (!url) continue;
    if (start > cursor) parts.push({ text: text.slice(cursor, start) });
    parts.push({ text: candidate, url });
    if (candidate.length < raw.length) parts.push({ text: raw.slice(candidate.length) });
    cursor = start + raw.length;
  }
  if (cursor < text.length) parts.push({ text: text.slice(cursor) });
  return parts.length ? parts : [{ text }];
}

function safeMessageUrl(value: string): string | null {
  if (!value) return null;
  const candidate = /^www\./i.test(value) ? `https://${value}` : value;
  try {
    const parsed = new URL(candidate);
    if (!(["http:", "https:"].includes(parsed.protocol)) || !parsed.hostname || parsed.username || parsed.password) return null;
    return parsed.toString();
  } catch {
    return null;
  }
}

export type SharedFile = { name: string; url: string };

export function readSharedFile(value: unknown, locale: AppLocale = "pt-BR"): SharedFile | null {
  if (!value || typeof value !== "object") return null;
  const attachment = value as Record<string, unknown>;
  if (String(attachment.contentType ?? attachment.contenttype ?? "").toLowerCase() !== "reference") return null;
  const name = typeof attachment.name === "string" && attachment.name.trim() ? attachment.name.trim() : formatMessage(locale, "message-content.sharedFile");
  const url = typeof attachment.webUrl === "string" ? attachment.webUrl : typeof attachment.contentUrl === "string" ? attachment.contentUrl : "";
  return { name, url };
}

function SharedFileCard({ file }: { file: SharedFile }) {
  const { t } = useLocale();

  const [issue, setIssue] = useState("");
  const openFile = async () => {
    if (!file.url) return;
    setIssue("");
    try { await invoke("open_channel_file", { webUrl: file.url }); }
    catch { setIssue(t("message-content.openFileFailed")); }
  };
  return <div className="flex max-w-full items-center gap-2 rounded-md border border-line bg-surface-1 px-2.5 py-2">
    <DocumentRegular fontSize={24} className="size-4 shrink-0 text-muted" />
    <span className="min-w-0 flex-1 truncate text-xs text-app-text" title={file.name}>{file.name}</span>
    {file.url && <button type="button" className="inline-flex size-7 shrink-0 items-center justify-center rounded text-muted transition-colors hover:bg-surface-3 hover:text-app-text" aria-label={`${t("message-content.openFile")}: ${file.name}`} title={t("message-content.openFile")} onClick={() => void openFile()}><OpenRegular fontSize={14} /></button>}
    {issue && <span className="text-[10px] text-danger" role="status">{issue}</span>}
  </div>;
}

function normalizeMessageBlocks(blocks: MessageBlock[], attachments: unknown[], formatDate: ReturnType<typeof useLocale>["formatDate"]) {
  const quotes = attachments.map(readQuotedAttachment).filter((quote): quote is QuotedAttachment => quote !== null);
  const normalized = blocks.map((block) => block.kind === "quote"
    ? (() => {
      const attachment = quotes.find((quote) => quote.messageId === block.messageId) ?? (quotes.length === 1 ? quotes[0] : undefined);
      return {
        ...block,
        senderName: block.senderName ?? attachment?.senderName ?? null,
        time: quoteTime(block.time, block.messageId, formatDate),
        preview: block.preview || attachment?.preview || "",
      };
    })()
    : block);
  for (let index = 0; index < normalized.length; index += 1) {
    if (normalized[index]?.kind === "quote" && normalized[index - 1]?.kind === "text") {
      const previous = normalized[index - 1];
      if (previous?.kind === "text") normalized[index - 1] = { ...previous, text: trimMessageBoundaryBlankLines(previous.text, "end") };
    }
    if (normalized[index]?.kind === "text" && normalized[index - 1]?.kind === "quote") {
      const current = normalized[index];
      if (current?.kind === "text") normalized[index] = { ...current, text: trimMessageBoundaryBlankLines(current.text, "start") };
    }
  }

  // Some locally cached and optimistic messages store adjacent text as separate
  // blocks. Join those boundaries with one line break while preserving authored
  // newlines already present inside either block.
  const compact: MessageBlock[] = [];
  for (const block of normalized) {
    if (block.kind === "text" && block.text.length === 0) continue;
    const previous = compact[compact.length - 1];
    if (block.kind === "text" && previous?.kind === "text") {
      const boundary = previous.text.endsWith("\n") || block.text.startsWith("\n") ? "" : "\n";
      compact[compact.length - 1] = { ...previous, text: `${previous.text}${boundary}${block.text}` };
    } else {
      compact.push(block);
    }
  }
  return compact;
}

type QuotedAttachment = { messageId: string; senderName: string | null; preview: string };

function readQuotedAttachment(value: unknown): QuotedAttachment | null {
  if (!value || typeof value !== "object") return null;
  const attachment = value as Record<string, unknown>;
  if (String(attachment.contentType ?? attachment.contenttype ?? "").toLowerCase() !== "messagereference") return null;
  let content = attachment.content;
  if (typeof content === "string") {
    try { content = JSON.parse(content) as unknown; } catch { return null; }
  }
  if (!content || typeof content !== "object") return null;
  const message = content as Record<string, unknown>;
  const messageId = typeof message.messageId === "string" ? message.messageId : "";
  if (!messageId) return null;
  const sender = message.messageSender && typeof message.messageSender === "object"
    ? (message.messageSender as Record<string, unknown>).user
    : null;
  const senderName = sender && typeof sender === "object"
    ? (sender as Record<string, unknown>).displayName
    : null;
  return {
    messageId,
    senderName: typeof senderName === "string" && senderName.trim() ? senderName.trim() : null,
    preview: typeof message.messagePreview === "string" ? message.messagePreview : "",
  };
}

function quoteTime(time: string | null, messageId: string, formatDate: ReturnType<typeof useLocale>["formatDate"]) {
  if (time && !/^\d{4}-\d{2}-\d{2}T/.test(time)) return time;
  const timestamp = time ?? Number(messageId);
  return formatDate(timestamp, {
    day: "2-digit", month: "2-digit", year: "numeric", hour: "2-digit", minute: "2-digit",
  }) || time;
}

function QuotedMessage({ senderName, time, preview, children }: { senderName: string | null; time: string | null; preview: string; children?: ReactNode }) {
  return <blockquote className="my-0 min-w-0 rounded-md border-l-4 border-message-quote-accent bg-message-quote-background px-3 py-1.5">
    <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 text-chat-meta text-muted">
      {senderName && <span className="truncate">{senderName}</span>}
      {time && <time className="shrink-0">{time}</time>}
    </div>
    {preview && <p className="mt-0.5 whitespace-pre-wrap break-words text-chat-body text-app-text">{preview}</p>}
    {children}
  </blockquote>;
}

function CodeBlock({ code, language }: { code: string; language: string }) {
  const { t } = useLocale();

  const [html, setHtml] = useState("");
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    let active = true;
    void import("../../lib/code-highlight").then(({ highlightCode }) => {
      if (active) setHtml(highlightCode(code, language));
    });
    return () => { active = false; };
  }, [code, language]);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(code);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch { setCopied(false); }
  };
  return <div className="my-1 min-w-0 overflow-hidden rounded-lg border border-line bg-app-bg">
    <div className="flex items-center justify-between border-b border-line px-3 py-1.5 text-chat-meta text-muted"><span>{language}</span><button type="button" className="inline-flex items-center gap-1 rounded px-2 py-1 transition-colors hover:bg-surface-3 hover:text-app-text" onClick={() => void copy()} aria-label={t("message-content.copyCode")}>{copied ? <CheckmarkRegular fontSize={13} /> : <CopyRegular fontSize={13} />}{copied ? t("message-content.copied") : t("message-content.copy")}</button></div>
    <pre className="max-w-full overflow-x-auto p-3 text-xs leading-5"><code className="font-mono" dangerouslySetInnerHTML={{ __html: html || escapeHtml(code) }} /></pre>
  </div>;
}

function escapeHtml(value: string) { return value.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/\"/g, "&quot;").replace(/'/g, "&#x27;"); }

function InlineEmoji({ chatId, messageId, block }: { chatId: string; messageId: string; block: EmojiBlock }) {
  const { t } = useLocale();
  const localUrl = messageMediaUrl(chatId, messageId, block.source);
  const [attempt, setAttempt] = useState(0);
  const [failedUrl, setFailedUrl] = useState("");
  const loadedUrl = useRef("");
  const source = attempt && localUrl ? `${localUrl}?retry=${attempt}` : localUrl;
  const name = block.alt.trim().replace(/^:+|:+$/g, "");
  const label = name ? `:${name}:` : t("chat-preview.customEmoji");

  useEffect(() => {
    if (!localUrl) return;
    return subscribeToMessageMedia(chatId, messageId, () => {
      if (loadedUrl.current !== localUrl) setAttempt((value) => value + 1);
    });
  }, [chatId, messageId, localUrl]);

  return source && source !== failedUrl
    ? <img src={source} alt={label} title={label} width={18} height={18}
      className="inline-block size-[18px] align-text-bottom object-contain"
      onLoad={() => { loadedUrl.current = localUrl; }}
      onError={() => { loadedUrl.current = ""; setFailedUrl(source); }} />
    : <span title={label}>{label}</span>;
}

type DecodedImage = {
  url: string;
  width: number;
  height: number;
  isGif?: boolean;
  pendingGifCheck?: Promise<boolean | undefined>;
};

// Reuse geometry and MIME when a virtual row remounts. Entries follow the block lifetime.
const decodedImages = new WeakMap<AttachmentImageBlock, DecodedImage>();

function MessageImage({ chatId, messageId, block, gallery, galleryIndex, layout }: {
  chatId: string;
  messageId: string;
  block: AttachmentImageBlock;
  gallery: AttachmentImageBlock[];
  galleryIndex: number;
  layout: "single" | "gallery";
}) {
  const { t } = useLocale();
  const localUrl = messageMediaUrl(chatId, messageId, block.source);
  const imageRef = useRef<HTMLImageElement>(null);
  const imageButtonRef = useRef<HTMLButtonElement>(null);
  const loaded = useRef(false);
  const mountedAt = useRef(performance.now());
  const [decoded, setDecoded] = useState(() => decodedImages.get(block));
  const [pausedFrame, setPausedFrame] = useState<HTMLCanvasElement | null>(null);
  const [pauseIssue, setPauseIssue] = useState(false);
  const [loadState, setLoadState] = useState<{ source: string; status: "ready" | "failed" }>();
  const [viewer, setViewer] = useState<{ items: MessageImageViewerItem[]; index: number; origin: MessageImageOrigin } | null>(null);
  const [attempt, setAttempt] = useState(0);
  const source = localUrl && (attempt ? `${localUrl}?retry=${attempt}` : localUrl);
  const intrinsicSize = decoded?.url === localUrl ? decoded : undefined;
  const isGifUrlHint = (block.source.kind === "public" || block.source.kind === "teams") && isGifUrl(block.source.url);
  const isGif = intrinsicSize?.isGif ?? isGifUrlHint;
  const previewLayout = isTeamsStickerSource(block.source) ? "sticker" : layout;
  const preview = messageImagePreviewSize(previewLayout, intrinsicSize ?? block);
  const status = loadState?.source === source ? loadState.status : "loading";

  useEffect(() => {
    if (!localUrl) return;
    return subscribeToMessageMedia(chatId, messageId, () => {
      if (!loaded.current) setAttempt((current) => current + 1);
    });
  }, [chatId, messageId, localUrl]);

  const openViewer = () => {
    const button = imageButtonRef.current;
    if (status !== "ready" || !button) return;
    const rect = button.getBoundingClientRect();
    const items = gallery.flatMap((item, position) => {
      const itemUrl = messageMediaUrl(chatId, messageId, item.source);
      if (!itemUrl) return [];
      const cached = decodedImages.get(item);
      const dimensions = cached?.url === itemUrl ? cached : item;
      return [{
        id: `${position}:${imageSourceKey(item.source)}`,
        src: position === galleryIndex ? source : itemUrl,
        alt: item.alt || t("message-content.messageImageAlt"),
        width: dimensions.width,
        height: dimensions.height,
        position,
      }];
    });
    const indexInViewer = items.findIndex((item) => item.position === galleryIndex);
    if (indexInViewer < 0) return;
    setViewer({
      items,
      index: indexInViewer,
      origin: {
        left: rect.left,
        top: rect.top,
        width: rect.width,
        height: rect.height,
        naturalWidth: intrinsicSize?.width || block.width || rect.width,
        naturalHeight: intrinsicSize?.height || block.height || rect.height,
      },
    });
  };

  const onImageLoad = (event: SyntheticEvent<HTMLImageElement>) => {
    const image = event.currentTarget;
    if (!loaded.current && attempt === 0) recordMessageImageLoad(performance.now() - mountedAt.current);
    loaded.current = true;
    setLoadState({ source, status: "ready" });
    if (!image.naturalWidth || !image.naturalHeight) return;

    const cached = decodedImages.get(block);
    const known = cached?.url === localUrl ? cached : undefined;
    const metadata: DecodedImage = {
      url: localUrl,
      width: image.naturalWidth,
      height: image.naturalHeight,
      isGif: known?.isGif ?? (isGifUrlHint || undefined),
      pendingGifCheck: known?.pendingGifCheck,
    };
    decodedImages.set(block, metadata);
    setDecoded(metadata);
    if (metadata.isGif !== undefined) return;

    // This local-only request reads MIME without retransferring the image bytes.
    metadata.pendingGifCheck ??= fetch(localUrl, { method: "HEAD" }).then((response) => {
      const mime = response.headers.get("content-type")?.split(";", 1)[0];
      return response.ok && mime ? mime === "image/gif" : undefined;
    }).catch(() => undefined);
    void metadata.pendingGifCheck.then((gif) => {
      if (decodedImages.get(block) !== metadata) return;
      const classified = { ...metadata, isGif: gif, pendingGifCheck: undefined };
      decodedImages.set(block, classified);
      if (imageRef.current === image) setDecoded(classified);
    });
  };

  const onImageError = () => {
    loaded.current = false;
    setLoadState({ source, status: "failed" });
    const cached = decodedImages.get(block);
    if (cached?.url === localUrl) {
      const dimensionsOnly = { url: cached.url, width: cached.width, height: cached.height };
      decodedImages.set(block, dimensionsOnly);
      setDecoded(dimensionsOnly);
    }
  };

  const toggleGifPlayback = () => {
    if (pausedFrame) {
      setPausedFrame(null);
      setPauseIssue(false);
      return;
    }
    const image = imageRef.current;
    if (!image?.complete || !image.naturalWidth || !image.naturalHeight) return;
    try {
      const displayWidth = Math.max(1, image.clientWidth);
      const displayHeight = Math.max(1, image.clientHeight);
      const scale = Math.min(window.devicePixelRatio || 1, 2, image.naturalWidth / displayWidth, image.naturalHeight / displayHeight);
      const frame = document.createElement("canvas");
      frame.width = Math.max(1, Math.round(displayWidth * scale));
      frame.height = Math.max(1, Math.round(displayHeight * scale));
      const context = frame.getContext("2d");
      if (!context) throw new Error("canvas_unavailable");
      context.drawImage(image, 0, 0, frame.width, frame.height);
      setPauseIssue(false);
      setPausedFrame(frame);
    } catch {
      setPauseIssue(true);
    }
  };

  const unavailable = <div className="flex flex-wrap items-center gap-1 p-1 text-xs text-muted">
    <span role="status">{source ? t("message-content.imageUnavailableDevice") : t("message-content.imageUnavailable")}</span>
    {source && <button type="button" className="cursor-pointer rounded px-1.5 py-1 font-medium text-brand-bright hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={() => setAttempt((current) => current + 1)}>{t("message-content.retry")}</button>}
  </div>;
  if (!source || (status === "failed" && (preview.width < 112 || preview.height < 60))) return unavailable;

  return <div
    className={`group/media relative min-w-0 max-w-full shrink-0 ${layout === "single" ? "my-0.5 self-start" : ""}`}
    style={{ width: preview.width, aspectRatio: `${preview.width} / ${preview.height}` }}
    aria-busy={status === "loading"}
  >
    {status === "failed" ? <div className="absolute inset-0 overflow-auto">{unavailable}</div> : <>
      <button ref={imageButtonRef} className="absolute inset-0 block size-full cursor-zoom-in rounded-md disabled:cursor-default focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright" type="button" onClick={openViewer} disabled={status !== "ready"} aria-label={t("message-content.enlargeImage")}>
        {pausedFrame ? <canvas className="block size-full rounded-md object-contain" width={pausedFrame.width} height={pausedFrame.height} ref={(canvas) => { canvas?.getContext("2d")?.drawImage(pausedFrame, 0, 0); }} aria-hidden="true" />
          : <img key={source} ref={imageRef} src={source} alt={block.alt || t(isGif ? "message-content.gif" : "message-content.messageImageAlt")} className="block size-full rounded-md object-contain" onLoad={onImageLoad} onError={onImageError} />}
      </button>
      {isGif && status === "ready" && <button className="absolute right-1 bottom-1 inline-flex size-7 cursor-pointer items-center justify-center rounded-full border border-line bg-chat-menu-background/90 text-app-text opacity-0 shadow-sm transition-opacity group-hover/media:opacity-100 group-focus-within/media:opacity-100 focus-visible:outline-2 focus-visible:outline-brand-bright [@media(hover:none)]:opacity-100" type="button" aria-label={pausedFrame ? t("message-content.resume") : t("message-content.pause")} aria-pressed={Boolean(pausedFrame)} title={pausedFrame ? t("message-content.resumeAnimation") : t("message-content.pauseAnimation")} onClick={toggleGifPlayback}>{pausedFrame ? <PlayFilled fontSize={14} /> : <PauseRegular fontSize={14} />}</button>}
      {pauseIssue && <span className="absolute bottom-1 left-1 rounded bg-chat-menu-background/90 px-1.5 py-1 text-[10px] text-app-text" role="status">{t("message-content.pauseGifUnavailable")}</span>}
    </>}
    {viewer && <MessageImageViewer items={viewer.items} initialIndex={viewer.index} origin={viewer.origin} onDismiss={() => {
      setViewer(null);
      window.requestAnimationFrame(() => imageButtonRef.current?.focus({ preventScroll: true }));
    }} />}
  </div>;
}

function imageSourceKey(source: AttachmentImageBlock["source"]) {
  if (source.kind === "hosted") return `hosted:${source.id}`;
  return source.kind === "unavailable" ? "unavailable" : `${source.kind}:${source.url}`;
}

function isGifUrl(value: string) {
  try {
    return new URL(value).pathname.toLowerCase().endsWith(".gif");
  } catch {
    return false;
  }
}

