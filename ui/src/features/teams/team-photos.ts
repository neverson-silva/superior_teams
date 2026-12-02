import { invoke } from "@tauri-apps/api/core";

const uuid = /^[a-f\d]{8}-(?:[a-f\d]{4}-){3}[a-f\d]{12}$/i;
const batchSize = 16;
const photoBudget = 2 * 1024 * 1024;
const photos = new Map<string, { src: string | null; expires: number }>();
const pending = new Map<string, Promise<string | null>>();
const waiting = new Map<string, (src: string | null) => void>();
let photoBytes = 0;
let processing = false;

function cachePhoto(id: string, src: string | null, maxAge: number) {
  photoBytes -= photos.get(id)?.src?.length ?? 0;
  photos.delete(id);
  photos.set(id, { src, expires: Date.now() + maxAge });
  photoBytes += src?.length ?? 0;
  while (photoBytes > photoBudget || photos.size > 128) {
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
      batch.forEach(([id]) => waiting.delete(id));
      const result = await invoke<Record<string, string | null>>("get_team_avatar_photos", {
        teamIds: batch.map(([id]) => id),
      }).catch((): Record<string, string | null> => ({}));
      for (const [id, resolve] of batch) {
        const src = result[id] ?? null;
        cachePhoto(id, src, src ? 30 * 60_000 : 60_000);
        pending.delete(id);
        resolve(src);
      }
    }
  } finally {
    processing = false;
  }
}

export function loadTeamPhoto(teamId: string) {
  const id = teamId.toLowerCase();
  if (!uuid.test(id)) return Promise.resolve(null);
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
