import { invoke } from "@tauri-apps/api/core";
import { useAuthStore } from "../../stores/auth.store";
import { isGroupConversation, isMeetingConversation, type Conversation } from "./chat-types";
import { publishChatSync } from "./chat-sync-service";
import { normalizeTeamsIdentity } from "./presence-follow";
import { loadChatUserProfile, readCachedChatUserProfile } from "./user-profile-cache";

export type ProfileChatTarget = { id: string; address?: string };

const DIRECTORY_OBJECT_ID = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
const resolvingDirectChats = new Map<string, Promise<Conversation>>();
const quickMessageSends = new Map<string, { body: string; send: Promise<void> }>();

export function profileChatAccountId() {
  const { status, profileCacheSafe, currentUserProfile } = useAuthStore.getState();
  return status === "authenticated" && profileCacheSafe
    ? normalizeTeamsIdentity(currentUserProfile?.id ?? "")
    : "";
}

export function requireProfileChatAccount(accountId: string) {
  if (!accountId || profileChatAccountId() !== accountId) {
    throw { code: "auth_required", message: "The authenticated account changed during the profile chat action." };
  }
}

function isDirectChat(chat: Conversation) {
  return Boolean(chat.id?.trim()) && typeof chat.chatType === "string"
    && !isMeetingConversation(chat)
    && !isGroupConversation({ chatType: chat.chatType, avatarMembers: chat.avatarMembers ?? [] });
}

function matchesChatPeer(chat: Conversation, recipientId: string) {
  return chat.avatarMembers?.length === 1
    && normalizeTeamsIdentity(chat.avatarMembers[0].userId ?? "") === recipientId;
}

function findDirectChat(chats: Conversation[], recipientId: string) {
  return chats.find((chat) => isDirectChat(chat) && matchesChatPeer(chat, recipientId));
}

export async function resolveProfileChat(person: ProfileChatTarget, accountId: string, knownChats: Conversation[] = []) {
  requireProfileChatAccount(accountId);
  const recipientId = normalizeTeamsIdentity(person.id);
  if (!recipientId) {
    throw { code: "chat_not_found", message: "The profile does not identify a direct chat recipient." };
  }

  const knownChat = recipientId === accountId ? knownChats.find(({ id }) => id === "48:notes") : findDirectChat(knownChats, recipientId);
  if (knownChat) return knownChat;

  const key = `${accountId}:${recipientId}`;
  const pending = resolvingDirectChats.get(key);
  if (pending) return pending;
  const request = loadDirectChat(person.address, recipientId, accountId);
  resolvingDirectChats.set(key, request);
  try {
    return await request;
  } finally {
    resolvingDirectChats.delete(key);
  }
}

async function loadDirectChat(addressHint: string | undefined, recipientId: string, accountId: string) {
  const { items } = await invoke<{ items: Conversation[] }>("list_cached_chats");
  requireProfileChatAccount(accountId);
  if (recipientId === accountId) {
    const notes = items.find(({ id }) => id === "48:notes");
    if (notes) return notes;
    throw { code: "chat_not_found", message: "The personal notes conversation is not cached." };
  }
  const cachedChat = findDirectChat(items, recipientId);
  if (cachedChat) return cachedChat;

  let recipient = DIRECTORY_OBJECT_ID.test(recipientId) ? recipientId : addressHint?.trim();
  if (!recipient) {
    const profile = readCachedChatUserProfile(recipientId) ?? await loadChatUserProfile(recipientId);
    requireProfileChatAccount(accountId);
    recipient = profile.userPrincipalName?.trim() || profile.mail?.trim();
  }
  if (!recipient) throw { code: "chat_not_found", message: "The directory profile did not provide a chat address." };

  // Graph returns the existing one-to-one chat when this pair already has one.
  const chat = await invoke<Conversation>("create_chat", {
    input: { recipients: [recipient], guestRecipients: [], topic: null },
  });
  requireProfileChatAccount(accountId);
  if (!isDirectChat(chat) || (chat.avatarMembers?.length && !matchesChatPeer(chat, recipientId))) {
    throw { code: "chat_not_found", message: "Graph did not return the requested direct chat." };
  }
  return chat;
}

export async function sendQuickProfileMessage(person: ProfileChatTarget, body: string) {
  const text = body.trim();
  const accountId = profileChatAccountId();
  requireProfileChatAccount(accountId);
  if (!text) throw { code: "empty_message", message: "The quick message is empty." };

  const key = `${accountId}:${normalizeTeamsIdentity(person.id)}`;
  const pending = quickMessageSends.get(key);
  if (pending) {
    if (pending.body === text) return pending.send;
    throw new Error("A quick message to this person is already in flight.");
  }

  const send = (async () => {
    const chat = await resolveProfileChat(person, accountId);
    requireProfileChatAccount(accountId);
    try {
      await invoke("send_rich_message", {
        chatId: chat.id,
        blocks: [{ kind: "text", text }],
        clientMessageId: `local:${crypto.randomUUID()}`,
        isImportant: false,
      });
      requireProfileChatAccount(accountId);
    } finally {
      // The native engine also persists a failed attempt for the history.
      if (profileChatAccountId() === accountId) publishChatSync(chat.id, true);
    }
  })();
  quickMessageSends.set(key, { body: text, send });
  try {
    await send;
  } finally {
    quickMessageSends.delete(key);
  }
}
