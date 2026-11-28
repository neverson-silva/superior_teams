import { invoke } from "@tauri-apps/api/core";
import { warmStartupMessageMedia } from "../../lib/message-media";
import { readAppError } from "../../lib/app-error";
import { hydrateCachedProfilePhotos } from "../../lib/profile-photos";
import type { Conversation } from "./chat-types";
import type { Message } from "./ChatScreen";
import type { ChatSection } from "./useChatSections";

type ConversationPage = { items: Conversation[]; hasMore: boolean };
type MessagePage = { items: Message[]; hasMoreOlder: boolean };

export type InitialChatSyncProgress =
  | { phase: "catalog"; catalogPages: number }
  | { phase: "messages"; completed: number; total: number };

export type ChatStartupStatus = {
  status: "started" | "progress" | "ready" | "degraded";
  phase?: "catalog" | "messages";
  catalogPages?: number;
  completed?: number;
  total?: number;
  message?: string;
};

export type ChatStartupSnapshot = {
  localReadFailed: boolean;
  conversations: ConversationPage | null;
  selectedChatId: string | null;
  latestMessages: { chatId: string; page: MessagePage } | null;
  sections: ChatSection[] | null;
  cachedPresence: { userId: string; availability: string; activity: string | null; outOfOffice: boolean; observedAt: number }[];
};

const LOCAL_STARTUP_DEADLINE_MS = 10_000;
const INITIAL_SYNC_DEADLINE_MS = 45_000;

/**
 * Refresh the first catalog page and reconcile only the chat that will open.
 * The background sync service continues paging the catalog and recent-message
 * windows alongside the first frame; older history remains lazy.
 */
export async function syncInitialChatData(
  onProgress: (progress: InitialChatSyncProgress) => void,
) {
  const deadlineAt = performance.now() + INITIAL_SYNC_DEADLINE_MS;
  onProgress({ phase: "catalog", catalogPages: 0 });
  const firstPage = await withDeadline(
    invoke<ConversationPage>("refresh_chats"),
    deadlineAt,
    "A sincronização inicial ultrapassou 45 segundos. Tente novamente.",
  );
  const catalogPages = 1;
  onProgress({ phase: "catalog", catalogPages });

  const [chatIds, selectedChatId] = await Promise.all([
    withDeadline(invoke<string[]>("get_cached_chat_ids"), deadlineAt, "A sincronização inicial ultrapassou 45 segundos. Tente novamente."),
    withDeadline(invoke<string | null>("get_last_selected_chat_id"), deadlineAt, "A sincronização inicial ultrapassou 45 segundos. Tente novamente."),
  ]);
  const uniqueChatIds = [...new Set(chatIds)];
  let chatToOpen = selectedChatId && uniqueChatIds.includes(selectedChatId)
    ? selectedChatId
    : firstPage.items[0]?.id ?? uniqueChatIds[0] ?? null;

  if (chatToOpen) {
    onProgress({ phase: "messages", completed: 0, total: 1 });
    let changed: boolean;
    try {
      changed = await withDeadline(invoke<boolean>("sync_chat_messages_if_due_for_startup", { chatId: chatToOpen }), deadlineAt, "A sincronização inicial ultrapassou 45 segundos. Tente novamente.");
    } catch (error) {
      const fallbackChatId = firstPage.items[0]?.id;
      if (readAppError(error).code !== "chat_not_found" || !fallbackChatId || fallbackChatId === chatToOpen) throw error;
      chatToOpen = fallbackChatId;
      changed = await withDeadline(invoke<boolean>("sync_chat_messages_if_due_for_startup", { chatId: chatToOpen }), deadlineAt, "A sincronização inicial ultrapassou 45 segundos. Tente novamente.");
    }
    if (changed) window.dispatchEvent(new CustomEvent("superior-teams:chat-synced", { detail: { chatId: chatToOpen } }));
    onProgress({ phase: "messages", completed: 1, total: 1 });
  } else {
    onProgress({ phase: "messages", completed: 0, total: 0 });
  }

  return { conversationCount: uniqueChatIds.length, catalogPages, selectedChatId: chatToOpen };
}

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
    // Keep the local hydration failure explicit. The authenticated shell stays
    // behind the splash and lets the user retry instead of showing an empty list.
    void invoke("prepare_chat_media", { chatId: null }).catch(() => {});
    return { ...empty, localReadFailed: true };
  }
}

function withDeadline<T>(promise: Promise<T>, deadlineAt: number, timeoutMessage = "startup_sync_timeout") {
  return new Promise<T>((resolve, reject) => {
    const timer = window.setTimeout(
      () => reject(new Error(timeoutMessage)),
      Math.max(0, deadlineAt - performance.now()),
    );
    promise.then(resolve, reject).finally(() => window.clearTimeout(timer));
  });
}
