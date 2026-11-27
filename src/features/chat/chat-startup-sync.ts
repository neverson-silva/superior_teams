import { invoke } from "@tauri-apps/api/core";
import { warmStartupMessageMedia } from "../../lib/message-media";
import { hydrateCachedProfilePhotos } from "../../lib/profile-photos";
import type { Conversation } from "./chat-types";
import type { Message } from "./ChatScreen";
import type { ChatSection } from "./useChatSections";

type ConversationPage = { items: Conversation[]; hasMore: boolean };
type MessagePage = { items: Message[]; hasMoreOlder: boolean };

export type ChatStartupSnapshot = {
  localReadFailed: boolean;
  conversations: ConversationPage | null;
  selectedChatId: string | null;
  latestMessages: { chatId: string; page: MessagePage } | null;
  sections: ChatSection[] | null;
  cachedPresence: { userId: string; availability: string; activity: string | null; outOfOffice: boolean; observedAt: number }[];
};

const LOCAL_STARTUP_DEADLINE_MS = 2_500;

/**
 * Read one account-scoped chat page and at most one bounded newest message
 * page. The snapshot is passed into ChatScreen so startup work is consumed
 * once instead of repeating the same SQLite reads after the window appears.
 */
export async function prepareChatStartup(): Promise<ChatStartupSnapshot> {
  const empty: ChatStartupSnapshot = {
    localReadFailed: false,
    conversations: null,
    selectedChatId: null,
    latestMessages: null,
    sections: null,
    cachedPresence: [],
  };
  const deadlineAt = performance.now() + LOCAL_STARTUP_DEADLINE_MS;

  try {
    const [cachedPage, lastSelectedChatId, cachedSections] = await withDeadline(
      Promise.all([
        invoke<ConversationPage>("list_cached_chats"),
        invoke<string | null>("get_last_selected_chat_id"),
        invoke<ChatSection[] | null>("get_cached_chat_sections").catch(() => null),
      ]),
      deadlineAt,
    );

    let selectedChat = lastSelectedChatId
      ? cachedPage.items.find((chat) => chat.id === lastSelectedChatId) ?? null
      : null;
    if (lastSelectedChatId && !selectedChat) {
      selectedChat = await withDeadline(
        invoke<Conversation | null>("get_cached_chat", { chatId: lastSelectedChatId }),
        deadlineAt,
      ).catch(() => null);
    }

    const conversations = selectedChat && !cachedPage.items.some((chat) => chat.id === selectedChat.id)
      ? { ...cachedPage, items: [...cachedPage.items, selectedChat] }
      : cachedPage;
    const selectedChatId = selectedChat?.id ?? cachedPage.items[0]?.id ?? null;
    const mediaReady = invoke("prepare_chat_media", { chatId: selectedChatId }).catch(() => {});
    const userIds = [...new Set(conversations.items.flatMap((chat) => chat.avatarMembers.map((member) => member.userId.trim())).filter(Boolean))].slice(0, 650);
    const [cachedPresence] = await Promise.all([
      withDeadline(invoke<ChatStartupSnapshot["cachedPresence"]>("get_cached_chat_presence", { userIds }), deadlineAt).catch(() => []),
      withDeadline(hydrateCachedProfilePhotos(userIds.slice(0, 64)), deadlineAt).catch(() => {}),
    ]);
    if (!selectedChatId || performance.now() >= deadlineAt) {
      await withDeadline(mediaReady, deadlineAt).catch(() => {});
      return { ...empty, conversations, selectedChatId, sections: cachedSections, cachedPresence };
    }

    const page = await withDeadline(
      invoke<MessagePage>("get_latest_messages", { chatId: selectedChatId }),
      deadlineAt,
    ).catch(() => null);
    await withDeadline(mediaReady, deadlineAt).catch(() => {});
    if (page && performance.now() < deadlineAt) {
      await withDeadline(warmStartupMessageMedia(selectedChatId, page.items), Math.min(deadlineAt, performance.now() + 220)).catch(() => {});
    }
    return {
      localReadFailed: false,
      conversations,
      selectedChatId,
      latestMessages: page ? { chatId: selectedChatId, page } : null,
      sections: cachedSections,
      cachedPresence,
    };
  } catch {
    // Startup is fail-open; ChatScreen can retry its bounded local reads.
    void invoke("prepare_chat_media", { chatId: null }).catch(() => {});
    return { ...empty, localReadFailed: true };
  }
}

function withDeadline<T>(promise: Promise<T>, deadlineAt: number) {
  return new Promise<T>((resolve, reject) => {
    const timer = window.setTimeout(
      () => reject(new Error("startup_sync_timeout")),
      Math.max(0, deadlineAt - performance.now()),
    );
    promise.then(resolve, reject).finally(() => window.clearTimeout(timer));
  });
}
