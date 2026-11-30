import { normalizeTeamsIdentity } from "./presence-follow.ts";
import { accountDate, dayjs } from "../../lib/date-time.ts";

export type MessageLayoutMetadata = {
  senderId: string | null;
  senderName: string;
  createdAt: string;
  isMine: boolean;
  deliveryState: string;
};

export function continuesMessageGroup(previous: MessageLayoutMetadata | undefined, current: MessageLayoutMetadata | undefined, timeZone?: string) {
  if (!previous || !current || previous.deliveryState === "system" || current.deliveryState === "system") return false;
  if (previous.deliveryState === "deleted" || current.deliveryState === "deleted") return false;
  if (previous.isMine !== current.isMine) return false;

  const previousDate = dayjs.utc(previous.createdAt);
  const currentDate = dayjs.utc(current.createdAt);
  if (!previousDate.isValid() || !currentDate.isValid()) return false;
  const elapsed = currentDate.diff(previousDate);
  if (elapsed < 0 || elapsed > 5 * 60 * 1000) return false;
  if (accountDate(previousDate, timeZone).format("YYYY-MM-DD") !== accountDate(currentDate, timeZone).format("YYYY-MM-DD")) return false;

  if (previous.isMine) return true;
  const previousSenderId = normalizeTeamsIdentity(previous.senderId ?? "");
  const currentSenderId = normalizeTeamsIdentity(current.senderId ?? "");
  if (previousSenderId && currentSenderId) return previousSenderId === currentSenderId;
  const previousSenderName = previous.senderName.trim().toLowerCase();
  return Boolean(previousSenderName && previousSenderName === current.senderName.trim().toLowerCase());
}

export function messageRowSpacingClass(message: MessageLayoutMetadata, next: MessageLayoutMetadata | undefined, timeZone?: string) {
  if (!next) return "pb-0";
  if (message.deliveryState === "system" && next.deliveryState === "system") return "pb-chat-event-row";
  if (message.deliveryState === "system" || next.deliveryState === "system") return "pb-chat-event-transition";
  return continuesMessageGroup(message, next, timeZone) ? "pb-chat-message-group" : "pb-chat-message-section";
}

export function messageBubbleRadiusClass(isMine: boolean, continuesToNext: boolean) {
  if (!isMine) return "rounded-tl-none!";
  return continuesToNext ? "rounded-tr-none! rounded-br-none" : "rounded-tr-none!";
}

export function latestSentMessageId(
  cursors: readonly { id: string }[],
  records: ReadonlyMap<string, { chatId: string; isMine: boolean; deliveryState: string }>,
  chatId: string,
  hasNewerMessages: boolean,
) {
  if (!chatId || hasNewerMessages) return null;
  for (let index = cursors.length - 1; index >= 0; index--) {
    const { id } = cursors[index];
    const record = records.get(id);
    if (!record || record.chatId !== chatId) return null;
    if (record.isMine && record.deliveryState === "sent" && !id.startsWith("local:")) return id;
  }
  return null;
}
