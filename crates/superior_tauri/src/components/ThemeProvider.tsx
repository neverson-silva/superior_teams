import { createContext, useContext, useEffect, useLayoutEffect, useState, type ReactNode } from "react";
import { useAppStore, type ThemePreference } from "../stores/app.store";
import { rememberStartupTheme } from "../features/auth/startup-bootstrap";
import { watchTauriStorageKey } from "../lib/tauri-storage";

type ThemeContextValue = {
  theme: ThemePreference;
  setTheme: (theme: ThemePreference) => void;
  availableThemes: readonly ThemePreference[];
};

const ThemeContext = createContext<ThemeContextValue | null>(null);
const AVAILABLE_THEMES: readonly ThemePreference[] = ["dark", "light"];

/** Loads the persisted theme before mounting the interface, keeping Zustand as its single source of truth. */
export function ThemeProvider({ children }: { children: ReactNode }) {
  const theme = useAppStore((state) => state.themePreference);
  const setTheme = useAppStore((state) => state.setThemePreference);
  const [firstPaintTheme] = useState<ThemePreference>(() => document.documentElement.dataset.theme === "light" ? "light" : "dark");
  const [hydrated, setHydrated] = useState(() => useAppStore.persist.hasHydrated());
  const resolvedTheme = hydrated ? theme : firstPaintTheme;

  useEffect(() => {
    let active = true;
    let stopWatching: (() => void) | undefined;
    const unsubscribe = useAppStore.persist.onFinishHydration(() => setHydrated(true));
    if (useAppStore.persist.hasHydrated()) {
      setHydrated(true);
    } else {
      void useAppStore.persist.rehydrate().catch(() => setHydrated(true));
    }
    void watchTauriStorageKey(useAppStore.persist.getOptions().name ?? "superior-teams.app-settings", () => {
      if (active) void useAppStore.persist.rehydrate().catch(() => {});
    }).then((dispose) => {
      if (active) stopWatching = dispose;
      else dispose();
    }).catch(() => {});
    return () => {
      active = false;
      unsubscribe();
      stopWatching?.();
    };
  }, []);

  useLayoutEffect(() => {
    if (!hydrated) return;
    const root = document.documentElement;
    root.dataset.theme = theme;
    root.style.colorScheme = theme;
    rememberStartupTheme(theme);
  }, [hydrated, theme]);

  return (
    <ThemeContext.Provider value={{ theme: resolvedTheme, setTheme, availableThemes: AVAILABLE_THEMES }}>
      {children}
    </ThemeContext.Provider>
  );
}

export function useTheme() {
  const value = useContext(ThemeContext);
  if (!value) throw new Error("useTheme deve ser usado dentro de ThemeProvider.");
  return value;
}
