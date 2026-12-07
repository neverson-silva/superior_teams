import type { AppLocale } from "./locale";
import type { MessageId } from "./messages";
import { formatMessage } from "./format";

const knownErrorIds: Record<string, MessageId> = {
  "auth_cancelled": "errors.auth_cancelled",
  "auth_exchange_unavailable": "errors.auth_exchange_unavailable",
  "auth_required": "errors.auth_required",
  "auth_session_expired": "errors.auth_session_expired",
  "auth_session_renewal": "errors.auth_session_renewal",
  "auth_status_timeout": "errors.auth_status_timeout",
  "auth_timeout": "errors.auth_timeout",
  "chat_list_busy": "errors.chat_list_busy",
  "chat_not_found": "errors.chat_not_found",
  "chat_window": "chat-screen.chatWindowFailed",
  "connection_lost": "errors.connection_lost",
  "empty_message": "errors.empty_message",
  "graph_forbidden": "errors.graph_forbidden",
  "graph_request": "errors.graph_request",
  "graph_url": "errors.graph_url",
  "local_account_clear_timeout": "errors.local_account_clear_timeout",
  "local_account_read_timeout": "errors.local_account_read_timeout",
  "local_profile_read_timeout": "errors.local_profile_read_timeout",
  "local_store": "errors.local_store",
  "meeting_camera_open": "errors.meeting_camera_open",
  "meeting_camera_start": "errors.meeting_camera_start",
  "meeting_inactive": "errors.meeting_inactive",
  "meeting_not_found": "errors.meeting_not_found",
  "meeting_request": "errors.meeting_request",
  "message_cache_update_failed": "errors.message_cache_update_failed",
  "message_sync_stopped": "errors.message_sync_stopped",
  "microsoft_request_failed": "errors.microsoft_request_failed",
  "pinned_message_timeout": "chat-screen.pinUpdateFailed",
  "pinned_messages_timeout": "chat-screen.pinnedLoadFailed",
  "pinned_messages_unavailable": "chat-screen.pinnedLoadFailed",
  "search_filter_invalid": "errors.search_filter_invalid",
  "teams_forbidden": "errors.teams_forbidden",
  "unread_state_partial": "errors.unread_state_partial",
};

const categories: Array<[string, MessageId]> = [
 ];

export function errorMessageId(code?: string): MessageId {
  if (!code) return "errors.generic";
  const exact = knownErrorIds[code];
  if (exact) return exact;
  return categories.find(([prefix]) => code.startsWith(prefix))?.[1] ?? "errors.generic";
}

export function formatAppError(code: string | undefined, locale: AppLocale) {
  return formatMessage(locale, errorMessageId(code));
}
