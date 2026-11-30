import { useLocale } from "../../i18n/LocaleProvider";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useVirtualizer, type VirtualItem, type Virtualizer } from "@tanstack/react-virtual";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type FormEvent, type KeyboardEvent, type PointerEvent, type SetStateAction, type UIEvent } from "react";
import {
  AddCircleRegular,
  AddRegular,
  ArrowClockwiseRegular,
  BookmarkRegular,
  CalendarMonthRegular,
  CallRegular,
  CheckmarkCircleRegular,
  CheckmarkRegular,
  ChevronDownRegular,
  ClockRegular,
  DismissRegular,
  DragRegular,
  EditRegular,
  FilterRegular,
  FlagRegular,
  MentionRegular,
  MoreHorizontalRegular,
  OpenRegular,
  PanelRightContractRegular,
  PanelRightExpandRegular,
  PeopleRegular,
  PersonAddRegular,
  PersonSubtractRegular,
  PinRegular,
  SearchRegular,
  SpinnerIosRegular,
  VideoRegular,
  WindowHeaderHorizontalRegular,
} from "@fluentui/react-icons";
import { ConversationAvatar } from "./ConversationAvatar";
import { ChatTabs } from "./ChatTabs";
import { ChatHeaderActionMenu, chatHeaderIconButtonClass, type ChatHeaderAction } from "./ChatHeaderActionMenu";
import { ChatSectionsList } from "./ChatSectionsList";
import { chatSectionsAvailability, includeFavoritesSelfChat, sectionChatLoadPolicy } from "./chat-sections-model";
import { ChatContextMenu } from "./ChatContextMenu";
import { TeamsFluentIcon } from "./TeamsFluentIcon";
import { availabilityFollowIds, normalizeTeamsIdentity, setAvailabilityFollow } from "./presence-follow";

import { ChatSectionDialog, type SectionDialog } from "./ChatSectionDialog";
import { useChatSections } from "./useChatSections";
import { useCurrentTeamsUserId } from "./useCurrentTeamsUserId";
import { compareConversationsByActivity, compareConversationTimestamps, isGroupConversation, isMeetingConversation, mergeConversationMetadata, type Conversation, type DirectoryPerson } from "./chat-types";
import type { ChatSection, SectionChange } from "./useChatSections";
import type { AppScreen } from "../../App";
import { isReauthenticationIssue, useAuthStore, type AuthIssue } from "../../stores/auth.store";
import { readAppError } from "../../lib/app-error";
import { accountDate, accountDayBoundary, dayjs } from "../../lib/date-time";
import { useAppStore } from "../../stores/app.store";
import { formatMessage } from "../../i18n/format";
import type { MessageId } from "../../i18n/messages";

import { ChatMembersDialog, type ChatMember } from "./ChatMembersDialog";
import { NewChatDialog } from "./NewChatDialog";
import { RenameGroupChatDialog } from "./RenameGroupChatDialog";
import { MessageChangeDialog, type MessageChangeKind } from "./MessageChangeDialog";
import { MessageReactionGlyph, MessageReactionList, MessageReactionPicker, REACTION_OPTIONS, reactionEmoji, type MessageReactionSummary } from "./MessageReactions";
import { SavedMessagesDialog, type SavedMessage } from "./SavedMessagesDialog";
import { PinnedMessagesDialog } from "./PinnedMessagesDialog";
import { PinnedMessageBar } from "./PinnedMessageBar";
import { MentionsDialog, type Mention } from "./MentionsDialog";
import { UserProfileDialog } from "./UserProfileDialog";
import { useUserProfileHoverTarget, type ProfileHoverView } from "./UserProfileHoverCard";
import { profileChatAccountId, resolveProfileChat, type ProfileChatTarget } from "./profile-chat";
import { MessageComposer, type OutgoingBlock } from "./MessageComposer";
import { MessageActionsMenu, type MessageActionsMenuProps, type MessageMenuAnchor } from "./MessageActionsMenu";
import { MessageForwardDialog } from "./MessageForwardDialog";

import { MessageContentView, type MessageBlock, type MessageContent } from "./MessageContentView";
import { chatUiStyles } from "./chat-ui-styles";
import { ChatSharedFiles, type SharedChatFile } from "./ChatSharedFiles";
import { ConversationSearchPanel, type ConversationSearchResult } from "./ConversationSearchPanel";
import { readSharedFile } from "./MessageContentView";
import { usePresenceStore } from "../../stores/presence.store";
import { PerformanceDiagnostics } from "../../components/PerformanceDiagnostics";
import { finishChatOpenMeasurement, startChatOpenMeasurement } from "./chat-open-metrics";
import { listenForChatCatalogReady, listenForChatSync, publishChatSync, requestChatSyncScan } from "./chat-sync-service";
import type { ChatStartupSnapshot } from "./chat-startup-sync";
import { CallsSidebar } from "./CallsSidebar";

import { formatMessagePreview } from "./message-preview";
import { boundMessageContext, mergeBoundedMessageRecords, mergeMessageCursors, shouldCompensateMessageResize, stableMessageRenderKey, transitionMessageScroll, type MessageCursor, type MessageScrollMode } from "./message-scroll-policy";
import { continuesMessageGroup, latestSentMessageId, messageBubbleRadiusClass, messageRowSpacingClass } from "./message-layout-policy";
import { formatMessageTimestamp, localStartOfDay, messageTimestampProps } from "./message-timestamp";
import { externalTranslationText } from "./message-translation";
import { applyOwnReactionIntent, mergeReactionsInOrder, reconcilePendingMessageReactions, restoreOwnReaction } from "./reaction-state";


type ConversationPage = { items: Conversation[]; hasMore: boolean };
type ChatUnreadState = { chatId: string; isUnread: boolean | null };
type ChatListFilter = "unread" | "chats" | "meetings";
type ChatMenuTarget = { chat: Conversation; x: number; y: number; anchor: "pointer" | "end" };

export type Message = {
  id: string;
  chatId: string;
  senderId: string | null;
  senderName: string;
  body: string;
  createdAt: string;
  isMine: boolean;
  deliveryState: "pending" | "sent" | "failed" | "system" | string;
  isImportant?: boolean;
  isUrgent?: boolean;
  reactions: MessageReactionSummary[];
  content: MessageContent;
  modifiedAt: string | null;
};

type MessageIdPage = { items: MessageCursor[]; hasMoreOlder: boolean; hasMoreNewer: boolean };
type MessageContextPage = { chatId: string; targetMessageId: string; items: Message[]; hasMoreOlder: boolean; hasMoreNewer: boolean };
type RealtimeSignal =
  | { kind: "status"; state: "connecting" | "connected" | "disconnected" | "degraded" }
  | { kind: "presence"; userId: string; availability: string; activity: string | null; outOfOffice?: boolean; observedAt: number }
  | { kind: "typing"; conversationId: string; userId: string; displayName: string; active: boolean }
  | { kind: "messageReceived"; conversationId: string; messageId: string; receivedAt: number }
  | { kind: "conversationChanged"; conversationId: string; refreshList: boolean }
  | { kind: "pinsChanged"; conversationId: string }
  | { kind: "messageLoss" };
const DEFAULT_CHAT_LIST_WIDTH = 353;
const MIN_CHAT_LIST_WIDTH = 280;
const MAX_CHAT_LIST_WIDTH = 500;
const MAX_MESSAGE_WINDOW = 150;
const MAX_MESSAGE_RECORDS = 80;
const MAX_SHARED_FILE_REFERENCES = 500;
const AVATAR_COLORS = ["var(--avatar-violet)", "var(--avatar-teal)", "var(--avatar-coral)", "var(--avatar-blue)", "var(--avatar-amber)", "var(--avatar-purple)"];

function hasPendingReactionMutation(keys: Set<string>, chatId: string, messageId: string) {
  const prefix = `${chatId}\u001f${messageId}\u001f`;
  for (const key of keys) if (key.startsWith(prefix)) return true;
  return false;
}

function getChatListWidthLimits(layout: HTMLElement | null) {
  if (!layout) return { min: MIN_CHAT_LIST_WIDTH, max: MAX_CHAT_LIST_WIDTH };
  const callPane = layout.querySelector<HTMLElement>(".call-history-pane");
  const callPaneWidth = window.matchMedia("(max-width: 1250px)").matches
    ? 0
    : callPane?.getBoundingClientRect().width ?? 0;
  const conversationMinWidth = window.matchMedia("(max-width: 900px)").matches
    ? 310
    : window.matchMedia("(max-width: 1250px)").matches ? 360 : 400;
  const availableMax = layout.clientWidth - 1 - callPaneWidth - conversationMinWidth;
  return { min: MIN_CHAT_LIST_WIDTH, max: Math.max(MIN_CHAT_LIST_WIDTH, Math.min(MAX_CHAT_LIST_WIDTH, availableMax)) };
}

function clampChatListWidth(width: number, layout: HTMLElement | null) {
  const limits = getChatListWidthLimits(layout);
  return Math.min(limits.max, Math.max(limits.min, width));
}

function availabilityTargetForChat(chat: Conversation, currentUserId: string) {
  const chatType = chat.chatType.trim().toLowerCase().replace(/[\s_-]/g, "");
  if (chatType !== "oneonone") return null;
  const current = normalizeTeamsIdentity(currentUserId);
  return chat.avatarMembers.find((member) => {
    const userId = member.userId?.trim() ?? "";
    return userId.length > 0 && normalizeTeamsIdentity(userId) !== current;
  }) ?? null;
}

function readIssue(error: unknown, trackConnection = false): AuthIssue {
  const issue = readAppError(error, formatMessage("chat-screen.refreshChatsError"));
  if (trackConnection && issue.code === "connection_lost") {
    useAuthStore.getState().setConnectionIssue(issue);
  }
  const message = issue.message.toLocaleLowerCase();
  if (issue.code === "teams_chat_cursor" || message.includes("cursor não pertence à lista de conversas") || message.includes("cursor does not belong to the conversation list")) {
    return {
      code: "teams_chat_cursor",
      message: formatMessage("chat-screen.invalidChatCursor"),
    };
  }
  return issue;
}

async function refreshChatPageFromStart() {
  // The Rust engine always requests the first page and clears its saved cursor.
  // Repeating the same command on failure only duplicates a request and cannot
  // repair a session or permission problem.
  return invoke<ConversationPage>("refresh_chats");
}

function reportError(
  error: unknown,
  setIssue: (issue: AuthIssue | null) => void,
  trackConnection = false,
) {
  const issue = readIssue(error, trackConnection);
  if (isReauthenticationIssue(issue)) {
    useAuthStore.getState().requireReauthentication(issue);
    setIssue(null);
  } else {
    setIssue(issue);
  }
}

async function getMessageRecordsByIds(chatId: string, ids: string[]) {
  const batches: string[][] = [];
  for (let index = 0; index < ids.length; index += 40) batches.push(ids.slice(index, index + 40));
  const records = await Promise.all(batches.map((batch) =>
    invoke<Message[]>("get_messages_by_ids", { chatId, ids: batch }),
  ));
  return records.flat();
}

function isChatScrollTraceEnabled() {
  return import.meta.env.DEV && window.sessionStorage.getItem("superior-teams.debug-chat-scroll") === "1";
}

function isMutationOutcomeUncertain(code?: string) {
  return code === "write_interrupted" || code === "connection_lost" || code === "browser_protocol";
}

type ReactionMutationQueue = {
  desiredMine: boolean;
  confirmed: MessageReactionSummary | null;
  running: boolean;
  revision: number;
};

type MessageRetryPayload = {
  chatId: string;
  blocks: OutgoingBlock[];
  isImportant: boolean;
  estimatedBytes: number;
};

const MAX_RETRY_MESSAGE_PAYLOAD_BYTES = 16 * 1024 * 1024;
const MAX_RETRY_MESSAGE_PAYLOADS = 8;

function estimateOutgoingPayloadBytes(blocks: OutgoingBlock[]) {
  return blocks.reduce((total, block) => total + (block.kind === "image"
    ? block.base64.length + block.name.length * 2
    : block.kind === "file"
      ? (block.path.length + block.name.length) * 2
      : block.kind === "code"
        ? (block.language.length + block.code.length) * 2
        : block.kind === "quote"
          ? (block.messageId.length + block.senderName.length + block.time.length + block.preview.length) * 2
          : (block.text.length + (block.mentions ?? []).reduce((sum, mention) => sum + mention.userId.length * 2 + 16, 0)) * 2), 0);
}

function recoverRetryPayload(message: Message): OutgoingBlock[] | null {
  if (!message.id.startsWith("local:")) return null;
  const blocks: OutgoingBlock[] = [];
  for (const block of message.content.blocks) {
    if (block.kind === "text") {
      if (block.text.startsWith("📎 ")) return null;
      blocks.push({ kind: "text", text: block.text });
    } else if (block.kind === "code") {
      blocks.push({ kind: "code", language: block.language, code: block.code });
    } else if (block.kind === "quote") {
      blocks.push({ kind: "quote", messageId: block.messageId, senderName: block.senderName ?? "", time: block.time ?? "", preview: block.preview });
    } else {
      // Image bytes and file paths are intentionally kept only in the bounded
      // in-memory retry cache; the durable message record does not contain them.
      return null;
    }
  }
  return blocks.length ? blocks : null;
}

function mergeConversations(current: Conversation[], incoming: Conversation[]) {
  const byId = new Map(current.map((chat) => [chat.id, chat]));
  for (const chat of incoming) {
    const previous = byId.get(chat.id);
    byId.set(chat.id, previous ? mergeConversationMetadata(previous, chat) : chat);
  }
  return [...byId.values()].sort(compareConversationsByActivity);
}

function sharedFilesFromMessages(messages: Message[]): SharedChatFile[] {
  const files: SharedChatFile[] = [];
  for (const message of messages) {
    for (const attachment of message.content.attachments) {
      const file = readSharedFile(attachment);
      if (!file) continue;
      files.push({
        ...file,
        key: `${message.chatId}\u001f${message.id}\u001f${file.name}\u001f${file.url}`,
        messageId: message.id,
        senderName: message.senderName,
        createdAt: message.createdAt,
      });
    }
  }
  return files;
}

function mergeSharedFiles(current: SharedChatFile[], incoming: SharedChatFile[]) {
  const byKey = new Map(current.map((file) => [file.key, file]));
  for (const file of incoming) byKey.set(file.key, file);
  return [...byKey.values()]
    .sort((left, right) => compareConversationTimestamps(right.createdAt, left.createdAt))
    .slice(0, MAX_SHARED_FILE_REFERENCES);
}

function updateConversationPreview(chats: Conversation[], chatId: string, message: Message, confirmedSend = false) {
  let changed = false;
  const next = chats.map((chat) => {
    if (chat.id !== chatId) return chat;
    const previousActivity = chat.effectiveActivityAt ?? null;
    const effectiveActivityAt = confirmedSend
      && (previousActivity === null || compareConversationTimestamps(message.createdAt, previousActivity) > 0)
      ? message.createdAt : previousActivity;
    if (chat.lastMessageAt && compareConversationTimestamps(message.createdAt, chat.lastMessageAt) < 0) {
      if (effectiveActivityAt === previousActivity) return chat;
      changed = true;
      return { ...chat, effectiveActivityAt };
    }
    const isGroup = isGroupConversation(chat);
    const normalizedSenderId = message.senderId?.trim().replace(/^8:orgid:/i, "").toLocaleLowerCase();
    const fallbackSenderName = isGroup && normalizedSenderId
      ? chat.avatarMembers.find((member) => member.userId.trim().replace(/^8:orgid:/i, "").toLocaleLowerCase() === normalizedSenderId)?.displayName?.trim()
      : undefined;
    const previewMessage = fallbackSenderName && (!message.senderName.trim() || message.senderName.trim().toLocaleLowerCase() === "microsoft teams")
      ? { ...message, senderName: fallbackSenderName }
      : message;
    const preview = formatMessagePreview(previewMessage, isGroup);
    if (chat.preview === preview && chat.lastMessageAt === message.createdAt && effectiveActivityAt === previousActivity) return chat;
    changed = true;
    return { ...chat, preview, lastMessageAt: message.createdAt, effectiveActivityAt };
  });
  return changed ? mergeConversations([], next) : chats;
}

function initialsFor(title: string) {
  const words = title.trim().split(/\s+/).filter(Boolean);
  if (words.length < 2) return (words[0] ?? "ST").slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[words.length - 1]?.[0] ?? ""}`.toUpperCase();
}

function colorFor(id: string) {
  let hash = 0;
  for (const character of id) hash = (hash * 31 + character.charCodeAt(0)) | 0;
  return AVATAR_COLORS[Math.abs(hash) % AVATAR_COLORS.length];
}

function formatChatListTime(value: string | null | undefined, today: string, { formatDate, timeZone }: ReturnType<typeof useLocale>) {
  if (!value) return "";
  const date = accountDate(value, timeZone);
  if (!date.isValid()) return "";
  const isToday = date.format("YYYY-MM-DD") === today;
  return formatDate(date, isToday ? { hour: "2-digit", minute: "2-digit" } : { day: "2-digit", month: "2-digit" });
}

function formatChatTypingPreview(names: string[]) {
  return formatMessage("chat-screen.typingPreviewNames", { names: names.join(", ") });
}

function formatMeetingRecordingDuration(value: string) {
  const match = /^PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+(?:\.\d+)?)S)?$/i.exec(value.trim());
  if (!match) return null;
  const hours = Number(match[1] ?? 0);
  const minutes = Number(match[2] ?? 0);
  const seconds = Math.floor(Number(match[3] ?? 0));
  const totalMinutes = hours * 60 + minutes;
  return totalMinutes > 0 ? `${totalMinutes}:${String(seconds).padStart(2, "0")}` : `0:${String(seconds).padStart(2, "0")}`;
}

function formatChatEventDuration(value: string) {
  const match = /^PT(?:(\d+(?:\.\d+)?)H)?(?:(\d+(?:\.\d+)?)M)?(?:(\d+(?:\.\d+)?)S)?$/i.exec(value.trim());
  if (!match) return null;
  const totalSeconds = Math.round(Number(match[1] ?? 0) * 3600 + Number(match[2] ?? 0) * 60 + Number(match[3] ?? 0));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  return [hours ? `${hours}h` : "", minutes ? `${minutes}min` : "", seconds || (!hours && !minutes) ? `${seconds}s` : ""]
    .filter(Boolean)
    .join(" ");
}

function formatDay(value: string | undefined, { t, formatDate }: ReturnType<typeof useLocale>) {
  return (value && formatDate(value, { day: "numeric", month: "long", year: "numeric" })) || t("chat-screen.recentMessages");
}

function savedMessageKey(conversationId: string, messageId: string) {
  return `${conversationId}\u0000${messageId}`;
}

const ignoreChatNavigation = () => {};

export function ChatScreen({
  onNavigate = ignoreChatNavigation,
  skipStartupCatalogRequest = false,
  startupSnapshot,
  skipInitialPresenceWatch = false,
  onOpenChannelMention = ignoreChatNavigation,
  searchConversationRequest = null,
  searchProfileRequest = null,
  onSearchConversationRequestHandled = ignoreChatNavigation,
  onSearchProfileRequestHandled = ignoreChatNavigation,
  profileHoverActionRequest = null,
  onProfileHoverActionHandled = ignoreChatNavigation,
  showCallPanel = false,
  onToggleCallPanel = ignoreChatNavigation,
  mainWindowPresented,
  detachedChatId,
}: {
  onNavigate?: (screen: AppScreen) => void;
  skipStartupCatalogRequest?: boolean;
  startupSnapshot: ChatStartupSnapshot | null;
  skipInitialPresenceWatch?: boolean;
  onOpenChannelMention?: (channelId: string) => void;
  searchConversationRequest?: { chatId: string; messageId?: string; requestId: string } | null;
  searchProfileRequest?: { person: { id: string; displayName: string }; view: ProfileHoverView; requestId: string } | null;
  onSearchConversationRequestHandled?: (requestId: string) => void;
  onSearchProfileRequestHandled?: (requestId: string) => void;
  profileHoverActionRequest?: { person: ProfileChatTarget; accountId: string; requestId: string } | null;
  onProfileHoverActionHandled?: (requestId: string) => void;
  showCallPanel?: boolean;
  onToggleCallPanel?: () => void;
  mainWindowPresented: boolean;
  detachedChatId?: string;
}) {
  const chatLocale = useLocale();
  const { t, timeZone } = chatLocale;
  const [messageDayState, setMessageDay] = useState(() => ({
    timeZone,
    start: localStartOfDay(undefined, timeZone),
  }));
  const messageDay = messageDayState.timeZone === timeZone
    ? messageDayState.start
    : localStartOfDay(undefined, timeZone);
  const messageDayKey = accountDate(messageDay, timeZone).format("YYYY-MM-DD");
  useLayoutEffect(() => {
    let timer: number;
    const updateDay = () => {
      window.clearTimeout(timer);
      const now = accountDate(undefined, timeZone);
      const day = now.format("YYYY-MM-DD");
      const start = accountDayBoundary(day, false, timeZone).valueOf();
      setMessageDay((previous) => previous.timeZone === timeZone && previous.start === start ? previous : { timeZone, start });
      const midnight = accountDayBoundary(day, true, timeZone);
      timer = window.setTimeout(updateDay, midnight.valueOf() - now.valueOf());
    };
    updateDay();
    window.addEventListener("focus", updateDay);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("focus", updateDay);
    };
  }, [timeZone]);

  const skippedInitialPresenceWatch = useRef(false);
  const mainWindowPresentedRef = useRef(mainWindowPresented);
  mainWindowPresentedRef.current = mainWindowPresented;
  const initialChatPage = startupSnapshot?.conversations ?? null;
  const initialSelectedChatId = detachedChatId ?? startupSnapshot?.selectedChatId ?? "";
  const initialMessagePage = startupSnapshot?.latestMessages?.chatId === initialSelectedChatId
    ? startupSnapshot.latestMessages.page
    : null;
  const startupChatListApplied = useRef(Boolean(initialChatPage));
  const [chats, setChats] = useState<Conversation[]>(() => initialChatPage?.items ?? []);
  const [chatActionIssue, setChatActionIssue] = useState<AuthIssue | null>(null);
  const [chatMenu, setChatMenu] = useState<ChatMenuTarget | null>(null);
  const [messageActionsMenu, setMessageActionsMenu] = useState<Omit<MessageActionsMenuProps, "onClose"> | null>(null);
  const [contextSectionDialog, setContextSectionDialog] = useState<SectionDialog | null>(null);
  const [mutedChatIds, setMutedChatIds] = useState<Set<string>>(() => new Set());
  const [muteStateLoaded, setMuteStateLoaded] = useState<Set<string>>(() => new Set());
  const muteStateLoadedRef = useRef(new Set<string>());
  const muteStateRequestsRef = useRef(new Set<string>());
  const muteStateRevisionRef = useRef(new Map<string, number>());
  const [markingChatReadStateId, setMarkingChatReadStateId] = useState<string | null>(null);
  const [fetchingSectionChats, setFetchingSectionChats] = useState(false);
  const [hasMoreChats, setHasMoreChats] = useState(initialChatPage?.hasMore ?? false);
  const [isLoadingMoreChats, setIsLoadingMoreChats] = useState(false);
  const [selectedChatId, setSelectedChatIdState] = useState(initialSelectedChatId);
  const selectedChatIdRef = useRef(initialSelectedChatId);
  useEffect(() => setMessageActionsMenu(null), [selectedChatId]);
  const [conversationSearchOpen, setConversationSearchOpen] = useState(false);
  const [searchTargetMessageId, setSearchTargetMessageId] = useState<string | null>(null);
  const [pendingGlobalSearchTarget, setPendingGlobalSearchTarget] = useState<{ chatId: string; messageId: string; requestId: string } | null>(null);
  const searchTriggerRef = useRef<HTMLButtonElement>(null);
  const searchNavigationRequestRef = useRef(0);
  const searchScrollPositionRequestRef = useRef(0);
  const searchWindowSnapshotRef = useRef<{
    chatId: string;
    window: MessageCursor[];
    records: Map<string, Message>;
    hasOlder: boolean;
    hasNewer: boolean;
    scrollTop: number;
    scrollMode: MessageScrollMode;
  } | null>(null);
  const searchScrollRestoreRef = useRef<{ chatId: string; scrollTop: number; scrollMode: MessageScrollMode } | null>(null);
  const chatsRef = useRef<Conversation[]>(initialChatPage?.items ?? []);
  const selfChatPreviewHydrationAttemptedRef = useRef(false);
  const pendingChatMutationIdsRef = useRef(new Set<string>());
  const sectionChatIdsRef = useRef(new Set<string>());
  const sectionsHydratedRef = useRef(false);
  const hasMoreChatsRef = useRef(initialChatPage?.hasMore ?? false);
  const loadingMoreChatsRef = useRef(false);
  const cachedMeetingOffsetRef = useRef(0);
  const cachedMeetingScanInFlightRef = useRef(false);
  const cachedMeetingScanCompleteRef = useRef(false);
  const initialMessageCursors = initialMessagePage?.items.map((message) => ({
    id: message.id,
    createdAt: message.createdAt,
  })) ?? [];
  const [messageWindow, setMessageWindowState] = useState<MessageCursor[]>(initialMessageCursors);
  const [conversationTab, setConversationTab] = useState<"chat" | "shared" | "apps">("chat");
  const [addTabRequest, setAddTabRequest] = useState(0);
  const hasVirtualizedMessages = messageWindow.length > 0;
  const [messageListScrollMargin, setMessageListScrollMargin] = useState(0);
  const messageListScrollMarginRef = useRef(0);
  const [sharedFiles, setSharedFiles] = useState<SharedChatFile[]>([]);
  const [isLoadingSharedFiles, setIsLoadingSharedFiles] = useState(false);
  const [isLoadingMoreSharedFiles, setIsLoadingMoreSharedFiles] = useState(false);
  const [hasMoreSharedFiles, setHasMoreSharedFiles] = useState(false);
  const [sharedFileCursor, setSharedFileCursor] = useState<MessageCursor | null>(null);
  const [sharedFilesIssue, setSharedFilesIssue] = useState("");
  const sharedFilesRequest = useRef(0);
  const messageWindowRef = useRef<MessageCursor[]>(initialMessageCursors);
  const messageRenderKeysRef = useRef(new Map<string, string>());
  const retryMessagePayloadsRef = useRef(new Map<string, MessageRetryPayload>());
  const sendingMessageIdsRef = useRef(new Set<string>());
  const setMessageWindow = useCallback((update: SetStateAction<MessageCursor[]>) => {
    const next = typeof update === "function" ? update(messageWindowRef.current) : update;
    messageWindowRef.current = next;
    const activeIds = new Set(next.map((cursor) => cursor.id));
    for (const id of messageRenderKeysRef.current.keys()) if (!activeIds.has(id)) messageRenderKeysRef.current.delete(id);
    setMessageWindowState(next);
  }, []);
  const messageRecordsRef = useRef<Map<string, Message>>(
    new Map(initialMessagePage?.items.map((message) => [message.id, message]) ?? []),
  );
  const messageChatGenerationRef = useRef(0);
  const pendingMessageRecordIdsRef = useRef(new Set<string>());
  const startupMessagesRef = useRef(startupSnapshot?.latestMessages ?? null);
  const [messageRecordsVersion, setMessageRecordsVersion] = useState(0);
  const [messageRecordsRefreshVersion, setMessageRecordsRefreshVersion] = useState(0);
  const previousVirtualMetricsRef = useRef(new Map<string, { start: number; size: number; end: number }>());
  const [chatListFilter, setChatListFilter] = useState<ChatListFilter>("chats");
  const [isLoadingUnreadStates, setIsLoadingUnreadStates] = useState(false);
  const [unreadStateIssue, setUnreadStateIssue] = useState<AuthIssue | null>(null);
  const [savedMessagesOpen, setSavedMessagesOpen] = useState(false);
  const [savedMessages, setSavedMessages] = useState<SavedMessage[]>([]);
  const [savedMessageIds, setSavedMessageIds] = useState<Record<string, true>>({});
  const [isLoadingSavedMessages, setIsLoadingSavedMessages] = useState(false);
  const [savedMessagesIssue, setSavedMessagesIssue] = useState<AuthIssue | null>(null);
  const [savingMessageKey, setSavingMessageKey] = useState<string | null>(null);
  const [savedActionIssue, setSavedActionIssue] = useState<AuthIssue | null>(null);
  const [mentionsOpen, setMentionsOpen] = useState(false);
  const [mentions, setMentions] = useState<Mention[]>([]);
  const [isLoadingMentions, setIsLoadingMentions] = useState(false);
  const [mentionsIssue, setMentionsIssue] = useState<AuthIssue | null>(null);
  const [markingMentionMessageId, setMarkingMentionMessageId] = useState<string | null>(null);
  const [isMarkingAllMentionsRead, setIsMarkingAllMentionsRead] = useState(false);
  const [openingMentionMessageId, setOpeningMentionMessageId] = useState<string | null>(null);
  const [isLoadingChats, setIsLoadingChats] = useState(!initialChatPage);
  const [isCheckingSession, setIsCheckingSession] = useState(false);
  const [isLoadingMessages, setIsLoadingMessages] = useState(false);
  const [loadedPinIds, setPinnedMessageIds] = useState<string[] | null>(null);
  const [loadedPinScope, setLoadedPinScope] = useState("");
  const [pinnedPreview, setPinnedPreview] = useState<{ scope: string; messageId: string; message: Message | null } | null>(null);
  const [pinnedMessagesOpen, setPinnedMessagesOpen] = useState(false);
  const [isLoadingPinnedMessages, setIsLoadingPinnedMessages] = useState(false);
  const [pinnedMessagesIssue, setPinnedMessagesIssue] = useState("");
  const [pinActionIssue, setPinActionIssue] = useState("");
  const [pinningMessageId, setPinningMessageId] = useState<string | null>(null);
  const activePinMutation = useRef<{ scope: string; refreshAfter: boolean } | null>(null);
  const pinnedMessagesRequest = useRef(0);
  const pinnedRevealRequest = useRef(0);
  const pinnedMessagesLoadedScope = useRef("");
  const pinnedMessagesLoading = useRef<{ scope: string; refreshAgain: boolean } | null>(null);
  const pendingPinnedReveal = useRef<{ scope: string; id: string } | null>(null);
  const pinnedRevealAwaitingInput = useRef(false);
  const headerOverflowRef = useRef<HTMLButtonElement>(null);
  const [typingByConversation, setTypingByConversation] = useState<Record<string, Record<string, string>>>({});
  const [hasOlderMessages, setHasOlderMessages] = useState(initialMessagePage?.hasMoreOlder ?? false);
  const [hasNewerMessages, updateHasNewerMessages] = useState(false);
  const hasNewerMessagesRef = useRef(false);
  const setHasNewerMessages = useCallback((hasNewer: boolean) => {
    hasNewerMessagesRef.current = hasNewer;
    updateHasNewerMessages(hasNewer);
  }, []);
  const lastSentId = useMemo(
    () => latestSentMessageId(messageWindow, messageRecordsRef.current, selectedChatId, hasNewerMessages),
    [messageWindow, messageRecordsVersion, selectedChatId, hasNewerMessages],
  );
  const [issue, setIssue] = useState<AuthIssue | null>(null);
  const [messageIssue, setMessageIssue] = useState<AuthIssue | null>(null);
  const authIssue = useAuthStore((state) => state.issue);
  const authStatus = useAuthStore((state) => state.status);
  const currentUserId = useCurrentTeamsUserId();
  const showChatPreviews = useAppStore((state) => state.showChatPreviews);
  const currentUserDisplayName = useAuthStore((state) => {
    const profile = state.currentUserProfile;
    return profile?.displayName?.trim()
      || profile?.mail?.trim()
      || profile?.userPrincipalName?.trim()
      || "Conta";
  });
  const currentAccountId = useAuthStore((state) => state.currentUserProfile?.id ?? "");
  const [availabilityFollows, setAvailabilityFollows] = useState<Set<string>>(() => new Set());
  const profileReady = useAuthStore((state) => state.profileReady);
  const clearPresence = usePresenceStore((state) => state.clear);
  const [presenceListenerReady, setPresenceListenerReady] = useState(false);
  const presenceUserIds = useMemo(() => [...new Set([
    currentUserId,
    ...chats
      .flatMap((chat) => chat.avatarMembers.map((member) => member.userId.trim())),
  ].filter(Boolean))].sort((left, right) => left === currentUserId ? -1 : right === currentUserId ? 1 : left.localeCompare(right)).slice(0, 650), [chats, currentUserId]);
  const presenceUserKey = presenceUserIds.join("|");
  const profileCacheSafe = useAuthStore((state) => state.profileCacheSafe);
  useEffect(() => {
    setAvailabilityFollows(new Set(availabilityFollowIds(currentAccountId)));
  }, [currentAccountId]);
  const dataRetryVersion = useAuthStore((state) => state.dataRetryVersion);
  const dataRetrying = useAuthStore((state) => state.dataRetrying);
  const lastDataRetryVersion = useRef(dataRetrying ? dataRetryVersion - 1 : dataRetryVersion);
  const [membersDialogChatId, setMembersDialogChatId] = useState("");
  const [chatMembers, setChatMembers] = useState<ChatMember[]>([]);
  const [isLoadingMembers, setIsLoadingMembers] = useState(false);
  const [membersIssue, setMembersIssue] = useState<AuthIssue | null>(null);
  const [removingChatMemberId, setRemovingChatMemberId] = useState<string | null>(null);
  const [addingChatMemberId, setAddingChatMemberId] = useState<string | null>(null);
  const [chatMemberActionIssue, setChatMemberActionIssue] = useState<AuthIssue | null>(null);
  const [newChatOpen, setNewChatOpen] = useState(false);
  const [mentionProfile, setMentionProfile] = useState<{ userId: string; displayName: string; view?: ProfileHoverView } | null>(null);
  const handledProfileHoverActionRef = useRef("");
  const closeMentionProfile = useCallback(() => setMentionProfile(null), []);
  const [isCreatingChat, setIsCreatingChat] = useState(false);
  const [newChatIssue, setNewChatIssue] = useState<AuthIssue | null>(null);
  const [renameChatTarget, setRenameChatTarget] = useState<{ chatId: string; title: string } | null>(null);
  const [isRenamingChat, setIsRenamingChat] = useState(false);
  const [renameChatIssue, setRenameChatIssue] = useState<AuthIssue | null>(null);
  const [messageChange, setMessageChange] = useState<{ message: Message; kind: MessageChangeKind } | null>(null);
  const [replyQuote, setReplyQuote] = useState<import("./MessageComposer").MessageReplyQuote | null>(null);
  const [forwardTargetMessage, setForwardTargetMessage] = useState<Message | null>(null);
  const [forwardingChats, setForwardingChats] = useState<Conversation[] | null>(null);
  const [messageChangeIssue, setMessageChangeIssue] = useState<AuthIssue | null>(null);
  const [isChangingMessage, setIsChangingMessage] = useState(false);
  const [restoringMessageId, setRestoringMessageId] = useState<string | null>(null);
  const [settingImportanceMessageId, setSettingImportanceMessageId] = useState<string | null>(null);
  const settingImportanceMessageIdRef = useRef<string | null>(null);
  const [pendingReactionKeys, setPendingReactionKeys] = useState<Set<string>>(() => new Set());
  const [chatListWidth, setChatListWidth] = useState(() => {
    const savedWidth = Number(window.localStorage.getItem("superior-teams.chat-list-width"));
    return Number.isFinite(savedWidth) && savedWidth >= MIN_CHAT_LIST_WIDTH && savedWidth <= MAX_CHAT_LIST_WIDTH
      ? savedWidth : DEFAULT_CHAT_LIST_WIDTH;
  });
  const [isResizingChatList, setIsResizingChatList] = useState(false);
  const chatLayoutRef = useRef<HTMLElement>(null);
  const messageStreamRef = useRef<HTMLDivElement>(null);
  const virtualMessagesRef = useRef<HTMLDivElement>(null);
  const typingTimersRef = useRef(new Map<string, number>());
  const resizeStart = useRef({ pointerX: 0, width: DEFAULT_CHAT_LIST_WIDTH });
  const loadingOlderRef = useRef(false);
  const loadingNewerRef = useRef(false);
  const membersRequestId = useRef(0);
  const unreadRequestId = useRef(0);
  const savedMessagesRequestId = useRef(0);
  const mentionsRequestId = useRef(0);
  const savingMessageKeyRef = useRef<string | null>(null);
  const creatingChatRef = useRef(false);
  const renamingChatRef = useRef(false);
  const changingMessageRef = useRef(false);
  const restoringMessageRef = useRef(false);
  const messageMutationTokensRef = useRef(new Map<string, string>());
  const pendingReactionKeysRef = useRef(new Set<string>());
  const reactionMutationQueuesRef = useRef(new Map<string, ReactionMutationQueue>());
  const manualUnreadChatIdsRef = useRef(new Set<string>());
  const incomingUnreadChatIdsRef = useRef(new Set<string>());
  const locallyReadChatIdsRef = useRef(new Set<string>());
  const messageChangeVersion = useRef(0);
  const visibleChatSyncInFlight = useRef(false);
  const loadedChatRef = useRef("");
  const messageScrollModeRef = useRef<MessageScrollMode>("INITIALIZING");
  const initialScrollChatRef = useRef("");
  const prependAuditRef = useRef<{
    chatId: string;
    generation: number;
    messageId: string;
    top: number;
    scrollTop: number;
    scrollHeight: number;
    pageCount: number;
  } | null>(null);
  const messageTouchYRef = useRef<number | null>(null);
  const setSelectedChatId = useCallback((id: string) => {
    if (detachedChatId && id !== detachedChatId) return;
    if (id) {
      const existing = chatsRef.current.find((chat) => chat.id === id);
      const hadLocalUnread = manualUnreadChatIdsRef.current.has(id) || incomingUnreadChatIdsRef.current.has(id);
      const shouldMarkRead = selectedChatIdRef.current !== id || existing?.isUnread !== false || hadLocalUnread;
      manualUnreadChatIdsRef.current.delete(id);
      incomingUnreadChatIdsRef.current.delete(id);
      locallyReadChatIdsRef.current.add(id);
      if (existing && (existing.isUnread !== false || hadLocalUnread)) {
        const nextChats = chatsRef.current.map((chat) => chat.id === id ? { ...chat, isUnread: false } : chat);
        chatsRef.current = nextChats;
        setChats(nextChats);
      }
      if (shouldMarkRead) void invoke<void>("mark_chat_read", { chatId: id }).catch(() => {});
    }
    if (selectedChatIdRef.current !== id) {
      setConversationTab("chat");
      setAddTabRequest(0);
      searchNavigationRequestRef.current += 1;
      searchScrollPositionRequestRef.current += 1;
      searchWindowSnapshotRef.current = null;
      searchScrollRestoreRef.current = null;
      setConversationSearchOpen(false);
      setSearchTargetMessageId(null);
      messageChatGenerationRef.current += 1;
      messageWindowRef.current = [];
      messageRecordsRef.current.clear();
      messageRenderKeysRef.current.clear();
      pendingMessageRecordIdsRef.current.clear();
      prependAuditRef.current = null;
      initialScrollChatRef.current = id;
      messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "OPEN_CHAT");
      setMessageWindow([]);
      setMessageRecordsVersion((version) => version + 1);
    }
    if (id && selectedChatIdRef.current !== id) startChatOpenMeasurement(id);
    selectedChatIdRef.current = id;
    setSelectedChatIdState(id);
    window.dispatchEvent(new CustomEvent("superior-teams:selected-chat", { detail: { chatId: id || null } }));
    if (id && !detachedChatId) {
      void invoke<void>("set_last_selected_chat_id", { chatId: id }).catch(() => {});
      requestChatSyncScan(id);
    }
  }, [detachedChatId]);

  useEffect(() => {
    window.dispatchEvent(new CustomEvent("superior-teams:selected-chat", { detail: { chatId: selectedChatId || null } }));
  }, [selectedChatId]);

  useEffect(() => () => {
    unreadRequestId.current += 1;
    for (const timer of typingTimersRef.current.values()) window.clearTimeout(timer);
    typingTimersRef.current.clear();
  }, []);

  const typingNames = useMemo(
    () => Object.values(typingByConversation[selectedChatId] ?? {}),
    [selectedChatId, typingByConversation],
  );

  useEffect(() => {
    if (detachedChatId || isResizingChatList) return;
    window.localStorage.setItem("superior-teams.chat-list-width", String(chatListWidth));
  }, [chatListWidth, detachedChatId, isResizingChatList]);

  useEffect(() => {
    const layout = chatLayoutRef.current;
    if (detachedChatId || !layout) return;
    setChatListWidth((width) => clampChatListWidth(width, layout));
  }, [detachedChatId]);

  const hasKnownUnreadState = chats.some((chat) => chat.isUnread !== null);
  const unknownUnreadCount = chats.filter((chat) => chat.isUnread === null).length;
  const selectedChat = chats.find((chat) => chat.id === selectedChatId);
  const supportsChatExtensions = selectedChat?.chatType === "oneOnOne"
    || selectedChat?.chatType === "group" || selectedChat?.chatType === "meeting";
  const pinAccount = authStatus === "authenticated" && profileCacheSafe ? normalizeTeamsIdentity(currentAccountId) : "";
  const pinScope = (pinAccount && supportsChatExtensions) ? JSON.stringify([pinAccount, selectedChatId]) : "";
  const pinnedMessageIds = pinScope && loadedPinScope === pinScope ? loadedPinIds : null;
  const primaryPinnedId = pinnedMessageIds?.[0];
  const livePinnedMessage = primaryPinnedId ? messageRecordsRef.current.get(primaryPinnedId) : undefined;
  const loadedPinnedPreview = pinnedPreview?.scope === pinScope && pinnedPreview?.messageId === primaryPinnedId ? pinnedPreview : null;
  const primaryPinnedMessage = (livePinnedMessage?.chatId === selectedChatId ? livePinnedMessage : loadedPinnedPreview?.message) ?? null;
  const selectedChatContact = selectedChat && !isGroupConversation(selectedChat)
    ? selectedChat.avatarMembers.find((member) => Boolean(member.userId))
    : undefined;
  const selectedChatContactHoverProps = useUserProfileHoverTarget({
    id: selectedChatContact?.userId,
    displayName: selectedChatContact?.displayName ?? selectedChat?.title,
  });
  const sectionAvailability = chatSectionsAvailability(
    authStatus,
    profileReady,
    profileCacheSafe,
  );
  const sectionCacheEnabled = !detachedChatId && sectionAvailability.cacheEnabled;
  const sectionRemoteEnabled = !detachedChatId && sectionAvailability.remoteEnabled;
  const { enabled: sectionChatLoadingEnabled, allowRemote: sectionChatRemoteEnabled } = sectionChatLoadPolicy(authStatus, sectionCacheEnabled);
  const chatSections = useChatSections(sectionRemoteEnabled, sectionCacheEnabled, startupSnapshot?.sections ?? null);
  const { sections, refresh: refreshSections } = chatSections;
  const sectionForChat = (chatId: string): ChatSection | undefined => sections?.find((section) => section.chatIds.includes(chatId));
  const chatsWithFavoritesSelfChat = useMemo(
    () => includeFavoritesSelfChat(chats, sections, currentUserDisplayName),
    [chats, currentUserDisplayName, sections],
  );
  const hasSelfChatInState = chats.some((chat) => chat.id === "48:notes");
  const selfChatPreviewMissing = chats.some((chat) => chat.id === "48:notes" && (!chat.preview.trim() || !chat.lastMessageAt));

  useEffect(() => {
    const current = chatsRef.current;
    const next = includeFavoritesSelfChat(current, sections, currentUserDisplayName);
    if (next === current) return;
    chatsRef.current = next;
    setChats(next);
  }, [currentUserDisplayName, sections]);

  useEffect(() => {
    if (authStatus !== "authenticated" || !sectionCacheEnabled || !mainWindowPresented) {
      selfChatPreviewHydrationAttemptedRef.current = false;
      return;
    }
    if (!hasSelfChatInState || !selfChatPreviewMissing || selfChatPreviewHydrationAttemptedRef.current) return;

    let active = true;
    selfChatPreviewHydrationAttemptedRef.current = true;
    void (async () => {
      try {
        // The self chat is omitted from the ordinary chat catalog, so hydrate its
        // preview directly from the account-scoped SQLite message index.
        const page = await invoke<MessageIdPage>("get_latest_message_ids", { chatId: "48:notes" });
        const latestCursor = page.items[page.items.length - 1];
        if (!latestCursor) return;
        const records = await getMessageRecordsByIds("48:notes", [latestCursor.id]);
        const latestMessage = records.find((message) => message.id === latestCursor.id) ?? records[records.length - 1];
        if (!active || !latestMessage) return;
        setChats((current) => updateConversationPreview(current, "48:notes", latestMessage));
      } catch {
        // The normal message load will still update this row when the self chat is opened.
      }
    })();
    return () => { active = false; };
  }, [authStatus, hasSelfChatInState, mainWindowPresented, sectionCacheEnabled, selfChatPreviewMissing]);

  const filteredChats = useMemo(() => chatsWithFavoritesSelfChat.filter((chat) => {
    if (chatListFilter === "meetings") return isMeetingConversation(chat);
    // Keep only an in-progress meeting thread in the regular chat list, as the
    // Teams sidebar does. Historical meeting threads belong to Chats de reunião.
    if (isMeetingConversation(chat) && chat.isActiveMeeting !== true) return false;
    if (chatListFilter === "unread") return chat.isUnread === true;
    return true;
  }), [chatListFilter, chatsWithFavoritesSelfChat]);

  const loadChatMuteState = useCallback(async (chatId: string, reportIssue = false) => {
    if (muteStateLoadedRef.current.has(chatId) || muteStateRequestsRef.current.has(chatId)) return;
    if (useAuthStore.getState().status !== "authenticated") return;
    muteStateRequestsRef.current.add(chatId);
    const revision = muteStateRevisionRef.current.get(chatId) ?? 0;
    try {
      const muted = await invoke<boolean>("get_chat_muted", { chatId });
      if (useAuthStore.getState().status !== "authenticated" || (muteStateRevisionRef.current.get(chatId) ?? 0) !== revision) return;
      setMutedChatIds((current) => {
        const next = new Set(current);
        if (muted) next.add(chatId); else next.delete(chatId);
        return next;
      });
      muteStateLoadedRef.current.add(chatId);
      setMuteStateLoaded((current) => new Set(current).add(chatId));
    } catch (error) {
      if (reportIssue) setChatActionIssue(readIssue(error));
    } finally {
      muteStateRequestsRef.current.delete(chatId);
    }
  }, []);

  useEffect(() => {
    if (authStatus === "authenticated") return;
    muteStateLoadedRef.current.clear();
    muteStateRevisionRef.current.clear();
    setMutedChatIds(new Set());
    setMuteStateLoaded(new Set());
  }, [authStatus]);

  useEffect(() => {
    if (detachedChatId || !mainWindowPresented || !profileReady || !profileCacheSafe || authStatus !== "authenticated") return;
    return listenForChatCatalogReady(() => {
      if (useAuthStore.getState().status !== "authenticated") return;
      // The first page also establishes the current user's Teams ID. This
      // retries both auxiliary reads after the session and identity are warm.
      if (!useAuthStore.getState().currentUserProfile) {
        void useAuthStore.getState().loadCurrentUserProfile(true);
      }
      void refreshSections();
    });
  }, [authStatus, detachedChatId, mainWindowPresented, profileCacheSafe, profileReady, refreshSections]);
  const markContextChatRead = async (chat: Conversation) => {
    if (pendingChatMutationIdsRef.current.has(chat.id)) return;
    pendingChatMutationIdsRef.current.add(chat.id);
    const previous = chatsRef.current.find((entry) => entry.id === chat.id);
    const wasManuallyUnread = manualUnreadChatIdsRef.current.has(chat.id);
    const hadIncomingUnread = incomingUnreadChatIdsRef.current.has(chat.id);
    manualUnreadChatIdsRef.current.delete(chat.id);
    incomingUnreadChatIdsRef.current.delete(chat.id);
    locallyReadChatIdsRef.current.add(chat.id);
    const optimistic = chatsRef.current.map((entry) => entry.id === chat.id ? { ...entry, isUnread: false } : entry);
    chatsRef.current = optimistic;
    setChats(optimistic);
    setChatActionIssue(null);
    try {
      await invoke<void>("mark_chat_read", { chatId: chat.id });
      manualUnreadChatIdsRef.current.delete(chat.id);
      incomingUnreadChatIdsRef.current.delete(chat.id);
      locallyReadChatIdsRef.current.add(chat.id);
    } catch (error) {
      locallyReadChatIdsRef.current.delete(chat.id);
      if (wasManuallyUnread) manualUnreadChatIdsRef.current.add(chat.id);
      if (hadIncomingUnread) incomingUnreadChatIdsRef.current.add(chat.id);
      if (previous) {
        const restored = chatsRef.current.map((entry) => entry.id === chat.id ? previous : entry);
        chatsRef.current = restored;
        setChats(restored);
      }
      const issue = readIssue(error);
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      setChatActionIssue(issue);
    } finally {
      pendingChatMutationIdsRef.current.delete(chat.id);
    }
  };
  const setContextChatMuted = async (chat: Conversation) => {
    if (pendingChatMutationIdsRef.current.has(chat.id)) return;
    pendingChatMutationIdsRef.current.add(chat.id);
    muteStateRevisionRef.current.set(chat.id, (muteStateRevisionRef.current.get(chat.id) ?? 0) + 1);
    const muted = !mutedChatIds.has(chat.id);
    const updateMuted = (value: boolean) => {
      setMutedChatIds((current) => {
        const next = new Set(current);
        if (value) next.add(chat.id); else next.delete(chat.id);
        return next;
      });
      muteStateLoadedRef.current.add(chat.id);
      setMuteStateLoaded((current) => new Set(current).add(chat.id));
    };
    updateMuted(muted);
    setChatActionIssue(null);
    try {
      await invoke<void>("set_chat_muted", { chatId: chat.id, muted });
    } catch (error) {
      const issue = readIssue(error);
      let reconciled = false;
      if (isMutationOutcomeUncertain(issue.code)) {
        try {
          const serverMuted = await invoke<boolean>("get_chat_muted", { chatId: chat.id });
          updateMuted(serverMuted);
          reconciled = serverMuted === muted;
        } catch {
          // The write and reconciliation both failed: restore the last known state
          // and let the user retry instead of leaving an unconfirmed optimistic value.
        }
      }
      if (reconciled) {
        setChatActionIssue(null);
        return;
      }
      updateMuted(!muted);
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      setChatActionIssue(issue);
    } finally {
      pendingChatMutationIdsRef.current.delete(chat.id);
    }
  };
  const removeChatFromVisibleList = (chatId: string) => {
    const next = chatsRef.current.filter((entry) => entry.id !== chatId);
    chatsRef.current = next;
    setChats(next);
    if (selectedChatIdRef.current === chatId) setSelectedChatId(next[0]?.id ?? "");
  };
  const hideContextChat = async (chat: Conversation) => {
    if (pendingChatMutationIdsRef.current.has(chat.id)) return;
    pendingChatMutationIdsRef.current.add(chat.id);
    const previousSelectedChatId = selectedChatIdRef.current;
    removeChatFromVisibleList(chat.id);
    setChatActionIssue(null);
    try {
      await invoke<void>("set_chat_hidden", { chatId: chat.id, hidden: true });
      removeChatFromVisibleList(chat.id);
    } catch (error) {
      if (!chatsRef.current.some((entry) => entry.id === chat.id)) {
        const restored = mergeConversations(chatsRef.current, [chat]);
        chatsRef.current = restored;
        setChats(restored);
      }
      if (previousSelectedChatId === chat.id && selectedChatIdRef.current !== chat.id) setSelectedChatId(chat.id);
      const issue = readIssue(error);
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      setChatActionIssue(issue);
    } finally {
      pendingChatMutationIdsRef.current.delete(chat.id);
    }
  };
  const removeContextChatHistory = async (chat: Conversation) => {

    if (!window.confirm(t("chat-context.removeHistoryConfirm", { arg1: chat.title }))) return;
    if (pendingChatMutationIdsRef.current.has(chat.id)) return;
    pendingChatMutationIdsRef.current.add(chat.id);
    const previousSelectedChatId = selectedChatIdRef.current;
    removeChatFromVisibleList(chat.id);
    setChatActionIssue(null);
    try {
      await invoke<void>("remove_chat_history", { chatId: chat.id });
      removeChatFromVisibleList(chat.id);
    } catch (error) {
      if (!chatsRef.current.some((entry) => entry.id === chat.id)) {
        const restored = mergeConversations(chatsRef.current, [chat]);
        chatsRef.current = restored;
        setChats(restored);
      }
      if (previousSelectedChatId === chat.id && selectedChatIdRef.current !== chat.id) setSelectedChatId(chat.id);
      const issue = readIssue(error);
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      setChatActionIssue(issue);
    } finally {
      pendingChatMutationIdsRef.current.delete(chat.id);
    }
  };
  const toggleAvailabilityFollow = (chat: Conversation) => {
    const target = availabilityTargetForChat(chat, currentUserId);
    if (!target || !currentAccountId) return;
    const key = normalizeTeamsIdentity(target.userId);
    const followed = !availabilityFollows.has(key);
    if (!setAvailabilityFollow(currentAccountId, { userId: target.userId, displayName: target.displayName ?? chat.title }, followed)) {
      setChatActionIssue({ code: "availability_follow_storage", message: t("chat-context.availabilityFollowStorageError") });
      return;
    }
    setAvailabilityFollows((current) => {
      const next = new Set(current);
      if (followed) next.add(key); else next.delete(key);
      return next;
    });
    setChatActionIssue(null);
  };
  const historyIssue = messageIssue ?? (isReauthenticationIssue(authIssue) ? authIssue : null);
  const issueMessage = issue?.code === "teams_chat_cursor" || issue?.code === "teams_chat_list_unavailable"
    ? t("chat-screen.chatListUnavailable")
    : issue?.message;
  const graphPermissionMissing = ["graph_scope_unavailable", "graph_forbidden"]
    .includes(authIssue?.code ?? "") || ["graph_scope_unavailable", "graph_forbidden"]
      .includes(issue?.code ?? "");
  const teamsPermissionMissing = authIssue?.code === "teams_scope_unavailable"
    || issue?.code === "teams_scope_unavailable";
  const messageStateLabel = selectedChat
    ? isLoadingMessages
      ? t("chat-screen.loadingMessages")
      : historyIssue
        ? messageWindow.length
          ? t("chat-screen.localMessagesPending", { arg1: messageWindow.length })
          : t("chat-screen.messagesNotLoadedRetry")
        : messageWindow.length
          ? t("chat-screen.recentMessagesLoaded", { arg1: messageWindow.length })
          : t("chat-screen.noMessagesReturned")
    : isLoadingChats
      ? t("chat-screen.waitingForChats")
      : chats.length
        ? t("chat-screen.selectConversation")
        : issue
          ? t("chat-screen.chatListUnavailable")
          : t("chat-screen.noConversationAvailable");
  const connectionHelpText = (() => {
    if (authStatus === "anonymous") return t("chat-screen.noTeamsSession");
    if (authStatus === "checking") return t("chat-screen.checkingTeamsSession");
    if (graphPermissionMissing) return t("chat-screen.graphReadDenied");
    if (teamsPermissionMissing) return t("chat-screen.teamsReadDenied");
    if (isReauthenticationIssue(authIssue)) return t("chat-screen.reauthenticationNeeded");
    if (issue?.code === "teams_chat_cursor" || issue?.code === "teams_chat_list_unavailable") {
      return authStatus === "authenticated" ? t("chat-screen.cursorRecoveryAuthenticated") : t("chat-screen.cursorRecoveryUnconfirmed");
    }
    if (issue) {
      return authStatus === "authenticated"
        ? t("chat-screen.syncFailedAuthenticated", { arg1: issueMessage ?? formatMessage("chat-screen.refreshChatsError") })
        : t("chat-screen.syncFailedUnconfirmed", { arg1: issueMessage ?? formatMessage("chat-screen.noTeamsSession") });
    }
    if (chats.length) return t("chat-screen.selectConversationLoad");
    return t("chat-screen.noMessagesToLoad");
  })();
  const composerPlaceholder = selectedChat
    ? t("chat-screen.composerPlaceholder")
    : authStatus === "authenticated"
      ? t("chat-screen.waitingForChats")
      : authStatus === "checking"
        ? t("chat-screen.checkingTeamsSession")
        : isReauthenticationIssue(authIssue)
          ? t("chat-screen.reauthenticationNeeded")
          : t("chat-screen.noTeamsSession");
  const shouldAdjustMessageSize = useCallback((item: VirtualItem, delta: number, instance: Virtualizer<HTMLDivElement, Element>) => {
    const stream = messageStreamRef.current;
    const scrollOffset = instance.scrollOffset ?? stream?.scrollTop ?? 0;
    const firstMeasurement = !instance.itemSizeCache.has(item.key);
    const shouldCompensate = shouldCompensateMessageResize({
      itemStart: item.start,
      itemSize: item.size,
      scrollOffset,
      firstMeasurement,
      scrollDirection: instance.scrollDirection,
    });
    if (isChatScrollTraceEnabled() && Math.abs(delta) >= 0.5) {
      const row = stream?.querySelector<HTMLElement>(`[data-index="${item.index}"]`);
      const streamTop = stream?.getBoundingClientRect().top ?? 0;
      const position = item.start >= scrollOffset
        ? "below-viewport"
        : item.start + item.size <= scrollOffset ? "above-viewport" : "crosses-viewport-top";
      console.debug("[chat-scroll-size-change]", {
        messageId: messageWindow[item.index]?.id ?? null,
        index: item.index,
        rowState: row?.dataset.messageState ?? null,
        mediaDimensions: row ? [...row.querySelectorAll<HTMLImageElement>("img")].map((image) => ({
          complete: image.complete,
          naturalWidth: image.naturalWidth,
          naturalHeight: image.naturalHeight,
        })) : [],
        source: firstMeasurement ? "estimate-to-measured" : "row-resize",
        previousHeight: item.size,
        nextHeight: item.size + delta,
        delta,
        scrollTop: stream ? Math.round(stream.scrollTop * 100) / 100 : null,
        virtualScrollOffset: Math.round(scrollOffset * 100) / 100,
        rowTopInViewport: row ? Math.round((row.getBoundingClientRect().top - streamTop) * 100) / 100 : null,
        scrollDirection: instance.scrollDirection,
        isScrolling: instance.isScrolling,
        position,
        compensation: shouldCompensate,
        compensationReason: shouldCompensate
          ? "entire-row-above-viewport"
          : position === "crosses-viewport-top" ? "visible-row-must-not-move" : "upward-motion-or-below-viewport",
      });
    }
    return shouldCompensate;
  }, [messageWindow]);
  const virtualizer = useVirtualizer({
    count: messageWindow.length,
    getScrollElement: () => messageStreamRef.current,
    scrollMargin: messageListScrollMargin,
    // The virtualizer still preserves the visible item while reading history,
    // and also keeps the timeline pinned to its end when rows resize there.
    anchorTo: "end",
    // Fallback for items not in the DOM yet; rendered rows use measureElement.
    estimateSize: () => 92,
    overscan: 6,
    getItemKey: (index) => {
      const id = messageWindow[index]?.id;
      if (!id) throw new Error(`Missing stable message identity at virtual index ${index}`);
      return stableMessageRenderKey(selectedChatId, id, messageRenderKeysRef.current);
    },
  });
  // The installed virtual-core exposes this public hook on the instance but
  // does not copy it from setOptions; assign it before React commits measured
  // rows so every ResizeObserver measurement uses the same anchor policy.
  virtualizer.shouldAdjustScrollPositionOnItemSizeChange = shouldAdjustMessageSize;
  const positionMessageIndex = useCallback((index: number, align: "start" | "center" | "end", reason: string, behavior: ScrollBehavior = "auto") => {
    const stream = messageStreamRef.current;
    if (!stream || index < 0 || index >= virtualizer.options.count) return;
    if (isChatScrollTraceEnabled()) {
      console.debug("[chat-scroll]", {
        reason,
        mode: messageScrollModeRef.current,
        chatKeyLength: selectedChatIdRef.current.length,
        messageIndex: index,
        scrollTop: Math.round(stream.scrollTop),
        scrollHeight: Math.round(stream.scrollHeight),
        clientHeight: Math.round(stream.clientHeight),
      });
    }
    virtualizer.scrollToIndex(index, { align, behavior });
  }, [virtualizer]);
  const openConversationSearch = useCallback(() => {
    if (!selectedChatIdRef.current) return;
    pinnedRevealAwaitingInput.current = false;
    searchNavigationRequestRef.current += 1;
    setSearchTargetMessageId(null);
    setConversationTab("chat");
    setConversationSearchOpen(true);
  }, []);
  const closeConversationSearch = useCallback(() => {
    searchNavigationRequestRef.current += 1;
    searchScrollPositionRequestRef.current += 1;
    const snapshot = searchWindowSnapshotRef.current;
    if (snapshot && snapshot.chatId === selectedChatIdRef.current) {
      searchScrollRestoreRef.current = {
        chatId: snapshot.chatId,
        scrollTop: snapshot.scrollTop,
        scrollMode: snapshot.scrollMode,
      };
      messageRecordsRef.current = new Map(snapshot.records);
      messageRenderKeysRef.current.clear();
      pendingMessageRecordIdsRef.current.clear();
      setMessageWindow(snapshot.window);
      setHasOlderMessages(snapshot.hasOlder);
      setHasNewerMessages(snapshot.hasNewer);
      setMessageRecordsVersion((version) => version + 1);
    }
    searchWindowSnapshotRef.current = null;
    setSearchTargetMessageId(null);
    setConversationSearchOpen(false);
    window.requestAnimationFrame(() => {
      const trigger = searchTriggerRef.current;
      (trigger?.getClientRects().length ? trigger : headerOverflowRef.current)?.focus();
    });
  }, [setMessageWindow]);
  const openSearchResult = useCallback(async (result: ConversationSearchResult, isCurrent: () => boolean) => {
    if (!isCurrent() || result.chatId !== selectedChatIdRef.current) return;
    const request = ++searchNavigationRequestRef.current;
    const chatGeneration = messageChatGenerationRef.current;
    if (!searchWindowSnapshotRef.current) {
      searchWindowSnapshotRef.current = {
        chatId: result.chatId,
        window: [...messageWindowRef.current],
        records: new Map(messageRecordsRef.current),
        hasOlder: hasOlderMessages,
        hasNewer: hasNewerMessages,
        scrollTop: messageStreamRef.current?.scrollTop ?? 0,
        scrollMode: messageScrollModeRef.current,
      };
    }
    setSearchTargetMessageId(null);
    const context = await invoke<MessageContextPage>("load_chat_message_context", {
      chatId: result.chatId,
      messageId: result.messageId,
    });
    if (!isCurrent()
      || request !== searchNavigationRequestRef.current
      || chatGeneration !== messageChatGenerationRef.current
      || selectedChatIdRef.current !== result.chatId) return;

    const bounded = boundMessageContext(context, result.chatId, result.messageId, MAX_MESSAGE_WINDOW);
    if (!bounded) return;
    messageRecordsRef.current = new Map(bounded.items.map((message) => [message.id, message]));
    messageRenderKeysRef.current.clear();
    pendingMessageRecordIdsRef.current.clear();
    setMessageWindow(bounded.items.map((message) => ({ id: message.id, createdAt: message.createdAt })));
    setHasOlderMessages(bounded.hasMoreOlder);
    setHasNewerMessages(bounded.hasMoreNewer);
    initialScrollChatRef.current = "";
    messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "USER_SCROLL");
    setMessageRecordsVersion((version) => version + 1);
    setSearchTargetMessageId(result.messageId);
  }, [hasNewerMessages, hasOlderMessages, setHasNewerMessages, setMessageWindow]);

  useEffect(() => {
    if (!searchProfileRequest) return;
    const { person, view, requestId } = searchProfileRequest;
    setMentionProfile({ userId: person.id, displayName: person.displayName, view });
    onSearchProfileRequestHandled(requestId);
  }, [onSearchProfileRequestHandled, searchProfileRequest]);

  useEffect(() => {
    const target = pendingGlobalSearchTarget;
    if (!target || target.chatId !== selectedChatId || !conversationSearchOpen) return;
    let active = true;
    const isCurrent = () => active
      && selectedChatIdRef.current === target.chatId
      && pendingGlobalSearchTarget?.requestId === target.requestId;
    void openSearchResult({
      chatId: target.chatId,
      messageId: target.messageId,
      summary: "",
      senderName: "",
      createdAt: "",
      isMine: false,
    }, isCurrent).catch((error) => {
      if (active && isCurrent()) reportError(error, setIssue, true);
    }).finally(() => {
      if (active && isCurrent()) setPendingGlobalSearchTarget(null);
    });
    return () => { active = false; };
  }, [conversationSearchOpen, openSearchResult, pendingGlobalSearchTarget, selectedChatId]);

  useEffect(() => {
    if (!selectedChatId) return;
    const handleConversationSearchShortcut = (event: globalThis.KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "f") {
        event.preventDefault();
        openConversationSearch();
      }
    };
    window.addEventListener("keydown", handleConversationSearchShortcut);
    return () => window.removeEventListener("keydown", handleConversationSearchShortcut);
  }, [openConversationSearch, selectedChatId]);
  useEffect(() => {
    if (!conversationSearchOpen || !searchTargetMessageId || !selectedChatId) return;
    const chatId = selectedChatId;
    const messageId = searchTargetMessageId;
    const request = ++searchScrollPositionRequestRef.current;
    const index = messageWindow.findIndex((cursor) => cursor.id === messageId);
    if (index < 0) return;

    positionMessageIndex(index, "center", "conversation-search-result", "auto");
    let frame = 0;
    let attempts = 0;
    const revealTarget = () => {
      if (request !== searchScrollPositionRequestRef.current || selectedChatIdRef.current !== chatId) return;
      const stream = messageStreamRef.current;
      const row = stream && [...stream.querySelectorAll<HTMLElement>("[data-message-id]")]
        .find((element) => element.dataset.messageId === messageId);
      if (stream && row) {
        const streamRect = stream.getBoundingClientRect();
        const rowRect = row.getBoundingClientRect();
        stream.scrollTop += rowRect.top - streamRect.top - (stream.clientHeight - rowRect.height) / 2;
        return;
      }
      if (attempts++ < 8) frame = window.requestAnimationFrame(revealTarget);
    };
    frame = window.requestAnimationFrame(() => {
      frame = window.requestAnimationFrame(revealTarget);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [conversationSearchOpen, messageRecordsVersion, messageWindow, positionMessageIndex, searchTargetMessageId, selectedChatId]);
  const virtualItems = virtualizer.getVirtualItems();
  useLayoutEffect(() => {
    if (!isChatScrollTraceEnabled()) return;
    const stream = messageStreamRef.current;
    const virtualList = stream?.querySelector<HTMLElement>(".virtual-messages");
    const virtualListParent = virtualList?.parentElement;
    const listGeometry = virtualList ? {
      cssHeight: virtualList.style.height,
      domHeight: virtualList.getBoundingClientRect().height,
      flexShrink: getComputedStyle(virtualList).flexShrink,
      scrollHeight: virtualList.scrollHeight,
      parentHeight: virtualListParent?.getBoundingClientRect().height ?? null,
      parentMinHeight: virtualListParent ? getComputedStyle(virtualListParent).minHeight : null,
    } : null;
    const previous = previousVirtualMetricsRef.current;
    const metrics = virtualItems.map((item) => {
      const cursor = messageWindow[item.index];
      const messageId = cursor?.id ?? "<missing-cursor>";
      const node = stream?.querySelector<HTMLElement>(`[data-index="${item.index}"]`);
      const recordPresent = messageRecordsRef.current.has(messageId);
      const domHeight = node?.getBoundingClientRect().height ?? null;
      const metric = { start: item.start, size: item.size, end: item.end };
      const prior = previous.get(messageId);
      if (prior && (prior.start !== metric.start || prior.size !== metric.size || prior.end !== metric.end)) {
        console.debug("[chat-virtual-measurement-change]", { messageId, index: item.index, previous: prior, next: metric, domHeight });
      }
      previous.set(messageId, metric);
      return {
        messageId,
        index: item.index,
        virtualKey: String(item.key),
        start: item.start,
        size: item.size,
        end: item.end,
        domHeight,
        recordPresent,
        contentPresent: Boolean(node?.querySelector("article,[role=note]")),
      };
    });
    const range = virtualItems.length ? {
      startIndex: virtualItems[0]?.index ?? null,
      endIndex: virtualItems[virtualItems.length - 1]?.index ?? null,
    } : null;
    console.debug("[chat-virtual-window]", {
      chatKeyLength: selectedChatId.length,
      reactWindowCount: messageWindow.length,
      recordCacheCount: messageRecordsRef.current.size,
      virtualItemCount: virtualItems.length,
      range,
      totalVirtualHeight: virtualizer.getTotalSize(),
      listGeometry,
      scrollTop: stream ? Math.round(stream.scrollTop) : null,
      scrollHeight: stream ? Math.round(stream.scrollHeight) : null,
      clientHeight: stream ? Math.round(stream.clientHeight) : null,
      items: metrics,
    });
  }, [messageRecordsVersion, messageWindow, selectedChatId, virtualItems, virtualizer]);
  useEffect(() => {
    if (!isChatScrollTraceEnabled() || !selectedChatId) return;
    let active = true;
    const chatId = selectedChatId;
    const generation = messageChatGenerationRef.current;
    void invoke<number>("get_chat_message_count", { chatId }).then((sqliteCount) => {
      if (active && selectedChatIdRef.current === chatId && messageChatGenerationRef.current === generation) {
        console.debug("[chat-virtual-sqlite-count]", {
          chatKeyLength: chatId.length,
          generation,
          sqliteCount,
          reactWindowCount: messageWindowRef.current.length,
          recordCacheCount: messageRecordsRef.current.size,
        });
      }
    }).catch((error: unknown) => console.debug("[chat-virtual-sqlite-count] failed", String(error)));
    return () => { active = false; };
  }, [selectedChatId]);
  const visibleMessageIds = useMemo(() => {
    const indices = virtualItems.map((item) => item.index);
    if (indices.length && indices[0] > 0) indices.unshift(indices[0] - 1);
    return [...new Set(indices.map((index) => messageWindow[index]?.id).filter((id): id is string => Boolean(id)))];
  }, [messageWindow, virtualItems]);
  const visibleMessageIdsKey = visibleMessageIds.join("\u001f");

  const sharedWindowKey = messageWindow.map((message) => message.id).join("\u001f");
  useEffect(() => {
    if (conversationTab !== "shared" || !selectedChatId) return;
    const request = ++sharedFilesRequest.current;
    const ids = messageWindow.map((message) => message.id);
    setSharedFiles([]);
    setSharedFileCursor(messageWindow[0] ?? null);
    setHasMoreSharedFiles(ids.length > 0 && hasOlderMessages);
    if (!ids.length) {
      setIsLoadingSharedFiles(false);
      setSharedFilesIssue("");
      return;
    }
    setIsLoadingSharedFiles(true);
    setSharedFilesIssue("");
    const chatId = selectedChatId;
    const batches: string[][] = [];
    for (let index = 0; index < ids.length; index += 40) batches.push(ids.slice(index, index + 40));
    void Promise.all(batches.map((batch) => invoke<Message[]>("get_messages_by_ids", { chatId, ids: batch })))
      .then((pages) => {
        if (sharedFilesRequest.current !== request || selectedChatIdRef.current !== chatId) return;
        setSharedFiles(mergeSharedFiles([], sharedFilesFromMessages(pages.flat())));
      })
      .catch(() => {
        if (sharedFilesRequest.current === request && selectedChatIdRef.current === chatId) {
          setSharedFilesIssue(t("chat-screen.loadingLocalFiles"));
          setSharedFiles([]);
        }
      })
      .finally(() => {
        if (sharedFilesRequest.current === request) setIsLoadingSharedFiles(false);
      });
    return () => { sharedFilesRequest.current += 1; };
  }, [conversationTab, hasOlderMessages, selectedChatId, sharedWindowKey]);

  const loadMoreSharedFiles = useCallback(async () => {
    if (!selectedChatId || !sharedFileCursor || !hasMoreSharedFiles || isLoadingMoreSharedFiles) return;
    const request = ++sharedFilesRequest.current;
    const chatId = selectedChatId;
    setIsLoadingMoreSharedFiles(true);
    setSharedFilesIssue("");
    try {
      const page = await invoke<MessageIdPage>("load_older_message_ids", {
        chatId,
        beforeCreatedAt: sharedFileCursor.createdAt,
        beforeId: sharedFileCursor.id,
      });
      if (sharedFilesRequest.current !== request || selectedChatIdRef.current !== chatId) return;
      if (!page.items.length) {
        setHasMoreSharedFiles(false);
        return;
      }
      const batches: string[][] = [];
      for (let index = 0; index < page.items.length; index += 40) {
        batches.push(page.items.slice(index, index + 40).map((message) => message.id));
      }
      const records = await Promise.all(batches.map((ids) =>
        invoke<Message[]>("get_messages_by_ids", { chatId, ids }),
      ));
      if (sharedFilesRequest.current !== request || selectedChatIdRef.current !== chatId) return;
      setSharedFiles((current) => mergeSharedFiles(current, sharedFilesFromMessages(records.flat())));
      setSharedFileCursor(page.items[0] ?? null);
      setHasMoreSharedFiles(page.hasMoreOlder);
    } catch {
      if (sharedFilesRequest.current === request && selectedChatIdRef.current === chatId) {
        setSharedFilesIssue(t("chat-screen.olderMessagesUnavailable"));
      }
    } finally {
      if (sharedFilesRequest.current === request) setIsLoadingMoreSharedFiles(false);
    }
  }, [hasMoreSharedFiles, isLoadingMoreSharedFiles, selectedChatId, sharedFileCursor]);
  const lastMessageRecordsRefreshVersionRef = useRef(messageRecordsRefreshVersion);
  useEffect(() => {
    if (!selectedChatId || visibleMessageIds.length === 0) return;
    const chatId = selectedChatId;
    const generation = messageChatGenerationRef.current;
    const forceRefresh = lastMessageRecordsRefreshVersionRef.current !== messageRecordsRefreshVersion;
    lastMessageRecordsRefreshVersionRef.current = messageRecordsRefreshVersion;
    const requestedIds = [...visibleMessageIds];
    const missingIds = requestedIds.filter((id) => {
      const pendingKey = `${generation}\u001f${chatId}\u001f${id}`;
      return (forceRefresh || !messageRecordsRef.current.has(id)) && !pendingMessageRecordIdsRef.current.has(pendingKey);
    });
    if (!missingIds.length) return;
    if (isChatScrollTraceEnabled()) console.debug("[chat-hydration]", {
      phase: "request",
      chatKeyLength: chatId.length,
      generation,
      windowCount: messageWindow.length,
      visibleCount: requestedIds.length,
      cachedCount: messageRecordsRef.current.size,
      requestedCount: missingIds.length,
      forceRefresh,
    });
    for (let start = 0; start < missingIds.length; start += 40) {
      const batch = missingIds.slice(start, start + 40);
      const pendingKeys = batch.map((id) => `${generation}\u001f${chatId}\u001f${id}`);
      pendingKeys.forEach((key) => pendingMessageRecordIdsRef.current.add(key));
      void invoke<Message[]>("get_messages_by_ids", { chatId, ids: batch }).then((records) => {
        if (selectedChatIdRef.current !== chatId || messageChatGenerationRef.current !== generation) {
          if (isChatScrollTraceEnabled()) console.debug("[chat-hydration]", { phase: "discard-stale", generation, returnedCount: records.length });
          return;
        }
        const returnedIds = new Set(records.map((message) => message.id));
        const missingFromSqlite = batch.filter((id) => !returnedIds.has(id));
        const reconciledRecords = reconcilePendingMessageReactions(records, messageRecordsRef.current, pendingReactionKeysRef.current);
        messageRecordsRef.current = mergeBoundedMessageRecords(
          messageRecordsRef.current,
          reconciledRecords,
          requestedIds,
          MAX_MESSAGE_RECORDS,
        );
        if (isChatScrollTraceEnabled()) console.debug("[chat-hydration]", {
          phase: "resolved",
          generation,
          requestedCount: batch.length,
          returnedCount: records.length,
          missingCount: missingFromSqlite.length,
          cacheCount: messageRecordsRef.current.size,
          missingIds: missingFromSqlite,
        });
        setMessageRecordsVersion((version) => version + 1);
      }).catch((error: unknown) => {
        if (selectedChatIdRef.current === chatId && messageChatGenerationRef.current === generation && isChatScrollTraceEnabled()) {
          console.debug("[chat-hydration]", { phase: "failed", generation, requestedCount: batch.length, error: String(error) });
        }
      }).finally(() => pendingKeys.forEach((key) => pendingMessageRecordIdsRef.current.delete(key)));
    }
  }, [messageRecordsRefreshVersion, messageWindow.length, selectedChatId, visibleMessageIds, visibleMessageIdsKey]);
  useEffect(() => { chatsRef.current = chats; }, [chats]);
  useEffect(() => {
    if (!mainWindowPresented) return;
    if (skipInitialPresenceWatch && !skippedInitialPresenceWatch.current) {
      skippedInitialPresenceWatch.current = true;
      return;
    }
    if (authStatus !== "authenticated") {
      clearPresence();
      return;
    }
    if (!presenceListenerReady || !presenceUserIds.length) return;
    let active = true;
    let retryTimer: number | undefined;
    let attempt = 0;
    const retryDelays = [1_500, 5_000, 15_000];
    const watch = () => {
      void invoke<{ presence: ChatStartupSnapshot["cachedPresence"] }>("watch_chat_presence", { userIds: presenceUserIds })
        .then(({ presence }) => {
          if (active && detachedChatId) usePresenceStore.getState().applyUpdates(presence);
        })
        .catch(() => {
          if (!active || attempt >= retryDelays.length) return;
          retryTimer = window.setTimeout(() => {
            attempt += 1;
            watch();
          }, retryDelays[attempt]);
        });
    };
    watch();
    return () => {
      active = false;
      if (retryTimer !== undefined) window.clearTimeout(retryTimer);
    };
  // The stable joined key prevents refreshing previews from re-requesting the same roster.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [authStatus, clearPresence, detachedChatId, mainWindowPresented, presenceListenerReady, presenceUserKey, skipInitialPresenceWatch]);

  const loadChatMembers = useCallback(async (chatId: string) => {
    const requestId = ++membersRequestId.current;
    setIsLoadingMembers(true);
    setMembersIssue(null);
    setChatMemberActionIssue(null);
    try {
      const members = await invoke<ChatMember[]>("get_chat_members", { chatId });
      if (requestId === membersRequestId.current) setChatMembers(members);
    } catch (error) {
      if (requestId !== membersRequestId.current) return;
      reportError(error, setMembersIssue);
    } finally {
      if (requestId === membersRequestId.current) setIsLoadingMembers(false);
    }
  }, []);

  const openChatMembers = useCallback(() => {
    if (!selectedChat) return;
    setMembersDialogChatId(selectedChat.id);
    setChatMembers([]);
    void loadChatMembers(selectedChat.id);
  }, [loadChatMembers, selectedChat]);

  const closeChatMembers = useCallback(() => {
    membersRequestId.current += 1;
    setMembersDialogChatId("");
    setChatMembers([]);
    setMembersIssue(null);
    setChatMemberActionIssue(null);
    setRemovingChatMemberId(null);
    setAddingChatMemberId(null);
    setIsLoadingMembers(false);
  }, []);

  const removeGroupChatMember = useCallback(async (userId: string) => {
    const chatId = membersDialogChatId;
    if (!chatId || !userId || removingChatMemberId || addingChatMemberId) return;
    setRemovingChatMemberId(userId);
    setChatMemberActionIssue(null);
    try {
      await invoke<void>("remove_group_chat_member", { chatId, userId });
      if (membersDialogChatId === chatId) {
        const normalize = (value: string) => value.trim().replace(/^8:orgid:/i, "").toLocaleLowerCase();
        setChatMembers((current) => current.filter((member) => !member.userId || normalize(member.userId) !== normalize(userId)));
      }
    } catch (error) {
      const actionIssue = readIssue(error);
      if (isReauthenticationIssue(actionIssue)) useAuthStore.getState().requireReauthentication(actionIssue);
      else if (membersDialogChatId === chatId) setChatMemberActionIssue(actionIssue);
    } finally {
      setRemovingChatMemberId(null);
    }
  }, [addingChatMemberId, membersDialogChatId, removingChatMemberId]);

  const addGroupChatMember = useCallback(async (person: DirectoryPerson, shareHistory: boolean, addAsGuest: boolean) => {
    const chatId = membersDialogChatId;
    if (!chatId || !person.id || addingChatMemberId || removingChatMemberId) return false;
    setAddingChatMemberId(person.id);
    setChatMemberActionIssue(null);
    try {
      await invoke<void>("add_group_chat_member", { chatId, userId: person.id, shareHistory, addAsGuest });
      if (membersDialogChatId === chatId) {
        const normalize = (value: string) => value.trim().replace(/^8:orgid:/i, "").toLocaleLowerCase();
        setChatMembers((current) => current.some((member) => member.userId && normalize(member.userId) === normalize(person.id))
          ? current
          : [...current, { id: null, userId: person.id, displayName: person.displayName, roles: addAsGuest ? ["guest"] : ["owner"] }]);
      }
      return true;
    } catch (error) {
      const actionIssue = readIssue(error);
      if (isReauthenticationIssue(actionIssue)) useAuthStore.getState().requireReauthentication(actionIssue);
      else if (membersDialogChatId === chatId) setChatMemberActionIssue(actionIssue);
      return false;
    } finally {
      setAddingChatMemberId(null);
    }
  }, [addingChatMemberId, membersDialogChatId, removingChatMemberId]);

  const closeNewChat = useCallback(() => setNewChatOpen(false), []);

  const loadSavedMessages = useCallback(async () => {
    const requestId = ++savedMessagesRequestId.current;
    setIsLoadingSavedMessages(true);
    setSavedMessagesIssue(null);
    try {
      const items = await invoke<SavedMessage[]>("list_saved_messages");
      if (requestId !== savedMessagesRequestId.current) return;
      setSavedMessages(items);
      setSavedMessageIds(Object.fromEntries(
        items.map((item) => [savedMessageKey(item.conversationId, item.messageId), true]),
      ));
      return items;
    } catch (error) {
      if (requestId !== savedMessagesRequestId.current) return;
      reportError(error, setSavedMessagesIssue);
      return null;
    } finally {
      if (requestId === savedMessagesRequestId.current) setIsLoadingSavedMessages(false);
    }
  }, []);

  const openSavedMessages = useCallback(() => {
    setSavedMessagesOpen(true);
    void loadSavedMessages();
  }, [loadSavedMessages]);

  const closeSavedMessages = useCallback(() => {
    savedMessagesRequestId.current += 1;
    setSavedMessagesOpen(false);
    setSavedMessages([]);
    setSavedMessagesIssue(null);
    setIsLoadingSavedMessages(false);
  }, []);

  const loadMentions = useCallback(async () => {
    const requestId = ++mentionsRequestId.current;
    setIsLoadingMentions(true);
    setMentionsIssue(null);
    try {
      const items = await invoke<Mention[]>("list_mentions");
      if (requestId === mentionsRequestId.current) setMentions(items);
    } catch (error) {
      if (requestId === mentionsRequestId.current) reportError(error, setMentionsIssue);
    } finally {
      if (requestId === mentionsRequestId.current) setIsLoadingMentions(false);
    }
  }, []);

  const openMentions = useCallback(() => {
    setMentionsOpen(true);
    void loadMentions();
  }, [loadMentions]);

  const closeMentions = useCallback(() => {
    mentionsRequestId.current += 1;
    setMentionsOpen(false);
    setMentions([]);
    setMentionsIssue(null);
    setIsLoadingMentions(false);
    setMarkingMentionMessageId(null);
    setIsMarkingAllMentionsRead(false);
    setOpeningMentionMessageId(null);
  }, []);

  const markMentionRead = useCallback(async (mention: Mention) => {
    if (markingMentionMessageId) return;
    setMarkingMentionMessageId(mention.messageId);
    setMentionsIssue(null);
    try {
      await invoke<void>("mark_mention_read", { messageId: mention.messageId });
      setMentions((current) => current.map((item) => item.messageId === mention.messageId
        ? { ...item, isRead: true }
        : item));
    } catch (error) {
      reportError(error, setMentionsIssue);
    } finally {
      setMarkingMentionMessageId(null);
    }
  }, [markingMentionMessageId]);

  const markAllMentionsRead = useCallback(async () => {
    if (isMarkingAllMentionsRead) return;
    setIsMarkingAllMentionsRead(true);
    setMentionsIssue(null);
    try {
      await invoke<void>("mark_all_mentions_read");
      setMentions((current) => current.map((item) => ({ ...item, isRead: true })));
    } catch (error) {
      reportError(error, setMentionsIssue);
    } finally {
      setIsMarkingAllMentionsRead(false);
    }
  }, [isMarkingAllMentionsRead]);

  const setMessageSaved = useCallback(async (
    conversationId: string,
    rootId: string,
    messageId: string,
    saved: boolean,
  ) => {
    const key = savedMessageKey(conversationId, messageId);
    if (savingMessageKeyRef.current || messageMutationTokensRef.current.has(messageId)
      || hasPendingReactionMutation(pendingReactionKeysRef.current, conversationId, messageId)) return;
    const wasSaved = Boolean(savedMessageIds[key]);
    if (wasSaved === saved) return;
    const mutationToken = crypto.randomUUID();
    const removedItems = saved ? [] : savedMessages.filter((item) =>
      savedMessageKey(item.conversationId, item.messageId) === key,
    );
    savingMessageKeyRef.current = key;
    messageMutationTokensRef.current.set(messageId, mutationToken);
    setSavingMessageKey(key);
    setSavedActionIssue(null);
    setSavedMessageIds((current) => {
      if (saved) return { ...current, [key]: true };
      const next = { ...current };
      delete next[key];
      return next;
    });
    if (!saved) {
      setSavedMessages((current) => current.filter((item) =>
        savedMessageKey(item.conversationId, item.messageId) !== key,
      ));
    }
    const rollbackSavedState = () => {
      setSavedMessageIds((current) => {
        if (wasSaved) return { ...current, [key]: true };
        const next = { ...current };
        delete next[key];
        return next;
      });
      if (removedItems.length) {
        setSavedMessages((current) => {
          const byKey = new Map(current.map((item) => [savedMessageKey(item.conversationId, item.messageId), item]));
          for (const item of removedItems) byKey.set(savedMessageKey(item.conversationId, item.messageId), item);
          return [...byKey.values()].sort((left, right) => right.savedAt.localeCompare(left.savedAt));
        });
      }
    };
    try {
      await invoke<void>("set_saved_message", { conversationId, rootId, messageId, saved });
      if (saved && savedMessagesOpen) {
        await loadSavedMessages();
      }
    } catch (error) {
      const actionIssue = readIssue(error);
      if (isMutationOutcomeUncertain(actionIssue.code)) {
        const serverItems = await loadSavedMessages();
        if (serverItems) {
          const serverSaved = serverItems.some((item) =>
            savedMessageKey(item.conversationId, item.messageId) === key,
          );
          if (serverSaved === saved) {
            setSavedActionIssue(null);
            return;
          }
          setSavedActionIssue(actionIssue);
          return;
        }
        rollbackSavedState();
        setSavedActionIssue({
          code: "saved_message_unconfirmed",
          message: t("chat-screen.savedStatusUnknown"),
        });
        return;
      }
      rollbackSavedState();
      if (isReauthenticationIssue(actionIssue)) useAuthStore.getState().requireReauthentication(actionIssue);
      setSavedActionIssue(actionIssue);
    } finally {
      savingMessageKeyRef.current = null;
      if (messageMutationTokensRef.current.get(messageId) === mutationToken) {
        messageMutationTokensRef.current.delete(messageId);
      }
      setSavingMessageKey(null);
    }
  }, [loadSavedMessages, savedMessageIds, savedMessages, savedMessagesOpen]);

  const createChat = useCallback(async (recipients: string[], guestRecipients: string[], topic: string | null) => {
    if (creatingChatRef.current) return;
    creatingChatRef.current = true;
    setIsCreatingChat(true);
    setNewChatIssue(null);
    try {
      const created = await invoke<Conversation>("create_chat", { input: { recipients, guestRecipients, topic } });
      const existing = chatsRef.current.find((chat) => chat.id === created.id);
      const nextChats = mergeConversations(chatsRef.current, [
        existing
          ? { ...created, preview: existing.preview, lastMessageAt: existing.lastMessageAt }
          : created,
      ]);
      chatsRef.current = nextChats;
      setChats(nextChats);
      requestChatSyncScan();
      setSelectedChatId(created.id);
      setNewChatOpen(false);
      setIssue(null);
    } catch (error) {
      reportError(error, setNewChatIssue, true);
    } finally {
      creatingChatRef.current = false;
      setIsCreatingChat(false);
    }
  }, [setSelectedChatId]);

  const openProfileChat = useCallback(async (person: ProfileChatTarget, accountId = profileChatAccountId()) => {
    const chat = await resolveProfileChat(person, accountId, chatsRef.current);
    if (detachedChatId && chat.id !== detachedChatId) {
      await invoke("open_chat_window", { chatId: chat.id });
      closeMentionProfile();
      return;
    }
    if (!chatsRef.current.some(({ id }) => id === chat.id)) {
      const next = mergeConversations(chatsRef.current, [chat]);
      chatsRef.current = next;
      setChats(next);
      requestChatSyncScan(chat.id);
    }
    setSelectedChatId(chat.id);
    closeMentionProfile();
  }, [closeMentionProfile, detachedChatId, setSelectedChatId]);

  useEffect(() => {
    const request = profileHoverActionRequest;
    if (!request || handledProfileHoverActionRef.current === request.requestId) return;
    handledProfileHoverActionRef.current = request.requestId;
    setChatActionIssue(null);
    void (async () => {
      try {
        await openProfileChat(request.person, request.accountId);
      } catch (error) {
        setChatActionIssue(readIssue(error));
      } finally {
        onProfileHoverActionHandled(request.requestId);
      }
    })();
  }, [profileHoverActionRequest?.requestId, openProfileChat, onProfileHoverActionHandled]);

  const renameGroupChat = useCallback(async (topic: string) => {
    const target = renameChatTarget;
    if (!target || renamingChatRef.current || pendingChatMutationIdsRef.current.has(target.chatId)) return;
    const previous = chatsRef.current.find((chat) => chat.id === target.chatId);
    if (!previous) return;
    pendingChatMutationIdsRef.current.add(target.chatId);
    renamingChatRef.current = true;
    const optimistic = chatsRef.current.map((chat) => chat.id === target.chatId ? { ...chat, title: topic } : chat);
    chatsRef.current = optimistic;
    setChats(optimistic);
    setIsRenamingChat(true);
    setRenameChatIssue(null);
    try {
      const updated = await invoke<Conversation>("rename_group_chat", { chatId: target.chatId, topic });
      const nextChats = chatsRef.current.map((chat) => chat.id === updated.id ? { ...chat, title: updated.title } : chat);
      chatsRef.current = nextChats;
      setChats(nextChats);
      setRenameChatTarget(null);
    } catch (error) {
      const issue = readIssue(error);
      if (isMutationOutcomeUncertain(issue.code)) {
        try {
          const confirmed = await invoke<Conversation>("refresh_chat_details", { chatId: target.chatId });
          const reconciled = chatsRef.current.map((chat) => chat.id === confirmed.id
            ? { ...chat, title: confirmed.title, preview: confirmed.preview || chat.preview, lastMessageAt: confirmed.lastMessageAt ?? chat.lastMessageAt }
            : chat);
          chatsRef.current = reconciled;
          setChats(reconciled);
          if (confirmed.title === topic) {
            setRenameChatTarget(null);
            setRenameChatIssue(null);
            return;
          }
          setRenameChatIssue(issue);
          return;
        } catch (reconciliationError) {
          const reconciliationIssue = readIssue(reconciliationError, true);
          if (isReauthenticationIssue(reconciliationIssue)) useAuthStore.getState().requireReauthentication(reconciliationIssue);
        }
      }
      const restored = chatsRef.current.map((chat) => chat.id === target.chatId && chat.title === topic ? previous : chat);
      chatsRef.current = restored;
      setChats(restored);
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      else setRenameChatIssue(issue);
    } finally {
      renamingChatRef.current = false;
      pendingChatMutationIdsRef.current.delete(target.chatId);
      setIsRenamingChat(false);
    }
  }, [renameChatTarget]);

  const searchDirectoryPeople = useCallback(async (query: string) => {
    try {
      return await invoke<DirectoryPerson[]>("search_directory_people", { query });
    } catch (error) {
      const searchIssue = readIssue(error);
      if (isReauthenticationIssue(searchIssue)) {
        useAuthStore.getState().requireReauthentication(searchIssue);
      }
      throw error;
    }
  }, []);

  const applyChatList = useCallback((page: ConversationPage, replace = false, preferredChatId?: string | null, preserveRemoteHasMore = false) => {
    const previousById = new Map(chatsRef.current.map((chat) => [chat.id, chat]));
    const items = page.items.map((entry) => {
      const chat = isMeetingConversation(entry) && entry.chatType !== "meeting"
        ? { ...entry, chatType: "meeting" }
        : entry;
      if (chat.isUnread === false) locallyReadChatIdsRef.current.delete(chat.id);
      const previous = previousById.get(chat.id);
      if (!previous) {
        if (manualUnreadChatIdsRef.current.has(chat.id) || incomingUnreadChatIdsRef.current.has(chat.id)) return { ...chat, isUnread: true };
        if (locallyReadChatIdsRef.current.has(chat.id)) return { ...chat, isUnread: false };
        return chat;
      }
      const preservesPeer = chat.chatType === "oneOnOne"
        && chat.title === "Chat individual"
        && previous.avatarMembers[0]?.displayName
        && previous.avatarMembers[0].userId === chat.avatarMembers[0]?.userId;
      return {
        ...mergeConversationMetadata(previous, chat),
        isUnread: manualUnreadChatIdsRef.current.has(chat.id) || incomingUnreadChatIdsRef.current.has(chat.id)
          ? true
          : locallyReadChatIdsRef.current.has(chat.id) ? false : chat.isUnread ?? previous.isUnread,
        ...(preservesPeer ? { title: previous.title, avatarMembers: previous.avatarMembers } : {}),
      };
    });
    const retainedIds = new Set<string>(sectionsHydratedRef.current ? sectionChatIdsRef.current : []);
    const pageIds = new Set(items.map((chat) => chat.id));
    const selectedChat = chatsRef.current.find((chat) => chat.id === selectedChatIdRef.current);
    if (selectedChat && !isMeetingConversation(selectedChat)) retainedIds.add(selectedChat.id);
    const retained = replace
      ? chatsRef.current
        .filter((chat) => retainedIds.has(chat.id) && !pageIds.has(chat.id))
        // A refresh establishes a new provider catalog snapshot. Cached rows
        // retained for sections/current selection must not keep ranks from the
        // previous snapshot and jump ahead of the new first page.
        .map((chat) => ({ ...chat, catalogOrder: null }))
      : chatsRef.current;
    const nextChats = mergeConversations(retained, items);
    chatsRef.current = nextChats;
    setChats(nextChats);
    if (!preserveRemoteHasMore) {
      hasMoreChatsRef.current = page.hasMore;
      setHasMoreChats(page.hasMore);
    }
    const current = selectedChatIdRef.current;
    if (preferredChatId && nextChats.some((chat) => chat.id === preferredChatId)) setSelectedChatId(preferredChatId);
    else if (!current && nextChats[0]) setSelectedChatId(nextChats[0].id);
    else if (current && !nextChats.some((chat) => chat.id === current) && nextChats[0]) setSelectedChatId(nextChats[0].id);
  }, [setSelectedChatId]);

  useEffect(() => {
    if (detachedChatId || !skipStartupCatalogRequest || !mainWindowPresented || !profileCacheSafe || authStatus !== "authenticated") return;
    let active = true;
    const unlisten = listenForChatCatalogReady(() => {
      void invoke<ConversationPage>("list_cached_chats").then((page) => {
        if (active) applyChatList(page, true);
      }).catch(() => {});
    });
    return () => { active = false; unlisten(); };
  }, [applyChatList, authStatus, detachedChatId, mainWindowPresented, profileCacheSafe, skipStartupCatalogRequest]);

  const markChatUnread = useCallback(async (chatId: string, lastMessageReadDateTime?: string) => {
    if (markingChatReadStateId) return;
    setChatActionIssue(null);
    setMarkingChatReadStateId(chatId);
    const previousUnread = chatsRef.current.find((chat) => chat.id === chatId)?.isUnread ?? null;
    const previousSelectedChatId = selectedChatIdRef.current;
    manualUnreadChatIdsRef.current.add(chatId);
    incomingUnreadChatIdsRef.current.delete(chatId);
    locallyReadChatIdsRef.current.delete(chatId);
    const optimisticChats = chatsRef.current.map((chat) => chat.id === chatId ? { ...chat, isUnread: true } : chat);
    chatsRef.current = optimisticChats;
    setChats(optimisticChats);
    let movedToChatId = "";
    if (previousSelectedChatId === chatId) {
      movedToChatId = optimisticChats.find((chat) => chat.id !== chatId)?.id ?? "";
      setSelectedChatId(movedToChatId);
    }
    try {
      if (lastMessageReadDateTime) {
        await invoke<void>("mark_chat_unread_from_message", { chatId, lastMessageReadDateTime });
      } else {
        await invoke<void>("mark_chat_unread", { chatId });
      }
    } catch (error) {
      const issue = readIssue(error);
      let serverUnread: boolean | undefined;
      if (isMutationOutcomeUncertain(issue.code)) {
        try {
          const states = await invoke<ChatUnreadState[]>("get_chat_unread_states", { chatIds: [chatId] });
          const state = states.find((item) => item.chatId === chatId);
          serverUnread = state?.isUnread ?? undefined;
        } catch (reconciliationError) {
          const reconciliationIssue = readIssue(reconciliationError);
          if (isReauthenticationIssue(reconciliationIssue)) useAuthStore.getState().requireReauthentication(reconciliationIssue);
        }
      }

      if (issue.code === "local_store" || serverUnread === true) {
        // Graph accepted the mark-unread operation, or its authoritative read
        // confirms it, so preserve the optimistic unread state.
        if (serverUnread === true) setChatActionIssue(null);
        else setChatActionIssue(issue);
        return;
      }

      const rolledBackChats = chatsRef.current.map((chat) => chat.id === chatId ? { ...chat, isUnread: previousUnread } : chat);
      chatsRef.current = rolledBackChats;
      setChats(rolledBackChats);
      manualUnreadChatIdsRef.current.delete(chatId);
      if (previousSelectedChatId === chatId && selectedChatIdRef.current === movedToChatId) {
        setSelectedChatId(chatId);
      }
      if (isReauthenticationIssue(issue)) {
        useAuthStore.getState().requireReauthentication(issue);
        setChatActionIssue(null);
      } else if (isMutationOutcomeUncertain(issue.code)) {
        setChatActionIssue({
          code: "chat_unread_unconfirmed",
          message: serverUnread === false
            ? t("chat-screen-labels.markUnreadFailed")
            : t("chat-screen-labels.markUnreadUnconfirmed"),
        });
      } else {
        setChatActionIssue(issue);
      }
    } finally {
      setMarkingChatReadStateId(null);
    }
  }, [markingChatReadStateId, setSelectedChatId, t]);

  const openMentionConversation = useCallback(async (mention: Mention) => {
    if (openingMentionMessageId) return;
    if (mention.kind === "channel" || mention.kind === "team") {
      if (!mention.threadId.startsWith("19:") || !mention.threadId.endsWith("@thread.tacv2")) return;
      setOpeningMentionMessageId(mention.messageId);
      setMentionsIssue(null);
      closeMentions();
      onOpenChannelMention(mention.threadId);
      return;
    }
    if (mention.threadId.endsWith("@thread.tacv2")) return;
    setOpeningMentionMessageId(mention.messageId);
    setMentionsIssue(null);
    let conversation = chatsRef.current.find((chat) => chat.id === mention.threadId);
    let acquiredPaginationLock = false;
    try {
      if (!conversation && hasMoreChatsRef.current) {
        if (loadingMoreChatsRef.current) {
          setMentionsIssue(readAppError({ code: "chat_list_busy" }));
          return;
        }
        loadingMoreChatsRef.current = true;
        acquiredPaginationLock = true;
        setIsLoadingMoreChats(true);
        for (let pageIndex = 0; pageIndex < 10 && hasMoreChatsRef.current && !conversation; pageIndex += 1) {
          const page = await invoke<ConversationPage>("load_more_chats");
          applyChatList(page);
          requestChatSyncScan();
          conversation = page.items.find((chat) => chat.id === mention.threadId);
          if (page.items.length === 0) break;
        }
      }
      if (!conversation) {
        setMentionsIssue({
          code: "mention_conversation_not_loaded",
          message: t("chat-screen-labels.mentionChatMissing"),
        });
        return;
      }
      closeMentions();
      setSelectedChatId(conversation.id);
    } catch (error) {
      reportError(error, setMentionsIssue);
    } finally {
      if (acquiredPaginationLock) {
        loadingMoreChatsRef.current = false;
        setIsLoadingMoreChats(false);
      }
      setOpeningMentionMessageId(null);
    }
  }, [applyChatList, closeMentions, onOpenChannelMention, openingMentionMessageId, setSelectedChatId]);

  const loadChatUnreadStates = useCallback(async () => {
    if (isLoadingUnreadStates) return;
    const unknownChats = chatsRef.current.filter((chat) => chat.isUnread === null).slice(0, 200);
    if (unknownChats.length === 0) {
      setUnreadStateIssue(null);
      return;
    }
    const session = useAuthStore.getState();
    if (session.status !== "authenticated") {
      setUnreadStateIssue({
        code: "unread_session_unconfirmed",
        message: session.status === "checking"
          ? t("chat-screen-labels.sessionChecking")
          : t("chat-screen-labels.sessionUnconfirmed"),
      });
      return;
    }

    const requestId = ++unreadRequestId.current;
    setIsLoadingUnreadStates(true);
    setUnreadStateIssue(null);
    try {
      const states = await invoke<ChatUnreadState[]>("get_chat_unread_states", {
        chatIds: unknownChats.map((chat) => chat.id),
      });
      if (requestId !== unreadRequestId.current) return;
      const stateByChatId = new Map(states.map((item) => [item.chatId, item.isUnread]));
      const nextChats = chatsRef.current.map((chat) => {
        const isUnread = stateByChatId.get(chat.id);
        return chat.isUnread === null && isUnread != null ? { ...chat, isUnread } : chat;
      });
      chatsRef.current = nextChats;
      setChats(nextChats);
      if (nextChats.some((chat) => chat.isUnread === null)) {
        setUnreadStateIssue({
          ...readAppError({ code: "unread_state_partial" }),
        });
      }
    } catch (error) {
      if (requestId !== unreadRequestId.current) return;
      const issue = readAppError(error, t("chat-screen.graphReadStatusFailed"));
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      setUnreadStateIssue(issue);
    } finally {
      if (requestId === unreadRequestId.current) setIsLoadingUnreadStates(false);
    }
  }, [isLoadingUnreadStates]);

  const loadChatUnreadStatesRef = useRef(loadChatUnreadStates);
  loadChatUnreadStatesRef.current = loadChatUnreadStates;
  const automaticUnreadLookupKey = useMemo(() => {
    const unknownChatIds = chats.filter((chat) => chat.isUnread === null).map((chat) => chat.id);
    return unknownChatIds.length > 0 ? JSON.stringify([currentAccountId, unknownChatIds]) : "";
  }, [chats, currentAccountId]);
  const automaticUnreadLookupKeyRef = useRef("");

  useEffect(() => {
    if (!mainWindowPresented || isLoadingChats || isLoadingUnreadStates
      || !profileReady || !profileCacheSafe || authStatus !== "authenticated") {
      if (authStatus !== "authenticated" || !profileReady || !profileCacheSafe) {
        automaticUnreadLookupKeyRef.current = "";
      }
      return;
    }
    if (!automaticUnreadLookupKey || automaticUnreadLookupKeyRef.current === automaticUnreadLookupKey) return;

    // Read state is auxiliary to the cached chat list. Resolve it after the
    // list is visible, and only once per set of chats so unresolved Graph
    // values cannot create a retry loop or block opening the conversation.
    automaticUnreadLookupKeyRef.current = automaticUnreadLookupKey;
    void loadChatUnreadStatesRef.current();
  }, [
    authStatus,
    automaticUnreadLookupKey,
    isLoadingChats,
    isLoadingUnreadStates,
    mainWindowPresented,
    profileCacheSafe,
    profileReady,
  ]);

  useEffect(() => {
    if (startupChatListApplied.current) return;
    if (!profileReady || !profileCacheSafe) {
      unreadRequestId.current += 1;
      setIsLoadingUnreadStates(false);
      setUnreadStateIssue(null);
      chatsRef.current = [];
      setChatActionIssue(null);
      setMarkingChatReadStateId(null);
      manualUnreadChatIdsRef.current.clear();
      incomingUnreadChatIdsRef.current.clear();
      locallyReadChatIdsRef.current.clear();
      messageWindowRef.current = [];
      messageRecordsRef.current.clear();
      setChats([]);
      setMessageWindow([]);
      setSelectedChatId("");
      setHasOlderMessages(false);
      setHasNewerMessages(false);
      setIsLoadingChats(!profileReady);
      setIssue(profileReady ? useAuthStore.getState().profileIssue ?? {
        code: "account_cache_unavailable",
        message: t("chat-screen.sessionCleanupFailed"),
      } : null);
      return;
    }
    let active = true;
    void (async () => {
      let lastSelectedChatId = startupSnapshot?.selectedChatId ?? null;
      try {
        // Render the account-scoped SQLite snapshot immediately, then refresh it
        // from Teams below. The profile request is auxiliary and must not gate the cache.
        try {
          const cached = startupSnapshot?.conversations;
          const [initialPage, restoredChatId] = cached
            ? [cached, startupSnapshot.selectedChatId]
            : await Promise.all([
              invoke<ConversationPage>("list_cached_chats"),
              invoke<string | null>("get_last_selected_chat_id"),
            ]);
          lastSelectedChatId = restoredChatId;
          const cachedSelection = !cached && lastSelectedChatId && !initialPage.items.some((chat) => chat.id === lastSelectedChatId)
            ? await invoke<Conversation | null>("get_cached_chat", { chatId: lastSelectedChatId }).catch(() => null)
            : null;
          const resolvedPage = cachedSelection
            ? { ...initialPage, items: [...initialPage.items, cachedSelection] }
            : initialPage;
          if (active) {
            applyChatList(resolvedPage, true, lastSelectedChatId);
            startupChatListApplied.current = true;
            setIsLoadingChats(false);
          }
        } catch (error) {
          if (active) reportError(error, setIssue);
        }

        // `auth_status` checks whether a durable refresh credential exists. Probe the
        // conversation service here so connectivity failures stay distinct
        // from login and Graph permission state.
        const authState = useAuthStore.getState();
        if (!skipStartupCatalogRequest && !authState.dataRetrying && !isReauthenticationIssue(authState.issue)) {
          try {
            const updated = await refreshChatPageFromStart();
            if (active) {
              applyChatList(updated, true, lastSelectedChatId);
              requestChatSyncScan();
              // The remote chat catalog establishes the current user's Teams ID.
              // Retry the auxiliary identity lookup only after that ID is known,
              // and refresh folders against the now-warm Teams session.
              void useAuthStore.getState().loadCurrentUserProfile(true);
              void refreshSections();
              setIssue(null);
              useAuthStore.getState().setConnectionIssue(null);
              useAuthStore.getState().clearReauthentication();
            }
          } catch (error) {
            if (active) reportError(error, setIssue, true);
          }
        }
      } finally {
        if (active) setIsLoadingChats(false);
      }
    })();
    return () => { active = false; };
  }, [applyChatList, profileCacheSafe, profileReady, refreshSections, skipStartupCatalogRequest, startupSnapshot]);

  useEffect(() => {
    if (!detachedChatId || !forwardTargetMessage) return;
    let active = true;
    void invoke<ConversationPage>("list_cached_chats").then(({ items }) => {
      if (active) setForwardingChats(items);
    }).catch(() => {});
    return () => { active = false; };
  }, [detachedChatId, forwardTargetMessage]);

  useEffect(() => {
    if (detachedChatId) return;
    setChats((current) => current.map((chat) =>
      chat.id === "48:notes" && chat.title !== currentUserDisplayName
        ? { ...chat, title: currentUserDisplayName }
        : chat,
    ));
  }, [currentUserDisplayName, detachedChatId]);

  useEffect(() => {
    const assigned = new Set(sections?.flatMap((section) => section.chatIds));
    sectionChatIdsRef.current = assigned;
    sectionsHydratedRef.current = sections !== null;
    if (!mainWindowPresented || isLoadingChats || !sectionChatLoadingEnabled) {
      setFetchingSectionChats(false);
      return;
    }
    const knownIds = new Set(chatsRef.current.map((chat) => chat.id));
    const missing = [...assigned].filter((id) => !knownIds.has(id));
    setFetchingSectionChats(missing.length > 0);
    if (!missing.length) return;
    let active = true;
    void (async () => {
      try {
        const unresolvedIds = new Set<string>();
        for (let index = 0; active && index < missing.length; index += 6) {
          const result = await invoke<{ items: Conversation[]; unresolvedChatIds: string[] }>("load_section_chats", {
            chatIds: missing.slice(index, index + 6),
            allowRemote: sectionChatRemoteEnabled,
          });
          if (!active) return;
          result.unresolvedChatIds.forEach((id) => unresolvedIds.add(id));
          if (!result.items.length) continue;
          const known = new Set(chatsRef.current.map((chat) => chat.id));
          const items = result.items.map((chat) => chat.id === "48:notes"
            ? { ...chat, title: currentUserDisplayName }
            : chat);
          applyChatList({ items: items.filter((chat) => !known.has(chat.id)), hasMore: hasMoreChatsRef.current });
          requestChatSyncScan();
        }
        if (active && unresolvedIds.size > 0) {
          setChatActionIssue({
            code: "section_chats_unavailable",
            message: `${unresolvedIds.size} conversa(s) da seção não puderam ser carregadas. Use Atualizar conversas para tentar novamente.`,
          });
        }
      } catch (error) {
        if (active) setChatActionIssue(readIssue(error));
      } finally {
        if (active) setFetchingSectionChats(false);
      }
    })();
    return () => { active = false; };
  }, [applyChatList, currentUserDisplayName, isLoadingChats, mainWindowPresented, sectionChatLoadingEnabled, sectionChatRemoteEnabled, sections]);

  useEffect(() => {
    if (dataRetryVersion === lastDataRetryVersion.current) return;
    lastDataRetryVersion.current = dataRetryVersion;
    let active = true;
    setIsLoadingChats(true);
    void (async () => {
      let retrySucceeded = false;
      let retryMessage: string | undefined;
      try {
        const updated = await refreshChatPageFromStart();
        if (active) {
          applyChatList(updated, true);
          requestChatSyncScan();
          setIssue(null);
          useAuthStore.getState().setConnectionIssue(null);
        }
        retrySucceeded = true;
      } catch (error) {
        const retryIssue = readIssue(error, true);
        retryMessage = retryIssue.message;
        if (active) reportError(error, setIssue, true);
      } finally {
        useAuthStore.getState().finishDataRetry(retrySucceeded, retryMessage);
        if (active) setIsLoadingChats(false);
      }
    })();
    return () => { active = false; };
  }, [applyChatList, dataRetryVersion]);

  const loadMoreChats = useCallback(async () => {
    if (!hasMoreChats || isLoadingChats || loadingMoreChatsRef.current) return;
    loadingMoreChatsRef.current = true;
    setIsLoadingMoreChats(true);
    try {
      const page = await invoke<ConversationPage>("load_more_chats");
      applyChatList(page);
      // The background catalog worker persists/sweeps these pages itself.
      // Requesting a full cached-chat scan after every page while the Meetings
      // filter drains the catalog would repeatedly restart expensive message
      // work and compete with the initial meeting history load.
      if (chatListFilter !== "meetings") requestChatSyncScan();
    } catch (error) {
      const loadIssue = readIssue(error);
      if (loadIssue.code === "teams_chat_cursor") {
        try {
          const firstPage = await refreshChatPageFromStart();
          applyChatList(firstPage, true);
          requestChatSyncScan();
          setIssue(null);
        } catch (refreshError) {
          reportError(refreshError, setIssue, true);
        }
      } else {
        reportError(error, setIssue, true);
      }
    } finally {
      loadingMoreChatsRef.current = false;
      setIsLoadingMoreChats(false);
    }
  }, [applyChatList, chatListFilter, hasMoreChats, isLoadingChats]);

  // The Meetings filter is a view over the conversation catalog, not a separate
  // server query. Continue the same bounded catalog cursor while this view is
  // active so older meeting threads are not hidden behind the first chat page.
  // This fetches conversation metadata only; message histories remain on-demand
  // and are loaded through the Message Engine when a meeting chat is opened.
  useEffect(() => {
    if (
      chatListFilter !== "meetings"
      || !mainWindowPresented
      || authStatus !== "authenticated"
      || isLoadingChats
      || isLoadingMoreChats
      || !hasMoreChats
    ) return;
    const timer = window.setTimeout(() => { void loadMoreChats(); }, 0);
    return () => window.clearTimeout(timer);
  }, [authStatus, chatListFilter, hasMoreChats, isLoadingChats, isLoadingMoreChats, loadMoreChats, mainWindowPresented]);

  // The remote catalog cursor can finish before all locally persisted meeting
  // threads are represented in the current UI list. Walk the SQLite meeting
  // index independently; this loads metadata only and merges by conversation ID.
  useEffect(() => {
    if (chatListFilter !== "meetings" || !mainWindowPresented || authStatus !== "authenticated"
      || isLoadingChats || cachedMeetingScanInFlightRef.current || cachedMeetingScanCompleteRef.current) return;
    let active = true;
    cachedMeetingScanInFlightRef.current = true;
    void (async () => {
      try {
        while (active) {
          const offset = cachedMeetingOffsetRef.current;
          const page = await invoke<ConversationPage>("list_cached_meeting_chats", { offset, limit: 50 });
          if (!active) break;
          if (page.items.length) {
            cachedMeetingOffsetRef.current += page.items.length;
            applyChatList(page, false, undefined, true);
          }
          if (!page.hasMore || page.items.length === 0) {
            cachedMeetingScanCompleteRef.current = true;
            break;
          }
          // Yield between bounded SQLite pages so chat rendering remains responsive.
          await new Promise<void>((resolve) => window.setTimeout(resolve, 0));
        }
      } catch (error) {
        if (active) reportError(error, setIssue, true);
      } finally {
        cachedMeetingScanInFlightRef.current = false;
      }
    })();
    return () => { active = false; };
  }, [applyChatList, authStatus, chatListFilter, isLoadingChats, mainWindowPresented]);

  useEffect(() => {
    const request = searchConversationRequest;
    if (!request || isLoadingChats || !profileReady || !profileCacheSafe) return;
    let active = true;
    void (async () => {
      let conversation = chatsRef.current.find((chat) => chat.id === request.chatId);
      let pagesLoaded = 0;
      let recoveredCursor = false;
      try {
        if (!conversation) {
          try {
            conversation = await invoke<Conversation>("resolve_search_chat", { chatId: request.chatId });
            if (!active) return;
            applyChatList({ items: [conversation], hasMore: hasMoreChatsRef.current }, false, request.chatId, true);
          } catch {
            // If the detail endpoint cannot resolve this chat, use the existing
            // bounded chat catalog pagination as a fallback.
          }
        }
        if (!conversation && hasMoreChatsRef.current && !loadingMoreChatsRef.current) {
          loadingMoreChatsRef.current = true;
          setIsLoadingMoreChats(true);
          while (!conversation && hasMoreChatsRef.current && pagesLoaded < 10) {
            let page: ConversationPage;
            try {
              page = await invoke<ConversationPage>("load_more_chats");
            } catch (error) {
              if (readIssue(error).code !== "teams_chat_cursor" || recoveredCursor) throw error;
              page = await refreshChatPageFromStart();
              if (!active) return;
              applyChatList(page, true);
              requestChatSyncScan();
              setIssue(null);
              recoveredCursor = true;
              pagesLoaded = 0;
              conversation = page.items.find((chat) => chat.id === request.chatId);
              continue;
            }
            if (!active) return;
            applyChatList(page);
            requestChatSyncScan();
            pagesLoaded += 1;
            conversation = page.items.find((chat) => chat.id === request.chatId);
            if (!page.items.length || !page.hasMore) break;
          }
        }
        if (!active) return;
        if (conversation) {
          setIssue(null);
          setSelectedChatId(conversation.id);
          if (request.messageId) {
            setPendingGlobalSearchTarget({ chatId: request.chatId, messageId: request.messageId, requestId: request.requestId });
            setConversationSearchOpen(true);
          }
        } else {
          const loadedCount = chatsRef.current.length;
          setIssue({
            code: "chat_search_result_not_loaded",
            message: `A busca encontrou uma mensagem, mas a conversa não está entre as ${loadedCount} conversas carregadas. Atualize a lista e tente novamente.`,
          });
        }
      } catch (error) {
        if (active) reportError(error, setIssue, true);
      } finally {
        loadingMoreChatsRef.current = false;
        if (active) setIsLoadingMoreChats(false);
        onSearchConversationRequestHandled(request.requestId);
      }
    })();
    return () => { active = false; };
  }, [
    applyChatList,
    isLoadingChats,
    onSearchConversationRequestHandled,
    profileCacheSafe,
    profileReady,
    searchConversationRequest?.requestId,
  ]);

  const refreshChats = useCallback(async () => {
    const accountState = useAuthStore.getState();
    if (!accountState.profileCacheSafe) {
      setIssue(accountState.profileIssue ?? {
        code: "account_cache_unavailable",
        message: t("chat-screen.sessionCleanupFailed"),
      });
      return;
    }
    if (loadingMoreChatsRef.current) return;
    setIsLoadingChats(true);
    setIssue(null);
    try {
      const page = await refreshChatPageFromStart();
      applyChatList(page, true);
      requestChatSyncScan();
      // Warm the Teams session and establish the user's ID before reloading
      // profile metadata and the folder roster.
      void useAuthStore.getState().loadCurrentUserProfile(true);
      void refreshSections();
      useAuthStore.getState().setConnectionIssue(null);
      useAuthStore.getState().clearReauthentication();
    } catch (error) {
      reportError(error, setIssue, true);
    } finally {
      setIsLoadingChats(false);
    }
  }, [applyChatList, refreshSections]);

  const verifySessionAndLoadChats = useCallback(async () => {
    setIsCheckingSession(true);
    try {
      const session = await useAuthStore.getState().verifySession();
      if (!session?.authenticated) return;
      const accountState = useAuthStore.getState();
      if (!accountState.profileReady || !accountState.profileCacheSafe) {
        await accountState.loadCurrentUserProfile();
      }
      await refreshChats();
    } finally {
      setIsCheckingSession(false);
    }
  }, [refreshChats]);

  const handleChatListScroll = useCallback((event: UIEvent<HTMLDivElement>) => {
    const list = event.currentTarget;
    if (list.scrollHeight - list.scrollTop - list.clientHeight < 180) void loadMoreChats();
  }, [loadMoreChats]);

  const markChatAsRead = useCallback(async (chatId: string) => {
    // Marking read requires Graph identity and write scopes. It is an optional
    // side effect and must never make a successfully loaded message history
    // look unavailable when the Teams session itself is still valid.
    if (manualUnreadChatIdsRef.current.has(chatId)) return;
    incomingUnreadChatIdsRef.current.delete(chatId);
    locallyReadChatIdsRef.current.add(chatId);
    const nextChats = chatsRef.current.map((chat) => chat.id === chatId ? { ...chat, isUnread: false } : chat);
    chatsRef.current = nextChats;
    setChats(nextChats);
    if (!useAuthStore.getState().currentUserProfile) return;
    try {
      await invoke<void>("mark_chat_read", { chatId });
      manualUnreadChatIdsRef.current.delete(chatId);
    } catch {
      // Read markers are best-effort; their permissions are independent from
      // permission to list conversations and read message history.
    }
  }, []);

  const ensurePinnedChatMessagesLoaded = useCallback(async (chatId: string, refresh = false) => {
    const account = profileChatAccountId();
    if (!account || selectedChatIdRef.current !== chatId) return;
    const chat = chatsRef.current.find((item) => item.id === chatId);
    if (!chat || !["oneOnOne", "group", "meeting"].includes(chat.chatType)) return;
    const scope = JSON.stringify([account, chatId]);
    const mutation = activePinMutation.current;
    if (mutation?.scope === scope) {
      mutation.refreshAfter ||= refresh;
      return;
    }
    const existingRequest = pinnedMessagesLoading.current;
    if (existingRequest?.scope === scope) {
      existingRequest.refreshAgain ||= refresh;
      return;
    }
    if (!refresh && pinnedMessagesLoadedScope.current === scope) return;
    const request = ++pinnedMessagesRequest.current;
    const pending = { scope, refreshAgain: false };
    pinnedMessagesLoading.current = pending;
    const isCurrent = () => request === pinnedMessagesRequest.current
      && selectedChatIdRef.current === chatId && profileChatAccountId() === account;
    const apply = (ids: string[], loading: boolean) => {
      if (!isCurrent()) return;
      setLoadedPinScope(scope);
      setPinnedMessageIds(ids);
      setMessageActionsMenu((current) => current?.message.chatId === chatId
        ? { ...current, isPinned: ids.includes(current.message.id), isLoadingPinned: loading }
        : current);
    };
    setLoadedPinScope(scope);
    setIsLoadingPinnedMessages(true);
    setPinnedMessagesIssue("");
    try {
      if (pinnedMessagesLoadedScope.current !== scope) {
        try {
          apply(await invoke<string[]>("list_cached_pinned_chat_message_ids", { chatId }), true);
        } catch { /* SQLite cache is a fast path. */ }
      }
      if (!isCurrent()) return;
      const ids = await invoke<string[]>("list_pinned_chat_message_ids", { chatId });
      if (!isCurrent()) return;
      pinnedMessagesLoadedScope.current = scope;
      apply(ids, false);
    } catch (error) {
      if (isCurrent()) {
        setPinnedMessagesIssue(readAppError(error, formatMessage("chat-screen.pinnedLoadFailed")).message);
      }
    } finally {
      if (pinnedMessagesLoading.current === pending) pinnedMessagesLoading.current = null;
      if (isCurrent()) {
        setIsLoadingPinnedMessages(false);
        setMessageActionsMenu((current) => current?.message.chatId === chatId
          ? { ...current, isLoadingPinned: false }
          : current);
      }
      if (pending.refreshAgain && isCurrent()) void ensurePinnedChatMessagesLoaded(chatId, true);
    }
  }, []);

  const setChatMessagePinned = useCallback(async (message: Message, pinned: boolean) => {
    const { chatId, id: messageId } = message;
    const account = profileChatAccountId();
    if (!account || selectedChatIdRef.current !== chatId) return;
    const scope = JSON.stringify([account, chatId]);
    if (!pinScope || pinScope !== scope || activePinMutation.current?.scope === scope || pinnedMessagesLoading.current?.scope === scope
      || messageMutationTokensRef.current.has(messageId)
      || hasPendingReactionMutation(pendingReactionKeysRef.current, chatId, messageId)) return;
    const previous = pinnedMessageIds ?? [];
    const mutationToken = crypto.randomUUID();
    const isCurrent = () => selectedChatIdRef.current === chatId && profileChatAccountId() === account;
    const mutation = { scope, refreshAfter: false };
    activePinMutation.current = mutation;
    messageMutationTokensRef.current.set(messageId, mutationToken);
    setPinningMessageId(messageId);
    setPinActionIssue("");
    setLoadedPinScope(scope);
    const remaining = previous.filter((id) => id !== messageId);
    setPinnedMessageIds(pinned ? [...remaining, messageId] : remaining);
    try {
      await invoke<void>("set_chat_message_pinned", { chatId, messageId, pinned });
    } catch (error) {
      if (isCurrent()) {
        setPinnedMessageIds(previous);
        setPinActionIssue(readAppError(error, formatMessage("chat-screen.pinUpdateFailed")).message);
        // A timed out write can already have reached the server.
        mutation.refreshAfter = true;
      }
    } finally {
      if (activePinMutation.current === mutation) {
        activePinMutation.current = null;
        if (isCurrent()) setPinningMessageId(null);
      }
      if (messageMutationTokensRef.current.get(messageId) === mutationToken) messageMutationTokensRef.current.delete(messageId);
      if (isCurrent() && mutation.refreshAfter) void ensurePinnedChatMessagesLoaded(chatId, true);
    }
  }, [ensurePinnedChatMessagesLoaded, pinnedMessageIds, pinScope]);

  const revealPinnedMessage = useCallback(async (messageId: string) => {
    const chatId = selectedChatIdRef.current;
    const account = profileChatAccountId();
    if (!chatId || !account || !pinScope) return;
    const generation = messageChatGenerationRef.current;
    const request = ++pinnedRevealRequest.current;
    const isCurrent = () => request === pinnedRevealRequest.current && selectedChatIdRef.current === chatId
      && profileChatAccountId() === account && messageChatGenerationRef.current === generation;
    setPinnedMessagesOpen(false);
    setPinActionIssue("");
    pendingPinnedReveal.current = null;
    const open = () => {
      initialScrollChatRef.current = "";
      messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "USER_SCROLL");
      pinnedRevealAwaitingInput.current = true;
      pendingPinnedReveal.current = { scope: pinScope, id: messageId };
      setConversationTab("chat");
      setMessageRecordsVersion((version) => version + 1);
    };
    try {
      if (!messageWindowRef.current.some((cursor) => cursor.id === messageId)) {
        // The pin itself may not have been indexed with the recent history.
        await invoke<Message>("get_chat_message_by_id", { chatId, messageId });
        if (!isCurrent()) return;
        const context = await invoke<MessageContextPage>("load_chat_message_context", { chatId, messageId });
        if (!isCurrent()) return;
        const bounded = boundMessageContext(context, chatId, messageId, MAX_MESSAGE_WINDOW);
        if (!bounded) {
          setPinActionIssue(formatMessage("chat-screen.pinnedOpenFailed"));
          return;
        }
        messageChangeVersion.current += 1;
        const cursors = bounded.items.map((item) => ({ id: item.id, createdAt: item.createdAt }));
        messageRecordsRef.current = new Map(bounded.items.map((item) => [item.id, item]));
        pendingMessageRecordIdsRef.current.clear();
        setMessageWindow(cursors);
        setHasOlderMessages(bounded.hasMoreOlder);
        setHasNewerMessages(bounded.hasMoreNewer);
      }
      open();
    } catch (error) {
      if (isCurrent()) setPinActionIssue(readAppError(error, formatMessage("chat-screen.pinnedOpenFailed")).message);
    }
  }, [pinScope, setHasNewerMessages, setMessageWindow]);

  useLayoutEffect(() => {
    const pending = pendingPinnedReveal.current;
    if (!pending || pending.scope !== pinScope || conversationTab !== "chat") return;
    const index = messageWindow.findIndex((cursor) => cursor.id === pending.id);
    if (index < 0 || !messageStreamRef.current) return;
    pendingPinnedReveal.current = null;
    positionMessageIndex(index, "center", "reveal-pinned-message", "auto");
  }, [conversationTab, messageRecordsVersion, messageWindow, pinScope, positionMessageIndex]);

  const refreshCachedConversation = useCallback(async (chatId: string) => {
    const updated = await invoke<Conversation | null>("get_cached_chat", { chatId });
    if (!updated || !chatsRef.current.some((chat) => chat.id === chatId)) return;
    const next = chatsRef.current.map((chat) => chat.id === chatId
      ? {
        ...mergeConversationMetadata(chat, updated),
        isUnread: manualUnreadChatIdsRef.current.has(chatId) || incomingUnreadChatIdsRef.current.has(chatId)
          ? true
          : locallyReadChatIdsRef.current.has(chatId) ? false : updated.isUnread ?? chat.isUnread,
      }
      : chat);
    chatsRef.current = next;
    setChats(next);
  }, []);

  const refreshActiveChat = useCallback(async (chatId: string, allowScroll = false) => {
    const version = messageChangeVersion.current;
    try {
      const page = await invoke<MessageIdPage>("get_latest_message_ids", { chatId });
      if (selectedChatIdRef.current !== chatId || version !== messageChangeVersion.current) return;
      setMessageRecordsRefreshVersion((current) => current + 1);
      const stream = messageStreamRef.current;
      const atBottom = !hasNewerMessagesRef.current && !pinnedRevealAwaitingInput.current && (
        messageScrollModeRef.current === "FOLLOWING_LATEST"
        || (stream !== null && stream.scrollHeight - stream.scrollTop - stream.clientHeight < 100)
      );
      const hasNewMessages = page.items.some((message) => !messageWindowRef.current.some((current) => current.id === message.id));
      if (atBottom || allowScroll) {
        setHasOlderMessages(page.hasMoreOlder);
        setMessageWindow((current) => mergeMessageCursors(current, page.items).slice(-MAX_MESSAGE_WINDOW));
        if (allowScroll || atBottom) messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "JUMP_TO_LATEST");
        setHasNewerMessages(false);
      } else {
        if (hasNewMessages) {
          setHasNewerMessages(true);
        }
      }
      setMessageIssue(null);
      useAuthStore.getState().setConnectionIssue(null);
      void refreshCachedConversation(chatId).catch(() => {});
      if (allowScroll || (atBottom && hasNewMessages)) void markChatAsRead(chatId);
    } catch (error) {
      reportError(error, setMessageIssue, true);
    }
  }, [refreshCachedConversation, setHasNewerMessages, setMessageWindow, markChatAsRead]);

  const syncOpenedChatInBackground = useCallback((chatId: string, allowScrollOnFailure = false) => {
    if (!mainWindowPresentedRef.current || !navigator.onLine) return;
    void invoke<void>("sync_chat_messages", { chatId }).then(async () => {
      if (selectedChatIdRef.current !== chatId) return;
      await refreshActiveChat(chatId);
      await refreshCachedConversation(chatId);
    }).catch(async (error) => {
      if (selectedChatIdRef.current !== chatId) return;
      await refreshActiveChat(chatId, allowScrollOnFailure);
      await refreshCachedConversation(chatId);
      reportError(error, setMessageIssue, true);
    });
  }, [refreshActiveChat, refreshCachedConversation]);

  useEffect(() => {
    let active = true;
    const unlisten = listenForChatSync((chatId, includeInCatalog) => {
      if (detachedChatId && chatId !== detachedChatId) return;
      const deliveryAccount = includeInCatalog ? profileChatAccountId() : null;
      if (selectedChatIdRef.current === chatId) void refreshActiveChat(chatId);
      if (!includeInCatalog && !chatsRef.current.some((chat) => chat.id === chatId)) return;
      void invoke<Conversation | null>("get_cached_chat", { chatId }).then((updated) => {
        if (!active || !updated || (deliveryAccount !== null && profileChatAccountId() !== deliveryAccount)) return;
        const current = chatsRef.current;
        const previous = current.find((chat) => chat.id === chatId);
        if (!previous && !includeInCatalog) return;
        const conversation = {
          ...updated,
          isUnread: manualUnreadChatIdsRef.current.has(chatId) || incomingUnreadChatIdsRef.current.has(chatId)
            ? true
            : locallyReadChatIdsRef.current.has(chatId) ? false : updated.isUnread ?? previous?.isUnread ?? null,
        };
        const next = mergeConversations(current, [conversation]);
        chatsRef.current = next;
        setChats(next);
      }).catch(() => {});
    });
    const unlistenRepair = listen<string>("message-media-reference-repaired", ({ payload: chatId }) => {
      if (active && selectedChatIdRef.current === chatId) void refreshActiveChat(chatId);
    });
    const unlistenWindow = listen<{ accountId: string; chatId: string; sourceWindow: string }>("chat-cache-changed", ({ payload }) => {
      if (!active || payload.sourceWindow === getCurrentWebviewWindow().label) return;
      if (normalizeTeamsIdentity(payload.accountId) !== profileChatAccountId()) return;
      if (detachedChatId && payload.chatId !== detachedChatId) return;
      publishChatSync(payload.chatId, !detachedChatId);
    });
    return () => {
      active = false;
      unlisten();
      void unlistenRepair.then((dispose) => dispose()).catch(() => {});
      void unlistenWindow.then((dispose) => dispose()).catch(() => {});
    };
  }, [detachedChatId, refreshActiveChat]);

  const loadChatMessages = useCallback(async (chatId: string, allowScroll = true) => {
    // Opening a conversation is a local SQLite read. Network synchronization is
    // owned by the app-wide background service and never awaited by navigation.
    setIsLoadingMessages(false);
    setMessageIssue(null);
    const generation = messageChatGenerationRef.current;
    const startupMessages = startupMessagesRef.current;
    if (startupMessages?.chatId === chatId) {
      startupMessagesRef.current = null;
      const { page } = startupMessages;
      const cursors = page.items.map((message) => ({ id: message.id, createdAt: message.createdAt }));
      messageWindowRef.current = cursors;
      messageRecordsRef.current = new Map(page.items.map((message) => [message.id, message]));
      setMessageWindow(cursors);
      setMessageRecordsVersion((version) => version + 1);
      setHasOlderMessages(page.hasMoreOlder);
      if (allowScroll) messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "JUMP_TO_LATEST");
      loadedChatRef.current = chatId;
      void refreshCachedConversation(chatId).catch(() => {});
      // Show the preloaded SQLite page first, then reconcile this selected
      // conversation as soon as the main window is visible. The account-wide
      // worker may have synced only a sparse page, so it cannot replace this
      // per-chat recent-window fill.
      syncOpenedChatInBackground(chatId);
      return;
    }
    try {
      const page = await invoke<MessageIdPage>("get_latest_message_ids", { chatId });
      if (selectedChatIdRef.current !== chatId || messageChatGenerationRef.current !== generation) return;
      let records: Message[] = [];
      try {
        records = await getMessageRecordsByIds(chatId, page.items.map((message) => message.id));
      } catch (error) {
        if (isChatScrollTraceEnabled()) console.debug("[chat-scroll-hydration]", { phase: "open-prefetch-failed", error: String(error) });
      }
      if (selectedChatIdRef.current !== chatId || messageChatGenerationRef.current !== generation) return;
      const reconciled = reconcilePendingMessageReactions(records, messageRecordsRef.current, pendingReactionKeysRef.current);
      messageRecordsRef.current = mergeBoundedMessageRecords(
        messageRecordsRef.current,
        reconciled,
        page.items.map((message) => message.id),
        MAX_MESSAGE_RECORDS,
      );
      setMessageWindow(page.items);
      setMessageRecordsVersion((version) => version + 1);
      setHasOlderMessages(page.hasMoreOlder);
      if (allowScroll) messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "JUMP_TO_LATEST");
      loadedChatRef.current = chatId;
      void refreshCachedConversation(chatId).catch(() => {});
      syncOpenedChatInBackground(chatId, true);
    } catch (error) {
      if (selectedChatIdRef.current === chatId) {
        reportError(error, setMessageIssue);
        if (isReauthenticationIssue(readIssue(error))) return;
      }
    } finally {
      if (selectedChatIdRef.current === chatId) setIsLoadingMessages(false);
    }
  }, [refreshActiveChat, refreshCachedConversation, syncOpenedChatInBackground]);

  const syncChatNow = useCallback(async (chatId: string) => {
    setIsLoadingMessages(true);
    setMessageIssue(null);
    try {
      await invoke<void>("sync_chat_messages", { chatId });
      if (selectedChatIdRef.current === chatId) await refreshActiveChat(chatId, true);
    } catch (error) {
      if (selectedChatIdRef.current === chatId) {
        await refreshActiveChat(chatId, true);
        await refreshCachedConversation(chatId);
        reportError(error, setMessageIssue, true);
      }
    } finally {
      if (selectedChatIdRef.current === chatId) setIsLoadingMessages(false);
    }
  }, [refreshActiveChat, refreshCachedConversation]);

  const syncVisibleChat = useCallback(async (chatId: string) => {
    if (!mainWindowPresented || visibleChatSyncInFlight.current || !navigator.onLine) return;
    visibleChatSyncInFlight.current = true;
    try {
      await invoke<void>("sync_chat_messages", { chatId });
      if (selectedChatIdRef.current === chatId) {
        await refreshActiveChat(chatId);
        await refreshCachedConversation(chatId);
      }
    } catch (error) {
      if (selectedChatIdRef.current === chatId) {
        await refreshActiveChat(chatId);
        reportError(error, setMessageIssue, true);
      }
    } finally {
      visibleChatSyncInFlight.current = false;
    }
  }, [mainWindowPresented, refreshActiveChat, refreshCachedConversation]);

  useEffect(() => {
    if (!selectedChatId) {
      initialScrollChatRef.current = "";
      setMessageWindow([]);
      messageRecordsRef.current.clear();
      setMessageIssue(null);
      setIsLoadingMessages(false);
      setHasOlderMessages(false);
      setHasNewerMessages(false);
      messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "OPEN_CHAT");
      loadingOlderRef.current = false;
      loadingNewerRef.current = false;
      return;
    }
    initialScrollChatRef.current = selectedChatId;
    loadedChatRef.current = "";
    prependAuditRef.current = null;
    messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "OPEN_CHAT");
    loadingOlderRef.current = false;
    loadingNewerRef.current = false;
    setMessageWindow([]);
    messageRecordsRef.current.clear();
    setMessageIssue(null);
    setIsLoadingMessages(false);
    setHasNewerMessages(false);
    void loadChatMessages(selectedChatId, true);
  }, [selectedChatId, loadChatMessages]);

  useEffect(() => {
    pinnedMessagesRequest.current += 1;
    pinnedRevealRequest.current += 1;
    pinnedMessagesLoading.current = null;
    pinnedMessagesLoadedScope.current = "";
    pendingPinnedReveal.current = null;
    pinnedRevealAwaitingInput.current = false;
    setPinningMessageId(null);
    setLoadedPinScope("");
    setPinnedPreview(null);
    setPinnedMessagesOpen(false);
    setPinnedMessageIds(null);
    setPinnedMessagesIssue("");
    setPinActionIssue("");
    setIsLoadingPinnedMessages(false);
    if (!pinScope || !mainWindowPresented) return;
    void ensurePinnedChatMessagesLoaded(selectedChatId);
    const refresh = () => {
      if (document.visibilityState === "visible") void ensurePinnedChatMessagesLoaded(selectedChatId, true);
    };
    window.addEventListener("focus", refresh);
    window.addEventListener("online", refresh);
    const unlisten = listen<{ accountId: string; chatId: string; sourceWindow: string }>("chat-pins-cache-changed", ({ payload }) => {
      if (payload.chatId === selectedChatId && normalizeTeamsIdentity(payload.accountId) === pinAccount
        && payload.sourceWindow !== getCurrentWebviewWindow().label) refresh();
    });
    return () => {
      pinnedMessagesRequest.current += 1;
      pinnedRevealRequest.current += 1;
      window.removeEventListener("focus", refresh);
      window.removeEventListener("online", refresh);
      void unlisten.then((dispose) => dispose()).catch(() => {});
    };
  }, [ensurePinnedChatMessagesLoaded, mainWindowPresented, pinAccount, pinScope, selectedChatId]);

  const previewIsInTimeline = Boolean(livePinnedMessage);
  useEffect(() => {
    if (!pinScope || !primaryPinnedId || previewIsInTimeline) return;
    let active = true;
    const messageId = primaryPinnedId;
    const isCurrent = () => active && profileChatAccountId() === pinAccount && selectedChatIdRef.current === selectedChatId;
    void invoke<Message>("get_chat_message_by_id", { chatId: selectedChatId, messageId })
      .then((message) => {
        if (isCurrent()) setPinnedPreview({ scope: pinScope, messageId, message });
      })
      .catch(() => {
        if (isCurrent()) setPinnedPreview({ scope: pinScope, messageId, message: null });
      });
    return () => { active = false; };
  }, [pinAccount, pinScope, previewIsInTimeline, primaryPinnedId, selectedChatId]);

  useEffect(() => {
    if (!mainWindowPresented || !selectedChatId) return;
    const refresh = () => {
      if (document.visibilityState !== "visible") return;
      if (detachedChatId && document.hasFocus() && incomingUnreadChatIdsRef.current.has(selectedChatId)
        && messageScrollModeRef.current === "FOLLOWING_LATEST") void markChatAsRead(selectedChatId);
      void syncVisibleChat(selectedChatId);
    };
    // Trouter is the primary live path. Keep a short visible-chat recovery
    // window so a missed/late source-inferred event does not wait a full minute.
    const interval = window.setInterval(refresh, 10_000);
    window.addEventListener("focus", refresh);
    return () => {
      window.clearInterval(interval);
      window.removeEventListener("focus", refresh);
    };
  }, [detachedChatId, mainWindowPresented, markChatAsRead, selectedChatId, syncVisibleChat]);

  useLayoutEffect(() => {
    if (!selectedChatId || loadedChatRef.current !== selectedChatId) return;
    const renderedMessages = messageWindow.filter((cursor) => messageRecordsRef.current.has(cursor.id)).length;
    if (messageWindow.length > 0 && renderedMessages === 0) return;
    finishChatOpenMeasurement(selectedChatId, renderedMessages);
  }, [messageRecordsVersion, messageWindow, selectedChatId]);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    let refreshTimer: number | undefined;
    let restartTimer: number | undefined;
    let refreshConversationList = false;
    let refreshConversationId = "";

    if (!mainWindowPresented) return () => { active = false; };
    if (authStatus !== "authenticated") {
      clearPresence();
      return () => { active = false; };
    }

    const scheduleRefresh = () => {
      if (refreshTimer !== undefined) return;
      refreshTimer = window.setTimeout(() => {
        refreshTimer = undefined;
        if (!active) return;
        if (refreshConversationList) {
          refreshConversationList = false;
          void refreshChats();
        }
        const conversationId = refreshConversationId;
        refreshConversationId = "";
        if (conversationId) {
          void invoke<void>("sync_chat_messages", { chatId: conversationId })
            .then(() => {
              if (selectedChatIdRef.current === conversationId) {
                void refreshActiveChat(conversationId);
                if (detachedChatId) void refreshCachedConversation(conversationId).catch(() => {});
              }
            })
            .catch(() => {
              if (selectedChatIdRef.current === conversationId) void refreshActiveChat(conversationId);
            });
        }
      }, 350);
    };

    const startRealtime = async () => {
      if (!active) return;
      try {
        await invoke<void>("start_teams_realtime");
      } catch {
        if (active) {
          restartTimer = window.setTimeout(() => void startRealtime(), 30_000);
        }
      }
    };

    void (async () => {
      try {
        unlisten = await listen<RealtimeSignal>("teams-realtime", ({ payload }) => {
          if (!active) return;
          if (payload.kind === "status") {
            return;
          }
          if (payload.kind === "pinsChanged") {
            if (payload.conversationId === selectedChatIdRef.current) {
              void ensurePinnedChatMessagesLoaded(payload.conversationId, true);
            }
            return;
          }
          if (payload.kind === "presence") {
            if (detachedChatId) {
              const userId = normalizeTeamsIdentity(payload.userId);
              const chat = chatsRef.current[0];
              if (userId && (userId === profileChatAccountId() || chat?.avatarMembers.some((member) => normalizeTeamsIdentity(member.userId) === userId))) {
                usePresenceStore.getState().applyUpdates([payload]);
              }
            }
            return;
          }
          if (payload.kind === "typing") {
            const conversationId = payload.conversationId.trim();
            const userId = payload.userId.trim();
            if (!conversationId || !userId) return;
            if (detachedChatId && conversationId !== detachedChatId) return;
            const timerKey = `${conversationId}\u0000${userId}`;
            const previousTimer = typingTimersRef.current.get(timerKey);
            if (previousTimer !== undefined) window.clearTimeout(previousTimer);
            if (payload.active) {
              const displayName = payload.displayName.trim() || formatMessage("chat-screen.unknownPerson");
              setTypingByConversation((current) => ({
                ...current,
                [conversationId]: { ...(current[conversationId] ?? {}), [userId]: displayName },
              }));
              const timer = window.setTimeout(() => {
                typingTimersRef.current.delete(timerKey);
                setTypingByConversation((current) => {
                  if (!current[conversationId]?.[userId]) return current;
                  const users = { ...(current[conversationId] ?? {}) };
                  delete users[userId];
                  if (Object.keys(users).length === 0) {
                    const next = { ...current };
                    delete next[conversationId];
                    return next;
                  }
                  return { ...current, [conversationId]: users };
                });
              }, 8_000);
              typingTimersRef.current.set(timerKey, timer);
            } else {
              typingTimersRef.current.delete(timerKey);
              setTypingByConversation((current) => {
                if (!current[conversationId]?.[userId]) return current;
                const users = { ...(current[conversationId] ?? {}) };
                delete users[userId];
                if (Object.keys(users).length === 0) {
                  const next = { ...current };
                  delete next[conversationId];
                  return next;
                }
                return { ...current, [conversationId]: users };
              });
            }
            return;
          }
          if (payload.kind === "messageReceived") {
            const chatId = payload.conversationId;
            if (detachedChatId) {
              if (chatId !== detachedChatId) return;
              refreshConversationId = chatId;
              scheduleRefresh();
            }
            const isVisibleAndFollowing = chatId === selectedChatIdRef.current
              && (!detachedChatId || document.hasFocus())
              && messageScrollModeRef.current === "FOLLOWING_LATEST";
            if (isVisibleAndFollowing) {
              if (incomingUnreadChatIdsRef.current.delete(chatId)) void markChatAsRead(chatId);
              return;
            }
            incomingUnreadChatIdsRef.current.add(chatId);
            locallyReadChatIdsRef.current.delete(chatId);
            // The app-level notification worker treats a focused chat as read.
            // When it is open but scrolled away from the latest message, retain
            // the unread marker locally until the user returns to the bottom.
            if (chatId === selectedChatIdRef.current && (!detachedChatId || document.hasFocus())) {
              void invoke<void>("mark_chat_unread_local", { chatId }).catch(() => {});
            }
            const nextChats = chatsRef.current.map((chat) => chat.id === chatId ? { ...chat, isUnread: true } : chat);
            if (nextChats.some((chat, index) => chat !== chatsRef.current[index])) {
              chatsRef.current = nextChats;
              setChats(nextChats);
            }
            return;
          }
          if (payload.kind === "messageLoss") {
            refreshConversationList = !detachedChatId;
            refreshConversationId = selectedChatIdRef.current;
          } else {
            refreshConversationList ||= !detachedChatId && payload.refreshList;
            if (payload.conversationId === selectedChatIdRef.current) {
              refreshConversationId = payload.conversationId;
            }
          }
          scheduleRefresh();
        });
        if (!active) {
          unlisten();
          return;
        }
        setPresenceListenerReady(true);
        if (!detachedChatId) await startRealtime();
      } catch { /* Keep live-sync failures out of the chat layout. */ }
    })();

    return () => {
      active = false;
      setPresenceListenerReady(false);
      if (refreshTimer !== undefined) window.clearTimeout(refreshTimer);
      if (restartTimer !== undefined) window.clearTimeout(restartTimer);
      unlisten?.();
    };
  }, [authStatus, clearPresence, detachedChatId, ensurePinnedChatMessagesLoaded, mainWindowPresented, markChatAsRead, refreshActiveChat, refreshCachedConversation, refreshChats]);

  useLayoutEffect(() => {
    const searchRestore = searchScrollRestoreRef.current;
    if (searchRestore) {
      searchScrollRestoreRef.current = null;
      const stream = messageStreamRef.current;
      if (stream && searchRestore.chatId === selectedChatIdRef.current) {
        stream.scrollTop = searchRestore.scrollTop;
        messageScrollModeRef.current = searchRestore.scrollMode;
        return;
      }
    }
    const prependAudit = prependAuditRef.current;
    if (prependAudit) {
      prependAuditRef.current = null;
      if (isChatScrollTraceEnabled()) {
        requestAnimationFrame(() => {
          if (selectedChatIdRef.current !== prependAudit.chatId
            || messageChatGenerationRef.current !== prependAudit.generation) return;
          const stream = messageStreamRef.current;
          const row = stream && [...stream.querySelectorAll<HTMLElement>("[data-message-id]")]
            .find((element) => element.dataset.messageId === prependAudit.messageId);
          const rowTop = row?.getBoundingClientRect().top ?? null;
          console.debug("[chat-scroll-prepend-audit]", {
            messageId: prependAudit.messageId,
            pageCount: prependAudit.pageCount,
            anchorTopBefore: Math.round(prependAudit.top * 100) / 100,
            anchorTopAfter: rowTop === null ? null : Math.round(rowTop * 100) / 100,
            anchorTopDelta: rowTop === null ? null : Math.round((rowTop - prependAudit.top) * 100) / 100,
            scrollTopDelta: stream ? Math.round((stream.scrollTop - prependAudit.scrollTop) * 100) / 100 : null,
            scrollHeightDelta: stream ? Math.round((stream.scrollHeight - prependAudit.scrollHeight) * 100) / 100 : null,
            isScrolling: virtualizer.isScrolling,
            scrollDirection: virtualizer.scrollDirection,
          });
        });
      }
    }
    if (!selectedChatId || messageWindow.length === 0) return;
    if (initialScrollChatRef.current === selectedChatId) {
      initialScrollChatRef.current = "";
      messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "INITIAL_POSITIONED");
      positionMessageIndex(messageWindow.length - 1, "end", "open-chat", "auto");
      return;
    }
    if (messageScrollModeRef.current === "FOLLOWING_LATEST") {
      positionMessageIndex(messageWindow.length - 1, "end", "follow-latest-update", "auto");
    }
  }, [conversationTab, messageListScrollMargin, messageWindow, positionMessageIndex, selectedChatId, messageRecordsVersion]);

  useLayoutEffect(() => {
    if (conversationTab !== "chat") return;
    const stream = messageStreamRef.current;
    if (!stream || typeof ResizeObserver === "undefined") return;

    let previousWidth: number | null = null;
    let previousHeight: number | null = null;
    let frame = 0;
    const virtualMessages = virtualMessagesRef.current;
    const measureListOffset = () => {
      const list = virtualMessagesRef.current;
      if (!list) {
        if (messageListScrollMarginRef.current !== 0) {
          messageListScrollMarginRef.current = 0;
          setMessageListScrollMargin(0);
        }
        return;
      }
      const streamRect = stream.getBoundingClientRect();
      const listRect = list.getBoundingClientRect();
      const offset = Math.max(0, Math.round(listRect.top - streamRect.top - stream.clientTop + stream.scrollTop));
      if (Math.abs(offset - messageListScrollMarginRef.current) < 0.5) return;
      messageListScrollMarginRef.current = offset;
      setMessageListScrollMargin(offset);
    };
    measureListOffset();

    const observer = new ResizeObserver((entries) => {
      let viewportChanged = false;
      for (const entry of entries) {
        if (entry.target === stream) {
          const width = entry.contentRect.width;
          const height = entry.contentRect.height;
          viewportChanged ||= (previousWidth !== null && Math.abs(width - previousWidth) >= 1)
            || (previousHeight !== null && Math.abs(height - previousHeight) >= 1);
          previousWidth = width;
          previousHeight = height;
        }
        if (entry.target === virtualMessagesRef.current) measureListOffset();
      }
      if (entries.some((entry) => entry.target === stream)) measureListOffset();
      if (!viewportChanged || messageScrollModeRef.current !== "FOLLOWING_LATEST") return;

      // The composer, chat-list divider, or window can resize the viewport.
      // Let the virtualizer refresh its rect and row measurements first, then
      // keep the newest message reachable above the composer.
      window.cancelAnimationFrame(frame);
      frame = window.requestAnimationFrame(() => {
        frame = 0;
        if (messageScrollModeRef.current !== "FOLLOWING_LATEST") return;
        const lastIndex = messageWindowRef.current.length - 1;
        if (lastIndex >= 0) positionMessageIndex(lastIndex, "end", "message-viewport-resize");
      });
    });

    observer.observe(stream);
    if (virtualMessages) observer.observe(virtualMessages);
    return () => {
      observer.disconnect();
      if (frame) window.cancelAnimationFrame(frame);
    };
  }, [conversationTab, hasVirtualizedMessages, positionMessageIndex]);

  const loadOlderMessages = useCallback(async () => {
    if (!selectedChatId || !hasOlderMessages || loadingOlderRef.current || messageWindow.length === 0) return;
    loadingOlderRef.current = true;
    const version = messageChangeVersion.current;
    const chatId = selectedChatId;
    const generation = messageChatGenerationRef.current;
    const before = messageWindow[0];
    try {
      const page = await invoke<MessageIdPage>("load_older_message_ids", {
        chatId,
        beforeCreatedAt: before.createdAt,
        beforeId: before.id,
      });
      if (selectedChatIdRef.current !== chatId
        || generation !== messageChatGenerationRef.current
        || version !== messageChangeVersion.current) return;
      if (page.items.length) {
        // Hydrate the page before inserting its cursors. Otherwise rows first
        // appear as short placeholders and expand after the user has scrolled
        // past them, invalidating the virtualizer's height model.
        let records: Message[] = [];
        try {
          records = await getMessageRecordsByIds(chatId, page.items.map((message) => message.id));
        } catch (error) {
          if (isChatScrollTraceEnabled()) console.debug("[chat-scroll-hydration]", {
            phase: "older-page-prefetch-failed",
            pageCount: page.items.length,
            error: String(error),
          });
        }
        if (selectedChatIdRef.current !== chatId
          || generation !== messageChatGenerationRef.current
          || version !== messageChangeVersion.current) return;

        const stream = messageStreamRef.current;
        const currentWindow = messageWindowRef.current;
        const scrollTop = stream?.scrollTop ?? 0;
        const viewportBottom = scrollTop + (stream?.clientHeight ?? 0);
        const firstVisible = virtualizer.getVirtualItems().find((item) =>
          item.end > scrollTop && item.start < viewportBottom,
        );
        const anchorMessage = firstVisible && currentWindow[firstVisible.index];
        const anchorRow = anchorMessage && [...(stream?.querySelectorAll<HTMLElement>("[data-message-id]") ?? [])]
          .find((element) => element.dataset.messageId === anchorMessage.id);
        if (anchorMessage && anchorRow && stream && isChatScrollTraceEnabled()) {
          prependAuditRef.current = {
            chatId,
            generation,
            messageId: anchorMessage.id,
            top: anchorRow.getBoundingClientRect().top,
            scrollTop,
            scrollHeight: stream.scrollHeight,
            pageCount: page.items.length,
          };
        }
        const combined = mergeMessageCursors(currentWindow, page.items);
        const nextWindow = combined.slice(0, MAX_MESSAGE_WINDOW);
        const reconciled = reconcilePendingMessageReactions(records, messageRecordsRef.current, pendingReactionKeysRef.current);
        messageRecordsRef.current = mergeBoundedMessageRecords(
          messageRecordsRef.current,
          reconciled,
          [...visibleMessageIds, ...page.items.map((message) => message.id)],
          MAX_MESSAGE_RECORDS,
        );
        setMessageWindow(nextWindow);
        setMessageRecordsVersion((current) => current + 1);
        if (combined.length > MAX_MESSAGE_WINDOW) setHasNewerMessages(true);
      }
      setHasOlderMessages(page.hasMoreOlder);
    } catch (error) {
      prependAuditRef.current = null;
      reportError(error, setMessageIssue, true);
    } finally {
      loadingOlderRef.current = false;
    }
  }, [hasOlderMessages, messageWindow, selectedChatId, visibleMessageIds, virtualizer]);

  const loadNewerMessages = useCallback(async () => {
    if (!selectedChatId || !hasNewerMessages || loadingNewerRef.current || messageWindow.length === 0) return;
    loadingNewerRef.current = true;
    const chatId = selectedChatId;
    const version = messageChangeVersion.current;
    try {
      const last = messageWindow[messageWindow.length - 1];
      const page = await invoke<MessageIdPage>("load_newer_message_ids", {
        chatId,
        afterCreatedAt: last.createdAt,
        afterId: last.id,
      });
      if (selectedChatIdRef.current !== chatId || version !== messageChangeVersion.current) {
        return;
      }
      if (!page.items.length) {
        setHasNewerMessages(false);
        return;
      }
      setMessageWindow((current) => {
        const combined = mergeMessageCursors(current, page.items);
        return combined.slice(-MAX_MESSAGE_WINDOW);
      });
      messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "JUMP_TO_LATEST");
      setHasNewerMessages(page.hasMoreNewer || messageWindow.length + page.items.length > MAX_MESSAGE_WINDOW);
    } catch (error) {
      reportError(error, setMessageIssue, true);
    } finally {
      loadingNewerRef.current = false;
    }
  }, [hasNewerMessages, messageWindow, selectedChatId, virtualizer]);

  const noteMessageScrollInput = useCallback((towardOlder = false) => {
    initialScrollChatRef.current = "";
    pinnedRevealAwaitingInput.current = false;
    messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "USER_SCROLL");
    const stream = messageStreamRef.current;
    if (towardOlder && stream && stream.scrollTop <= 140 && hasOlderMessages && !loadingOlderRef.current) {
      void loadOlderMessages();
    }
  }, [hasOlderMessages, loadOlderMessages]);

  const handleMessageStreamScroll = useCallback(() => {
    const stream = messageStreamRef.current;
    if (!stream || pinnedRevealAwaitingInput.current) return;
    const distanceToBottom = stream.scrollHeight - stream.scrollTop - stream.clientHeight;
    const wasReadingHistory = messageScrollModeRef.current === "READING_HISTORY";
    if (messageScrollModeRef.current !== "INITIALIZING") {
      messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "SCROLL_POSITION_CHANGED", distanceToBottom);
    }
    if (
      stream.scrollTop <= 140
      && hasOlderMessages
      && (wasReadingHistory || messageScrollModeRef.current === "READING_HISTORY")
      && !loadingOlderRef.current
    ) {
      void loadOlderMessages();
    }
    if (distanceToBottom <= 100 && hasNewerMessages && !loadingNewerRef.current) {
      messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "JUMP_TO_LATEST");
      void loadNewerMessages();
    }
    if (!hasNewerMessages && distanceToBottom <= 100 && incomingUnreadChatIdsRef.current.has(selectedChatIdRef.current)) {
      void markChatAsRead(selectedChatIdRef.current);
    }
  }, [hasNewerMessages, hasOlderMessages, loadNewerMessages, loadOlderMessages, markChatAsRead]);

  const jumpToLatest = async () => {
    const chatId = selectedChatId;
    if (!chatId) return;
    try {
      const page = await invoke<MessageIdPage>("get_latest_message_ids", { chatId });
      if (selectedChatIdRef.current !== chatId) return;
      pinnedRevealAwaitingInput.current = false;
      setMessageWindow(page.items);
      setHasOlderMessages(page.hasMoreOlder);
      setHasNewerMessages(false);
      messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "JUMP_TO_LATEST");
      void refreshCachedConversation(chatId).catch(() => {});
      if (navigator.onLine) {
        void invoke<void>("sync_chat_messages", { chatId }).then(async () => {
          if (selectedChatIdRef.current === chatId) {
            await refreshActiveChat(chatId, true);
            await refreshCachedConversation(chatId);
          }
        }).catch(async (error) => {
          if (selectedChatIdRef.current !== chatId) return;
          await refreshActiveChat(chatId, true);
          await refreshCachedConversation(chatId);
          reportError(error, setMessageIssue, true);
        });
      }
    } catch (error) {
      reportError(error, setMessageIssue, true);
    }
  };

  const transmitMessage = async (chatId: string, clientMessageId: string, blocks: OutgoingBlock[], isImportant: boolean) => {
    if (sendingMessageIdsRef.current.has(clientMessageId)) return;
    sendingMessageIdsRef.current.add(clientMessageId);
    try {
      const sent = await invoke<Message>("send_rich_message", { chatId, blocks, clientMessageId, isImportant });
      retryMessagePayloadsRef.current.delete(clientMessageId);
      if (selectedChatIdRef.current === chatId) {
        const stableRenderKey = messageRenderKeysRef.current.get(clientMessageId) ?? clientMessageId;
        messageRenderKeysRef.current.set(sent.id, stableRenderKey);
        messageRenderKeysRef.current.delete(clientMessageId);
        messageRecordsRef.current.delete(clientMessageId);
        messageRecordsRef.current.set(sent.id, sent);
        setMessageWindow((current) => mergeMessageCursors(current.filter((cursor) => cursor.id !== clientMessageId), [{ id: sent.id, createdAt: sent.createdAt }]).slice(-MAX_MESSAGE_WINDOW));
        setMessageRecordsVersion((version) => version + 1);
        setMessageIssue(null);
      }
      setChats((current) => updateConversationPreview(current, chatId, sent, true));
    } catch (error) {
      const estimatedBytes = estimateOutgoingPayloadBytes(blocks);
      if (estimatedBytes <= MAX_RETRY_MESSAGE_PAYLOAD_BYTES) {
        retryMessagePayloadsRef.current.delete(clientMessageId);
        while (retryMessagePayloadsRef.current.size >= MAX_RETRY_MESSAGE_PAYLOADS
          || [...retryMessagePayloadsRef.current.values()].reduce((sum, payload) => sum + payload.estimatedBytes, 0) + estimatedBytes > MAX_RETRY_MESSAGE_PAYLOAD_BYTES) {
          const oldestId = retryMessagePayloadsRef.current.keys().next().value as string | undefined;
          if (!oldestId) break;
          retryMessagePayloadsRef.current.delete(oldestId);
        }
        retryMessagePayloadsRef.current.set(clientMessageId, { chatId, blocks, isImportant, estimatedBytes });
      }
      const issue = readIssue(error, true);
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      if (selectedChatIdRef.current === chatId) {
        const failed = messageRecordsRef.current.get(clientMessageId);
        if (failed) messageRecordsRef.current.set(clientMessageId, { ...failed, deliveryState: "failed" });
        setMessageRecordsVersion((version) => version + 1);
      }
    } finally {
      sendingMessageIdsRef.current.delete(clientMessageId);
    }
  };

  const sendMessage = async (blocks: OutgoingBlock[], isImportant: boolean): Promise<boolean> => {
    const chatId = selectedChatId;
    if (!blocks.length || !chatId) return false;
    const wasShowingHistory = hasNewerMessagesRef.current;
    pinnedRevealAwaitingInput.current = false;
    const body = blocks.map((block) => block.kind === "text" ? block.text
      : block.kind === "code" ? t("chat-screen.codeBlockLabel")
        : block.kind === "file" ? `📎 ${block.name}`
          : block.kind === "quote" ? `${block.senderName}: ${block.preview}`
            : t("chat-screen.imageLabel")).join("\n");
    const clientMessageId = `local:${crypto.randomUUID()}`;
    messageRenderKeysRef.current.set(clientMessageId, clientMessageId);
    const optimistic: Message = {
      id: clientMessageId,
      chatId,
      senderId: null,
      senderName: t("chat-screen.currentUserName"),
      body,
      createdAt: dayjs.utc().toISOString(),
      isMine: true,
      deliveryState: "pending",
      isImportant,
      reactions: [],
      content: {
        blocks: blocks.map((block): MessageBlock => block.kind === "image"
          ? { kind: "image", source: { kind: "unavailable" }, alt: block.name, width: null, height: null }
          : block.kind === "file" ? { kind: "text", text: `📎 ${block.name}` }
            : block.kind === "text" ? { kind: "text", text: block.text } : block),
        attachments: [],
        mentions: [],
      },
      modifiedAt: null,
    };
    setMessageWindow((current) => mergeMessageCursors(current, [{ id: optimistic.id, createdAt: optimistic.createdAt }]).slice(-MAX_MESSAGE_WINDOW));
    messageRecordsRef.current.set(optimistic.id, optimistic);
    setMessageRecordsVersion((version) => version + 1);
    setChats((current) => updateConversationPreview(current, chatId, optimistic));
    setMessageIssue(null);
    messageScrollModeRef.current = transitionMessageScroll(messageScrollModeRef.current, "JUMP_TO_LATEST");

    // Give the composer its success acknowledgement as soon as the local row is
    // queued. Network latency stays on the message's delivery status, not the UI.
    if (wasShowingHistory) void refreshActiveChat(chatId, true);
    void transmitMessage(chatId, clientMessageId, blocks, isImportant);
    return true;
  };

  const forwardMessageToChat = async (targetChatId: string, message: Message): Promise<boolean> => {

    const messageLink = `https://teams.microsoft.com/l/message/${encodeURIComponent(message.chatId)}/${encodeURIComponent(message.id)}`;
    const text = t("message-actions.forwardBody", { arg1: message.senderName, arg2: message.body, arg3: messageLink });
    const clientMessageId = `local:${crypto.randomUUID()}`;
    try {
      const sent = await invoke<Message>("send_rich_message", {
        chatId: targetChatId,
        blocks: [{ kind: "text", text }],
        clientMessageId,
        isImportant: false,
      });
      if (selectedChatIdRef.current === targetChatId) {
        messageRecordsRef.current.set(sent.id, sent);
        setMessageWindow((current) => mergeMessageCursors(current, [{ id: sent.id, createdAt: sent.createdAt }]).slice(-MAX_MESSAGE_WINDOW));
        setMessageRecordsVersion((version) => version + 1);
      }
      setChats((current) => updateConversationPreview(current, targetChatId, sent, true));
      setChatActionIssue(null);
      return true;
    } catch (error) {
      const issue = readIssue(error, true);
      if (isReauthenticationIssue(issue)) useAuthStore.getState().requireReauthentication(issue);
      setChatActionIssue(issue);
      return false;
    }
  };

  const openReplyComposer = (message: Message) => {
    setReplyQuote({
      messageId: message.id,
      senderName: message.senderName,
      time: formatMessageTimestamp(message.createdAt, messageDay, chatLocale),
      preview: message.body.trim().slice(0, 1000),
    });
    requestAnimationFrame(() => document.querySelector<HTMLTextAreaElement>("[data-message-composer-textarea='true']")?.focus());
  };

  const copyMessageLink = async (message: Message) => {
    const url = `https://teams.microsoft.com/l/message/${encodeURIComponent(message.chatId)}/${encodeURIComponent(message.id)}`;
    try {
      await navigator.clipboard.writeText(url);
      setChatActionIssue(null);
    } catch (error) {
      setChatActionIssue({ code: "message_link_copy", message: t("message-actions.copyFailed") });
    }
  };

  const openMessageOutlook = (message: Message) => {

    const url = `https://outlook.office.com/mail/deeplink/compose?${new URLSearchParams({
      subject: t("message-actions.forwardSubject", { arg1: message.senderName }),
      body: t("message-actions.forwardBody", { arg1: message.senderName, arg2: message.body, arg3: `https://teams.microsoft.com/l/message/${encodeURIComponent(message.chatId)}/${encodeURIComponent(message.id)}` }),
    }).toString()}`;
    void invoke<void>("open_external_url", { url }).catch((error) => setChatActionIssue(readIssue(error)));
  };

  const openMessageTranslation = (message: Message) => {
    const text = externalTranslationText(message);
    if (!text) return;
    const url = `https://www.bing.com/translator?${new URLSearchParams({ text, from: "auto" }).toString()}`;
    void invoke<void>("open_external_url", { url }).catch((error) => setChatActionIssue(readIssue(error)));
  };

  const retryMessage = (message: Message) => {
    if (message.deliveryState !== "failed" || sendingMessageIdsRef.current.has(message.id)) return;
    const cached = retryMessagePayloadsRef.current.get(message.id);
    const blocks = cached?.blocks ?? recoverRetryPayload(message);
    if (!blocks?.length) return;
    const isImportant = cached?.isImportant ?? message.isImportant ?? false;
    retryMessagePayloadsRef.current.delete(message.id);
    messageRecordsRef.current.set(message.id, { ...message, deliveryState: "pending" });
    setMessageRecordsVersion((version) => version + 1);
    if (selectedChatIdRef.current === message.chatId) setMessageIssue(null);
    void transmitMessage(message.chatId, message.id, blocks, isImportant);
  };

  async function saveMessageChange(
    target: { message: Message; kind: MessageChangeKind },
    body: string,
    setIssue: (issue: AuthIssue | null) => void,
    onSuccess: () => void,
  ) {
    if (changingMessageRef.current || messageMutationTokensRef.current.has(target.message.id)
      || hasPendingReactionMutation(pendingReactionKeysRef.current, target.message.chatId, target.message.id)) return;
    changingMessageRef.current = true;
    setIsChangingMessage(true);
    setIssue(null);
    const { message, kind } = target;
    const ids = { chatId: message.chatId, messageId: message.id };
    const original = messageRecordsRef.current.get(message.id) ?? message;
    const mutationToken = crypto.randomUUID();
    const optimisticAt = dayjs.utc().toISOString();
    const optimistic: Message = kind === "edit"
      ? {
        ...original,
        body,
        content: { blocks: [{ kind: "text", text: body }], attachments: [], mentions: [] },
        modifiedAt: optimisticAt,
      }
      : { ...original, body: t("chat-screen-labels.deletedMessage"), deliveryState: "deleted", modifiedAt: optimisticAt };
    messageMutationTokensRef.current.set(message.id, mutationToken);
    messageChangeVersion.current += 1;
    if (selectedChatIdRef.current === message.chatId) {
      messageRecordsRef.current.set(message.id, optimistic);
      setMessageRecordsVersion((version) => version + 1);
    }
    setChats((current) => updateConversationPreview(current, message.chatId, optimistic));
    try {
      const updated = kind === "edit"
        ? await invoke<Message>("edit_message", { ...ids, body })
        : await invoke<Message>("delete_message", ids);
      messageChangeVersion.current += 1;
      if (messageMutationTokensRef.current.get(message.id) === mutationToken) {
        const latest = messageRecordsRef.current.get(updated.id) ?? optimistic;
        const confirmed = {
          ...latest,
          body: updated.body,
          content: updated.content,
          deliveryState: updated.deliveryState,
          modifiedAt: updated.modifiedAt,
        };
        if (selectedChatIdRef.current === updated.chatId) {
          messageRecordsRef.current.set(updated.id, confirmed);
          setMessageRecordsVersion((version) => version + 1);
        }
        setChats((current) => updateConversationPreview(current, updated.chatId, confirmed));
        messageMutationTokensRef.current.delete(message.id);
      }
      onSuccess();
    } catch (error) {
      messageChangeVersion.current += 1;
      const issue = readAppError(error);
      const serverConfirmed = issue.code === "message_cache_update_failed";
      const outcomeMayBeUnknown = isMutationOutcomeUncertain(issue.code);
      if (messageMutationTokensRef.current.get(message.id) === mutationToken) {
        if (serverConfirmed) {
          onSuccess();
        } else if (outcomeMayBeUnknown) {
          try {
            const refreshed = await invoke<Message>("refresh_chat_message_from_server", ids);
            if (selectedChatIdRef.current === refreshed.chatId) {
              messageRecordsRef.current.set(refreshed.id, refreshed);
              setMessageRecordsVersion((version) => version + 1);
            }
            setChats((current) => updateConversationPreview(current, refreshed.chatId, refreshed));
            const desiredStateConfirmed = kind === "edit"
              ? refreshed.body.trim() === body.trim()
              : refreshed.deliveryState === "deleted";
            if (desiredStateConfirmed) {
              onSuccess();
              setIssue(null);
              return;
            }
          } catch (reconciliationError) {
            const latest = messageRecordsRef.current.get(message.id) ?? optimistic;
            if (latest.body === optimistic.body && latest.modifiedAt === optimistic.modifiedAt) {
              const restored = { ...latest, ...original };
              if (selectedChatIdRef.current === message.chatId) {
                messageRecordsRef.current.set(message.id, restored);
                setMessageRecordsVersion((version) => version + 1);
              }
              setChats((current) => updateConversationPreview(current, message.chatId, restored));
            }
            const reconciliationIssue = readIssue(reconciliationError, true);
            if (isReauthenticationIssue(reconciliationIssue)) {
              reportError(reconciliationError, setIssue, true);
            } else {
              setIssue({
                code: "message_change_unconfirmed",
                message: t("chat-screen-labels.editUnconfirmed"),
              });
            }
            return;
          }
        } else {
          const latest = messageRecordsRef.current.get(message.id) ?? optimistic;
          if (latest.body === optimistic.body && latest.modifiedAt === optimistic.modifiedAt) {
            const restored = {
              ...latest,
              body: original.body,
              content: original.content,
              deliveryState: original.deliveryState,
              modifiedAt: original.modifiedAt,
            };
            if (selectedChatIdRef.current === message.chatId) {
              messageRecordsRef.current.set(message.id, restored);
              setMessageRecordsVersion((version) => version + 1);
            }
            setChats((current) => updateConversationPreview(current, message.chatId, restored));
          }
        }
        if (outcomeMayBeUnknown) reportError(error, setIssue, true);
        messageMutationTokensRef.current.delete(message.id);
      }
      if (!outcomeMayBeUnknown) reportError(error, setIssue, true);
    } finally {
      if (messageMutationTokensRef.current.get(message.id) === mutationToken) {
        messageMutationTokensRef.current.delete(message.id);
      }
      changingMessageRef.current = false;
      setIsChangingMessage(false);
    }
  }

  async function setMessageImportant(message: Message, important: boolean) {
    const current = messageRecordsRef.current.get(message.id) ?? message;
    if (settingImportanceMessageIdRef.current || current.isUrgent || current.isImportant === important
      || messageMutationTokensRef.current.has(message.id)
      || hasPendingReactionMutation(pendingReactionKeysRef.current, message.chatId, message.id)) return;
    const mutationToken = crypto.randomUUID();
    messageMutationTokensRef.current.set(message.id, mutationToken);
    settingImportanceMessageIdRef.current = message.id;
    messageChangeVersion.current += 1;
    setSettingImportanceMessageId(message.id);
    messageRecordsRef.current.set(message.id, { ...current, isImportant: important });
    setMessageRecordsVersion((version) => version + 1);
    try {
      const updated = await invoke<Message>("set_message_important", {
        chatId: message.chatId,
        messageId: message.id,
        important,
      });
      messageChangeVersion.current += 1;
      if (messageMutationTokensRef.current.get(message.id) === mutationToken) {
        const latest = messageRecordsRef.current.get(message.id) ?? current;
        messageRecordsRef.current.set(message.id, { ...latest, isImportant: updated.isImportant });
        if (selectedChatIdRef.current === message.chatId) {
          setMessageRecordsVersion((version) => version + 1);
        }
        messageMutationTokensRef.current.delete(message.id);
      }
      setMessageIssue(null);
    } catch (error) {
      messageChangeVersion.current += 1;
      const issue = readAppError(error);
      const ownsMutation = messageMutationTokensRef.current.get(message.id) === mutationToken;
      if (issue.code !== "message_cache_update_failed" && ownsMutation) {
        if (isMutationOutcomeUncertain(issue.code)) {
          try {
            const refreshed = await invoke<Message>("refresh_chat_message_from_server", {
              chatId: message.chatId,
              messageId: message.id,
            });
            if (selectedChatIdRef.current === message.chatId) {
              messageRecordsRef.current.set(message.id, refreshed);
              setMessageRecordsVersion((version) => version + 1);
            }
            if (refreshed.isImportant === important) {
              setMessageIssue(null);
              return;
            }
          } catch (reconciliationError) {
            if (selectedChatIdRef.current === message.chatId) {
              const latest = messageRecordsRef.current.get(message.id) ?? current;
              if (latest.isImportant === important) {
                messageRecordsRef.current.set(message.id, { ...latest, isImportant: current.isImportant });
                setMessageRecordsVersion((version) => version + 1);
              }
            }
            const reconciliationIssue = readIssue(reconciliationError, true);
            if (isReauthenticationIssue(reconciliationIssue)) {
              reportError(reconciliationError, setMessageIssue, true);
            } else {
              setMessageIssue({
                code: "message_importance_unconfirmed",
                message: t("chat-screen-labels.importanceUnconfirmed"),
              });
            }
            return;
          }
        } else if (selectedChatIdRef.current === message.chatId) {
          const latest = messageRecordsRef.current.get(message.id) ?? current;
          if (latest.isImportant === important) {
            messageRecordsRef.current.set(message.id, { ...latest, isImportant: current.isImportant });
            setMessageRecordsVersion((version) => version + 1);
          }
        }
      }
      reportError(error, setMessageIssue, true);
    } finally {
      if (messageMutationTokensRef.current.get(message.id) === mutationToken) {
        messageMutationTokensRef.current.delete(message.id);
      }
      if (settingImportanceMessageIdRef.current === message.id) settingImportanceMessageIdRef.current = null;
      setSettingImportanceMessageId((pending) => pending === message.id ? null : pending);
    }
  }

  async function changeMessageReaction(message: Message, reactionType: string, remove: boolean) {
    const key = `${message.chatId}\u001f${message.id}\u001f${reactionType}`;
    if (messageMutationTokensRef.current.has(message.id)) return;
    const currentMessage = messageRecordsRef.current.get(message.id) ?? message;
    const previousReaction = currentMessage.reactions.find((reaction) => reaction.reactionType === reactionType) ?? null;
    const currentUser = useAuthStore.getState().currentUserProfile;
    let queue = reactionMutationQueuesRef.current.get(key);
    if (!queue) {
      queue = { desiredMine: Boolean(previousReaction?.isMine), confirmed: previousReaction, running: false, revision: 0 };
      reactionMutationQueuesRef.current.set(key, queue);
    }
    const desiredMine = !remove;
    if (queue.desiredMine === desiredMine) return;
    queue.desiredMine = desiredMine;
    queue.revision += 1;
    const chatGeneration = messageChatGenerationRef.current;
    const updateVisibleMessage = (update: (current: Message) => Message) => {
      if (selectedChatIdRef.current !== message.chatId || messageChatGenerationRef.current !== chatGeneration) return;
      const current = messageRecordsRef.current.get(message.id) ?? message;
      messageRecordsRef.current.set(message.id, update(current));
      setMessageRecordsVersion((version) => version + 1);
    };
    const mergeServerReactions = (current: Message, incoming: Message) => {
      const prefix = `${message.chatId}\u001f${message.id}\u001f`;
      const pendingTypes = new Set([...pendingReactionKeysRef.current]
        .filter((pendingKey) => pendingKey.startsWith(prefix) && pendingKey !== key)
        .map((pendingKey) => pendingKey.slice(prefix.length)));
      return mergeReactionsInOrder(current.reactions, incoming.reactions, pendingTypes);
    };

    pendingReactionKeysRef.current.add(key);
    setPendingReactionKeys(new Set(pendingReactionKeysRef.current));
    updateVisibleMessage((current) => ({
      ...current,
      reactions: applyOwnReactionIntent(current.reactions, reactionType, desiredMine, currentUser),
    }));
    if (queue.running) return;
    queue.running = true;

    void (async () => {
      let lastError: unknown = null;
      try {
        // One operation per reaction at a time. New clicks update desiredMine immediately;
        // the drain reconciles them in order after the in-flight server response.
        while (Boolean(queue!.confirmed?.isMine) !== queue!.desiredMine) {
          const operationMine = queue!.desiredMine;
          const operationRevision = queue!.revision;
          try {
            const updated = await invoke<Message>("change_message_reaction", {
              chatId: message.chatId,
              messageId: message.id,
              reactionType,
              remove: !operationMine,
            });
            messageChangeVersion.current += 1;
            queue!.confirmed = updated.reactions.find((reaction) => reaction.reactionType === reactionType) ?? null;
            updateVisibleMessage((current) => {
              const serverMerged = mergeServerReactions(current, updated);
              return { ...current, reactions: applyOwnReactionIntent(serverMerged, reactionType, queue!.desiredMine, currentUser) };
            });
            lastError = null;
          } catch (error) {
            lastError = error;
            const issue = readAppError(error);
            const outcomeMayBeUnknown = issue.code === "message_cache_update_failed"
              || ["write_interrupted", "connection_lost", "browser_protocol"].includes(issue.code ?? "");
            if (outcomeMayBeUnknown) {
              try {
                const refreshed = await invoke<Message>("refresh_chat_message_from_server", {
                  chatId: message.chatId,
                  messageId: message.id,
                });
                queue!.confirmed = refreshed.reactions.find((reaction) => reaction.reactionType === reactionType) ?? null;
                updateVisibleMessage((current) => {
                  const serverMerged = mergeServerReactions(current, refreshed);
                  return { ...current, reactions: applyOwnReactionIntent(serverMerged, reactionType, queue!.desiredMine, currentUser) };
                });
                lastError = null;
              } catch (reconciliationError) {
                lastError = reconciliationError;
                break;
              }
            } else if (queue!.revision === operationRevision) {
              break;
            }
            // A newer intent arrived while this request was in flight. Reconcile once
            // against its latest desired state; never replay an old click after a newer one.
            if (queue!.revision === operationRevision) break;
          }
        }

        if (lastError && Boolean(queue!.confirmed?.isMine) !== queue!.desiredMine) {
          updateVisibleMessage((current) => ({
            ...current,
            reactions: restoreOwnReaction(current.reactions, reactionType, queue!.confirmed, currentUser),
          }));
          const issue = readIssue(lastError, true);
          if (isReauthenticationIssue(issue)) reportError(lastError, setMessageIssue, true);
          else if (readAppError(lastError).code === "message_cache_update_failed"
            || ["write_interrupted", "connection_lost", "browser_protocol"].includes(readAppError(lastError).code ?? "")) {
            setMessageIssue({
              code: "message_reaction_unconfirmed",
              message: t("chat-screen-labels.reactionUnconfirmed"),
            });
          } else reportError(lastError, setMessageIssue, true);
        } else {
          setMessageIssue(null);
        }
      } finally {
        queue!.running = false;
        pendingReactionKeysRef.current.delete(key);
        setPendingReactionKeys(new Set(pendingReactionKeysRef.current));
        if (reactionMutationQueuesRef.current.get(key) === queue) reactionMutationQueuesRef.current.delete(key);
      }
    })();
  }

  async function restoreMessage(message: Message) {
    if (restoringMessageRef.current || messageMutationTokensRef.current.has(message.id)
      || hasPendingReactionMutation(pendingReactionKeysRef.current, message.chatId, message.id)) return;
    const original = messageRecordsRef.current.get(message.id) ?? message;
    if (original.deliveryState !== "deleted") return;
    restoringMessageRef.current = true;
    const mutationToken = crypto.randomUUID();
    messageMutationTokensRef.current.set(message.id, mutationToken);
    setRestoringMessageId(message.id);
    setMessageIssue(null);
    const optimistic: Message = {
      ...original,
      body: original.content.blocks.length ? original.body : t("chat-screen-labels.restoring"),
      deliveryState: "sent",
      modifiedAt: dayjs.utc().toISOString(),
    };
    if (selectedChatIdRef.current === message.chatId) {
      messageRecordsRef.current.set(message.id, optimistic);
      setMessageRecordsVersion((version) => version + 1);
    }
    setChats((current) => updateConversationPreview(current, message.chatId, optimistic));
    try {
      const restored = await invoke<Message>("restore_message", { chatId: message.chatId, messageId: message.id });
      messageChangeVersion.current += 1;
      if (messageMutationTokensRef.current.get(message.id) === mutationToken) {
        if (selectedChatIdRef.current === restored.chatId) {
          messageRecordsRef.current.set(restored.id, restored);
          setMessageRecordsVersion((version) => version + 1);
        }
        setChats((current) => updateConversationPreview(current, restored.chatId, restored));
        setMessageIssue(null);
      }
    } catch (error) {
      if (messageMutationTokensRef.current.get(message.id) === mutationToken) {
        const issue = readAppError(error);
        if (issue.code === "message_cache_update_failed") {
          // Graph confirmed the restore; retain the confirmed state if SQLite failed.
          reportError(error, setMessageIssue, true);
          return;
        }
        if (isMutationOutcomeUncertain(issue.code)) {
          try {
            const refreshed = await invoke<Message>("refresh_chat_message_from_server", {
              chatId: message.chatId,
              messageId: message.id,
            });
            if (selectedChatIdRef.current === refreshed.chatId) {
              messageRecordsRef.current.set(refreshed.id, refreshed);
              setMessageRecordsVersion((version) => version + 1);
            }
            setChats((current) => updateConversationPreview(current, refreshed.chatId, refreshed));
            if (refreshed.deliveryState !== "deleted") {
              setMessageIssue(null);
              return;
            }
            setMessageIssue(issue);
            return;
          } catch (reconciliationError) {
            if (selectedChatIdRef.current === message.chatId) {
              messageRecordsRef.current.set(message.id, original);
              setMessageRecordsVersion((version) => version + 1);
            }
            setChats((current) => updateConversationPreview(current, message.chatId, original));
            const reconciliationIssue = readIssue(reconciliationError, true);
            if (isReauthenticationIssue(reconciliationIssue)) {
              reportError(reconciliationError, setMessageIssue, true);
            } else {
              setMessageIssue({
                code: "message_restore_unconfirmed",
                message: t("chat-screen-labels.restoreUnconfirmed"),
              });
            }
            return;
          }
        }
        if (selectedChatIdRef.current === message.chatId) {
          messageRecordsRef.current.set(message.id, original);
          setMessageRecordsVersion((version) => version + 1);
        }
        setChats((current) => updateConversationPreview(current, message.chatId, original));
        reportError(error, setMessageIssue, true);
      }
    } finally {
      if (messageMutationTokensRef.current.get(message.id) === mutationToken) {
        messageMutationTokensRef.current.delete(message.id);
      }
      restoringMessageRef.current = false;
      setRestoringMessageId((current) => current === message.id ? null : current);
    }
  }

  const startChatListResize = (event: PointerEvent<HTMLButtonElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    resizeStart.current = { pointerX: event.clientX, width: chatListWidth };
    event.currentTarget.setPointerCapture(event.pointerId);
    setIsResizingChatList(true);
  };
  const moveChatListResize = (event: PointerEvent<HTMLButtonElement>) => {
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
    setChatListWidth(clampChatListWidth(resizeStart.current.width + event.clientX - resizeStart.current.pointerX, chatLayoutRef.current));
  };
  const stopChatListResize = (event: PointerEvent<HTMLButtonElement>) => {
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
    setIsResizingChatList(false);
  };
  const handleChatListResizeKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    let nextWidth: number;
    if (event.key === "ArrowLeft") nextWidth = chatListWidth - 12;
    else if (event.key === "ArrowRight") nextWidth = chatListWidth + 12;
    else if (event.key === "Home") nextWidth = MIN_CHAT_LIST_WIDTH;
    else if (event.key === "End") nextWidth = MAX_CHAT_LIST_WIDTH;
    else return;
    event.preventDefault();
    setChatListWidth(clampChatListWidth(nextWidth, chatLayoutRef.current));
  };
  const resetChatListWidth = () => setChatListWidth(clampChatListWidth(DEFAULT_CHAT_LIST_WIDTH, chatLayoutRef.current));
  const openPinnedMessages = () => {
    if (!pinScope) return;
    setPinnedMessagesOpen(true);
    void ensurePinnedChatMessagesLoaded(selectedChatId);
  };
  const selectConversationTab = (tab: typeof conversationTab) => {
    setConversationTab(tab);
    setAddTabRequest(0);
  };
  const openAddTab = () => {
    setConversationTab("apps");
    setAddTabRequest((request) => request + 1);
  };
  const callPanelLabel = showCallPanel ? t("chat-screen-labels.collapseCallPanel") : t("chat-screen-labels.expandCallPanel");
  const headerActions: ChatHeaderAction[] = [
    { icon: PersonAddRegular, label: t("chat-list.participants"), onSelect: openChatMembers, className: "@min-[580px]:hidden" },
    { icon: SearchRegular, label: t("chat-list.searchConversation"), onSelect: openConversationSearch, className: "@min-[430px]:hidden" },
  ];
  if (supportsChatExtensions) {
    headerActions.push(
      { icon: WindowHeaderHorizontalRegular, label: t("chat-list.apps"), onSelect: () => selectConversationTab("apps"), className: "@min-[660px]:hidden" },
      { icon: AddRegular, label: t("chat-tabs.addSite"), onSelect: openAddTab, className: "@min-[480px]:hidden" },
    );
  }
  if (pinScope) headerActions.push({ icon: PinRegular, label: t("message-dialog.pinnedTitle"), onSelect: openPinnedMessages });
  if (!detachedChatId && selectedChat) {
    headerActions.push(
      { icon: OpenRegular, label: t("chat-context.openWindow"), onSelect: () => {
        void invoke("open_chat_window", { chatId: selectedChat.id }).catch((error) => setChatActionIssue(readIssue(error)));
      } },
      { icon: CalendarMonthRegular, label: t("meeting.openCalendar"), onSelect: () => onNavigate("calendar"), className: "@min-[700px]:hidden" },
      { icon: showCallPanel ? PanelRightContractRegular : PanelRightExpandRegular, label: callPanelLabel, onSelect: onToggleCallPanel, className: "@min-[760px]:hidden" },
    );
  }
  const handleComposerFormattingChange = () => {
    const stream = messageStreamRef.current;
    if (!stream || messageScrollModeRef.current !== "FOLLOWING_LATEST" || messageWindow.length === 0) return;
    positionMessageIndex(messageWindow.length - 1, "end", "composer-resize");
  };

  return (
    <section
      ref={chatLayoutRef}
      className={detachedChatId ? "relative grid h-full min-h-0 w-full grid-cols-[minmax(0,1fr)] overflow-hidden bg-app-bg" : `${chatUiStyles.conversationLayout.shell}${isResizingChatList ? " cursor-col-resize select-none transition-none [&_*]:cursor-col-resize [&_*]:select-none" : ""}`}
      style={detachedChatId ? undefined : { "--chat-list-width": `${chatListWidth}px`, "--call-pane-width": showCallPanel ? "330px" : "0px" } as CSSProperties}
      aria-label={t("chat-list.chat")}
    >
      {!detachedChatId && <>
      <aside className="flex min-h-0 min-w-0 flex-col bg-[var(--chat-list)] group-data-[native-window-material=true]/app:bg-[color-mix(in_srgb,var(--chat-list)_84%,transparent)] group-data-[native-window-material=true]/app:[-webkit-backdrop-filter:blur(22px)_saturate(125%)] group-data-[native-window-material=true]/app:[backdrop-filter:blur(22px)_saturate(125%)] max-[740px]:hidden" id="chat-list-pane">
        <div className="flex h-12 shrink-0 items-center justify-between pl-3 pr-2.5">
          <div className="min-w-0">
            <h1 className="m-0 text-[17px] font-semibold tracking-[-0.04em]">{t("chat-list.chat")}</h1>
          </div>
          <div className="flex gap-[3px]">
            <button className="inline-flex h-8 min-w-8 items-center justify-center rounded-md px-2 text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:cursor-wait disabled:opacity-60" aria-label={t("chat-list.refresh")} title={t("chat-list.refresh")} onClick={() => void refreshChats()} disabled={isLoadingChats}><ArrowClockwiseRegular fontSize={16} className={isLoadingChats ? "animate-spin" : ""} /></button>
            <button className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label={t("chat-list.filter")}><FilterRegular fontSize={18} /></button>
            <button className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label={t("chat-list.newMessage")} onClick={() => { setNewChatIssue(null); setNewChatOpen(true); }}><AddCircleRegular fontSize={18} /></button>
          </div>
        </div>
        <div className="flex gap-[7px] border-b border-line px-3 pb-2">
          <button className={`inline-flex min-h-[29px] items-center whitespace-nowrap rounded-lg border px-2.5 text-[11px] transition-colors ${chatListFilter === "unread" ? "border-brand bg-brand text-text-on-accent" : "border-line bg-surface-1 text-muted hover:bg-surface-2"}`} type="button" aria-pressed={chatListFilter === "unread"} onClick={() => { setChatListFilter("unread"); void loadChatUnreadStates(); }} title={hasKnownUnreadState ? t("chat-list.unreadFilter") : t("chat-list.unreadLookup")}>{t("chat-list.unread")}</button>
          <button className={`inline-flex min-h-[29px] items-center whitespace-nowrap rounded-lg border px-2.5 text-[11px] transition-colors ${chatListFilter === "chats" ? "border-brand bg-brand text-text-on-accent" : "border-line bg-surface-1 text-muted hover:bg-surface-2"}`} type="button" aria-pressed={chatListFilter === "chats"} onClick={() => setChatListFilter("chats")}>{t("chat-list.chats")}</button>
          <button className={`inline-flex min-h-[29px] items-center whitespace-nowrap rounded-lg border px-2.5 text-[11px] transition-colors ${chatListFilter === "meetings" ? "border-brand bg-brand text-text-on-accent" : "border-line bg-surface-1 text-muted hover:bg-surface-2"}`} type="button" aria-pressed={chatListFilter === "meetings"} onClick={() => setChatListFilter("meetings")}>{t("chat-list.meetings")}</button>
        </div>
        {chatActionIssue && <div className="mx-3 mt-2 flex items-center justify-between gap-2 rounded-md border border-line bg-surface-1 px-3 py-2 text-xs text-muted" role="status" aria-live="polite">
          <span className="min-w-0 truncate">{chatActionIssue.message}</span>
          {chatActionIssue && <button className="inline-flex size-6 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text" type="button" aria-label={t("chat-list.closeActionNotice")} onClick={() => setChatActionIssue(null)}><DismissRegular fontSize={13} /></button>}
        </div>}
        {chatListFilter === "unread" && (isLoadingUnreadStates || unreadStateIssue || unknownUnreadCount > 0) && <div className="mx-3 mt-2 flex items-center justify-between gap-2 rounded-md border border-line bg-surface-1 px-3 py-2 text-xs text-muted" role="status" aria-live="polite">
          <span className="min-w-0">{isLoadingUnreadStates
            ? "Consultando estado de leitura…"
            : unreadStateIssue?.code === "graph_scope_unavailable" || unreadStateIssue?.code === "graph_forbidden"
              ? t("chat-screen-labels.syncReadDenied")
              : unreadStateIssue?.message ?? t("chat-list.unreadUnknown", { arg1: unknownUnreadCount })}</span>
          {!isLoadingUnreadStates && unknownUnreadCount > 0 && <button className="shrink-0 rounded-md border border-line bg-surface-2 px-2 py-1 font-medium text-app-text transition-colors hover:bg-surface-3" type="button" onClick={() => void loadChatUnreadStates()}>{t("chat-list.lookup")}</button>}
        </div>}
        <div data-chat-list-viewport className="min-h-0 flex-1 overflow-y-auto px-[7px] pb-4 pt-2 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden" onScroll={handleChatListScroll}>
          <div className="flex items-center gap-1.5 px-[7px] pb-[7px] pt-3 text-[10px] font-semibold tracking-[0.07em] text-muted"><ChevronDownRegular fontSize={14} /> {t("chat-list.quickViews")}</div>
          <button className="flex h-[34px] w-full items-center gap-2.5 rounded-[7px] border-0 bg-transparent px-3.5 text-left text-xs text-muted transition-colors hover:bg-surface-2 [&_svg]:text-brand-bright" type="button" onClick={openMentions}><MentionRegular fontSize={17} /> {t("chat-list.mentions")}</button>
          <button className="flex h-[34px] w-full items-center gap-2.5 rounded-[7px] border-0 bg-transparent px-3.5 text-left text-xs text-muted transition-colors hover:bg-surface-2 [&_svg]:text-brand-bright" type="button" onClick={openSavedMessages}><BookmarkRegular fontSize={17} /> {t("chat-list.saved")}</button>
          <ChatSectionsList
            state={chatSections}
            chats={filteredChats}
            fetchingChats={fetchingSectionChats}
            renderChat={(chat) => (
              <ChatRow
                chat={chat}
                today={messageDayKey}
                typingNames={Object.values(typingByConversation[chat.id] ?? {})}
                active={chat.id === selectedChatId}
                showPreview={showChatPreviews}
                muted={mutedChatIds.has(chat.id)}
                authStatus={authStatus}
                currentUserId={currentUserId}
                onEnsureMuteState={loadChatMuteState}
                onClick={() => setSelectedChatId(chat.id)}
                onOpenContextMenu={(x, y, anchor) => {
                  setChatMenu({ chat, x, y, anchor });
                  if (!muteStateLoaded.has(chat.id)) void loadChatMuteState(chat.id, true);
                }}
              />
            )}
          />
          {chatMenu && <ChatContextMenu
            chat={chatMenu.chat}
            x={chatMenu.x}
            y={chatMenu.y}
            anchor={chatMenu.anchor}
            sections={sections ?? []}
            currentSection={sectionForChat(chatMenu.chat.id)}
            muted={mutedChatIds.has(chatMenu.chat.id)}
            muteReady={muteStateLoaded.has(chatMenu.chat.id)}
            availabilityFollowSupported={Boolean(availabilityTargetForChat(chatMenu.chat, currentUserId) && currentAccountId)}
            availabilityFollowed={availabilityFollows.has(normalizeTeamsIdentity(availabilityTargetForChat(chatMenu.chat, currentUserId)?.userId ?? ""))}
            onClose={() => setChatMenu(null)}
            onOpenWindow={() => {
              setChatActionIssue(null);
              void invoke("open_chat_window", { chatId: chatMenu.chat.id }).catch((error) => setChatActionIssue(readIssue(error)));
            }}
            onMarkUnread={() => void markChatUnread(chatMenu.chat.id)}
            onMarkRead={() => void markContextChatRead(chatMenu.chat)}
            onMove={(sectionId) => void chatSections.change({ kind: "moveChat", chatId: chatMenu.chat.id, sectionId })}
            onCreateSection={() => setContextSectionDialog({ kind: "create" })}
            onMute={() => void setContextChatMuted(chatMenu.chat)}
            onToggleAvailabilityFollow={() => toggleAvailabilityFollow(chatMenu.chat)}
            onManageApps={() => { setSelectedChatId(chatMenu.chat.id); selectConversationTab("apps"); }}
            onWorkflows={() => {
              void invoke<void>("open_workflows_portal").catch((error) => setChatActionIssue(readIssue(error)));
            }}
            onCopyLink={() => {
              const context = encodeURIComponent(JSON.stringify({ contextType: "chat" }));
              void navigator.clipboard.writeText(`https://teams.microsoft.com/l/chat/${chatMenu.chat.id}/conversations?context=${context}`)
                .then(() => setChatActionIssue(null))
                .catch((error) => setChatActionIssue(readIssue(error)));
            }}
            onRemoveHistory={() => void removeContextChatHistory(chatMenu.chat)}
            onHide={() => void hideContextChat(chatMenu.chat)}
          />}
          {contextSectionDialog && <ChatSectionDialog
            key={`context-${contextSectionDialog.kind}`}
            dialog={contextSectionDialog}
            sections={sections ?? []}
            saving={chatSections.saving}
            issue={chatSections.issue}
            onClose={() => setContextSectionDialog(null)}
            onChange={(change: SectionChange) => {
              void chatSections.change(change).then((saved) => { if (saved) setContextSectionDialog(null); });
            }}
            onAction={setContextSectionDialog}
          />}
          {hasMoreChats && chatListFilter !== "meetings" && <button className="my-2 inline-flex min-h-[34px] w-full cursor-pointer items-center justify-center rounded-[7px] border border-line bg-transparent px-2 text-[11px] text-muted transition-colors hover:border-brand hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-progress disabled:opacity-65 motion-reduce:transition-none" type="button" onClick={() => void loadMoreChats()} disabled={isLoadingMoreChats}>{isLoadingMoreChats ? t("chat-screen.loadingConversations") : t("chat-screen.loadMoreConversations")}</button>}
          {!filteredChats.length && <p className="empty-search [padding:16px_10px] text-muted [font-size:12px]">{isLoadingChats
            ? profileReady ? t("chat-screen.loadingConversations") : t("chat-screen.confirmingAccountCache")
            : chatListFilter === "unread" ? unknownUnreadCount === 0
                ? hasKnownUnreadState ? t("chat-screen.noUnreadConversations") : t("chat-screen.noUnreadFilter")
                : isLoadingUnreadStates ? t("chat-screen.checkingUnread")
                  : unreadStateIssue?.code === "graph_scope_unavailable" || unreadStateIssue?.code === "graph_forbidden"
                    ? t("chat-screen-labels.syncReadDenied")
                    : unreadStateIssue?.message ?? t("chat-screen.readStateNotChecked")
              : chatListFilter === "meetings" ? isLoadingMoreChats ? t("chat-screen.searchingMeetings") : t("chat-screen.noMeetingConversations")
              : isReauthenticationIssue(authIssue) ? t("chat-screen.sessionNeedsAttention")
                : issue ? authStatus === "authenticated"
                  ? t("chat-screen.authenticatedSyncHint")
                  : t("chat-screen.unconfirmedSyncHint")
                  : t("chat-screen.listNotSynced")}</p>}
          {!filteredChats.length && !isLoadingChats && chatListFilter === "unread" && unknownUnreadCount > 0 && <button
            className="mx-4 mt-2 inline-flex min-h-8 items-center gap-2 rounded-md border border-line bg-surface-2 px-3 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60"
            type="button"
            onClick={() => void loadChatUnreadStates()}
            disabled={isLoadingUnreadStates}
          ><ArrowClockwiseRegular fontSize={13} className={isLoadingUnreadStates ? "animate-spin" : ""} /> {isLoadingUnreadStates ? t("chat-screen.checkingReadState") : t("chat-screen.checkReadState")}</button>}
          {!filteredChats.length && !isLoadingChats && chatListFilter !== "unread" && <button
            className="mx-4 mt-2 inline-flex min-h-8 items-center gap-2 rounded-md border border-line bg-surface-2 px-3 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60"
            type="button"
            onClick={() => void refreshChats()}
            disabled={isLoadingChats}
          ><ArrowClockwiseRegular fontSize={13} /> {t("chat-screen.updateConversations")}</button>}
        </div>
      </aside>

      <button
        type="button"
        className="group relative z-[2] flex min-h-0 w-px min-w-0 touch-none cursor-col-resize items-stretch justify-center border-0 bg-transparent p-0 outline-none max-[740px]:hidden"
        role="separator"
        aria-label={t("chat-list.resize")}
        aria-controls="chat-list-pane conversation-pane"
        aria-orientation="vertical"
        aria-valuemin={MIN_CHAT_LIST_WIDTH}
        aria-valuemax={getChatListWidthLimits(chatLayoutRef.current).max}
        aria-valuenow={Math.round(chatListWidth)}
        aria-valuetext={`${Math.round(chatListWidth)} pixels`}
        tabIndex={0}
        title={t("chat-list.resizeHint")}
        onPointerDown={startChatListResize}
        onPointerMove={moveChatListResize}
        onPointerUp={stopChatListResize}
        onPointerCancel={stopChatListResize}
        onLostPointerCapture={() => setIsResizingChatList(false)}
        onKeyDown={handleChatListResizeKey}
        onDoubleClick={resetChatListWidth}
      >
        <span className="absolute inset-y-0 left-1/2 z-[1] w-[9px] -translate-x-1/2 cursor-col-resize" aria-hidden="true" />
        <span className="relative z-[1] block h-full w-[var(--chat-list-divider-width)] min-w-[var(--chat-list-divider-width)] bg-[var(--chat-list-divider-color)] transition-colors group-hover:bg-brand-bright group-focus-visible:bg-brand-bright" aria-hidden="true" />
        <span className="pointer-events-none absolute left-1/2 top-1/2 z-[2] inline-flex h-8 w-3 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full border border-line bg-surface-2 text-muted opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100 group-active:opacity-100">
          <DragRegular fontSize={12} aria-hidden="true" />
        </span>
      </button>
      </>}

      <section className={chatUiStyles.conversationLayout.pane} id="conversation-pane">
        <header className="relative z-30 flex h-[60px] shrink-0 items-center gap-2 border-b border-line bg-surface-1 px-3 @min-[580px]:gap-3 @min-[580px]:px-4">
          {selectedChat ? <div {...selectedChatContactHoverProps} className={selectedChatContact ? "shrink-0 cursor-pointer" : "shrink-0"}><ConversationAvatar
            chatId={selectedChat.id}
            initials={initialsFor(selectedChat.title)}
            color={colorFor(selectedChat.id)}
            size="md"
            group={isGroupConversation(selectedChat)}
            meeting={isMeetingConversation(selectedChat)}
            members={selectedChat.avatarMembers}
            hasCustomAvatar={selectedChat.hasCustomAvatar}
            avatarPhotoRef={selectedChat.avatarPhotoRef}
          /></div> : <span className="size-avatar-chat-header shrink-0 rounded-full bg-surface-3" aria-hidden="true" />}
          <div className="flex min-w-0 max-w-80 flex-col gap-0.5">
            <div className="flex min-w-0 items-center gap-1.5">
              <h2 title={selectedChat?.title} className="m-0 min-w-0 truncate text-base leading-5 font-semibold text-app-text">{selectedChat?.title ?? t("chat-screen-labels.noChatSelected")}</h2>
              {selectedChat?.chatType === "group" && <button
                type="button"
                className="inline-flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright"
                aria-label={t("chat-list.renameGroup")}
                title={t("chat-list.renameGroup")}
                onClick={() => {
                  setRenameChatIssue(null);
                  setRenameChatTarget({ chatId: selectedChat.id, title: selectedChat.title });
                }}
              ><EditRegular fontSize={13} /></button>}
            </div>
            {(isLoadingMessages || historyIssue) && <span className="hidden truncate text-xs text-muted @min-[480px]:block" role="status" aria-live="polite">{isLoadingMessages
              ? t("chat-screen.loadingMessages")
              : messageWindow.length ? t("chat-screen.localMessagesPending", { arg1: messageWindow.length }) : t("chat-screen.messagesNotLoadedRetry")}</span>}
            {typingNames.length > 0 && <span className="flex min-w-0 items-center gap-1.5 text-xs font-medium text-good" role="status" aria-live="polite" aria-atomic="true">
              <span className="size-1.5 shrink-0 animate-pulse rounded-full bg-good" aria-hidden="true" />
              <span className="truncate">{formatChatTypingPreview(typingNames)}</span>
            </span>}
          </div>
          {selectedChat && <div className="flex shrink-0 items-center gap-0.5 self-stretch" role="group" aria-label={t("chat-list.conversationContent")}>
            {(["chat", "shared", "apps"] as const).filter((tab) => tab !== "apps" || supportsChatExtensions).map((tab) => {
              const title = tab === "chat" ? t("chat-list.chat") : tab === "shared" ? t("chat-list.shared") : t("chat-list.apps");
              return <button
                key={tab}
                type="button"
                aria-label={title}
                aria-pressed={conversationTab === tab}
                className={`relative cursor-pointer items-center justify-center self-stretch whitespace-nowrap px-1.5 text-xs font-medium transition-colors hover:text-app-text focus-visible:rounded-md focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-brand-bright after:absolute after:inset-x-1.5 after:bottom-0 after:h-[3px] after:rounded-t-sm @min-[580px]:px-2.5 @min-[580px]:after:inset-x-2.5 ${conversationTab === tab ? "text-app-text after:bg-brand" : "text-muted after:bg-transparent"} ${tab === "apps" ? "hidden @min-[660px]:inline-flex" : "inline-flex"}`}
                onClick={() => selectConversationTab(tab)}
              >{tab === "shared" ? <><span className="@max-[400px]:hidden">{title}</span><span className="@min-[400px]:hidden" aria-hidden="true">{t("chat-list.files")}</span></> : title}</button>;
            })}
            {supportsChatExtensions && <button type="button" className={`${chatHeaderIconButtonClass} ml-0.5 hidden @min-[480px]:grid`} aria-label={t("chat-tabs.addSite")} title={t("chat-tabs.addSite")} onClick={openAddTab}><AddRegular fontSize={17} aria-hidden="true" /></button>}
          </div>}
          <div className="ml-auto flex shrink-0 items-center gap-0.5" role="group" aria-label={t("chat-screen-labels.conversationActions")}>
            {!detachedChatId && <button
              type="button" className={`${chatHeaderIconButtonClass} ${selectedChat ? "hidden @min-[700px]:grid" : ""}`}
              aria-label={t("meeting.openCalendar")} title={t("meeting.openCalendar")} onClick={() => onNavigate("calendar")}
            ><CalendarMonthRegular fontSize={17} aria-hidden="true" /></button>}
            {selectedChat && <>
              <button className={`${chatHeaderIconButtonClass} hidden @min-[580px]:grid`} type="button" aria-label={t("chat-list.participants")} title={t("chat-list.participants")} onClick={openChatMembers}><PersonAddRegular fontSize={17} aria-hidden="true" /></button>
              <button ref={searchTriggerRef} className={`${chatHeaderIconButtonClass} hidden @min-[430px]:grid`} type="button" aria-label={t("chat-list.searchConversation")} aria-expanded={conversationSearchOpen} title={t("chat-list.searchThisConversation")} onClick={openConversationSearch}><SearchRegular fontSize={17} aria-hidden="true" /></button>
              {!detachedChatId && <button className={`${chatHeaderIconButtonClass} hidden @min-[760px]:grid`} type="button" aria-label={callPanelLabel} aria-pressed={showCallPanel} title={callPanelLabel} onClick={onToggleCallPanel}>{showCallPanel ? <PanelRightContractRegular fontSize={17} aria-hidden="true" /> : <PanelRightExpandRegular fontSize={17} aria-hidden="true" />}</button>}
              {(pinScope || !detachedChatId || supportsChatExtensions) && <ChatHeaderActionMenu key={selectedChat.id} label={t("chat-screen-labels.conversationActions")} actions={headerActions} triggerRef={headerOverflowRef} />}
            </>}
          </div>
        </header>
        {primaryPinnedId && <PinnedMessageBar
          key={pinScope}
          message={primaryPinnedMessage}
          loading={!loadedPinnedPreview}
          canUnpin={primaryPinnedMessage?.deliveryState === "sent" && !isLoadingPinnedMessages && !pinningMessageId}
          onOpenMessage={() => void revealPinnedMessage(primaryPinnedId)}
          onOpenList={openPinnedMessages}
          onUnpin={() => { if (primaryPinnedMessage) void setChatMessagePinned(primaryPinnedMessage, false); }}
        />}
        {pinScope && loadedPinScope === pinScope && pinActionIssue && <div className="flex shrink-0 items-center justify-between gap-2 border-b border-warning/30 bg-warning/10 px-4 py-1 text-xs text-warning" role="alert">
          <span>{pinActionIssue}</span>
          <button type="button" className={chatHeaderIconButtonClass} aria-label={t("chat-list.closeActionNotice")} onClick={() => setPinActionIssue("")}><DismissRegular fontSize={14} aria-hidden="true" /></button>
        </div>}
        {detachedChatId && chatActionIssue && <div className="flex items-center justify-between gap-2 border-b border-line px-4 py-2 text-xs text-warning" role="alert">
          <span>{chatActionIssue.message}</span>
          <button type="button" className="grid size-6 shrink-0 cursor-pointer place-items-center rounded-sm hover:bg-surface-2" aria-label={t("chat-list.closeActionNotice")} onClick={() => setChatActionIssue(null)}><DismissRegular fontSize={13} /></button>
        </div>}
        {conversationSearchOpen && selectedChat && <ConversationSearchPanel
          key={selectedChat.id}
          chatId={selectedChat.id}
          onClose={closeConversationSearch}
          onSelect={openSearchResult}
        />}
        {issue && <div className={`flex min-h-10 items-center justify-between gap-3 border-b px-4 py-2 text-sm ${issue.code === "teams_chat_cursor" || issue.code === "teams_chat_list_unavailable" ? "border-line bg-surface-2 text-app-text" : "border-warning/30 bg-warning/10 text-warning"}`} role="status" aria-live="polite">
          <span className="min-w-0">{graphPermissionMissing
            ? t("chat-screen.sessionConnectedGraph", { arg1: messageStateLabel })
            : issue.code === "teams_chat_cursor" || issue.code === "teams_chat_list_unavailable"
              ? authStatus === "authenticated"
                ? t("chat-screen.sessionConnectedList", { arg1: messageStateLabel })
                : authStatus === "checking"
                  ? t("chat-screen.sessionChecking", { arg1: messageStateLabel })
                  : t("chat-screen.sessionUnconfirmed", { arg1: messageStateLabel })
              : authStatus === "authenticated"
                ? t("chat-screen.sessionConnectedList", { arg1: messageStateLabel })
                : t("chat-screen.sessionUnconfirmed", { arg1: messageStateLabel })}</span>
          {!isReauthenticationIssue(issue) && <button
            className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-line bg-surface-2 px-3 py-1.5 text-xs font-medium text-app-text transition-colors hover:bg-surface-3"
            type="button"
            onClick={() => void (authStatus === "authenticated" ? refreshChats() : verifySessionAndLoadChats())}
            disabled={isLoadingChats || isCheckingSession}
          ><ArrowClockwiseRegular fontSize={13} className={isCheckingSession || isLoadingChats ? "animate-spin" : ""} /> {isCheckingSession ? t("chat-screen-labels.checkingTeamsSession") : isLoadingChats ? t("chat-screen.loadingConversations") : t("chat-screen.updateConversations")}</button>}
        </div>}
        {selectedChat && messageIssue && <div className="flex min-h-10 items-center justify-between gap-3 border-b border-warning/30 bg-warning/10 px-4 py-2 text-sm text-warning" role="alert" aria-live="assertive">
          <span className="min-w-0">{messageWindow.length
            ? t("chat-screen.messageSyncFailed", { arg1: messageWindow.length, arg2: messageIssue.message })
            : t("chat-screen.messageLoadFailed", { arg1: messageIssue.message })}</span>
          <button
            className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-warning/30 bg-surface-2 px-3 py-1.5 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60"
            type="button"
            disabled={isLoadingMessages}
            onClick={() => void syncChatNow(selectedChat.id)}
          ><ArrowClockwiseRegular fontSize={13} className={isLoadingMessages ? "animate-spin" : ""} /> {t("chat-list.syncMessages")}</button>
        </div>}
        {savedActionIssue && <div className="flex min-h-9 items-center justify-between gap-3 border-b border-warning/30 bg-warning/10 px-4 py-1.5 text-sm text-warning" role="status" aria-live="polite">
          <span className="min-w-0">{t("chat-screen-labels.savedMessageUpdateFailed")} {savedActionIssue.message}</span>
          <button className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md hover:bg-surface-2" type="button" aria-label={t("chat-list.closeSavedNotice")} onClick={() => setSavedActionIssue(null)}><DismissRegular fontSize={14} /></button>
        </div>}
        <div className="flex min-h-0 flex-1 flex-col gap-4 pb-1">
        {selectedChat && conversationTab === "apps" ? (
          <ChatTabs chatId={selectedChat.id} addRequest={addTabRequest} />
        ) : selectedChat && conversationTab === "shared" ? (
          <ChatSharedFiles
            files={sharedFiles}
            loading={isLoadingSharedFiles}
            hasMore={hasMoreSharedFiles && sharedFiles.length < MAX_SHARED_FILE_REFERENCES}
            reachedLimit={sharedFiles.length >= MAX_SHARED_FILE_REFERENCES}
            loadingMore={isLoadingMoreSharedFiles}
            issue={sharedFilesIssue}
            onLoadMore={() => void loadMoreSharedFiles()}
          />
        ) : <div
          className={chatUiStyles.conversationLayout.stream}
          ref={messageStreamRef}
          onScroll={handleMessageStreamScroll}
          onWheel={(event) => noteMessageScrollInput(event.deltaY < 0)}
          onTouchStart={(event) => { messageTouchYRef.current = event.touches[0]?.clientY ?? null; }}
          onTouchEnd={() => { messageTouchYRef.current = null; }}
          onTouchMove={(event) => {
            const currentY = event.touches[0]?.clientY;
            const previousY = messageTouchYRef.current;
            messageTouchYRef.current = currentY ?? null;
            noteMessageScrollInput(currentY !== undefined && previousY !== null && currentY > previousY);
          }}
          onPointerDown={(event) => {
            if (event.target === event.currentTarget) noteMessageScrollInput();
          }}
          onKeyDown={(event) => {
            if (["ArrowUp", "PageUp", "Home"].includes(event.key)) noteMessageScrollInput(true);
          }}
          tabIndex={0}
          aria-label={t("chat-list.chatHistory")}
        >
          <div className={chatUiStyles.conversationLayout.messageViewport}>
            {messageWindow.length > 0 && (
              <div className={`${!searchTargetMessageId && (initialScrollChatRef.current === selectedChatId || messageScrollModeRef.current === "FOLLOWING_LATEST") ? "mt-auto" : ""} flex min-w-0 shrink-0 flex-col`}>
                {!selectedChatId.startsWith("19:meeting_") && <div className={chatUiStyles.dateSeparators.day}><span>{formatDay(messageWindow[0]?.createdAt, chatLocale)}</span></div>}
                <div ref={virtualMessagesRef} className="virtual-messages relative shrink-0" style={{ height: `${virtualizer.getTotalSize()}px` }}>
              {virtualItems.map((item) => {
                const cursor = messageWindow[item.index];
                if (!cursor) {
                  if (import.meta.env.DEV) console.error("[chat-virtual-invariant] missing cursor for virtual item", {
                    index: item.index,
                    virtualKey: String(item.key),
                    windowCount: messageWindow.length,
                  });
                  return null;
                }
                const message = cursor && messageRecordsRef.current.get(cursor.id);
                const previousCursor = messageWindow[item.index - 1];
                const previous = previousCursor && messageRecordsRef.current.get(previousCursor.id);
                const nextCursor = messageWindow[item.index + 1];
                const nextMessage = nextCursor && messageRecordsRef.current.get(nextCursor.id);
                if (!message) return <div
                  key={stableMessageRenderKey(selectedChatId, cursor.id, messageRenderKeysRef.current)}
                  ref={virtualizer.measureElement}
                  data-index={item.index}
                  data-message-id={cursor?.id}
                  data-message-state="hydrating"
                  className={chatUiStyles.messageLayout.loadingVirtualRow}
                  style={{ transform: `translateY(${item.start - messageListScrollMargin}px)` }}
                  role="status"
                  aria-label={t("chat-list.loadingCachedMessage")}
                ><span className="inline-block px-2 text-xs leading-5 text-muted">{t("chat-screen-labels.loadingCachedMessages")}</span></div>;
                const continuesSenderGroup = continuesMessageGroup(previous, message, timeZone);
                const continuesNextGroup = continuesMessageGroup(message, nextMessage, timeZone);
                const spacingAfterMessage = messageRowSpacingClass(message, nextMessage, timeZone);
                return (
                  <div
                    key={stableMessageRenderKey(selectedChatId, cursor.id, messageRenderKeysRef.current)}
                    ref={virtualizer.measureElement}
                    data-index={item.index}
                    data-message-id={cursor.id}
                    data-message-state="loaded"
                    className={`${chatUiStyles.messageLayout.virtualRow} ${spacingAfterMessage} ${searchTargetMessageId === cursor.id ? "z-10 rounded-lg outline outline-2 outline-offset-2 outline-brand-bright" : ""}`}
                    style={{ transform: `translateY(${item.start - messageListScrollMargin}px)` }}
                    data-search-target={searchTargetMessageId === cursor.id ? "true" : undefined}
                  >
                    <MessageRow
                      message={message}
                      renderKey={stableMessageRenderKey(selectedChatId, message.id, messageRenderKeysRef.current)}
                      isPinned={pinnedMessageIds?.includes(message.id) ?? false}
                      isLoadingPinned={isLoadingPinnedMessages}
                      canPinInChat={Boolean(pinScope)}
                      isPinning={pinningMessageId === message.id}
                      continuesPreviousGroup={continuesSenderGroup}
                      continuesNextGroup={continuesNextGroup}
                      messageDay={messageDay}
                      showSentState={message.id === lastSentId && message.id !== restoringMessageId}
                      pendingReactionTypes={[...pendingReactionKeys]
                        .filter((key) => key.startsWith(`${message.chatId}\u001f${message.id}\u001f`))
                        .map((key) => key.slice(`${message.chatId}\u001f${message.id}\u001f`.length))}
                      isSaved={savedMessageIds[savedMessageKey(message.chatId, message.id)] === true}
                      isSaving={savingMessageKey === savedMessageKey(message.chatId, message.id)}
                      isChangingMessage={isChangingMessage}
                      isSettingImportant={settingImportanceMessageId === message.id}
                      isRestoring={restoringMessageId === message.id}
                    canRetry={message.deliveryState === "failed" && (retryMessagePayloadsRef.current.has(message.id) || recoverRetryPayload(message) !== null)}
                      isActionsMenuOpen={messageActionsMenu?.message.chatId === message.chatId && messageActionsMenu.message.id === message.id}
                      onOpenActions={(menu) => {
                        setMessageActionsMenu(menu);
                        void ensurePinnedChatMessagesLoaded(message.chatId);
                      }}
                      onCloseActions={() => setMessageActionsMenu(null)}
                    onRetry={() => retryMessage(message)}
                      onChangeReaction={(reactionType, remove) => void changeMessageReaction(message, reactionType, remove)}
                      onSetSaved={(saved) => void setMessageSaved(message.chatId, message.id, message.id, saved)}
                      onSetImportant={(important) => void setMessageImportant(message, important)}
                      onTogglePin={(pinned) => void setChatMessagePinned(message, pinned)}
                      onMarkUnreadFromMessage={() => void markChatUnread(message.chatId, message.createdAt)}
                      onReplyQuote={() => openReplyComposer(message)}
                      onForward={() => setForwardTargetMessage(message)}
                      onCopyLink={() => void copyMessageLink(message)}
                      onOutlook={() => openMessageOutlook(message)}
                      onTranslate={() => openMessageTranslation(message)}
                      onChange={(kind) => {
                        setMessageChangeIssue(null);
                        if (kind === "delete") setMessageChange({ message, kind });
                      }}
                      onSaveEdit={(body, setIssue, onSuccess) => void saveMessageChange({ message, kind: "edit" }, body, setIssue, onSuccess)}
                      onRestore={() => void restoreMessage(message)}
                      onOpenMentionProfile={(userId, displayName) => setMentionProfile({ userId, displayName })}
                    />
                  </div>
                );
              })}
                </div>
              </div>
            )}
          {!selectedChat && !isLoadingChats && (
            <div className="flex min-h-full flex-col items-center justify-center gap-2 px-6 py-8 text-center [&>svg]:text-brand-bright [&>b]:text-[13px] [&>b]:font-semibold [&>b]:text-app-text [&>span]:max-w-[330px] [&>span]:text-[11px] [&>span]:leading-[1.5]">
              {authStatus === "authenticated" || graphPermissionMissing ? <CheckmarkRegular fontSize={27} className="text-good" /> : <SearchRegular fontSize={27} />}
              <b>{graphPermissionMissing
                ? t("chat-screen-labels.graphPermissionUnavailable")
                : teamsPermissionMissing
                  ? t("chat-screen-labels.teamsListUnconfirmed")
                : authStatus === "checking"
                  ? t("chat-screen-labels.checkingTeamsSession")
                  : authStatus === "anonymous"
                    ? t("chat-screen-labels.teamsDisconnected")
                    : authStatus === "needs-attention"
                      ? t("chat-screen-labels.sessionNeedsAttention")
                : isReauthenticationIssue(authIssue)
                  ? t("chat-screen-labels.signInAgain")
                  : issue?.code === "teams_chat_cursor" || issue?.code === "teams_chat_list_unavailable"
                    ? t("chat-screen-labels.syncConversationList")
                  : issue
                    ? t("chat-screen-labels.loadConversationsFailed")
                    : chats.length === 0
                      ? t("chat-screen-labels.noConversationsReturned")
                      : t("chat-screen-labels.chooseConversation")}</b>
              <span>{connectionHelpText}</span>
              {authStatus === "authenticated" && (issue || chats.length === 0) && (
                <button
                  className="mt-1 inline-flex min-h-9 items-center gap-2 rounded-md border border-line bg-surface-2 px-3 text-sm font-medium text-app-text transition-colors hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60"
                  type="button"
                  onClick={() => void refreshChats()}
                  disabled={isLoadingChats}
                >
                  <ArrowClockwiseRegular className={isLoadingChats ? "animate-spin" : ""} fontSize={14} />
                  {issue ? t("chat-screen-labels.syncConversations") : t("chat-screen-labels.refreshConversationList")}
                </button>
              )}
            </div>
          )}
          {!selectedChat && isLoadingChats && (
            <div className="flex min-h-full flex-col items-center justify-center gap-2 px-6 py-8 text-center [&>svg]:text-brand-bright [&>b]:text-[13px] [&>b]:font-semibold [&>b]:text-app-text [&>span]:max-w-[330px] [&>span]:text-[11px] [&>span]:leading-[1.5]" role="status" aria-live="polite">
              <SpinnerIosRegular className="animate-spin" fontSize={22} />
              <b>{profileReady ? t("chat-screen.loadingChats") : t("chat-screen.checkingAccount")}</b>
              <span>{profileReady
                ? t("chat-screen.validatingSession")
                : t("chat-screen.syncConversationList")}</span>
            </div>
          )}
          {selectedChat && isLoadingMessages && messageWindow.length === 0 && (
            <div className="flex min-h-full flex-col items-center justify-center gap-2 px-6 py-8 text-center [&>svg]:text-brand-bright [&>b]:text-[13px] [&>b]:font-semibold [&>b]:text-app-text [&>span]:max-w-[330px] [&>span]:text-[11px] [&>span]:leading-[1.5]" role="status" aria-live="polite">
              <SpinnerIosRegular className="animate-spin" fontSize={22} />
              <b>{t("chat-list.loadingHistory")}</b>
              <span>{t("chat-list.loadingHistoryDetail")}</span>
            </div>
          )}
          {selectedChat && !isLoadingMessages && messageWindow.length === 0 && (
            <div className="flex min-h-full flex-col items-center justify-center gap-2 px-6 py-8 text-center [&>svg]:text-brand-bright [&>b]:text-[13px] [&>b]:font-semibold [&>b]:text-app-text [&>span]:max-w-[330px] [&>span]:text-[11px] [&>span]:leading-[1.5]">
              <b>{historyIssue ? t("chat-screen.noMessagesLoaded") : isMeetingConversation(selectedChat) ? t("chat-screen.noMeetingActivity") : t("chat-screen.noMessagesInConversation")}</b>
              <span>{historyIssue?.message ?? (isMeetingConversation(selectedChat)
                ? t("chat-screen.noMessagesMeetingHelp")
                : t("chat-screen.noMessagesHelp"))}</span>
              <button className="my-2 inline-flex min-h-[34px] w-full cursor-pointer items-center justify-center rounded-[7px] border border-line bg-transparent px-2 text-[11px] text-muted transition-colors hover:border-brand hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-progress disabled:opacity-65 motion-reduce:transition-none" type="button" onClick={() => void syncChatNow(selectedChat.id)} disabled={isLoadingMessages}>
                {historyIssue ? t("chat-screen.reloadMessages") : t("chat-screen.updateMessages")}
              </button>
            </div>
          )}
          </div>
        </div>}
        {hasNewerMessages && (
          <div className="relative z-3 mx-auto h-0 w-full max-w-[1024px] shrink-0 px-4 sm:px-8 lg:w-[calc(100%-24px)]">
            <button
              className="absolute bottom-2 right-4 inline-flex min-h-7 cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-md bg-brand px-2.5 text-xs font-medium text-text-on-accent shadow-md transition-colors hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright sm:right-8"
              type="button"
              onClick={() => void jumpToLatest()}
            >
              <ChevronDownRegular fontSize={15} aria-hidden="true" /> {t("chat-list.newMessages")}
            </button>
          </div>
        )}
        <div className={chatUiStyles.conversationLayout.composerRow}>
          <MessageComposer chatId={selectedChatId} enabled={Boolean(selectedChat) && (!detachedChatId || authStatus === "authenticated")} placeholder={composerPlaceholder} onSend={sendMessage} onFormattingChange={handleComposerFormattingChange} replyQuote={replyQuote} onClearReplyQuote={() => setReplyQuote(null)} />
        </div>
        </div>
      </section>

      {!detachedChatId && <CallsSidebar
        ready={mainWindowPresented}
        open={showCallPanel}
        chats={chats}
        onOpenChat={setSelectedChatId}
        onClose={onToggleCallPanel}
        onNavigate={() => onNavigate("calendar")}
      />}
      {membersDialogChatId && (
        <ChatMembersDialog
          chatTitle={chats.find((chat) => chat.id === membersDialogChatId)?.title ?? t("chat-list.conversation")}
          members={chatMembers}
          isLoading={isLoadingMembers}
          issue={membersIssue}
          canManageMembers={chats.find((chat) => chat.id === membersDialogChatId)?.chatType === "group"}
          currentUserId={currentUserId}
          removingUserId={removingChatMemberId}
          addingUserId={addingChatMemberId}
          actionIssue={chatMemberActionIssue?.message ?? null}
          searchPeople={searchDirectoryPeople}
          onClose={closeChatMembers}
          onRetry={() => void loadChatMembers(membersDialogChatId)}
          onRemove={(userId) => void removeGroupChatMember(userId)}
          onAdd={addGroupChatMember}
        />
      )}
      {newChatOpen && (
        <NewChatDialog
          isCreating={isCreatingChat}
          issue={newChatIssue}
          searchPeople={searchDirectoryPeople}
          onClose={closeNewChat}
          onCreate={(recipients, guestRecipients, topic) => void createChat(recipients, guestRecipients, topic)}
        />
      )}
      {renameChatTarget && (
        <RenameGroupChatDialog
          currentTopic={renameChatTarget.title}
          isSaving={isRenamingChat}
          issue={renameChatIssue?.message ?? null}
          onClose={() => {
            if (isRenamingChat) return;
            setRenameChatTarget(null);
            setRenameChatIssue(null);
          }}
          onSave={(topic) => void renameGroupChat(topic)}
        />
      )}
      {messageChange?.kind === "delete" && (
        <MessageChangeDialog
          kind="delete"
          originalBody={messageChange.message.body}
          isSaving={isChangingMessage}
          issue={messageChangeIssue?.message ?? null}
          onClose={() => setMessageChange(null)}
          onSave={(body) => void saveMessageChange(messageChange, body, setMessageChangeIssue, () => setMessageChange(null))}
        />
      )}
      {forwardTargetMessage && (
        <MessageForwardDialog
          chats={detachedChatId ? forwardingChats ?? chats : chats}
          message={forwardTargetMessage}
          onClose={() => setForwardTargetMessage(null)}
          onForward={forwardMessageToChat}
        />
      )}
      {savedMessagesOpen && (
        <SavedMessagesDialog
          items={savedMessages}
          isLoading={isLoadingSavedMessages}
          issue={savedMessagesIssue?.message ?? null}
          pendingMessageKey={savingMessageKey}
          onClose={closeSavedMessages}
          onRetry={() => void loadSavedMessages()}
          onRemove={(item) => void setMessageSaved(item.conversationId, item.rootId, item.messageId, false)}
        />
      )}
      {pinScope && loadedPinScope === pinScope && pinnedMessagesOpen && selectedChat && (
        <PinnedMessagesDialog
          key={JSON.stringify([pinScope, pinnedMessageIds])}
          chatId={selectedChat.id}
          chatTitle={selectedChat.title}
          messageIds={pinnedMessageIds ?? []}
          isLoadingPins={isLoadingPinnedMessages}
          pinsIssue={pinnedMessagesIssue}
          onRetryPins={() => void ensurePinnedChatMessagesLoaded(selectedChat.id, true)}
          onClose={() => setPinnedMessagesOpen(false)}
          onOpenMessage={(messageId) => void revealPinnedMessage(messageId)}
        />
      )}
      {mentionsOpen && (
        <MentionsDialog
          items={mentions}
          isLoading={isLoadingMentions}
          issue={mentionsIssue?.message ?? null}
          isMarkingAllRead={isMarkingAllMentionsRead}
          markingMessageId={markingMentionMessageId}
          openingMessageId={openingMentionMessageId}
          onClose={closeMentions}
          onRetry={() => void loadMentions()}
          onMarkRead={(mention) => void markMentionRead(mention)}
          onMarkAllRead={() => void markAllMentionsRead()}
          onOpenConversation={(mention) => void openMentionConversation(mention)}
        />
      )}
      {mentionProfile && <UserProfileDialog
        key={`${mentionProfile.userId}:${mentionProfile.view ?? "overview"}`}
        userId={mentionProfile.userId}
        mentionName={mentionProfile.displayName}
        initialView={mentionProfile.view}
        onClose={closeMentionProfile}
        onOpenChat={openProfileChat}
      />}
      {messageActionsMenu && <MessageActionsMenu
        {...messageActionsMenu}
        onClose={() => setMessageActionsMenu(null)}
      />}
      {!detachedChatId && <PerformanceDiagnostics />}
    </section>
  );
}

function ChatRow({
  chat,
  today,
  typingNames,
  active,
  showPreview,
  muted,
  authStatus,
  currentUserId,
  onEnsureMuteState,
  onClick,
  onOpenContextMenu,
}: {
  chat: Conversation;
  today: string;
  typingNames: string[];
  active: boolean;
  showPreview: boolean;
  muted: boolean;
  authStatus: string;
  currentUserId: string;
  onEnsureMuteState: (chatId: string) => void;
  onClick: () => void;
  onOpenContextMenu: (x: number, y: number, anchor: "pointer" | "end") => void;
}) {
  const rowFormatting = useLocale();
  const { t, locale: rowLocale } = rowFormatting;

  const rowRef = useRef<HTMLDivElement>(null);
  const longPressTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const hoverMember = availabilityTargetForChat(chat, currentUserId);
  const profileHoverProps = useUserProfileHoverTarget({ id: hoverMember?.userId, displayName: hoverMember?.displayName ?? chat.title });
  const clearLongPress = () => {
    if (longPressTimer.current) clearTimeout(longPressTimer.current);
    longPressTimer.current = null;
  };
  const unread = chat.isUnread === true;
  useEffect(() => {
    const row = rowRef.current;
    if (!row) return;
    if (typeof IntersectionObserver === "undefined") {
      onEnsureMuteState(chat.id);
      return;
    }
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry?.isIntersecting) return;
      onEnsureMuteState(chat.id);
      observer.disconnect();
    }, { root: row.closest<HTMLElement>("[data-chat-list-viewport]"), rootMargin: "96px" });
    observer.observe(row);
    return () => observer.disconnect();
  }, [authStatus, chat.id, onEnsureMuteState]);
  return (
    <div
      ref={rowRef}
      className={`group flex min-h-12 cursor-pointer items-center gap-1 rounded-lg border px-1 py-1.5 transition-colors ${active ? "border-transparent bg-chat-row-selected hover:border-chat-row-hover-border" : "border-transparent bg-transparent hover:border-chat-row-hover-border"}`}
      onContextMenu={(event) => {
        event.preventDefault();
        onOpenContextMenu(event.clientX, event.clientY, "pointer");
      }}
    >
      <button
        className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 rounded-md text-left outline-none focus-visible:ring-2 focus-visible:ring-brand"
        onClick={onClick}
        onKeyDown={(event) => {
          if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
          event.preventDefault();
          const bounds = event.currentTarget.getBoundingClientRect();
          onOpenContextMenu(bounds.left + 24, bounds.top + bounds.height / 2, "pointer");
        }}
        onPointerDown={(event) => {
          if (event.pointerType !== "touch") return;
          clearLongPress();
          const x = event.clientX;
          const y = event.clientY;
          longPressTimer.current = setTimeout(() => onOpenContextMenu(x, y, "pointer"), 550);
        }}
        onPointerUp={clearLongPress}
        onPointerCancel={clearLongPress}
        onPointerLeave={() => {
          clearLongPress();
        }}
        type="button"
        aria-label={`${chat.title}${chat.isUnread === true ? `, ${t(`chat-screen-labels.unreadLabel.${rowLocale}` as MessageId)}` : ""}`}
      >
        <span
          className="inline-flex shrink-0 rounded-full outline-none focus-visible:ring-2 focus-visible:ring-brand"
          aria-haspopup={profileHoverProps["aria-haspopup"]}
          onPointerEnter={profileHoverProps.onPointerEnter}
          onPointerLeave={profileHoverProps.onPointerLeave}
        >
          <ConversationAvatar
            chatId={chat.id}
            initials={initialsFor(chat.title)}
            color={colorFor(chat.id)}
            size="list"
            group={isGroupConversation(chat)}
            meeting={isMeetingConversation(chat)}
            members={chat.avatarMembers}
            hasCustomAvatar={chat.hasCustomAvatar}
            avatarPhotoRef={chat.avatarPhotoRef}
            muted={muted}
            presenceRingClassName={active ? "border-chat-row-selected" : "border-surface-1"}
          />
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <b className={`truncate text-sm leading-[18px] ${unread ? "font-semibold text-chat-row-unread" : "font-normal text-chat-row-read"}`} title={chat.title}>{chat.title}</b>
          {(typingNames.length > 0 || (showPreview && chat.preview.trim())) && <small className={`truncate text-[13px] leading-[17px] ${typingNames.length > 0 ? "font-medium text-chat-row-unread" : unread ? "font-semibold text-chat-row-unread" : "font-normal text-chat-row-read"}`}>
            {typingNames.length > 0 ? formatChatTypingPreview(typingNames) : chat.preview}
          </small>}
        </span>
      </button>
      <div className="relative flex h-9 w-9 shrink-0 flex-col items-end justify-between text-xs font-medium text-muted">
        <small className={`truncate text-xs group-hover:hidden group-focus-within:hidden ${unread ? "font-semibold text-chat-row-unread" : "text-muted"}`}>{formatChatListTime(chat.lastMessageAt, today, rowFormatting)}</small>
        {(chat.isActiveMeeting === true || chat.isUnread === true) && <span className="flex h-4 items-center justify-end gap-1.5">
        {chat.isActiveMeeting === true && <span
          className="inline-flex h-4 w-4 items-center justify-center text-brand-bright"
          role="img"
          aria-label={t("chat-context.activeMeeting")}
          title={t("chat-context.activeMeeting")}
        ><TeamsFluentIcon name="videoFilled" size={14} /></span>}
        {chat.isUnread === true && <span className="inline-flex h-2 w-2 rounded-full bg-brand-bright" role="img" aria-label={t("chat-list.unreadLabel")} title={t("chat-list.unreadTag")} />}
        </span>}
        <button
          type="button"
          className="absolute -right-1 -top-1 inline-flex h-8 w-8 cursor-pointer items-center justify-center rounded-md text-muted opacity-0 transition-opacity hover:bg-surface-3 hover:text-app-text focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand group-hover:opacity-100 group-focus-within:opacity-100"
          aria-label={t("chat-context.actionsFor", { arg1: chat.title })}
          title={t("chat-context.actionsFor", { arg1: chat.title })}
          onClick={(event) => {
            event.stopPropagation();
            const bounds = event.currentTarget.getBoundingClientRect();
            onOpenContextMenu(bounds.right, bounds.top, "end");
          }}
        >
          <TeamsFluentIcon name="moreHorizontal" size={20} className="shrink-0" />
        </button>
      </div>
    </div>
  );
}

function MessageRow({ message, renderKey, isPinned, isLoadingPinned, isPinning, canPinInChat, continuesPreviousGroup, continuesNextGroup, messageDay, showSentState, pendingReactionTypes, isSaved, isSaving, isChangingMessage, isSettingImportant, isRestoring, canRetry, isActionsMenuOpen, onOpenActions, onCloseActions, onRetry, onChangeReaction, onSetSaved, onSetImportant, onTogglePin, onMarkUnreadFromMessage, onReplyQuote, onForward, onCopyLink, onOutlook, onTranslate, onChange, onSaveEdit, onRestore, onOpenMentionProfile }: {
  message: Message;
  renderKey: string;
  isPinned: boolean;
  isLoadingPinned: boolean;
  isPinning: boolean;
  canPinInChat: boolean;
  continuesPreviousGroup: boolean;
  continuesNextGroup: boolean;
  messageDay: number;
  showSentState: boolean;
  pendingReactionTypes: string[];
  isSaved: boolean;
  isSaving: boolean;
  isChangingMessage: boolean;
  isSettingImportant: boolean;
  isRestoring: boolean;
  canRetry: boolean;
  isActionsMenuOpen: boolean;
  onOpenActions: (menu: Omit<MessageActionsMenuProps, "onClose">) => void;
  onCloseActions: () => void;
  onRetry: () => void;
  onChangeReaction: (reactionType: string, remove: boolean) => void;
  onSetSaved: (saved: boolean) => void;
  onSetImportant: (important: boolean) => void;
  onTogglePin: (pinned: boolean) => void;
  onMarkUnreadFromMessage: () => void;
  onReplyQuote: () => void;
  onForward: () => void;
  onCopyLink: () => void;
  onOutlook: () => void;
  onTranslate: () => void;
  onChange: (kind: MessageChangeKind) => void;
  onSaveEdit: (body: string, setIssue: (issue: AuthIssue | null) => void, onSuccess: () => void) => void;
  onRestore: () => void;
  onOpenMentionProfile: (userId: string, displayName: string) => void;
}) {
  const messageLocale = useLocale();
  const { t } = messageLocale;
  useEffect(() => {
    if (!import.meta.env.DEV) return;
    console.debug("[chat-message-row]", { phase: "mount", messageId: message.id, renderKey });
    return () => console.debug("[chat-message-row]", { phase: "unmount", messageId: message.id, renderKey });
  }, []);
  const [isEditing, setIsEditing] = useState(false);
  const [editBody, setEditBody] = useState(message.body);
  const [editIssue, setEditIssue] = useState<AuthIssue | null>(null);
  const editBodyRef = useRef<HTMLTextAreaElement>(null);
  const isSystem = message.deliveryState === "system";
  const showTimestamp = isSystem || !continuesPreviousGroup;
  const timestamp = showTimestamp ? formatMessageTimestamp(message.createdAt, messageDay, messageLocale) : "";
  const timestampProps = timestamp ? messageTimestampProps(message.createdAt, messageLocale) : {};
  const senderHoverProps = useUserProfileHoverTarget({
    id: !isSystem && !message.isMine ? message.senderId : null,
    displayName: message.senderName,
  });
  useEffect(() => {
    if (isEditing) editBodyRef.current?.focus();
  }, [isEditing]);
  function beginEditing() {
    onCloseActions();
    setEditBody(message.body);
    setEditIssue(null);
    setIsEditing(true);
  }
  function cancelEditing() {
    if (isChangingMessage) return;
    setIsEditing(false);
    setEditIssue(null);
  }
  function submitEdit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isChangingMessage || !editBody.trim() || editBody.trim() === message.body) return;
    setEditIssue(null);
    onSaveEdit(editBody, setEditIssue, () => setIsEditing(false));
  }
  const openActionsAt = (anchor: MessageMenuAnchor) => {
    onOpenActions({
      menuId: `message-actions-${renderKey}`,
      anchor,
      message,
      canChange,
      canSave,
      canPin,
      canSetImportant: canChange,
      isPinned,
      isSaved,
      isSaving,
      isPinning,
      isLoadingPinned,
      isSettingImportant,
      onReply: onReplyQuote,
      onForward,
      onCopyLink,
      onDelete: () => onChange("delete"),
      onPin: onTogglePin,
      onMarkUnread: onMarkUnreadFromMessage,
      onOutlook,
      onTranslate,
      onSave: () => onSetSaved(!isSaved),
      onImportant: () => onSetImportant(!message.isImportant),
      onEdit: beginEditing,
      onRestore,
    });
  };
  const setActionsMenuFromButton = (button: HTMLButtonElement, toggle = false) => {
    if (isActionsMenuOpen) {
      if (toggle) onCloseActions();
      return;
    }
    const rect = button.getBoundingClientRect();
    openActionsAt({
      kind: "rect",
      rect: { top: rect.top, right: rect.right, bottom: rect.bottom, left: rect.left },
      trigger: button,
    });
  };
  if (isSystem) {
    const meetingEvent = message.content?.meetingEvent;
    const eventDetail = meetingEvent?.detail ?? {};
    const callDetailType = typeof eventDetail["@odata.type"] === "string" ? eventDetail["@odata.type"] : "";
    const isMeetingCall = meetingEvent?.kind === "call"
      && (eventDetail.callEventType === "meeting" || message.chatId.startsWith("19:meeting_"));
    const callDuration = typeof eventDetail.callDuration === "string"
      ? formatChatEventDuration(eventDetail.callDuration)
      : null;
    const eventBody = meetingEvent?.kind === "call"
      ? callDetailType.endsWith("callStartedEventMessageDetail")
        ? `${isMeetingCall ? t("chat-screen-labels.meeting") : t("chat-screen-labels.call")} ${t("chat-screen-labels.started")}`
        : callDetailType.endsWith("callEndedEventMessageDetail")
          ? `${isMeetingCall ? t("chat-screen-labels.meeting") : t("chat-screen-labels.call")} ${t("chat-screen-labels.ended")}${callDuration ? `: ${callDuration}` : ""}`
          : message.body
      : message.body;
    const recordingStatus = typeof eventDetail.callRecordingStatus === "string" ? eventDetail.callRecordingStatus : "";
    const recordingUrl = typeof eventDetail.callRecordingUrl === "string" ? eventDetail.callRecordingUrl : "";
    const recordingName = typeof eventDetail.callRecordingDisplayName === "string" && eventDetail.callRecordingDisplayName.trim()
      ? eventDetail.callRecordingDisplayName.trim()
      : t("chat-screen-labels.recording");
    const recordingDuration = typeof eventDetail.callRecordingDuration === "string"
      ? formatMeetingRecordingDuration(eventDetail.callRecordingDuration)
      : null;
    const eventAuthor = message.senderName.trim() && message.senderName.trim().toLocaleLowerCase() !== "microsoft teams"
      ? message.senderName.trim()
      : "";
    if (meetingEvent?.kind === "recording" && recordingStatus === "success") {
      return <div className={chatUiStyles.systemEvents.recordingRow} role="note">
        <div className={chatUiStyles.systemEvents.recordingCard}>
          <div className="flex items-start justify-between gap-3">
            <div className="flex min-w-0 items-center gap-2.5">
              <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-surface-3 text-muted"><VideoRegular fontSize={18} aria-hidden="true" /></span>
              <div className="min-w-0">
                <div className="truncate text-sm font-semibold text-app-text" title={recordingName}>{recordingName}</div>
                <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-muted">
                  {eventAuthor && <span className="truncate">{eventAuthor}</span>}
                  {eventAuthor && <span aria-hidden="true">·</span>}
                  {timestamp && <time className="shrink-0" {...timestampProps}>{timestamp}</time>}
                  {recordingDuration && <><span aria-hidden="true">·</span><span className="shrink-0">{recordingDuration}</span></>}
                </div>
              </div>
            </div>
            {recordingUrl && <button
              type="button"
              className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-line bg-surface-1 px-2.5 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright"
              onClick={() => void invoke("open_external_url", { url: recordingUrl })}
            ><VideoRegular fontSize={14} aria-hidden="true" /> {t("chat-screen-labels.openRecording")}</button>}
          </div>
        </div>
      </div>;
    }
    const EventIcon = isMeetingCall
      ? VideoRegular
      : message.body.includes(" adicionou ")
      ? PersonAddRegular
      : message.body.includes(" removeu ") || message.body.includes(" saiu ")
        ? PersonSubtractRegular
        : meetingEvent?.kind === "call"
          ? CallRegular
          : PeopleRegular;
    return (
      <div className={chatUiStyles.systemEvents.row} role="note">
        <span className={chatUiStyles.systemEvents.iconSlot}>
          <EventIcon fontSize={14} className="shrink-0 text-chat-event-text" aria-hidden="true" />
        </span>
        {timestamp && <time className="shrink-0" {...timestampProps}>{timestamp}</time>}
        <span className="min-w-0">{eventBody}</span>
      </div>
    );
  }
  const avatar = initialsFor(message.senderName || "ST");

  const canChange = message.isMine && message.deliveryState === "sent" && message.senderId !== null;
  const canReact = message.deliveryState === "sent";
  const canPin = canReact && canPinInChat;
  const canSave = canReact && /^\d+$/.test(message.id);
  const isDeleted = message.deliveryState === "deleted";
  const bubbleRadius = messageBubbleRadiusClass(message.isMine, continuesNextGroup);
  const visibleBlocks = message.content?.blocks.filter((block) => block.kind !== "text" || block.text.trim().length > 0) ?? [];
  const mediaOnly = visibleBlocks.length > 0 && visibleBlocks.every((block) => block.kind === "image" && !block.inlineEmoji);
  return (
    <article className={message.isMine ? chatUiStyles.messageLayout.outgoingArticle : chatUiStyles.messageLayout.incomingArticle}>
      {!message.isMine && !continuesPreviousGroup && <div {...senderHoverProps} className={`${chatUiStyles.messageLayout.avatarCell} ${message.senderId ? "cursor-pointer" : ""}`}>
        <ConversationAvatar
          chatId={message.chatId}
          initials={avatar}
          color={colorFor(message.senderId ?? message.senderName)}
          size="md"
          group={false}
          members={message.senderId ? [{ userId: message.senderId, displayName: message.senderName }] : []}
        />
      </div>}
      {!message.isMine && !continuesPreviousGroup && <div className={`${chatUiStyles.messageMetadata.incomingHeader} ${chatUiStyles.messageTypography.senderHeader}`}>
        <span {...senderHoverProps} className={`${chatUiStyles.messageTypography.senderName} ${message.senderId ? "cursor-pointer" : ""}`} title={message.senderName}>{message.senderName}</span>
        {timestamp && <time className={chatUiStyles.messageTypography.timestamp} {...timestampProps}>{timestamp}</time>}
      </div>}
      <div className={message.isMine ? chatUiStyles.messageLayout.outgoingColumn : chatUiStyles.messageLayout.incomingColumn}>
        {message.isMine && timestamp && <time className={chatUiStyles.messageMetadata.outgoingTime} {...timestampProps}>{timestamp}</time>}
        <div className={`${chatUiStyles.messageLayout.messageGroup} ${message.isMine ? "self-end" : "self-start"}`}>
          <div className={chatUiStyles.reactions.toolbar}>
            {canReact && REACTION_OPTIONS.slice(0, 4).map((reaction) => {
              const currentReaction = message.reactions.find((item) => reactionEmoji(item.reactionType) === reaction.type);
              const pending = pendingReactionTypes.includes(reaction.type);
              return <button
                key={reaction.type}
                className={`${chatUiStyles.reactions.toolbarButton} ${currentReaction?.isMine ? "bg-brand-wash" : ""}`}
                type="button"
                aria-label={t(`reaction.reactions.${REACTION_OPTIONS.findIndex((option) => option.type === reaction.type)}` as MessageId) ?? reaction.label}
                aria-pressed={currentReaction?.isMine ?? false}
                title={t(`reaction.reactions.${REACTION_OPTIONS.findIndex((option) => option.type === reaction.type)}` as MessageId) ?? reaction.label}
                disabled={pending}
                onClick={() => onChangeReaction(reaction.type, currentReaction?.isMine ?? false)}
              ><MessageReactionGlyph type={reaction.type} /></button>;
            })}
            {canReact && <MessageReactionPicker
              disabled={false}
              pendingReactionTypes={pendingReactionTypes}
              onReact={(reactionType) => onChangeReaction(reactionType, false)}
              toolbar
            />}
            {canChange && <span className="mx-0.5 h-5 w-px bg-line" aria-hidden="true" />}
            {canChange && <button
              className="inline-flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright"
              type="button"
              aria-label={t("chat-screen-labels.editMessage")}
              title={t("message-actions.edit")}
              onClick={beginEditing}
            ><EditRegular fontSize={15} /></button>}
            <button
              type="button"
              className="inline-flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright"
              aria-label={t("message-actions.menu")}
              aria-haspopup="menu"
              aria-expanded={isActionsMenuOpen}
              aria-controls={`message-actions-${renderKey}`}
              title={t("message-actions.more")}
              onClick={(event) => {
                event.preventDefault();
                event.stopPropagation();
                setActionsMenuFromButton(event.currentTarget, true);
              }}
            ><MoreHorizontalRegular fontSize={12} /></button>
          </div>
          <div
          className={`${mediaOnly ? `${chatUiStyles.messageBubble.mediaOnly} ${message.isMine ? "self-end" : ""}` : `${chatUiStyles.messageBubble.incoming} ${bubbleRadius} ${message.isMine ? "bg-message-outgoing text-message-outgoing-text" : ""} ${message.deliveryState === "failed" ? "border border-danger" : ""}`} ${isDeleted ? "italic" : ""}`}
          onContextMenu={(event) => {
            event.preventDefault();
            openActionsAt({ kind: "point", x: event.clientX, y: event.clientY });
          }}
        >
          <div className={chatUiStyles.messageBubble.bodyStack}>
          {isPinned && <span className="inline-flex items-center gap-1 self-start text-[10px] font-medium text-brand-bright"><PinRegular fontSize={11} aria-hidden="true" /> {t("chat-screen.pinned")}</span>}
          {message.isImportant && <span className="inline-flex items-center gap-1 self-start text-[10px] font-semibold text-warning" aria-label={t("chat-screen.importantMessage")}><FlagRegular fontSize={11} aria-hidden="true" />{t("chat-screen.importantMessage")}</span>}
          {isEditing && <form className="flex w-full min-w-[min(300px,75vw)] flex-col gap-2" onSubmit={submitEdit}>
            <label className="sr-only" htmlFor={`edit-message-${renderKey}`}>{t("chat-screen.editMessageText")}</label>
            <textarea
              ref={editBodyRef}
              id={`edit-message-${renderKey}`}
              className="min-h-20 w-full resize-y rounded-md border border-line bg-surface-1 px-2.5 py-2 text-chat-body text-app-text outline-none focus-visible:border-brand-bright focus-visible:ring-1 focus-visible:ring-brand-bright"
              value={editBody}
              onChange={(event) => setEditBody(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") { event.preventDefault(); cancelEditing(); }
                if ((event.metaKey || event.ctrlKey) && event.key === "Enter") { event.preventDefault(); event.currentTarget.form?.requestSubmit(); }
              }}
              aria-describedby={editIssue ? `edit-message-issue-${renderKey}` : `edit-message-help-${renderKey}`}
            />
            <span id={`edit-message-help-${renderKey}`} className="text-chat-meta text-muted">{t("chat-screen.editHelp")}</span>
            {editIssue && <span id={`edit-message-issue-${renderKey}`} className="text-chat-meta text-danger" role="alert">{editIssue.message}</span>}
            <div className="flex justify-end gap-2">
              <button className="rounded-md px-2.5 py-1.5 text-xs text-app-text hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright disabled:opacity-50" type="button" onClick={cancelEditing} disabled={isChangingMessage}>{t("chat-screen.cancel")}</button>
              <button className="inline-flex items-center gap-1.5 rounded-md bg-brand px-2.5 py-1.5 text-xs font-medium text-on-brand hover:bg-brand-bright focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-50" type="submit" disabled={isChangingMessage || !editBody.trim() || editBody.trim() === message.body}>
                {isChangingMessage && <SpinnerIosRegular className="animate-spin" fontSize={13} aria-hidden="true" />}{isChangingMessage ? t("chat-screen.saving") : t("chat-screen.save")}
              </button>
            </div>
          </form>}
          {!isEditing && isDeleted
            ? <div><span>{t("chat-screen.deletedMessage")}</span>{message.isMine && message.senderId && <button className="ml-1 text-sm font-medium text-brand-bright underline-offset-2 hover:underline disabled:cursor-wait disabled:opacity-60" type="button" onClick={onRestore} disabled={isRestoring} aria-busy={isRestoring}>{isRestoring ? t("chat-screen.restoring") : t("chat-screen.undo")}</button>}</div>
            : !isEditing && <MessageContentView chatId={message.chatId} messageId={message.id} content={message.content} fallback={message.body} isMine={message.isMine} onOpenMentionProfile={onOpenMentionProfile} />}
          </div>
          </div>
          {showSentState && <span className={`${chatUiStyles.messageMetadata.deliveryState} text-brand-bright`} role="img" aria-label={t("chat-screen.sent")} title={t("chat-screen.sent")}>
            <CheckmarkCircleRegular fontSize={14} aria-hidden="true" />
          </span>}
          {message.isMine && message.deliveryState === "pending" && <span className={`${chatUiStyles.messageMetadata.deliveryState} text-muted`} role="img" aria-label={t("chat-screen.sending")} title={t("chat-screen.sending")}>
            <ClockRegular fontSize={13} aria-hidden="true" />
          </span>}
          {/* Zero inline width keeps chips out of the bubble's intrinsic width.
              Their actual height is included in the virtual row. */}
          {canReact && message.reactions.length > 0 && <div className={`${chatUiStyles.reactions.row} ${message.isMine ? "ml-auto justify-end" : "justify-start"}`}>
            <div className={chatUiStyles.reactions.boundedList}>
              <MessageReactionList className={`flex flex-wrap ${message.isMine ? "justify-end" : "justify-start"}`} reactions={message.reactions} chatId={message.chatId} messageId={message.id} disabled={false} pendingReactionTypes={pendingReactionTypes} onReact={(reactionType, remove) => onChangeReaction(reactionType, remove)} onAdd={(reactionType) => onChangeReaction(reactionType, false)} />
            </div>
          </div>}
        </div>
        {message.isMine && message.deliveryState === "failed" && (canRetry
          ? <button className="mx-0.5 mt-[3px] inline-flex cursor-pointer items-center gap-1 text-[10px] text-danger hover:underline focus-visible:rounded-sm focus-visible:outline-2 focus-visible:outline-brand-bright" type="button" onClick={onRetry} aria-label={t("chat-screen-labels.retryMessage")}><ArrowClockwiseRegular fontSize={11} aria-hidden="true" /> {t("chat-screen-labels.retry")}</button>
          : <small className="mx-0.5 mt-[3px] text-[9px] text-danger" role="status">{t("chat-screen-labels.notSent")}</small>)}
      </div>
    </article>
  );
}

