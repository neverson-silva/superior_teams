import type { ChatSection } from "./useChatSections";
import type { Conversation } from "./chat-types";

export function chatSectionsAvailability(
  authStatus: "checking" | "authenticated" | "needs-attention" | "anonymous",
  profileReady: boolean,
  profileCacheSafe: boolean,
) {
  const cacheEnabled = profileReady && profileCacheSafe;
  return {
    cacheEnabled,
    remoteEnabled: cacheEnabled && (authStatus === "authenticated" || authStatus === "needs-attention"),
  };
}

export function sectionChatLoadPolicy(
  authStatus: "checking" | "authenticated" | "needs-attention" | "anonymous",
  cacheEnabled: boolean,
) {
  return {
    enabled: cacheEnabled && authStatus !== "checking" && authStatus !== "anonymous",
    allowRemote: cacheEnabled && authStatus === "authenticated",
  };
}

export function hydrateSectionSnapshot(
  current: ChatSection[] | null,
  cached: ChatSection[] | null,
): ChatSection[] | null {
  return current ?? cached;
}

/** Teams' self chat is a pinned section item, but is not part of the regular chat catalog. */
export function includeFavoritesSelfChat(
  chats: Conversation[],
  sections: ChatSection[] | null,
  displayName: string,
): Conversation[] {
  const hasSelfChat = sections?.some((section) => section.chatIds.includes("48:notes")) ?? false;
  if (!hasSelfChat || chats.some((chat) => chat.id === "48:notes")) return chats;
  return [
    ...chats,
    {
      id: "48:notes",
      title: displayName.trim() || "Conta",
      preview: "",
      lastMessageAt: null,
      chatType: "oneOnOne",
      isUnread: null,
      avatarMembers: [],
      hasCustomAvatar: false,
      avatarPhotoRef: null,
    },
  ];
}
