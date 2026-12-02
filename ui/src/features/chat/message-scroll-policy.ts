export type MessageScrollMode = "INITIALIZING" | "FOLLOWING_LATEST" | "READING_HISTORY";
export type MessageScrollEvent = "OPEN_CHAT" | "INITIAL_POSITIONED" | "USER_SCROLL" | "SCROLL_POSITION_CHANGED" | "JUMP_TO_LATEST";
export type MessageCursor = { id: string; createdAt: string };

export function shouldCompensateMessageResize({
  itemStart,
  itemSize,
  scrollOffset,
  firstMeasurement,
  scrollDirection,
}: {
  itemStart: number;
  itemSize: number;
  scrollOffset: number;
  firstMeasurement: boolean;
  scrollDirection: "forward" | "backward" | null;
}) {
  // Only content entirely above the viewport can be compensated without
  // moving the visible portion of that same message. In particular, a newly
  // hydrated row that crosses the top edge must not move scrollTop just
  // because its estimated height was replaced by its real height.
  if (itemStart + itemSize > scrollOffset) return false;

  // Re-measurements while moving backward are intentionally left to layout:
  // writing scrollTop during an active upward gesture can disturb trackpad
  // inertia. First measurements above the viewport still need anchoring.
  return firstMeasurement || scrollDirection !== "backward";
}

export function stableMessageRenderKey(chatId: string, id: string, aliases: Map<string, string>) {
  // TanStack Virtual retains measured sizes by item key. Message IDs are only
  // conversation-scoped, so including the chat prevents a reused ID from
  // inheriting another conversation's height while preserving optimistic IDs.
  return JSON.stringify([chatId, aliases.get(id) ?? id]);
}

export function transitionMessageScroll(
  _mode: MessageScrollMode,
  event: MessageScrollEvent,
  distanceToBottom = Number.POSITIVE_INFINITY,
  followThreshold = 100,
): MessageScrollMode {
  switch (event) {
    case "OPEN_CHAT": return "INITIALIZING";
    case "INITIAL_POSITIONED":
    case "JUMP_TO_LATEST": return "FOLLOWING_LATEST";
    case "USER_SCROLL": return "READING_HISTORY";
    case "SCROLL_POSITION_CHANGED":
      return distanceToBottom <= followThreshold ? "FOLLOWING_LATEST" : "READING_HISTORY";
  }
}

export function mergeMessageCursors(current: MessageCursor[], incoming: MessageCursor[]) {
  const byId = new Map(current.map((message) => [message.id, message]));
  for (const message of incoming) byId.set(message.id, message);
  return [...byId.values()].sort((left, right) =>
    left.createdAt.localeCompare(right.createdAt) || left.id.localeCompare(right.id),
  );
}

export function boundMessageContext<T extends { id: string; chatId: string }>(
  context: { chatId: string; targetMessageId: string; items: T[]; hasMoreOlder: boolean; hasMoreNewer: boolean },
  chatId: string,
  messageId: string,
  limit: number,
) {
  if (context.chatId !== chatId || context.targetMessageId !== messageId
    || context.items.some((message) => message.chatId !== chatId)) return null;
  const targetIndex = context.items.findIndex((message) => message.id === messageId);
  if (targetIndex < 0) return null;

  const start = Math.max(0, Math.min(targetIndex - Math.floor(limit / 2), context.items.length - limit));
  const end = start + limit;
  return {
    items: context.items.slice(start, end),
    hasMoreOlder: context.hasMoreOlder || start > 0,
    hasMoreNewer: context.hasMoreNewer || end < context.items.length,
  };
}

export function mergeBoundedMessageRecords<T extends { id: string }>(
  current: Map<string, T>,
  incoming: T[],
  visibleIds: string[],
  maxRecords = 80,
) {
  const next = new Map(current);
  for (const id of visibleIds) {
    const record = next.get(id);
    if (record) {
      next.delete(id);
      next.set(id, record);
    }
  }
  for (const record of incoming) {
    next.delete(record.id);
    next.set(record.id, record);
  }
  const limit = Math.max(maxRecords, visibleIds.length);
  while (next.size > limit) {
    const oldest = next.keys().next().value as string | undefined;
    if (oldest === undefined) break;
    next.delete(oldest);
  }
  return next;
}

