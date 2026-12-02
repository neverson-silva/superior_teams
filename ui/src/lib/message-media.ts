import { convertFileSrc, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { MessageBlock } from "../features/chat/MessageContentView";

type Source = Extract<MessageBlock, { kind: "image" }>["source"];
type MessageTarget = { chatId: string; messageId: string };

const listeners = new Map<string, Set<() => void>>();
let readyEvents: Promise<() => void> | undefined;
const imageLoadSamples: number[] = [];

export function recordMessageImageLoad(elapsedMs: number) {
  imageLoadSamples.push(elapsedMs);
  if (imageLoadSamples.length > 128) imageLoadSamples.shift();
}

export function readMessageImageLoadStats() {
  const sorted = [...imageLoadSamples].sort((left, right) => left - right);
  const quantile = (fraction: number) => {
    const value = sorted[Math.ceil(sorted.length * fraction) - 1];
    return value === undefined ? null : Math.round(value * 10) / 10;
  };
  return { samples: sorted.length, p50MountToLoadMs: quantile(0.5), p95MountToLoadMs: quantile(0.95) };
}

export function messageMediaUrl(chatId: string, messageId: string, source: Source) {
  if (!isTauri() || source.kind === "unavailable") return "";
  const value = source.kind === "hosted" ? source.id : source.url;
  return convertFileSrc(JSON.stringify({ chatId, messageId, kind: source.kind, value }), "message-media");
}

export function channelMediaId(teamId: string, channelId: string, parentMessageId?: string) {
  const root = `channel:${teamId}:${channelId}`;
  return parentMessageId ? `channel-reply:${JSON.stringify([root, parentMessageId])}` : root;
}

export function subscribeToMessageMedia(chatId: string, messageId: string, notify: () => void) {
  if (!isTauri()) return () => {};
  readyEvents ??= listen<MessageTarget[]>("message-media-ready", ({ payload }) => {
    for (const target of payload) {
      for (const listener of listeners.get(keyOf(target.chatId, target.messageId)) ?? []) listener();
    }
  }).catch(() => {
    readyEvents = undefined;
    return () => {};
  });
  const key = keyOf(chatId, messageId);
  const subscribers = listeners.get(key) ?? new Set();
  subscribers.add(notify);
  listeners.set(key, subscribers);
  return () => {
    subscribers.delete(notify);
    if (!subscribers.size) listeners.delete(key);
  };
}

function keyOf(chatId: string, messageId: string) {
  return JSON.stringify([chatId, messageId]);
}

export async function warmStartupMessageMedia(chatId: string, messages: { id: string; content?: { blocks?: MessageBlock[] } | null }[]) {
  const urls = new Set<string>();
  for (const message of [...messages].reverse()) {
    for (const block of imageBlocks(message.content?.blocks ?? [])) {
      const url = messageMediaUrl(chatId, message.id, block.source);
      if (url) urls.add(url);
      if (urls.size >= 6) break;
    }
    if (urls.size >= 6) break;
  }
  await Promise.allSettled([...urls].map((url) => {
    const image = new Image();
    image.src = url;
    return image.decode();
  }));
}

function* imageBlocks(blocks: MessageBlock[]): Generator<Extract<MessageBlock, { kind: "image" }>> {
  for (const block of blocks) {
    if (block.kind === "image") yield block;
    if (block.kind === "quote" && block.media) yield* imageBlocks(block.media);
    if (block.kind === "list") {
      for (const item of block.items) yield* imageBlocks(item.blocks);
    }
  }
}
