import { createContext, useContext, useEffect, useLayoutEffect, useState, type ReactNode } from "react";
import { useAppStore, type ThemePreference } from "../stores/app.store";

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
  const [hydrated, setHydrated] = useState(() => useAppStore.persist.hasHydrated());

  useEffect(() => {
    const unsubscribe = useAppStore.persist.onFinishHydration(() => setHydrated(true));
    if (useAppStore.persist.hasHydrated()) {
      setHydrated(true);
    } else {
      void useAppStore.persist.rehydrate().catch(() => setHydrated(true));
    }
    return unsubscribe;
  }, []);

  useLayoutEffect(() => {
    if (!hydrated) return;
    const root = document.documentElement;
    root.dataset.theme = theme;
    root.style.colorScheme = theme;
  }, [hydrated, theme]);

  // Avoid briefly painting the fallback dark palette when a saved light preference is being restored.
  if (!hydrated) return null;

  return (
    <ThemeContext.Provider value={{ theme, setTheme, availableThemes: AVAILABLE_THEMES }}>
      {children}
    </ThemeContext.Provider>
  );
}

export function useTheme() {
  const value = useContext(ThemeContext);
  if (!value) throw new Error("useTheme deve ser usado dentro de ThemeProvider.");
  return value;
}
