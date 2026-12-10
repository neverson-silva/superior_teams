import { create } from "zustand";
import { persist } from "zustand/middleware";
import { createTauriJSONStorage } from "../lib/tauri-storage";

export type ThemePreference = "dark" | "light";
export type CalendarViewPreference = "week" | "month" | "day";

type AppState = {
  themePreference: ThemePreference;
  showChatPreviews: boolean;
  calendarView: CalendarViewPreference;
  setThemePreference: (themePreference: ThemePreference) => void;
  setShowChatPreviews: (showChatPreviews: boolean) => void;
  setCalendarView: (calendarView: CalendarViewPreference) => void;
};

/** Dark is the first-run default; both palettes implement the full semantic theme contract. */
export const useAppStore = create<AppState>()(
  persist(
    (set) => ({
      themePreference: "dark",
      showChatPreviews: true,
      calendarView: "week",
      setThemePreference: (themePreference) => set({ themePreference }),
      setShowChatPreviews: (showChatPreviews) => set({ showChatPreviews }),
      setCalendarView: (calendarView) => set({ calendarView }),
    }),
    {
      name: "superior-teams.app-settings",
      version: 7,
      migrate: (persistedState) => {
        const persisted = (persistedState ?? {}) as Partial<AppState>;
        const calendarView: CalendarViewPreference = persisted.calendarView === "month" || persisted.calendarView === "day"
          ? persisted.calendarView
          : "week";
        return {
          // A browsed date belongs to the current calendar session.
          themePreference: persisted.themePreference === "light" ? "light" : "dark",
          showChatPreviews: persisted.showChatPreviews !== false,
          calendarView,
        };
      },
      storage: createTauriJSONStorage(),
      partialize: (state) => ({ themePreference: state.themePreference, showChatPreviews: state.showChatPreviews, calendarView: state.calendarView }),
    },
  ),
);
