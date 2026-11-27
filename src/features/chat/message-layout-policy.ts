export type MessageLayoutMetadata = {
  senderId: string | null;
  senderName: string;
  createdAt: string;
  isMine: boolean;
  deliveryState: string;
};

export function continuesMessageGroup(previous: MessageLayoutMetadata | undefined, current: MessageLayoutMetadata | undefined) {
  if (!previous || !current || previous.deliveryState === "system" || current.deliveryState === "system") return false;
  if (previous.isMine !== current.isMine) return false;

  const previousDate = new Date(previous.createdAt);
  const currentDate = new Date(current.createdAt);
  if (Number.isNaN(previousDate.getTime()) || Number.isNaN(currentDate.getTime())) return false;
  if (previousDate.getFullYear() !== currentDate.getFullYear()
    || previousDate.getMonth() !== currentDate.getMonth()
    || previousDate.getDate() !== currentDate.getDate()) return false;
  if (currentDate.getTime() - previousDate.getTime() > 5 * 60 * 1000) return false;

  const previousSenderId = previous.senderId?.trim().toLocaleLowerCase();
  const currentSenderId = current.senderId?.trim().toLocaleLowerCase();
  if (previousSenderId && currentSenderId) return previousSenderId === currentSenderId;
  return previous.senderName.trim().toLocaleLowerCase() === current.senderName.trim().toLocaleLowerCase();
}

export function messageRowSpacingClass(message: MessageLayoutMetadata, next: MessageLayoutMetadata | undefined) {
  if (!next) return "pb-0";
  if (message.deliveryState === "system" && next.deliveryState === "system") return "pb-chat-event-row";
  if (message.deliveryState === "system" || next.deliveryState === "system") return "pb-chat-event-transition";
  return continuesMessageGroup(message, next) ? "pb-chat-message-group" : "pb-chat-message-section";
}

export function messageBubbleRadiusClass(isMine: boolean, continuesFromPrevious: boolean, continuesToNext: boolean) {
  if (!isMine) return "rounded-tl-sm";

  if (continuesFromPrevious && continuesToNext) return "rounded-tr-none rounded-br-none";
  if (continuesFromPrevious) return "rounded-tr-none";
  if (continuesToNext) return "rounded-br-none";
  return "";
}
