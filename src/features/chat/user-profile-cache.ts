import { invoke } from "@tauri-apps/api/core";
import { useAuthStore } from "../../stores/auth.store";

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

function profileCacheKey(userId: string) {
  const { status, profileCacheSafe, currentUserProfile } = useAuthStore.getState();
  const owner = currentUserProfile?.id?.trim().toLowerCase();
  return status === "authenticated" && profileCacheSafe && owner ? `${owner}:${userId.trim().toLowerCase()}` : null;
}

export function readCachedChatUserProfile(userId: string) {
  const key = profileCacheKey(userId);
  if (!key) return null;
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

function cacheChatUserProfile(key: string, profile: ChatUserProfile) {
  profileCache.delete(key);
  profileCache.set(key, { profile, expiresAt: Date.now() + PROFILE_CACHE_TTL_MS });
  while (profileCache.size > PROFILE_CACHE_MAX_ENTRIES) {
    const oldest = profileCache.keys().next().value;
    if (!oldest) break;
    profileCache.delete(oldest);
  }
}

export function loadChatUserProfile(userId: string) {
  const key = profileCacheKey(userId);
  if (!key) return invoke<ChatUserProfile>("get_chat_user_profile", { userId });
  const pending = pendingProfiles.get(key);
  if (pending) return pending;
  const request = invoke<ChatUserProfile>("get_chat_user_profile", { userId })
    .then((profile) => {
      if (profileCacheKey(userId) === key) cacheChatUserProfile(key, profile);
      return profile;
    })
    .finally(() => pendingProfiles.delete(key));
  pendingProfiles.set(key, request);
  return request;
}
