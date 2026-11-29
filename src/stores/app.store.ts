import { create } from "zustand";
import { persist } from "zustand/middleware";
import { createTauriJSONStorage } from "../lib/tauri-storage";

export type ThemePreference = "dark" | "light";
export type CalendarViewPreference = "week" | "month" | "day";

type AppState = {
  themePreference: ThemePreference;
  showChatPreviews: boolean;
  calendarView: CalendarViewPreference;
  calendarAnchorDate: string;
  setThemePreference: (themePreference: ThemePreference) => void;
  setShowChatPreviews: (showChatPreviews: boolean) => void;
  setCalendarView: (calendarView: CalendarViewPreference) => void;
  setCalendarAnchorDate: (calendarAnchorDate: string) => void;
};

function localTodayKey() {
  const today = new Date();
  return `${today.getFullYear()}-${String(today.getMonth() + 1).padStart(2, "0")}-${String(today.getDate()).padStart(2, "0")}`;
}

/** Dark is the first-run default; both palettes implement the full semantic theme contract. */
export const useAppStore = create<AppState>()(
  persist(
    (set) => ({
      themePreference: "dark",
      showChatPreviews: true,
      calendarView: "week",
      calendarAnchorDate: localTodayKey(),
      setThemePreference: (themePreference) => set({ themePreference }),
      setShowChatPreviews: (showChatPreviews) => set({ showChatPreviews }),
      setCalendarView: (calendarView) => set({ calendarView }),
      setCalendarAnchorDate: (calendarAnchorDate) => set({ calendarAnchorDate }),
    }),
    {
      name: "superior-teams.app-settings",
      version: 6,
      migrate: (persistedState) => {
        const persisted = persistedState as Partial<AppState>;
        const calendarView: CalendarViewPreference = persisted.calendarView === "month" || persisted.calendarView === "day"
          ? persisted.calendarView
          : "week";
        const anchor = typeof persisted.calendarAnchorDate === "string" && /^\d{4}-\d{2}-\d{2}$/.test(persisted.calendarAnchorDate)
          ? persisted.calendarAnchorDate
          : localTodayKey();
        return {
          ...persisted,
          // Keep valid preferences across migrations; dark/week remain first-run defaults.
          themePreference: persisted.themePreference === "light" ? "light" : "dark",
          showChatPreviews: persisted.showChatPreviews !== false,
          calendarView,
          calendarAnchorDate: anchor,
        };
      },
      storage: createTauriJSONStorage(),
      partialize: (state) => ({ themePreference: state.themePreference, showChatPreviews: state.showChatPreviews, calendarView: state.calendarView, calendarAnchorDate: state.calendarAnchorDate }),
    },
  ),
);
