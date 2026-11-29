import { lazy, startTransition, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { isPermissionGranted, onAction, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { RefreshCw } from "lucide-react";
import { AppRail } from "./components/AppRail";
import { TopBar } from "./components/TopBar";
import { AuthScreen } from "./features/auth/AuthScreen";
import { startChatSyncService } from "./features/chat/chat-sync-service";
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

const ChatScreen = lazy(() => import("./features/chat/ChatScreen").then((module) => ({ default: module.ChatScreen })));
const TeamsScreen = lazy(() => import("./features/teams/TeamsScreen").then((module) => ({ default: module.TeamsScreen })));
const CalendarScreen = lazy(() => import("./features/calendar/CalendarScreen").then((module) => ({ default: module.CalendarScreen })));
const SettingsScreen = lazy(() => import("./features/settings/SettingsScreen").then((module) => ({ default: module.SettingsScreen })));
const GlobalSearchResultsScreen = lazy(() => import("./features/search/GlobalSearchResultsScreen").then((module) => ({ default: module.GlobalSearchResultsScreen })));

export type AppScreen = "chat" | "teams" | "calendar" | "settings" | "search";
type SearchConversationRequest = { chatId: string; messageId?: string; requestId: string };
type TeamChannelNavigationRequest = { channelId: string; messageId?: string; requestId: string };
type SearchPageRequest = { query: string; category: GlobalSearchCategory };
type SearchProfileRequest = { person: GlobalSearchPerson; requestId: string };
type CalendarSearchNavigationRequest = { eventId: string; startsAt: string; requestId: string };
const MINIMUM_SPLASH_DURATION_MS = 600;
const CHAT_SCREEN_PRELOAD_DEADLINE_MS = 3_500;

export default function App() {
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
  mainWindowPresentedRef.current = mainWindowPresented;
  const [mainFirstFramePresented, setMainFirstFramePresented] = useState(false);
  const [startupChatSnapshot, setStartupChatSnapshot] = useState<ChatStartupSnapshot | null>(null);
  const startupFinished = useRef(false);
  const startupWorkStarted = useRef(false);
  const startupStatusRef = useRef<ChatStartupStatus>({ status: "started", message: "Restaurando sua sessão…" });
  const syncServiceCleanup = useRef<(() => void) | null>(null);
  const startupCycleStartedAt = useRef(performance.now());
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
  const [searchConversationRequest, setSearchConversationRequest] = useState<SearchConversationRequest | null>(null);
  const [searchProfileRequest, setSearchProfileRequest] = useState<SearchProfileRequest | null>(null);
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
        ? { status: "started", message: "Confirmando sua conta Microsoft…" }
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
          window.dispatchEvent(new CustomEvent("superior-teams:chat-synced", { detail: { chatId } }));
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
                let body = "Nova mensagem";
                if (decision.includePreview) {
                  const text = message.body.replace(/\s+/g, " ").trim().slice(0, 180);
                  const groupPrefix = conversation.chatType === "group" ? `${message.senderName.split(/\s+/)[0]}: ` : "";
                  body = text ? `${groupPrefix}${text}` : "Nova mensagem";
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
      startupStatusRef.current = { status: "started", message: "Restaurando sua sessão…" };
      startupCycleStartedAt.current = performance.now();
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
    let revealTimer: number | undefined;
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
          message: authStatus === "needs-attention"
            ? "Sua sessão Microsoft precisa ser conectada novamente…"
            : "Nenhuma sessão Microsoft encontrada. Preparando o acesso à sua conta…",
        });
        const remainingSplashTime = Math.max(
          0,
          MINIMUM_SPLASH_DURATION_MS - (performance.now() - startupCycleStartedAt.current),
        );
        revealTimer = window.setTimeout(() => {
          if (active) finishStartup();
        }, remainingSplashTime);
        return;
      }

      const reportChatProgress = (progress: InitialChatSyncProgress) => {
        publishChatStartupStatus({ status: "progress", ...progress });
      };
      publishChatStartupStatus({ status: "started", message: "Atualizando suas conversas recentes…" });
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
          throw new Error("A sincronização terminou, mas não foi possível hidratar as conversas salvas.");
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
          publishChatStartupStatus({ status: "ready" });
          const remainingSplashTime = Math.max(
            0,
            MINIMUM_SPLASH_DURATION_MS - (performance.now() - startupCycleStartedAt.current),
          );
          revealTimer = window.setTimeout(finishStartup, remainingSplashTime);
        }
      } catch (error) {
        if (!active) return;
        const issue = readAppError(error, "Não foi possível sincronizar suas conversas.");
        if (isReauthenticationIssue(issue)) {
          useAuthStore.getState().requireReauthentication(issue);
          return;
        }
        useAuthStore.getState().setConnectionIssue(issue);
        publishChatStartupStatus({ status: "degraded", message: issue.message });
        markStartupMilestone("remote-sync-degraded", { message: issue.message });
        startupWorkStarted.current = false;
      }
    })();

    return () => {
      active = false;
      if (!startupFinished.current) startupWorkStarted.current = false;
      if (revealTimer !== undefined) window.clearTimeout(revealTimer);
    };
  }, [applyPresenceUpdates, authStatus, chatStartupRetryVersion, finishStartup, profileCacheSafe, profileReady, publishChatStartupStatus]);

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

  const openSearchPerson = useCallback((person: GlobalSearchPerson) => {
    navigateScreen("chat");
    setSearchProfileRequest({ person, requestId: crypto.randomUUID() });
  }, [navigateScreen]);

  const openGlobalSearchResults = useCallback((query: string, category: GlobalSearchCategory) => {
    if (screen !== "search") searchReturnScreenRef.current = screen;
    setSearchPageRequest({ query, category });
    navigateScreen("search");
  }, [navigateScreen, screen]);

  const closeGlobalSearchResults = useCallback(() => {
    navigateScreen(searchReturnScreenRef.current);
  }, [navigateScreen]);

  const openSearchCalendarEvent = useCallback((event: GlobalSearchCalendarEvent) => {
    setCalendarSearchNavigationRequest({ eventId: event.id, startsAt: event.startsAt, requestId: crypto.randomUUID() });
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
      <main className="grid h-full place-items-center bg-app-bg text-sm text-muted" role="status" aria-live="polite">
        <div className="flex items-center gap-2">
          {signingIn && <RefreshCw size={15} className="animate-spin" aria-hidden="true" />}
          <span>{signingIn ? "Abrindo a entrada segura da Microsoft…" : "A sessão precisa ser conectada novamente."}</span>
          {!signingIn && (
            <button
              type="button"
              className="ml-2 rounded-md border border-line px-3 py-1.5 text-app-text transition-colors hover:bg-surface-2"
              onClick={() => void startSignIn()}
            >
              Entrar com a Microsoft
            </button>
          )}
        </div>
      </main>
    );
  }
  if (!mainStartupReady) return (
    <main className="grid h-full place-items-center bg-startup-canvas text-sm text-startup-ink" role="status">
      Preparando sua janela de conversas…
    </main>
  );
  if (authStatus === "anonymous") return <AuthScreen />;

  return (
    <div data-native-window-material={nativeWindowMaterial ? "true" : "false"} className="app-window-root flex h-full min-h-0 flex-col overflow-hidden rounded-window bg-app-bg font-sans text-app-text">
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
      {authStatus === "checking" ? (
        <main className="auth-loading flex [min-height:0] [flex:1] [align-items:center] [justify-content:center] [gap:11px] text-muted bg-app-bg [font-size:13px]" role="status" aria-live="polite"><span className="auth-loader [width:17px] [height:17px] [border:2px_solid_var(--line)] border-top-brand-bright [border-radius:50%] [animation:auth-spin_.8s_linear_infinite]" /> Restaurando sua sessão segura…</main>
      ) : !profileReady ? (
        <main className="auth-loading flex [min-height:0] [flex:1] [align-items:center] [justify-content:center] [gap:11px] text-muted bg-app-bg [font-size:13px]" role="status" aria-live="polite">
          <span className="auth-loader" />
          {authStatus === "needs-attention"
            ? "Entre novamente para validar a conta antes de abrir as conversas…"
            : "Confirmando a conta e protegendo os dados locais…"}
        </main>
      ) : !profileCacheSafe ? (
        <main className="auth-loading flex [min-height:0] [flex:1] [align-items:center] [justify-content:center] [gap:11px] text-muted bg-app-bg [font-size:13px]" role="alert">
          <div className="flex max-w-lg flex-col items-center gap-3 text-center">
            <span>{profileIssue?.message ?? "Não foi possível confirmar a conta nem proteger o cache local."}</span>
            <button
              className="inline-flex min-h-9 items-center gap-2 rounded-md border border-line bg-surface-2 px-3 text-sm font-medium text-app-text transition-colors hover:bg-surface-3"
              type="button"
              onClick={() => void loadCurrentUserProfile(true)}
            ><RefreshCw size={14} /> Tentar novamente</button>
          </div>
        </main>
      ) : (
        <div className="flex min-h-0 flex-1 overflow-hidden">
          <AppRail active={screen === "teams" ? "teams" : screen === "calendar" ? "calendar" : screen === "settings" ? "settings" : "chat"} onNavigate={navigateScreen} />
          <main className="relative min-w-0 flex-1 overflow-hidden bg-app-bg max-[680px]:pb-14">
            <Suspense fallback={<div className="absolute inset-0 z-10 flex items-center justify-center gap-2 bg-app-bg text-sm text-muted" role="status" aria-live="polite"><RefreshCw size={16} className="animate-spin" aria-hidden="true" />Carregando esta área…</div>}>
              {screen === "chat" && <div className="absolute inset-0 app-screen-enter">
                <ChatScreen
                onNavigate={navigateScreen}
                skipStartupCatalogRequest={Boolean(startupChatSnapshot)}
                startupSnapshot={startupChatSnapshot}
                skipInitialPresenceWatch={Boolean(startupChatSnapshot)}
                onOpenChannelMention={openTeamChannelMention}
                searchConversationRequest={searchConversationRequest}
                searchProfileRequest={searchProfileRequest}
                onSearchConversationRequestHandled={finishSearchConversationRequest}
                showCallPanel={callPanelOpen}
                onToggleCallPanel={() => setCallPanelOpen((open) => !open)}
                mainWindowPresented={mainFirstFramePresented}
                />
              </div>}
              {screen === "teams" && <div className="absolute inset-0 app-screen-enter">
                <TeamsScreen
                channelNavigationRequest={teamChannelNavigationRequest}
                onChannelNavigationHandled={finishTeamChannelNavigation}
                />
              </div>}
              {calendarVisited && (
                <div className={screen === "calendar" ? "absolute inset-0 app-screen-enter" : "hidden"} aria-hidden={screen !== "calendar"}>
                  <CalendarScreen active={screen === "calendar"} onOpenChat={openSearchConversation} navigationRequest={calendarSearchNavigationRequest} onNavigationHandled={finishCalendarSearchNavigation} />
                </div>
              )}
              {screen === "settings" && <div className="absolute inset-0 app-screen-enter"><SettingsScreen /></div>}
              {screen === "search" && searchPageRequest && <div className="absolute inset-0 app-screen-enter"><GlobalSearchResultsScreen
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
      )}
    </div>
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
