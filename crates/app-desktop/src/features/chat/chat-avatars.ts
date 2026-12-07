import { invoke } from "@tauri-apps/api/core";
export { loadProfilePhoto as loadChatPhoto } from "../../lib/profile-photos";

export type AvatarMember = { userId: string; displayName: string | null };

const rosters = new Map<string, { request: Promise<AvatarMember[]>; expires: number }>();
const CHAT_AVATAR_CACHE_BUDGET = 4 * 1024 * 1024;
const CHAT_AVATAR_CACHE_ENTRIES = 96;
const chatPhotos = new Map<string, { request: Promise<string | null>; expires: number; bytes: number }>();
let chatPhotoBytes = 0;
let displayUserIdRequest: Promise<string> | null = null;

export function loadCustomChatAvatarPhoto(chatId: string) {
  const id = chatId.toLowerCase();
  const cached = chatPhotos.get(id);
  if (cached && cached.expires > Date.now()) return cached.request;
  if (cached) chatPhotoBytes -= cached.bytes;
  chatPhotos.delete(id);
  const request = invoke<string | null>("get_chat_custom_avatar_photo", { chatId }).then(async (source) => {
    if (!source) return null;
    const thumbnail = await downsampleChatAvatar(source).catch(() => source.length <= 700_000 ? source : null);
    if (!thumbnail) return null;
    if (thumbnail.length <= 700_000) {
      await invoke<void>("cache_chat_custom_avatar_thumbnail", { chatId, dataUrl: thumbnail }).catch(() => {});
    }
    return thumbnail;
  });
  const entry = { request, expires: Number.POSITIVE_INFINITY, bytes: 0 };
  chatPhotos.set(id, entry);
  void request.then((photo) => {
    if (chatPhotos.get(id) !== entry) return;
    entry.expires = Date.now() + (photo ? 30 * 60_000 : 30_000);
    entry.bytes = photo?.length ?? 0;
    chatPhotoBytes += entry.bytes;
    while (chatPhotos.size > CHAT_AVATAR_CACHE_ENTRIES || chatPhotoBytes > CHAT_AVATAR_CACHE_BUDGET) {
      const oldestId = chatPhotos.keys().next().value;
      if (!oldestId) break;
      chatPhotoBytes -= chatPhotos.get(oldestId)?.bytes ?? 0;
      chatPhotos.delete(oldestId);
    }
  }, () => {
    // Do not retain a rejected request as an infinite-lived in-flight entry.
    if (chatPhotos.get(id) === entry) chatPhotos.delete(id);
  });
  return request;
}

async function downsampleChatAvatar(source: string): Promise<string> {
  const image = new Image();
  image.decoding = "async";
  image.src = source;
  await image.decode();
  const side = Math.min(image.naturalWidth, image.naturalHeight);
  if (!side) throw new Error("empty avatar image");
  const canvas = document.createElement("canvas");
  canvas.width = 128;
  canvas.height = 128;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("avatar canvas unavailable");
  context.drawImage(image, (image.naturalWidth - side) / 2, (image.naturalHeight - side) / 2, side, side, 0, 0, 128, 128);
  const thumbnail = canvas.toDataURL("image/webp", 0.82);
  if (!thumbnail.startsWith("data:image/webp;base64,")) {
    return canvas.toDataURL("image/jpeg", 0.82);
  }
  return thumbnail;
}

export function loadDisplayUserId() {
  if (!displayUserIdRequest) {
    displayUserIdRequest = invoke<string>("get_chat_display_user_id")
      .then((userId) => userId.trim())
      .catch(() => "")
      .finally(() => { displayUserIdRequest = null; });
  }
  return displayUserIdRequest;
}
const rosterWorkers = Array.from({ length: 3 }, () => Promise.resolve<unknown>(undefined));
let nextWorker = 0;

export function loadGroupAvatarMembers(chatId: string) {
  const cached = rosters.get(chatId);
  if (cached && cached.expires > Date.now()) return cached.request;
  rosters.delete(chatId);
  const worker = nextWorker;
  nextWorker = (nextWorker + 1) % rosterWorkers.length;
  const request = rosterWorkers[worker]
    .then(() => invoke<AvatarMember[]>("get_chat_avatar_members", { chatId }))
    .catch((): AvatarMember[] => []);
  rosterWorkers[worker] = request;
  const entry = { request, expires: Number.POSITIVE_INFINITY };
  rosters.set(chatId, entry);
  void request.then((members) => {
    entry.expires = Date.now() + (members.length ? 5 * 60_000 : 60_000);
    while (rosters.size > 96) {
      const oldestId = rosters.keys().next().value;
      if (!oldestId) break;
      rosters.delete(oldestId);
    }
  });
  return request;
}
