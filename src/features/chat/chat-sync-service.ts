import { invoke } from "@tauri-apps/api/core";
import { readAppError } from "../../lib/app-error";
import { isReauthenticationIssue, useAuthStore, type AuthIssue } from "../../stores/auth.store";

const SCAN_REQUEST_EVENT = "superior-teams:chat-sync-scan-requested";
const CHAT_SYNCED_EVENT = "superior-teams:chat-synced";
const CHAT_CATALOG_READY_EVENT = "superior-teams:chat-catalog-ready";
const SCAN_INTERVAL_MS = 120_000;
const CATALOG_REFRESH_INTERVAL_MS = 15 * 60_000;
const CATALOG_CONTINUE_DELAY_MS = 1_500;
const MAX_CHATS_PER_SWEEP = 40;
let chatCatalogReady = false;

function reportBackgroundIssue(issue: AuthIssue) {
  const auth = useAuthStore.getState();
  if (isReauthenticationIssue(issue)) auth.requireReauthentication(issue);
  else auth.setConnectionIssue(issue);
}

type ChatSyncEvent = CustomEvent<{ chatId: string }>;
type ChatSyncScanEvent = CustomEvent<{ priorityChatId?: string }>;

/** Ask the app-wide background worker to include newly cached chats. */
export function requestChatSyncScan(priorityChatId?: string) {
  window.dispatchEvent(new CustomEvent(SCAN_REQUEST_EVENT, {
    detail: priorityChatId ? { priorityChatId } : {},
  }));
}

/**
 * Runs independently of the selected screen. SQLite remains the message source;
 * this worker only requests bounded syncs from the MessageEngine.
 */
export function startChatSyncService(initialPriorityChatId?: string) {
  chatCatalogReady = false;
  let active = true;
  let running = false;
  let scanPending = false;
  let priorityChatId = initialPriorityChatId ?? "";
  let lastSyncedChatId = "";
  let catalogContinuationTimer: number | undefined;

  const syncCachedChats = async () => {
    let batchSucceeded = true;
    let batchIssue: AuthIssue | null = null;
    let requiresReauthentication = false;
    try {
      let catalogHasMore = false;
      try {
        // Start the bounded catalog page before the cached-message sweep. It
        // establishes the Teams identity and unlocks profile/folder hydration
        // without waiting for the message sweep to finish. Read cached IDs only
        // after this page is persisted, so newly discovered conversations are
        // eligible in the same startup pass (including muted chats).
        catalogHasMore = await invoke<boolean>("sync_background_chat_catalog_page");
        if (!chatCatalogReady) {
          chatCatalogReady = true;
          window.dispatchEvent(new Event(CHAT_CATALOG_READY_EVENT));
        }
      } catch (error) {
        const issue = readAppError(error, "Não foi possível atualizar a lista de conversas em segundo plano.");
        batchSucceeded = false;
        if (isReauthenticationIssue(issue)) {
          requiresReauthentication = true;
          reportBackgroundIssue(issue);
        } else {
          batchIssue ??= issue;
        }
      }
      const [chatIds, lastSelectedChatId] = await Promise.all([
        invoke<string[]>("get_cached_chat_ids"),
        invoke<string | null>("get_last_selected_chat_id"),
      ]);
      const uniqueChatIds = [...new Set(chatIds)];
      if (!priorityChatId) priorityChatId = lastSelectedChatId ?? "";
      const cursorIndex = lastSyncedChatId ? uniqueChatIds.indexOf(lastSyncedChatId) : -1;
      const startIndex = cursorIndex >= 0 ? cursorIndex + 1 : 0;
      const rotatedChatIds = [
        ...uniqueChatIds.slice(startIndex),
        ...uniqueChatIds.slice(0, startIndex),
      ];
      const prioritizedChatIds = priorityChatId && uniqueChatIds.includes(priorityChatId)
        ? [priorityChatId, ...rotatedChatIds.filter((chatId) => chatId !== priorityChatId)]
        : rotatedChatIds;
      const remainingIds = prioritizedChatIds.slice(0, MAX_CHATS_PER_SWEEP);
      const hasMoreCachedChats = uniqueChatIds.length > remainingIds.length;
      if (remainingIds.length) lastSyncedChatId = remainingIds[remainingIds.length - 1];
      const worker = async () => {
        while (active && !requiresReauthentication && remainingIds.length) {
          const [chatId] = remainingIds.splice(0, 1);
          for (let attempt = 0; attempt < 3 && active; attempt += 1) {
            if (!navigator.onLine) {
              batchSucceeded = false;
              batchIssue ??= {
                code: "connection_lost",
                message: "O dispositivo está offline. A sincronização será retomada quando a conexão voltar.",
              };
              break;
            }
            try {
              const changed = await invoke<boolean>("sync_chat_messages_if_due", { chatId });
              if (active && changed) {
                window.dispatchEvent(new CustomEvent(CHAT_SYNCED_EVENT, { detail: { chatId } }));
              }
              break;
            } catch (error) {
              const issue = readAppError(error, "Não foi possível sincronizar esta conversa.");
              if (isReauthenticationIssue(issue)) {
                batchSucceeded = false;
                requiresReauthentication = true;
                reportBackgroundIssue(issue);
                break;
              }
              const retryable = ["connection_lost", "graph_throttled", "teams_rate_limited", "timeout"]
                .includes(issue.code ?? "");
              if (retryable && attempt < 2 && active && navigator.onLine) {
                await new Promise((resolve) => window.setTimeout(resolve, 1000 * 2 ** attempt));
              } else {
                batchSucceeded = false;
                batchIssue ??= issue;
                break;
              }
            }
          }
        }
      };

      // Keep startup reconciliation gentle on the desktop: each conversation
      // may require remote paging and SQLite writes. A single in-flight chat
      // still drains the same rotating queue, without competing with the
      // first interactive frames or doubling disk/network pressure.
      await worker();
      if (!active) return;
      if (batchIssue) reportBackgroundIssue(batchIssue);
      else if (batchSucceeded) useAuthStore.getState().setConnectionIssue(null);
      // A failed chat must not hold the rest of the catalog behind it. Each
      // bounded sweep advances its cursor, while the next online scan retries
      // transient failures. Authentication failures are the only reason to
      // pause the queue until the session is repaired.
      const shouldContinue = catalogHasMore || hasMoreCachedChats;
      if (
        shouldContinue
        && !requiresReauthentication
        && active
        && navigator.onLine
        && catalogContinuationTimer === undefined
      ) {
        catalogContinuationTimer = window.setTimeout(() => {
          catalogContinuationTimer = undefined;
          requestScan();
        }, CATALOG_CONTINUE_DELAY_MS);
      }
    } catch (error) {
      // Cached conversations remain readable; make the remote failure visible and actionable.
      reportBackgroundIssue(readAppError(error, "Não foi possível sincronizar as conversas em segundo plano."));
    }
  };

  const requestScan = () => {
    if (!active) return;
    scanPending = true;
    if (running) return;
    running = true;
    void (async () => {
      try {
        while (active && scanPending) {
          scanPending = false;
          await syncCachedChats();
        }
      } finally {
        running = false;
        if (active && scanPending) requestScan();
      }
    })();
  };

  const onRequested = (event: Event) => {
    const requestedPriority = (event as ChatSyncScanEvent).detail?.priorityChatId;
    if (requestedPriority) priorityChatId = requestedPriority;
    requestScan();
  };
  const onOnline = () => requestScan();
  const refreshCatalog = () => {
    void invoke<void>("restart_background_chat_catalog").catch(() => {}).finally(requestScan);
  };
  window.addEventListener(SCAN_REQUEST_EVENT, onRequested);
  window.addEventListener("online", onOnline);
  const interval = window.setInterval(requestScan, SCAN_INTERVAL_MS);
  const catalogInterval = window.setInterval(refreshCatalog, CATALOG_REFRESH_INTERVAL_MS);
  requestScan();

  return () => {
    active = false;
    chatCatalogReady = false;
    scanPending = false;
    window.removeEventListener(SCAN_REQUEST_EVENT, onRequested);
    window.removeEventListener("online", onOnline);
    window.clearInterval(interval);
    window.clearInterval(catalogInterval);
    if (catalogContinuationTimer !== undefined) window.clearTimeout(catalogContinuationTimer);
  };
}

export function listenForChatSync(onSynced: (chatId: string) => void) {
  const listener = (event: Event) => onSynced((event as ChatSyncEvent).detail.chatId);
  window.addEventListener(CHAT_SYNCED_EVENT, listener);
  return () => window.removeEventListener(CHAT_SYNCED_EVENT, listener);
}

/** Runs once the authenticated Teams conversation catalog has completed a page. */
export function listenForChatCatalogReady(onReady: () => void) {
  const listener = () => onReady();
  window.addEventListener(CHAT_CATALOG_READY_EVENT, listener);
  if (chatCatalogReady) queueMicrotask(listener);
  return () => window.removeEventListener(CHAT_CATALOG_READY_EVENT, listener);
}
