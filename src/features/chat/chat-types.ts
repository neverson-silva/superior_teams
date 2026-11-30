import type { AvatarMember } from "./chat-avatars";
import { dayjs } from "../../lib/date-time.ts";

export type Conversation = {
  id: string;
  title: string;
  preview: string;
  lastMessageAt: string | null;
  effectiveActivityAt?: string | null;
  catalogOrder?: number | null;
  isActiveMeeting?: boolean | null;
  chatType: string;
  isUnread: boolean | null;
  avatarMembers: AvatarMember[];
  hasCustomAvatar?: boolean;
  avatarPhotoRef?: string | null;
};

export function isMeetingConversation(chat: Pick<Conversation, "id" | "chatType">) {
  const chatType = chat.chatType.trim().toLowerCase().replace(/[\s_-]/g, "");
  return chatType === "meeting" || chat.id.toLowerCase().startsWith("19:meeting_");
}

export function mergeConversationMetadata(previous: Conversation, incoming: Conversation): Conversation {
  const previousActivity = previous.effectiveActivityAt ?? null;
  const incomingActivity = incoming.effectiveActivityAt ?? null;
  const effectiveActivityAt = incomingActivity !== null
    && (previousActivity === null || compareConversationTimestamps(incomingActivity, previousActivity) > 0)
    ? incomingActivity
    : previousActivity;
  const incomingMessageIsOlder = previous.lastMessageAt !== null
    && (incoming.lastMessageAt === null
      || compareConversationTimestamps(incoming.lastMessageAt, previous.lastMessageAt) < 0);

  return {
    ...incoming,
    effectiveActivityAt,
    lastMessageAt: incomingMessageIsOlder ? previous.lastMessageAt : incoming.lastMessageAt,
    preview: incomingMessageIsOlder || !incoming.preview.trim() ? previous.preview : incoming.preview,
    avatarMembers: incoming.avatarMembers.length ? incoming.avatarMembers : previous.avatarMembers,
    hasCustomAvatar: incoming.hasCustomAvatar || previous.hasCustomAvatar,
    avatarPhotoRef: incoming.avatarPhotoRef ?? previous.avatarPhotoRef,
    isActiveMeeting: incoming.isActiveMeeting ?? previous.isActiveMeeting,
  };
}

export function compareConversationTimestamps(left: string, right: string) {
  const leftTime = dayjs.utc(left).valueOf();
  const rightTime = dayjs.utc(right).valueOf();
  if (Number.isFinite(leftTime) && Number.isFinite(rightTime)) return leftTime - rightTime;
  return left.localeCompare(right);
}

export function compareConversationsByActivity(left: Conversation, right: Conversation) {
  const leftActivity = left.effectiveActivityAt ?? null;
  const rightActivity = right.effectiveActivityAt ?? null;
  if (leftActivity !== null || rightActivity !== null) {
    if (leftActivity === null) return 1;
    if (rightActivity === null) return -1;
    const activityOrder = compareConversationTimestamps(rightActivity, leftActivity);
    if (activityOrder !== 0) return activityOrder;
  }

  // Teams orders conversations by recent eligible activity. The provider
  // catalog position is a stable tie-breaker and fallback for empty chats.
  return compareCatalogOrder(left, right) || compareConversationIds(left, right);
}

function compareConversationIds(left: Conversation, right: Conversation) {
  if (left.id === right.id) return 0;
  return left.id < right.id ? -1 : 1;
}

function compareCatalogOrder(left: Conversation, right: Conversation) {
  if (left.catalogOrder != null || right.catalogOrder != null) {
    if (left.catalogOrder == null) return 1;
    if (right.catalogOrder == null) return -1;
    if (left.catalogOrder !== right.catalogOrder) return left.catalogOrder - right.catalogOrder;
  }
  return 0;
}

export function isGroupConversation(chat: Pick<Conversation, "chatType" | "avatarMembers">) {
  const chatType = chat.chatType.trim().toLowerCase().replace(/[\s_-]/g, "");

  // Presence badges belong to one-to-one chats only. Treat unrecognized chat
  // types as non-direct conversations so a group never inherits a person's
  // status dot while its metadata is incomplete or uses another spelling.
  return chatType !== "oneonone" || chat.avatarMembers.length > 1;
}

export type DirectoryPerson = {
  id: string;
  displayName: string | null;
  mail: string | null;
  userPrincipalName: string | null;
};
