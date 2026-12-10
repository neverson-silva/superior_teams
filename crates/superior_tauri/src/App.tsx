import { useLocale } from "./i18n/LocaleProvider";
import type { MessageId } from "./i18n/messages";
import { lazy, startTransition, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { isPermissionGranted, onAction, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ArrowClockwiseRegular } from "@fluentui/react-icons";
import { AppRail } from "./components/AppRail";
import { TopBar } from "./components/TopBar";
import { AuthScreen } from "./features/auth/AuthScreen";
import { StartupExperience } from "./features/auth/StartupExperience";
import { publishChatSync, startChatSyncService } from "./features/chat/chat-sync-service";
import { availabilityFollowIds, availabilityFollowName, normalizeTeamsIdentity } from "./features/chat/presence-follow";

import {
  prepareChatStartup,
  syncInitialChatData,
  type ChatStartupStatus,
  type InitialChatSyncProgress,
  type ChatStartupSnapshot,
} from "./features/chat/chat-startup-sync";
import { syncPreferredCalendarRangeToCache } from "./features/calendar/calendar";
import { beginStartupCycle, markStartupMilestone } from "./features/chat/startup-metrics";
import { ConnectionBanner } from "./features/auth/ConnectionBanner";
import { classifyNotificationCategory, decideChatNotification, notificationChatIdFromAction } from "./features/notifications/notification-policy";
import { ReauthBanner } from "./features/auth/ReauthBanner";
import { isReauthenticationIssue, useAuthStore } from "./stores/auth.store";
import { readAppError } from "./lib/app-error";
import { usePresenceStore } from "./stores/presence.store";
import type { GlobalSearchCalendarEvent, GlobalSearchCategory, GlobalSearchPerson } from "./features/search/search-types";
import { UserProfileHoverProvider, type ProfileHoverView } from "./features/chat/UserProfileHoverCard";
import { profileChatAccountId, sendQuickProfileMessage, type ProfileChatTarget } from "./features/chat/profile-chat";

const ChatScreen = lazy(() => import("./features/chat/ChatScreen").then((module) => ({ default: module.ChatScreen })));
const TeamsScreen = lazy(() => import("./features/teams/TeamsScreen").then((module) => ({ default: module.TeamsScreen })));
const CalendarScreen = lazy(() => import("./features/calendar/CalendarScreen").then((module) => ({ default: module.CalendarScreen })));
const SettingsScreen = lazy(() => import("./features/settings/SettingsScreen").then((module) => ({ default: module.SettingsScreen })));
const GlobalSearchResultsScreen = lazy(() => import("./features/search/GlobalSearchResultsScreen").then((module) => ({ default: module.GlobalSearchResultsScreen })));

export type AppScreen = "chat" | "teams" | "calendar" | "settings" | "search";
type SearchConversationRequest = { chatId: string; messageId?: string; requestId: string };
type TeamChannelNavigationRequest = { channelId: string; messageId?: string; requestId: string };
type SearchPageRequest = { query: string; category: GlobalSearchCategory };
type SearchProfileRequest = { person: GlobalSearchPerson; view: ProfileHoverView; requestId: string };
type ProfileHoverActionRequest = { person: ProfileChatTarget; accountId: string; requestId: string };
type CalendarSearchNavigationRequest = { eventId: string; startsAt: string; allDay: boolean; requestId: string };
const CHAT_SCREEN_PRELOAD_DEADLINE_MS = 3_500;

function LocalizedLoadingFallback() {
  const { t } = useLocale();

  return <div className="absolute inset-0 z-10 flex items-center justify-center gap-2 bg-app-bg text-sm text-muted" role="status" aria-live="polite"><ArrowClockwiseRegular fontSize={16} className="animate-spin" aria-hidden="true" />{t("app-shell.loadingArea")}</div>;
}

type PresenceNotificationState = { availability: string; observedAt: number };

function isAvailablePresence(availability: string) {
  const value = availability.trim().toLocaleLowerCase();
  return value === "available" || value === "free";
}

export default function App() {
  const { t, locale } = useLocale();

  const startupCycleInitialized = useRef(false);
  if (!startupCycleInitialized.current) {
    beginStartupCycle("app-open");
    startupCycleInitialized.current = true;
  }
  const [screen, setScreen] = useState<AppScreen>("chat");
  const [calendarVisited, setCalendarVisited] = useState(false);
  const navigateScreen = useCallback((next: AppScreen) => {
    startTransition(() => {
      if (next === "calendar") setCalendarVisited(true);
      setScreen(next);
    });
  }, []);
  const [mainStartupReady, setMainStartupReady] = useState(false);
  const [nativeWindowMaterial, setNativeWindowMaterial] = useState(false);
  const [mainWindowPresented, setMainWindowPresented] = useState(false);
  const mainWindowPresentedRef = useRef(mainWindowPresented);
  const appSurfaceRef = useRef<HTMLDivElement>(null);
  mainWindowPresentedRef.current = mainWindowPresented;
  const [mainFirstFramePresented, setMainFirstFramePresented] = useState(false);
  const [startupChatSnapshot, setStartupChatSnapshot] = useState<ChatStartupSnapshot | null>(null);
  const startupFinished = useRef(false);
  const startupWorkStarted = useRef(false);
  const startupStatusRef = useRef<ChatStartupStatus>({ status: "started", stage: "restoring-session" });
  const syncServiceCleanup = useRef<(() => void) | null>(null);
  const activeChatIdRef = useRef("");
  const [chatStartupRetryVersion, setChatStartupRetryVersion] = useState(0);
  const searchReturnScreenRef = useRef<AppScreen>("chat");
  const [searchPageRequest, setSearchPageRequest] = useState<SearchPageRequest | null>(null);
  useEffect(() => {
    let active = true;
    void invoke<boolean>("native_window_material_enabled")
      .then((enabled) => { if (active) setNativeWindowMaterial(enabled); })
      .catch(() => { if (active) setNativeWindowMaterial(false); });
    return () => { active = false; };
  }, []);
  const notificationQueueRef = useRef(new Map<string, { conversationId: string; messageId: string; receivedAt: number }>());
  const notificationWorkerRef = useRef(false);
  const notificationPreferencesRef = useRef<{ expiresAt: number; value: { chatMessagesBanner: boolean; personalMentionsBanner: boolean; everyoneMentionsBanner: boolean; showPreview: boolean } } | null>(null);
  const notificationMuteCacheRef = useRef(new Map<string, { expiresAt: number; value: { alertsMuted: boolean; desktopOverride: "inherit" | "on" | "off" } }>());
  const notificationPermissionAsked = useRef(false);
  const availabilityNotificationState = useRef({ accountId: "", byUserId: new Map<string, PresenceNotificationState>() });
  const [searchConversationRequest, setSearchConversationRequest] = useState<SearchConversationRequest | null>(null);
  const [searchProfileRequest, setSearchProfileRequest] = useState<SearchProfileRequest | null>(null);
  const [profileHoverActionRequest, setProfileHoverActionRequest] = useState<ProfileHoverActionRequest | null>(null);
  const [teamChannelNavigationRequest, setTeamChannelNavigationRequest] = useState<TeamChannelNavigationRequest | null>(null);
  const [calendarSearchNavigationRequest, setCalendarSearchNavigationRequest] = useState<CalendarSearchNavigationRequest | null>(null);
  const [callPanelOpen, setCallPanelOpen] = useState(false);
  const authStatus = useAuthStore((state) => state.status);
  const authIssue = useAuthStore((state) => state.issue);
  const signingIn = useAuthStore((state) => state.signingIn);
  const startSignIn = useAuthStore((state) => state.startSignIn);
  const profileReady = useAuthStore((state) => state.profileReady);
  const profileCacheSafe = useAuthStore((state) => state.profileCacheSafe);
  const profileIssue = useAuthStore((state) => state.profileIssue);
  const initializeAuth = useAuthStore((state) => state.initialize);
  const loadCurrentUserProfile = useAuthStore((state) => state.loadCurrentUserProfile);
  const validateChatSession = useAuthStore((state) => state.validateChatSession);
  const requestDataRetry = useAuthStore((state) => state.requestDataRetry);
  const applyPresenceUpdates = usePresenceStore((state) => state.applyUpdates);
  const reauthenticationAutoLaunchAttempted = useRef(false);

  useEffect(() => {
    const reauthenticationRequired = authStatus === "needs-attention" && isReauthenticationIssue(authIssue);
    if (!reauthenticationRequired) {
      reauthenticationAutoLaunchAttempted.current = false;
      return;
    }
    if (!signingIn && !reauthenticationAutoLaunchAttempted.current) {
      reauthenticationAutoLaunchAttempted.current = true;
      void startSignIn();
    }
  }, [authIssue, authStatus, signingIn, startSignIn]);

  const finishStartup = useCallback(() => {
    if (startupFinished.current) return;
    startupFinished.current = true;
    startupWorkStarted.current = true;
    markStartupMilestone("startup-ready");
    setMainStartupReady(true);
  }, []);

  const publishChatStartupStatus = useCallback((status: ChatStartupStatus) => {
    startupStatusRef.current = status;
    void emit("chat-startup-sync-status", status).catch(() => {});
  }, []);

  useEffect(() => {
    void initializeAuth();
  }, [initializeAuth]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    const retry = () => {
      if (!startupFinished.current) setChatStartupRetryVersion((version) => version + 1);
    };
    void listen("chat-startup-retry", retry).then((dispose) => { unlisten = dispose; });
    window.addEventListener("online", retry);
    return () => {
      unlisten?.();
      window.removeEventListener("online", retry);
    };
  }, []);

  // The splash and main window are separate webviews. Replay the latest state
  // when the splash is ready so its first status never depends on event timing.
  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void listen("chat-startup-splash-ready", () => {
      if (!active) return;
      const auth = useAuthStore.getState();
      const status: ChatStartupStatus = auth.signingIn && auth.status !== "authenticated"
        ? { status: "started", stage: "confirming-account" }
        : startupStatusRef.current;
      void emit("chat-startup-sync-status", status).catch(() => {});
    }).then((dispose) => {
      unlisten = dispose;
      if (!active) dispose();
    }).catch(() => {});
    return () => { active = false; unlisten?.(); };
  }, []);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void listen<{ kind: string; userId?: string; availability?: string; activity?: string | null; outOfOffice?: boolean; observedAt?: number }>("teams-realtime", ({ payload }) => {
      if (!active || payload.kind !== "presence" || !payload.userId || !payload.availability) return;
      const auth = useAuthStore.getState();
      const accountId = auth.currentUserProfile?.id?.trim() ?? "";
      const accountKey = normalizeTeamsIdentity(accountId);
      if (accountKey && availabilityNotificationState.current.accountId !== accountKey) {
        const existing = usePresenceStore.getState().byUserId;
        availabilityNotificationState.current = {
          accountId: accountKey,
          byUserId: new Map(Object.entries(existing).map(([userId, presence]) => [userId, {
            availability: presence.availability,
            observedAt: presence.observedAt,
          }])),
        };
      }
      const userKey = normalizeTeamsIdentity(payload.userId);
      if (!userKey) return;
      const observedAt = payload.observedAt ?? Date.now();
      const previous = availabilityNotificationState.current.byUserId.get(userKey);
      const cached = usePresenceStore.getState().byUserId[userKey];
      if ((previous?.observedAt ?? cached?.observedAt ?? -1) > observedAt) return;
      availabilityNotificationState.current.byUserId.set(userKey, {
        availability: payload.availability,
        observedAt,
      });
      const isFollowed = accountKey
        && normalizeTeamsIdentity(accountId) !== userKey
        && availabilityFollowIds(accountId).includes(userKey);
      if (isFollowed && previous && !isAvailablePresence(previous.availability) && isAvailablePresence(payload.availability)) {

        const displayName = availabilityFollowName(accountId, payload.userId) || payload.userId;
        void isPermissionGranted()
          .then((granted) => {
            if (granted) sendNotification({
              title: t("chat-context.notificationTitle"),
              body: t("chat-context.notificationBody", { arg1: displayName }),
            });
          })
          .catch(() => {});
      }
      applyPresenceUpdates([{
        userId: payload.userId,
        availability: payload.availability,
        activity: payload.activity ?? null,
        outOfOffice: payload.outOfOffice,
        observedAt: payload.observedAt,
      }]);
    }).then((dispose) => {
      unlisten = dispose;
    }).catch(() => {});
    return () => { active = false; unlisten?.(); };
  }, [applyPresenceUpdates]);

  useEffect(() => {
    const onSelectedChat = (event: Event) => {
      const chatId = (event as CustomEvent<{ chatId: string | null }>).detail?.chatId ?? "";
      activeChatIdRef.current = chatId;
    };
    window.addEventListener("superior-teams:selected-chat", onSelectedChat);
    return () => window.removeEventListener("superior-teams:selected-chat", onSelectedChat);
  }, []);

  useEffect(() => {
    if (authStatus !== "authenticated" || !mainFirstFramePresented || notificationPermissionAsked.current) return;
    notificationPermissionAsked.current = true;
    void (async () => {
      try {
        if (!(await isPermissionGranted())) await requestPermission();
      } catch {
        // OS permission denial/unavailability is handled as a suppressed delivery.
      }
    })();
  }, [authStatus, mainFirstFramePresented]);

  useEffect(() => {
    if (authStatus !== "authenticated" || !profileReady) {
      notificationQueueRef.current.clear();
      notificationPreferencesRef.current = null;
      notificationMuteCacheRef.current.clear();
      if (authStatus !== "authenticated") void invoke("stop_teams_realtime").catch(() => {});
      return;
    }

    let active = true;
    let unlisten: (() => void) | undefined;
    const sessionUserId = useAuthStore.getState().currentUserProfile?.id?.trim() ?? "";
    if (!sessionUserId) return;
    const sessionIsCurrent = () => active
      && useAuthStore.getState().status === "authenticated"
      && useAuthStore.getState().currentUserProfile?.id?.trim() === sessionUserId;
    type RecentMessagePage = { items: Array<{ id: string; senderName: string; body: string; isMine: boolean; deliveryState: string; createdAt: string; content?: { mentions?: unknown[] } }> };
    const realtimeSyncs = new Map<string, Promise<RecentMessagePage>>();
    const recentRealtimePages = new Map<string, { page: RecentMessagePage; expiresAt: number }>();
    const syncRealtimeConversation = (chatId: string): Promise<RecentMessagePage> => {
      const pending = realtimeSyncs.get(chatId);
      if (pending) return pending;
      const cached = recentRealtimePages.get(chatId);
      if (cached && cached.expiresAt > Date.now()) return Promise.resolve(cached.page);
      const startedAt = performance.now();
      const request = invoke<RecentMessagePage>("sync_chat_messages", { chatId })
        .then((page) => {
          if (!sessionIsCurrent()) return page;
          recentRealtimePages.delete(chatId);
          recentRealtimePages.set(chatId, { page, expiresAt: Date.now() + 5_000 });
          while (recentRealtimePages.size > 16) {
            const oldest = recentRealtimePages.keys().next().value;
            if (oldest === undefined) break;
            recentRealtimePages.delete(oldest);
          }
          // Refresh chat rows as soon as the bounded page is durable. Notification
          // policy and native banner delivery continue independently afterwards.
          publishChatSync(chatId);
          if (import.meta.env.DEV) console.debug("[realtime-delivery] sync-complete", {
            remoteSyncMs: Math.round(performance.now() - startedAt),
          });
          return page;
        })
        .finally(() => realtimeSyncs.delete(chatId));
      realtimeSyncs.set(chatId, request);
      return request;
    };
    const getPreferences = async () => {
      const cached = notificationPreferencesRef.current;
      if (cached && cached.expiresAt > Date.now()) return cached.value;
      const value = await invoke<{ chatMessagesBanner: boolean; personalMentionsBanner: boolean; everyoneMentionsBanner: boolean; showPreview: boolean }>("get_chat_notification_preferences");
      notificationPreferencesRef.current = { value, expiresAt: Date.now() + 60_000 };
      return value;
    };
    const getConversationMuted = async (chatId: string) => {
      const cached = notificationMuteCacheRef.current.get(chatId);
      if (cached && cached.expiresAt > Date.now()) return cached.value;
      const value = await invoke<{ alertsMuted: boolean; desktopOverride: "inherit" | "on" | "off" }>("get_chat_notification_delivery_settings", { chatId });
      if (!sessionIsCurrent()) return { alertsMuted: true, desktopOverride: "off" as const };
      notificationMuteCacheRef.current.set(chatId, { value, expiresAt: Date.now() + 60_000 });
      while (notificationMuteCacheRef.current.size > 256) {
        const oldest = notificationMuteCacheRef.current.keys().next().value;
        if (oldest === undefined) break;
        notificationMuteCacheRef.current.delete(oldest);
      }
      return value;
    };
    const processQueue = async () => {
      if (notificationWorkerRef.current) return;
      notificationWorkerRef.current = true;
      try {
        while (sessionIsCurrent() && notificationQueueRef.current.size) {
          const batch = Array.from(notificationQueueRef.current.values());
          notificationQueueRef.current.clear();
          const eventsByConversation = new Map<string, typeof batch>();
          for (const event of batch) {
            const events = eventsByConversation.get(event.conversationId) ?? [];
            events.push(event);
            eventsByConversation.set(event.conversationId, events);
          }

          for (const [conversationId, events] of eventsByConversation) {
            if (!sessionIsCurrent()) break;
            const startedAt = performance.now();
            let confirmedMessages = 0;
            let unreadMarkersWritten = 0;
            let suppressedNotifications = 0;
            let submittedNotifications = 0;
            try {
              // One bounded recent-page reconciliation per conversation per
              // drain batch, then decide each confirmed event independently.
              const page = await syncRealtimeConversation(conversationId);
              if (!sessionIsCurrent()) break;
              if (import.meta.env.DEV) console.debug("[realtime-delivery] sync-complete", {
                eventAgeMs: Math.max(0, Date.now() - (events[0]?.receivedAt ?? Date.now())),
                batchSize: events.length,
              });
              const conversation = await invoke<{ title: string; chatType: string } | null>("get_cached_chat", { chatId: conversationId });
              if (!conversation) continue;
              const [preferences, deliverySettings, permissionGranted] = await Promise.all([
                getPreferences(),
                getConversationMuted(conversationId),
                isPermissionGranted(),
              ]);
              if (!sessionIsCurrent()) break;
              const userId = sessionUserId;
              const selfPresence = usePresenceStore.getState().byUserId[userId.replace(/^8:orgid:/i, "").toLowerCase()];
              for (const event of events) {
                if (!sessionIsCurrent()) break;
                const message = page.items.find((item) => item.id === event.messageId);
                if (!message) continue;
                const durableKey = `${userId}\u001f${conversationId}\u001f${event.messageId}`;
                if (!(await invoke<boolean>("claim_notification_event", { eventKey: durableKey })) || !sessionIsCurrent()) continue;
                confirmedMessages += 1;
                if (message.isMine || message.deliveryState === "deleted") continue;
                const chatIsVisibleAndFocused = activeChatIdRef.current === conversationId
                  && document.visibilityState === "visible"
                  && document.hasFocus();
                if (!chatIsVisibleAndFocused) {
                  // Incoming messages update the local unread marker even when
                  // banner policy suppresses delivery (mute, DND, or preview).
                  // This is a local-only write and respects disabled read receipts.
                  try {
                    await invoke<void>("mark_chat_unread_local", { chatId: conversationId });
                    unreadMarkersWritten += 1;
                    window.dispatchEvent(new CustomEvent("superior-teams:chat-synced", { detail: { chatId: conversationId } }));
                  } catch {
                    if (import.meta.env.DEV) console.debug("[notifications] local-unread-update-failed", { receivedAt: event.receivedAt });
                  }
                }
                const decision = decideChatNotification({
                  category: classifyNotificationCategory(message.content?.mentions, userId),
                  accountAllowsBanner: preferences.chatMessagesBanner,
                  accountAllowsPersonalMention: preferences.personalMentionsBanner,
                  accountAllowsEveryoneMention: preferences.everyoneMentionsBanner,
                  conversationMuted: deliverySettings.alertsMuted,
                  desktopOverride: deliverySettings.desktopOverride,
                  showPreview: preferences.showPreview,
                  ownMessage: message.isMine,
                  activeConversation: activeChatIdRef.current === conversationId,
                  appFocused: document.visibilityState === "visible" && document.hasFocus(),
                  doNotDisturb: selfPresence?.availability.toLowerCase() === "donotdisturb",
                  osPermission: permissionGranted,
                });
                if (!decision.deliver) {
                  suppressedNotifications += 1;
                  if (import.meta.env.DEV) console.debug("[notifications] suppressed", { reason: decision.reason, receivedAt: event.receivedAt });
                  continue;
                }
                const title = decision.includePreview ? conversation.title : "SuperiorTeams";
                let body = t("app-shell.newMessage");
                if (decision.includePreview) {
                  const text = message.body.replace(/\s+/g, " ").trim().slice(0, 180);

                  body = text ? t("app-shell.notificationPreview", { arg1: message.senderName.split(/\s+/)[0], arg2: text, arg3: conversation.chatType === "group" }) : t("app-shell.newMessage");
                }
                sendNotification({
                  title,
                  body,
                  group: `chat-${conversationId}`,
                  extra: { chatId: conversationId, messageId: event.messageId },
                });
                submittedNotifications += 1;
                if (import.meta.env.DEV) console.debug("[notifications] submitted-to-os", {
                  receivedAt: event.receivedAt,
                  reconciledAt: Date.now(),
                  nativeSubmissionAt: Date.now(),
                  reconcileAndPolicyMs: Math.round(performance.now() - startedAt),
                });
              }
              if (import.meta.env.DEV) console.debug("[notifications] batch-reconciled", {
                eventCount: events.length,
                confirmedMessages,
                unreadMarkersWritten,
                suppressedNotifications,
                submittedNotifications,
                receivedAt: events[0]?.receivedAt,
                elapsedMs: Math.round(performance.now() - startedAt),
              });
            } catch {
              if (import.meta.env.DEV) console.debug("[notifications] delivery suppressed after reconcile/policy error", {
                eventCount: events.length,
                receivedAt: events[0]?.receivedAt,
                elapsedMs: Math.round(performance.now() - startedAt),
                failed: true,
              });
            }
          }
        }
      } finally {
        notificationWorkerRef.current = false;
        if (sessionIsCurrent() && notificationQueueRef.current.size) void processQueue();
      }
    };

    void listen<{ kind: string; state?: string; conversationId?: string; messageId?: string; receivedAt?: number }>("teams-realtime", ({ payload }) => {
      if (!active) return;
      if (payload.kind === "status") {
        if (import.meta.env.DEV) console.debug("[teams-realtime] status", { state: payload.state, observedAt: Date.now() });
        return;
      }
      if (payload.kind === "messageLoss") {
        // Recover content/unread state without replaying old OS banners.
        window.dispatchEvent(new Event("superior-teams:chat-sync-scan-requested"));
        return;
      }
      if (payload.kind !== "messageReceived" || !payload.conversationId || !payload.messageId) return;
      const receivedAt = payload.receivedAt ?? Date.now();
      if (import.meta.env.DEV) console.debug("[realtime-delivery] event-received", {
        eventAgeMs: Math.max(0, Date.now() - receivedAt),
        queuedAt: Date.now(),
        pendingEvents: notificationQueueRef.current.size + 1,
      });
      // Do not let an earlier event's short-lived cached page hide this arrival.
      recentRealtimePages.delete(payload.conversationId);
      if (activeChatIdRef.current === payload.conversationId) {
        const visibleSyncStartedAt = performance.now();
        void syncRealtimeConversation(payload.conversationId)
          .then(() => {
            if (!sessionIsCurrent()) return;
            if (import.meta.env.DEV) console.debug("[realtime-delivery] visible-chat-synced", {
              eventAgeMs: Math.max(0, Date.now() - receivedAt),
              syncMs: Math.round(performance.now() - visibleSyncStartedAt),
            });
          })
          .catch((error: unknown) => {
            if (import.meta.env.DEV) console.debug("[realtime-delivery] visible-chat-sync-failed", {
              syncMs: Math.round(performance.now() - visibleSyncStartedAt),
              error: String(error),
            });
          });
      }
      const key = `${payload.conversationId}\u001f${payload.messageId}`;
      notificationQueueRef.current.delete(key);
      notificationQueueRef.current.set(key, {
        conversationId: payload.conversationId,
        messageId: payload.messageId,
        receivedAt,
      });
      let overflowed = false;
      while (notificationQueueRef.current.size > 64) {
        const oldest = notificationQueueRef.current.keys().next().value;
        if (oldest === undefined) break;
        notificationQueueRef.current.delete(oldest);
        overflowed = true;
      }
      if (overflowed) window.dispatchEvent(new Event("superior-teams:chat-sync-scan-requested"));
      void processQueue();
    }).then((dispose) => {
      unlisten = dispose;
      if (!active) dispose();
      else void invoke<void>("start_teams_realtime").catch((error) => {
        if (import.meta.env.DEV) console.debug("[teams-realtime] start-failed", { message: String(error) });
      });
    }).catch(() => {});

    const recover = () => {
      if (!navigator.onLine || document.visibilityState !== "visible") return;
      notificationPreferencesRef.current = null;
      notificationMuteCacheRef.current.clear();
      void invoke<void>("start_teams_realtime").catch(() => {});
      window.dispatchEvent(new Event("superior-teams:chat-sync-scan-requested"));
    };
    window.addEventListener("online", recover);
    document.addEventListener("visibilitychange", recover);
    return () => {
      active = false;
      unlisten?.();
      notificationQueueRef.current.clear();
      window.removeEventListener("online", recover);
      document.removeEventListener("visibilitychange", recover);
    };
  }, [authStatus, profileReady]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void listen("microsoft-auth-complete", () => {
      const auth = useAuthStore.getState();
      if (!auth.signingIn) void auth.verifySession();
    }).then((dispose) => { unlisten = dispose; });
    return () => unlisten?.();
  }, []);

  const previousAuthStatus = useRef(authStatus);
  useLayoutEffect(() => {
    const previous = previousAuthStatus.current;
    previousAuthStatus.current = authStatus;
    if (startupFinished.current && previous !== "authenticated" && authStatus === "authenticated") {
      startupFinished.current = false;
      startupWorkStarted.current = false;
      startupStatusRef.current = { status: "started", stage: "restoring-session" };
      beginStartupCycle("post-login");
      setStartupChatSnapshot(null);
      setMainWindowPresented(false);
      setMainFirstFramePresented(false);
      setMainStartupReady(false);
    }
  }, [authStatus]);

  useLayoutEffect(() => {
    if (!mainStartupReady || mainWindowPresentedRef.current) return;
    markStartupMilestone("main-dom-committed");
    let active = true;
    let frame = 0;
    let fallbackTimer = 0;
    let started = false;
    const reveal = () => {
      if (!active || started) return;
      started = true;
      window.cancelAnimationFrame(frame);
      window.clearTimeout(fallbackTimer);
      const surface = appSurfaceRef.current;
      if (surface && !surface.contains(document.activeElement)) {
        surface.focus({ preventScroll: true });
      }
      void invoke("finish_startup", { authenticated: authStatus === "authenticated" })
        .catch(() => {})
        .finally(() => {
          if (!active) return;
          setMainWindowPresented(true);
          if (authStatus !== "authenticated") {
            return;
          }
          markStartupMilestone("native-window-presented");
        });
    };
    frame = window.requestAnimationFrame(reveal);
    fallbackTimer = window.setTimeout(reveal, 100);
    return () => {
      active = false;
      window.cancelAnimationFrame(frame);
      window.clearTimeout(fallbackTimer);
    };
  }, [authStatus, mainStartupReady]);

  useEffect(() => {
    if (!mainWindowPresented || mainFirstFramePresented) return;
    if (authStatus !== "authenticated") {
      setMainFirstFramePresented(true);
      return;
    }
    let visibleFrame = 0;
    const settledFrame = window.requestAnimationFrame(() => {
      visibleFrame = window.requestAnimationFrame(() => {
        markStartupMilestone("first-visible-frame");
        void invoke("complete_startup_splash")
          .then(() => markStartupMilestone("splash-closed"))
          .catch(() => {});
        setMainFirstFramePresented(true);
      });
    });
    return () => {
      window.cancelAnimationFrame(settledFrame);
      window.cancelAnimationFrame(visibleFrame);
    };
  }, [authStatus, mainFirstFramePresented, mainWindowPresented]);

  useEffect(() => {
    if (authStatus !== "checking") markStartupMilestone("session-ready");
  }, [authStatus]);

  useEffect(() => () => { syncServiceCleanup.current?.(); }, []);

  useEffect(() => {
    if (authStatus === "authenticated" || !syncServiceCleanup.current) return;
    syncServiceCleanup.current();
    syncServiceCleanup.current = null;
  }, [authStatus]);

  useEffect(() => {
    if (!startupFinished.current || !mainFirstFramePresented || authStatus !== "authenticated" || !profileReady || !profileCacheSafe) return;
    void loadCurrentUserProfile(true);
  }, [authStatus, loadCurrentUserProfile, mainFirstFramePresented, profileCacheSafe, profileReady]);

  useEffect(() => {
    if (!startupFinished.current || !mainFirstFramePresented || authStatus !== "authenticated" || !profileReady || !profileCacheSafe) return;
    void validateChatSession();
  }, [authStatus, mainFirstFramePresented, profileCacheSafe, profileReady, validateChatSession]);

  useEffect(() => {
    const accountReady = authStatus !== "checking"
      && (authStatus !== "authenticated" || profileReady);
    if (!accountReady || startupWorkStarted.current) return;
    startupWorkStarted.current = true;
    if (authStatus === "authenticated" && !profileCacheSafe) {
      // Never start a remote sync against a cache whose account ownership or
      // clearing state could not be confirmed. Show the existing recovery UI
      // instead of leaving the splash waiting on work that cannot be trusted.
      finishStartup();
      return;
    }
    let active = true;
    const chatImport = authStatus === "authenticated"
      ? import("./features/chat/ChatScreen").then((module) => {
        if (active) markStartupMilestone("chat-module-ready");
        return module;
      })
      : null;
    const preloadChatScreen = authStatus === "authenticated"
      ? settleWithin(chatImport!, CHAT_SCREEN_PRELOAD_DEADLINE_MS)
      : Promise.resolve();
    void (authStatus === "authenticated" && profileCacheSafe
      ? syncPreferredCalendarRangeToCache().then((summary) => {
        if (active) markStartupMilestone("calendar-cache-ready", {
          events: summary.eventCount,
          skippedFreshCache: summary.skippedFreshCache,
        });
      }).catch(() => {
        if (active) markStartupMilestone("calendar-cache-degraded");
      })
      : Promise.resolve());

    void (async () => {
      if (authStatus !== "authenticated") {
        publishChatStartupStatus({
          status: "ready",
          stage: authStatus === "needs-attention" ? "needs-auth" : "connecting-microsoft",
        });
        if (active) finishStartup();
        return;
      }

      const reportChatProgress = (progress: InitialChatSyncProgress) => {
        publishChatStartupStatus({ status: "progress", ...progress });
      };
      publishChatStartupStatus({ status: "started", stage: "syncing-catalog" });
      markStartupMilestone("remote-sync-started");
      try {
        const [chatSyncSummary] = await Promise.all([
          syncInitialChatData(reportChatProgress),
          preloadChatScreen,
        ]);
        if (!active) return;
        markStartupMilestone("remote-sync-ready", {
          conversations: chatSyncSummary.conversationCount,
          catalogPages: chatSyncSummary.catalogPages,
        });

        const snapshot = await prepareChatStartup();
        if (!active) return;
        if (snapshot.localReadFailed || !snapshot.conversations) {
          throw new Error(t("app-shell.startupHydrationFailed"));
        }
        const accountId = normalizeTeamsIdentity(useAuthStore.getState().currentUserProfile?.id ?? "");
        if (accountId && availabilityNotificationState.current.accountId !== accountId) {
          availabilityNotificationState.current = { accountId, byUserId: new Map() };
        }
        for (const presence of snapshot.cachedPresence) {
          const userId = normalizeTeamsIdentity(presence.userId);
          if (!userId) continue;
          const current = availabilityNotificationState.current.byUserId.get(userId);
          if (!current || current.observedAt <= presence.observedAt) {
            availabilityNotificationState.current.byUserId.set(userId, {
              availability: presence.availability,
              observedAt: presence.observedAt,
            });
          }
        }
        applyPresenceUpdates(snapshot.cachedPresence);
        setStartupChatSnapshot(snapshot);
        markStartupMilestone("local-snapshot-ready", {
          conversations: snapshot.conversations.items.length,
          latestMessages: snapshot.latestMessages?.page.items.length ?? 0,
          localReadFailed: false,
        });
        markStartupMilestone("sections-cache-ready", { sections: snapshot.sections?.length ?? 0 });
        markStartupMilestone("presence-cache-applied", { contacts: snapshot.cachedPresence.length });

        const userIds = [...new Set(
          snapshot.conversations.items.flatMap((chat) => chat.avatarMembers.map((member) => member.userId.trim())),
        )].filter(Boolean).slice(0, 650);
        if (userIds.length) {
          void invoke("start_teams_realtime").catch(() => {});
          void invoke<{
            presence: Parameters<typeof applyPresenceUpdates>[0];
            requested: number;
            returned: number;
            cached: number;
            fetched: number;
            elapsedMs: number;
          }>("watch_chat_presence", { userIds }).then((presenceSnapshot) => {
            for (const presence of presenceSnapshot.presence) {
              const userId = normalizeTeamsIdentity(presence.userId);
              if (!userId) continue;
              const current = availabilityNotificationState.current.byUserId.get(userId);
              if (!current || current.observedAt <= (presence.observedAt ?? 0)) {
                availabilityNotificationState.current.byUserId.set(userId, {
                  availability: presence.availability,
                  observedAt: presence.observedAt ?? 0,
                });
              }
            }
            applyPresenceUpdates(presenceSnapshot.presence);
            markStartupMilestone("presence-initial-ready", {
              requested: presenceSnapshot.requested,
              returned: presenceSnapshot.returned,
              cached: presenceSnapshot.cached,
              fetched: presenceSnapshot.fetched,
              requestMs: presenceSnapshot.elapsedMs,
            });
          }).catch(() => markStartupMilestone("presence-initial-degraded", { requested: userIds.length }));
        } else {
          markStartupMilestone("presence-initial-ready");
        }

        if (active && !syncServiceCleanup.current) {
          syncServiceCleanup.current = startChatSyncService(snapshot.selectedChatId ?? undefined);
        }
        if (active) {
          publishChatStartupStatus({ status: "ready", stage: "preparing-window" });
          finishStartup();
        }
      } catch (error) {
        if (!active) return;
        const issue = readAppError(error, t(`chat-screen.refreshChatsError.${locale}` as MessageId));
        if (isReauthenticationIssue(issue)) {
          useAuthStore.getState().requireReauthentication(issue);
          return;
        }
        useAuthStore.getState().setConnectionIssue(issue);
        publishChatStartupStatus({ status: "degraded", stage: "startup-error", issueCode: issue.code });
        markStartupMilestone("remote-sync-degraded", { message: issue.message });
        startupWorkStarted.current = false;
      }
    })();

    return () => {
      active = false;
      if (!startupFinished.current) startupWorkStarted.current = false;
    };
  }, [applyPresenceUpdates, authStatus, chatStartupRetryVersion, finishStartup, locale, profileCacheSafe, profileReady, publishChatStartupStatus]);

  useEffect(() => {
    if (authStatus !== "anonymous") return;
    notificationQueueRef.current.clear();
    notificationPreferencesRef.current = null;
    notificationMuteCacheRef.current.clear();
    usePresenceStore.getState().clear();
    activeChatIdRef.current = "";
    setStartupChatSnapshot(null);
    setSearchPageRequest(null);
    setSearchConversationRequest(null);
    setSearchProfileRequest(null);
    setProfileHoverActionRequest(null);
    setTeamChannelNavigationRequest(null);
    setCalendarSearchNavigationRequest(null);
    searchReturnScreenRef.current = "chat";
    setCallPanelOpen(false);
    navigateScreen("chat");
  }, [authStatus, navigateScreen]);

  const openSearchConversation = useCallback((chatId: string, messageId?: string) => {
    if (chatId.startsWith("channel:")) {
      const channelPath = chatId.slice("channel:".length);
      const separator = channelPath.indexOf(":");
      if (separator >= 0 && channelPath.slice(separator + 1)) {
        navigateScreen("teams");
        setTeamChannelNavigationRequest({ channelId: channelPath.slice(separator + 1), messageId, requestId: crypto.randomUUID() });
        return;
      }
    }
    navigateScreen("chat");
    setSearchConversationRequest({ chatId, messageId, requestId: crypto.randomUUID() });
  }, [navigateScreen]);

  const openSearchPerson = useCallback((person: GlobalSearchPerson, view: ProfileHoverView = "overview") => {
    navigateScreen("chat");
    setSearchProfileRequest({ person, view, requestId: crypto.randomUUID() });
  }, [navigateScreen]);

  const finishSearchProfile = useCallback((requestId: string) => {
    setSearchProfileRequest((current) => current?.requestId === requestId ? null : current);
  }, []);

  const dispatchProfileHoverAction = useCallback((person: ProfileChatTarget) => {
    navigateScreen("chat");
    setProfileHoverActionRequest({ person, accountId: profileChatAccountId(), requestId: crypto.randomUUID() });
  }, [navigateScreen]);

  const finishProfileHoverAction = useCallback((requestId: string) => {
    setProfileHoverActionRequest((current) => current?.requestId === requestId ? null : current);
  }, []);

  const openGlobalSearchResults = useCallback((query: string, category: GlobalSearchCategory) => {
    if (screen !== "search") searchReturnScreenRef.current = screen;
    setSearchPageRequest({ query, category });
    navigateScreen("search");
  }, [navigateScreen, screen]);

  const closeGlobalSearchResults = useCallback(() => {
    navigateScreen(searchReturnScreenRef.current);
  }, [navigateScreen]);

  const openSearchCalendarEvent = useCallback((event: GlobalSearchCalendarEvent) => {
    setCalendarSearchNavigationRequest({ eventId: event.id, startsAt: event.startsAt, allDay: event.allDay, requestId: crypto.randomUUID() });
    navigateScreen("calendar");
  }, [navigateScreen]);

  const finishCalendarSearchNavigation = useCallback((requestId: string) => {
    setCalendarSearchNavigationRequest((current) => current?.requestId === requestId ? null : current);
  }, []);

  const finishSearchConversationRequest = useCallback((requestId: string) => {
    setSearchConversationRequest((current) => current?.requestId === requestId ? null : current);
  }, []);

  useEffect(() => {
    if (authStatus !== "authenticated") return;
    let active = true;
    let unlisten: { unregister: () => Promise<void> } | undefined;
    void onAction(({ actionId, notification }) => {
      if (!active || actionId !== "tap") return;
      const chatId = notificationChatIdFromAction(notification);
      if (!chatId) return;
      openSearchConversation(chatId);
      void (async () => {
        try {
          const appWindow = getCurrentWindow();
          await appWindow.unminimize();
          await appWindow.show();
          await appWindow.setFocus();
        } catch {
          // Some desktop environments do not permit programmatic focus.
        }
      })();
    }).then((dispose) => {
      unlisten = dispose;
      if (!active) void dispose.unregister();
    }).catch(() => {});
    return () => {
      active = false;
      if (unlisten) void unlisten.unregister();
    };
  }, [authStatus, openSearchConversation]);

  const openTeamChannelMention = useCallback((channelId: string) => {
    navigateScreen("teams");
    setTeamChannelNavigationRequest({ channelId, requestId: crypto.randomUUID() });
  }, [navigateScreen]);

  const finishTeamChannelNavigation = useCallback((requestId: string) => {
    setTeamChannelNavigationRequest((current) => current?.requestId === requestId ? null : current);
  }, []);

  if (authStatus === "needs-attention" && isReauthenticationIssue(authIssue)) {
    return (
      <StartupExperience
        mode="reauth"
        busy={signingIn}
        issueCode={signingIn ? null : authIssue ? authIssue.code ?? "unknown" : null}
        onAction={() => void startSignIn()}
      />
    );
  }
  if (!mainStartupReady) return (
    <StartupExperience mode="preparing" progress={startupStatusRef.current} />
  );
  if (authStatus === "anonymous") return <AuthScreen />;
  if (authStatus === "checking") return (
    <StartupExperience
      mode="preparing"
      progress={{ status: "started", stage: "restoring-session" }}
    />
  );
  if (!profileReady) return (
    <StartupExperience
      mode="preparing"
      progress={{ status: "started", stage: "confirming-account" }}
    />
  );
  if (!profileCacheSafe) return (
    <StartupExperience
      mode="preparing"
      issueCode={profileIssue?.code ?? "profile_cache_unavailable"}
      onAction={() => void loadCurrentUserProfile(true)}
    />
  );

  return (
    <UserProfileHoverProvider onShowMore={openSearchPerson} onAction={dispatchProfileHoverAction} onQuickMessage={sendQuickProfileMessage}>
    <div ref={appSurfaceRef} tabIndex={-1} data-native-window-material={nativeWindowMaterial ? "true" : "false"} className={`group/app isolate flex h-full min-h-0 flex-col overflow-hidden rounded-window [clip-path:inset(0_round_12px)] font-sans text-app-text focus:outline-none ${nativeWindowMaterial ? "bg-transparent" : "bg-app-bg"}`}>
      <TopBar
        authStatus={authStatus}
        onOpenConversation={openSearchConversation}
        onOpenPerson={openSearchPerson}
        onOpenChannel={openTeamChannelMention}
        onOpenCalendarEvent={openSearchCalendarEvent}
        onShowResults={openGlobalSearchResults}
      />
      {authStatus === "authenticated" && <ConnectionBanner onRetry={() => {
        navigateScreen("chat");
        requestDataRetry();
      }} />}
      {authStatus === "needs-attention" && !isReauthenticationIssue(authIssue) && (
        <ReauthBanner onRetry={() => {
          navigateScreen("chat");
          requestDataRetry();
        }} />
      )}
      <div className="flex min-h-0 flex-1 overflow-hidden">
          <AppRail active={screen === "teams" ? "teams" : screen === "calendar" ? "calendar" : screen === "settings" ? "settings" : "chat"} onNavigate={navigateScreen} />
          <main className="relative min-w-0 flex-1 overflow-hidden bg-app-bg max-[680px]:pb-14">
            <Suspense fallback={<LocalizedLoadingFallback />}>
              {screen === "chat" && <div className="absolute inset-0 animate-[app-screen-enter_160ms_cubic-bezier(0.2,0.75,0.25,1)] motion-reduce:animate-none">
                <ChatScreen
                onNavigate={navigateScreen}
                skipStartupCatalogRequest={Boolean(startupChatSnapshot)}
                startupSnapshot={startupChatSnapshot}
                skipInitialPresenceWatch={Boolean(startupChatSnapshot)}
                onOpenChannelMention={openTeamChannelMention}
                searchConversationRequest={searchConversationRequest}
                searchProfileRequest={searchProfileRequest}
                onSearchConversationRequestHandled={finishSearchConversationRequest}
                onSearchProfileRequestHandled={finishSearchProfile}
                profileHoverActionRequest={profileHoverActionRequest}
                onProfileHoverActionHandled={finishProfileHoverAction}
                showCallPanel={callPanelOpen}
                onToggleCallPanel={() => setCallPanelOpen((open) => !open)}
                mainWindowPresented={mainFirstFramePresented}
                />
              </div>}
              {screen === "teams" && <div className="absolute inset-0 animate-[app-screen-enter_160ms_cubic-bezier(0.2,0.75,0.25,1)] motion-reduce:animate-none">
                <TeamsScreen
                channelNavigationRequest={teamChannelNavigationRequest}
                onChannelNavigationHandled={finishTeamChannelNavigation}
                />
              </div>}
              {calendarVisited && (
                <div className={screen === "calendar" ? "absolute inset-0 animate-[app-screen-enter_160ms_cubic-bezier(0.2,0.75,0.25,1)] motion-reduce:animate-none" : "hidden"} aria-hidden={screen !== "calendar"}>
                  <CalendarScreen active={screen === "calendar"} onOpenChat={openSearchConversation} navigationRequest={calendarSearchNavigationRequest} onNavigationHandled={finishCalendarSearchNavigation} />
                </div>
              )}
              {screen === "settings" && <div className="absolute inset-0 animate-[app-screen-enter_160ms_cubic-bezier(0.2,0.75,0.25,1)] motion-reduce:animate-none"><SettingsScreen /></div>}
              {screen === "search" && searchPageRequest && <div className="absolute inset-0 animate-[app-screen-enter_160ms_cubic-bezier(0.2,0.75,0.25,1)] motion-reduce:animate-none"><GlobalSearchResultsScreen
                query={searchPageRequest.query}
                initialCategory={searchPageRequest.category}
                bootstrap={null}
                onBack={closeGlobalSearchResults}
                onOpenConversation={openSearchConversation}
                onOpenPerson={openSearchPerson}
                onOpenChannel={openTeamChannelMention}
                onOpenCalendarEvent={openSearchCalendarEvent}
              /></div>}
            </Suspense>
          </main>
      </div>
    </div>
    </UserProfileHoverProvider>
  );
}

function settleWithin<T>(promise: Promise<T>, timeoutMs: number): Promise<boolean> {
  return new Promise((resolve) => {
    let settled = false;
    const timer = window.setTimeout(() => {
      if (settled) return;
      settled = true;
      resolve(false);
    }, timeoutMs);
    promise.then(() => {
      if (settled) return;
      settled = true;
      window.clearTimeout(timer);
      resolve(true);
    }, () => {
      if (settled) return;
      settled = true;
      window.clearTimeout(timer);
      resolve(true);
    });
  });
}
