export type MessageScrollMode = "INITIALIZING" | "FOLLOWING_LATEST" | "READING_HISTORY" | "RESTORING_ANCHOR";
export type MessageScrollEvent = "OPEN_CHAT" | "INITIAL_POSITIONED" | "USER_SCROLL" | "SCROLL_POSITION_CHANGED" | "BEGIN_ANCHOR_RESTORE" | "ANCHOR_RESTORED" | "JUMP_TO_LATEST";
export type MessageCursor = { id: string; createdAt: string };

export function stableMessageRenderKey(chatId: string, id: string, aliases: Map<string, string>) {
  // TanStack Virtual retains measured sizes by item key. Message IDs are only
  // conversation-scoped, so including the chat prevents a reused ID from
  // inheriting another conversation's height while preserving optimistic IDs.
  return JSON.stringify([chatId, aliases.get(id) ?? id]);
}

export function transitionMessageScroll(
  mode: MessageScrollMode,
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
    case "BEGIN_ANCHOR_RESTORE": return "RESTORING_ANCHOR";
    case "ANCHOR_RESTORED": return mode === "RESTORING_ANCHOR" ? "READING_HISTORY" : mode;
  }
}

export function mergeMessageCursors(current: MessageCursor[], incoming: MessageCursor[]) {
  const byId = new Map(current.map((message) => [message.id, message]));
  for (const message of incoming) byId.set(message.id, message);
  return [...byId.values()].sort((left, right) =>
    left.createdAt.localeCompare(right.createdAt) || left.id.localeCompare(right.id),
  );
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

