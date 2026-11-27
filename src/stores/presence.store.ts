import { create } from "zustand";

export type TeamsPresence = {
  availability: string;
  activity: string | null;
  outOfOffice?: boolean;
  observedAt: number;
};

type PresenceState = {
  byUserId: Record<string, TeamsPresence>;
  applyUpdates: (updates: { userId: string; availability: string; activity: string | null; outOfOffice?: boolean; observedAt?: number }[]) => void;
  restoreIfUnchanged: (userId: string, expectedObservedAt: number, previous: TeamsPresence | undefined) => void;
  clear: () => void;
};

const normalizeUserId = (userId: unknown) => typeof userId === "string"
  ? userId.trim().replace(/^8:orgid:/i, "").toLowerCase()
  : "";

export const usePresenceStore = create<PresenceState>((set) => ({
  byUserId: {},
  applyUpdates: (updates) => set((state) => {
    const byUserId = { ...state.byUserId };
    for (const update of updates) {
      const key = normalizeUserId(update.userId);
      if (key && typeof update.availability === "string") {
        const observedAt = update.observedAt ?? Date.now();
        if ((byUserId[key]?.observedAt ?? -1) > observedAt) continue;
        byUserId[key] = {
          availability: update.availability,
          activity: update.activity,
          outOfOffice: update.outOfOffice ?? state.byUserId[key]?.outOfOffice,
          observedAt,
        };
      }
    }
    return { byUserId };
  }),
  restoreIfUnchanged: (userId, expectedObservedAt, previous) => set((state) => {
    const key = normalizeUserId(userId);
    if (!key || state.byUserId[key]?.observedAt !== expectedObservedAt) return state;
    const byUserId = { ...state.byUserId };
    if (previous) byUserId[key] = previous;
    else delete byUserId[key];
    return { byUserId };
  }),
  clear: () => set({ byUserId: {} }),
}));

export function presenceKey(userId: string) {
  return normalizeUserId(userId);
}
