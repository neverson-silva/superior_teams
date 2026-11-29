import type { MessageBlock } from "./MessageContentView";
import { formatMessage } from "../../i18n/format";
import type { MessageId } from "../../i18n/messages";

type PreviewMessage = {
  body: string;
  deliveryState: string;
  isMine: boolean;
  senderName: string;
  content: { blocks: MessageBlock[]; attachments: unknown[] };
};

type AttachmentCounts = { images: number; gifs: number; videos: number; files: number; cards: number };
type PreviewCopy = (id: MessageId, values?: Record<string, string | number>) => string;

/** Formats only the newest message's own content for a chat-list row. */
export function formatMessagePreview(message: PreviewMessage, includeSenderName = false) {
  const { body, attachmentOnly } = buildMessagePreview(message, formatMessage);
  if (!body || message.deliveryState === "system" || message.deliveryState === "deleted") return body;
  if (message.isMine) return `${formatMessage("chat-preview.you")}: ${body}`;
  const sender = message.senderName.trim();
  return (includeSenderName || attachmentOnly) && sender && sender.toLocaleLowerCase() !== "microsoft teams"
    ? `${sender.split(/\s+/)[0]}: ${body}`
    : body;
}

export function formatMessagePreviewContent(message: PreviewMessage, copy: PreviewCopy) {
  return buildMessagePreview(message, copy).body;
}

function buildMessagePreview(message: PreviewMessage, copy: PreviewCopy) {
  if (message.deliveryState === "deleted") return { body: copy("chat-preview.deleted"), attachmentOnly: false };
  const blocks = previewBlocks(message.content.blocks ?? []);
  const hasText = blocks.some((block) => block.kind === "mention" || block.kind === "image" && block.inlineEmoji
    || block.kind === "text" && block.text.trim() && !isUrlOnlyText(block.text)
    || block.kind === "link" && block.text.trim() && !isUrlOnlyText(block.text, block.url));
  const hasQuote = blocks.some((block) => block.kind === "quote");
  const blockImageCount = blocks.reduce((count, block) => count + Number(block.kind === "image" && !block.inlineEmoji), 0);
  const blockGifCount = blocks.reduce((count, block) => count + Number(block.kind === "image" && !block.inlineEmoji && isGifSource(block.source)), 0);
  const attachments = countPreviewAttachments(message.content.attachments ?? []);
  const totalGifs = Math.max(blockGifCount, attachments.gifs);
  const totalImages = Math.max(blockImageCount, attachments.images + attachments.gifs);
  const descriptions: string[] = [];
  let imageInserted = false;
  let hasSharedLink = false;
  for (const block of blocks) {
    if (block.kind === "text" && block.text.trim()) {
      const sharedLink = isUrlOnlyText(block.text);
      hasSharedLink ||= sharedLink;
      descriptions.push(sharedLink ? copy("chat-preview.sharedLink") : block.text.trim());
    }
    else if (block.kind === "mention") descriptions.push(block.text.trim());
    else if (block.kind === "link" && block.text.trim()) {
      const sharedLink = isUrlOnlyText(block.text, block.url);
      hasSharedLink ||= sharedLink;
      descriptions.push(sharedLink ? copy("chat-preview.sharedLink") : block.text.trim());
    }
    else if (block.kind === "code") descriptions.push(copy("chat-preview.codeBlock"));
    else if (block.kind === "image" && block.inlineEmoji) {
      const name = block.alt.trim().replace(/^:+|:+$/g, "");
      descriptions.push(name ? `:${name}:` : copy("chat-preview.customEmoji"));
    }
    else if (block.kind === "image" && !imageInserted) {
      descriptions.push(previewMediaLabel(totalImages, totalGifs, "image", copy));
      imageInserted = true;
    }
  }
  if (!imageInserted && totalImages > 0) descriptions.push(previewMediaLabel(totalImages, totalGifs, "image", copy));
  const attachmentDescriptions = [
    previewMediaLabel(attachments.videos, 0, "video", copy),
    previewMediaLabel(attachments.files, 0, "file", copy),
    previewMediaLabel(attachments.cards, 0, "card", copy),
  ].filter(Boolean);
  if (attachmentDescriptions.length) descriptions.push(attachmentDescriptions.join(" · "));
  const content = descriptions.join(" ");
  const rawBody = message.body.trim();
  const body = (content || (hasQuote ? copy("chat-preview.reply") : "") || (isUrlOnlyText(rawBody) ? copy("chat-preview.sharedLink") : rawBody))
    .split(/\s+/).filter(Boolean).join(" ");
  const attachmentOnly = !hasText && (blockImageCount > 0 || attachments.images + attachments.gifs + attachments.videos + attachments.files + attachments.cards > 0 || hasSharedLink || isUrlOnlyText(rawBody));
  return { body, attachmentOnly };
}

function previewBlocks(blocks: MessageBlock[]): Exclude<MessageBlock, { kind: "list" }>[] {
  if (!blocks.some((block) => block.kind === "list")) {
    return blocks as Exclude<MessageBlock, { kind: "list" }>[];
  }
  return blocks.flatMap((block) => block.kind === "list"
    ? block.items.flatMap((item) => previewBlocks(item.blocks))
    : [block]);
}

export function countPreviewAttachments(attachments: unknown[]): AttachmentCounts {
  const counts: AttachmentCounts = { images: 0, gifs: 0, videos: 0, files: 0, cards: 0 };
  for (const value of attachments) {
    if (!value || typeof value !== "object") continue;
    const attachment = value as Record<string, unknown>;
    const contentType = String(attachment.contentType ?? attachment.contenttype ?? "").trim().toLocaleLowerCase();
    if (contentType === "messagereference" || contentType === "forwardedmessagereference") continue;
    const name = typeof attachment.name === "string" ? attachment.name.trim().toLocaleLowerCase() : "";
    const extension = name.split(".").pop() ?? "";
    if (contentType.startsWith("application/vnd.microsoft.card.")) counts.cards += 1;
    else if (contentType.startsWith("video/") || ["mp4", "mov", "webm", "m4v", "avi"].includes(extension)) counts.videos += 1;
    else if (contentType === "image/gif" || extension === "gif") counts.gifs += 1;
    else if (contentType.startsWith("image/") || ["png", "jpg", "jpeg", "webp", "bmp"].includes(extension)) counts.images += 1;
    else if (contentType || name) counts.files += 1;
  }
  return counts;
}

function previewMediaLabel(count: number, gifs: number, kind: "image" | "video" | "file" | "card", copy: PreviewCopy) {
  if (count === 0) return "";
  if (kind === "image" && gifs === count) return copy(count === 1 ? "chat-preview.gifOne" : "chat-preview.gifs", { count });
  if (kind === "image") {
    const images = Math.max(0, count - gifs);
    const parts = [images > 0 ? copy(images === 1 ? "chat-preview.imageOne" : "chat-preview.images", { count: images }) : "", gifs > 0 ? copy(gifs === 1 ? "chat-preview.gifOne" : "chat-preview.gifs", { count: gifs }) : ""].filter(Boolean);
    return parts.join(" · ");
  }
  const labels = {
    video: ["chat-preview.videoOne", "chat-preview.videos"],
    file: ["chat-preview.fileOne", "chat-preview.files"],
    card: ["chat-preview.cardOne", "chat-preview.cards"],
  } as const;
  return copy(count === 1 ? labels[kind][0] : labels[kind][1], { count });
}

function isGifSource(source: unknown) {
  if (!source || typeof source !== "object") return false;
  const url = "url" in source && typeof source.url === "string" ? source.url : "";
  return /\.gif(?:$|[?#])/i.test(url);
}

function isUrlOnlyText(text: string, url?: string) {
  const value = text.trim();
  if (!value) return false;
  const candidate = url?.trim() || value;
  try {
    const parsed = new URL(candidate.startsWith("www.") ? `https://${candidate}` : candidate);
    if (!/^https?:$/.test(parsed.protocol) || !parsed.hostname) return false;
    const displayed = new URL(value.startsWith("www.") ? `https://${value}` : value);
    return displayed.hostname === parsed.hostname && displayed.pathname === parsed.pathname && displayed.search === parsed.search;
  } catch {
    return false;
  }
}
