import { LazyStore } from "@tauri-apps/plugin-store";

export type MeetingMediaPreferences = {
  cameraOn: boolean;
  microphoneOn: boolean;
};

const STORAGE_PREFIX = "meeting-media-preferences:v1:";
const preferencesStore = new LazyStore("meeting-preferences.json");
let pendingSave = Promise.resolve();
const DEFAULT_PREFERENCES: MeetingMediaPreferences = {
  cameraOn: false,
  microphoneOn: false,
};

function storageKey(accountId: string | undefined) {
  const accountKey = accountId?.trim().toLowerCase() || "default";
  return `${STORAGE_PREFIX}${encodeURIComponent(accountKey)}`;
}

function parsePreferences(value: unknown): MeetingMediaPreferences | null {
  if (!value || typeof value !== "object") return null;
  const preferences = value as Partial<MeetingMediaPreferences>;
  if (typeof preferences.cameraOn !== "boolean" || typeof preferences.microphoneOn !== "boolean") return null;
  return { cameraOn: preferences.cameraOn, microphoneOn: preferences.microphoneOn };
}

export function readMeetingMediaPreferencesSync(accountId?: string): MeetingMediaPreferences {
  try {
    const stored = window.localStorage.getItem(`superior-teams:meeting-media-preferences:v1:${encodeURIComponent(accountId?.trim().toLowerCase() || "default")}`);
    if (stored) {
      const parsed = parsePreferences(JSON.parse(stored));
      if (parsed) return parsed;
    }
  } catch {
    // The pre-join window can still open with first-run defaults.
  }
  return DEFAULT_PREFERENCES;
}

export async function readMeetingMediaPreferences(accountId?: string): Promise<MeetingMediaPreferences> {
  try {
    const stored = parsePreferences(await preferencesStore.get<unknown>(storageKey(accountId)));
    if (stored) return stored;
  } catch {
    // A localStorage fallback keeps the preview available if the native store is unavailable.
  }

  try {
    const legacy = window.localStorage.getItem(`superior-teams:meeting-media-preferences:v1:${encodeURIComponent(accountId?.trim().toLowerCase() || "default")}`);
    if (legacy) {
      const parsed = parsePreferences(JSON.parse(legacy));
      if (parsed) return parsed;
    }
  } catch {
    // Use the first-run defaults when neither persistent store can be read.
  }
  return DEFAULT_PREFERENCES;
}

export function saveMeetingMediaPreferences(accountId: string | undefined, preferences: MeetingMediaPreferences) {
  const key = storageKey(accountId);
  try {
    window.localStorage.setItem(
      `superior-teams:meeting-media-preferences:v1:${encodeURIComponent(accountId?.trim().toLowerCase() || "default")}`,
      JSON.stringify(preferences),
    );
  } catch {
    // The native store below is the durable source shared by all app windows.
  }
  pendingSave = pendingSave.catch(() => {}).then(async () => {
    await preferencesStore.set(key, preferences);
    await preferencesStore.save();
  });
  return pendingSave;
}
