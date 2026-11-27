import { invoke } from "@tauri-apps/api/core";

export type ChatUserProfile = {
  id: string;
  displayName: string | null;
  mail: string | null;
  userPrincipalName: string | null;
  jobTitle: string | null;
  department: string | null;
};

const profileCache = new Map<string, { profile: ChatUserProfile; expiresAt: number }>();
const pendingProfiles = new Map<string, Promise<ChatUserProfile>>();
const PROFILE_CACHE_TTL_MS = 10 * 60_000;
const PROFILE_CACHE_MAX_ENTRIES = 100;

export function readCachedChatUserProfile(userId: string) {
  const key = userId.trim().toLowerCase();
  const entry = profileCache.get(key);
  if (!entry) return null;
  if (entry.expiresAt <= Date.now()) {
    profileCache.delete(key);
    return null;
  }
  profileCache.delete(key);
  profileCache.set(key, entry);
  return entry.profile;
}

function cacheChatUserProfile(userId: string, profile: ChatUserProfile) {
  const key = userId.trim().toLowerCase();
  profileCache.delete(key);
  profileCache.set(key, { profile, expiresAt: Date.now() + PROFILE_CACHE_TTL_MS });
  while (profileCache.size > PROFILE_CACHE_MAX_ENTRIES) {
    const oldest = profileCache.keys().next().value;
    if (!oldest) break;
    profileCache.delete(oldest);
  }
}

export function loadChatUserProfile(userId: string) {
  const key = userId.trim().toLowerCase();
  const pending = pendingProfiles.get(key);
  if (pending) return pending;
  const request = invoke<ChatUserProfile>("get_chat_user_profile", { userId })
    .then((profile) => {
      cacheChatUserProfile(userId, profile);
      return profile;
    })
    .finally(() => pendingProfiles.delete(key));
  pendingProfiles.set(key, request);
  return request;
}
