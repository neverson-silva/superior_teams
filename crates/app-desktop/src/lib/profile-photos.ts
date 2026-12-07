import { invoke } from "@tauri-apps/api/core";

const uuid = /^[a-f\d]{8}-(?:[a-f\d]{4}-){3}[a-f\d]{12}$/i;
const batchSize = 16;
const photoBudget = 4 * 1024 * 1024;
const photos = new Map<string, { src: string | null; expires: number }>();
const pending = new Map<string, Promise<string | null>>();
const currentUserPending = new Map<string, Promise<string | null>>();
const waiting = new Map<string, (src: string | null) => void>();
const updates = new Map<string, Set<(src: string | null) => void>>();
let photoBytes = 0;
let processing = false;

export function readCachedProfilePhoto(userId: string) {
  const entry = photos.get(userId.trim().toLowerCase());
  if (!entry || entry.expires <= Date.now()) return undefined;
  return entry.src;
}

export function isCacheableCurrentUserPhoto(src: string | null) {
  return Boolean(src);
}

function cachePhoto(id: string, src: string | null, maxAge: number) {
  photoBytes -= photos.get(id)?.src?.length ?? 0;
  photos.delete(id);
  photos.set(id, { src, expires: Date.now() + maxAge });
  photoBytes += src?.length ?? 0;
  while (photoBytes > photoBudget || photos.size > 256) {
    const oldestId = photos.keys().next().value;
    if (!oldestId) break;
    photoBytes -= photos.get(oldestId)?.src?.length ?? 0;
    photos.delete(oldestId);
  }
}

async function flushPhotos() {
  try {
    while (waiting.size) {
      const batch = [...waiting.entries()].slice(0, batchSize);
      for (const [id] of batch) waiting.delete(id);
      const cached = await invoke<Record<string, string | null>>("get_cached_chat_avatar_photos", {
        userIds: batch.map(([id]) => id),
      }).catch((): Record<string, string | null> => ({}));
      for (const [id, resolve] of batch) {
        if (!(id in cached)) continue;
        const src = cached[id] ?? null;
        cachePhoto(id, src, src ? 30 * 60_000 : 5 * 60_000);
        resolve(src);
        pending.delete(id);
        updates.delete(id);
      }

      const missing = batch.filter(([id]) => !(id in cached));
      if (!missing.length) continue;
      const result = await invoke<Record<string, string | null>>("get_chat_avatar_photos", {
        userIds: missing.map(([id]) => id),
      }).catch((): Record<string, string | null> => ({}));
      for (const [id, resolve] of missing) {
        const hasRemoteResult = id in result;
        const src = result[id] ?? null;
        // An omitted ID means the batch request failed for that user; it is
        // not the same as a confirmed 404 and must not poison the photo cache.
        if (hasRemoteResult) {
          cachePhoto(id, src, src ? 30 * 60_000 : 5 * 60_000);
        }
        pending.delete(id);
        resolve(src);
        if (hasRemoteResult) {
          for (const update of updates.get(id) ?? []) update(src);
        }
        updates.delete(id);
      }
    }
  } finally {
    processing = false;
    if (waiting.size && !processing) {
      processing = true;
      window.setTimeout(() => void flushPhotos(), 0);
    }
  }
}

export async function hydrateCachedProfilePhotos(userIds: string[]) {
  const ids = [...new Set(userIds.map((id) => id.toLowerCase()).filter((id) => uuid.test(id)))];
  if (!ids.length) return;
  const cached = await invoke<Record<string, string | null>>("get_cached_chat_avatar_photos", { userIds: ids });
  for (const [id, src] of Object.entries(cached)) cachePhoto(id, src, src ? 30 * 60_000 : 5 * 60_000);
}

export function loadProfilePhoto(userId: string, onUpdate?: (src: string | null) => void) {
  const id = userId.toLowerCase();
  if (!uuid.test(id)) return Promise.resolve(null);
  if (onUpdate) {
    const listeners = updates.get(id) ?? new Set<(src: string | null) => void>();
    listeners.add(onUpdate);
    updates.set(id, listeners);
  }
  const cached = photos.get(id);
  if (cached && cached.expires > Date.now()) {
    photos.delete(id);
    photos.set(id, cached);
    return Promise.resolve(cached.src);
  }
  const active = pending.get(id);
  if (active) return active;
  const request = new Promise<string | null>((resolve) => waiting.set(id, resolve));
  pending.set(id, request);
  if (!processing) {
    processing = true;
    window.setTimeout(() => void flushPhotos(), 16);
  }
  return request;
}

export function loadCurrentUserPhoto(userId: string, onUpdate?: (src: string | null) => void) {
  const id = userId.toLowerCase();
  if (!uuid.test(id)) return Promise.resolve(null);
  if (onUpdate) {
    const listeners = updates.get(id) ?? new Set<(src: string | null) => void>();
    listeners.add(onUpdate);
    updates.set(id, listeners);
  }
  const cached = photos.get(id);
  if (cached?.src && cached.expires > Date.now()) {
    photos.delete(id);
    photos.set(id, cached);
    return Promise.resolve(cached.src);
  }
  const active = currentUserPending.get(id);
  if (active) return active;
  const request = (async () => {
    let cachedPhoto: string | null = null;
    try {
      const cached = await invoke<Record<string, string | null>>("get_cached_chat_avatar_photos", {
        userIds: [id],
      });
      cachedPhoto = cached[id] ?? null;
      if (cachedPhoto) {
        cachePhoto(id, cachedPhoto, 30 * 60_000);
        for (const update of updates.get(id) ?? []) update(cachedPhoto);
        currentUserPending.delete(id);
        updates.delete(id);
        return cachedPhoto;
      }
    } catch {
      // The authenticated request below remains the fallback if local cache
      // access is unavailable.
    }
    try {
      const src = await invoke<string | null>("current_user_photo");
      // A missing `/me/photo` response is not a confirmed missing profile
      // picture. Keep it out of the shared cache so ProfilePhoto can fall back
      // to the already-supported `/users/{id}/photo` lookup.
      if (isCacheableCurrentUserPhoto(src)) {
        cachePhoto(id, src, 30 * 60_000);
        for (const update of updates.get(id) ?? []) update(src);
      }
      currentUserPending.delete(id);
      updates.delete(id);
      return src ?? cachedPhoto;
    } catch (error) {
      currentUserPending.delete(id);
      updates.delete(id);
      if (cachedPhoto) return cachedPhoto;
      throw error;
    }
  })();
  currentUserPending.set(id, request);
  return request;
}
