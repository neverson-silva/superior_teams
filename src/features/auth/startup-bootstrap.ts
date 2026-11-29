import { resolveStartupLocale, startupCopy } from "./startup-copy";

const STARTUP_THEME_KEY = "superior-teams.startup-theme";

/** Runs before React so both the splash and auth window paint with the last known theme and language. */
export function bootstrapStartupDocument() {
  const root = document.documentElement;
  let theme: "dark" | "light" = "dark";
  try {
    const cachedTheme = window.localStorage.getItem(STARTUP_THEME_KEY);
    if (cachedTheme === "dark" || cachedTheme === "light") theme = cachedTheme;
  } catch {
    // Storage is only a first-paint hint; the persisted app store remains authoritative.
  }
  const locale = resolveStartupLocale();
  root.dataset.theme = theme;
  root.style.colorScheme = theme;
  root.lang = locale;
  if (window.location.pathname.endsWith("/auth.html")) {
    document.title = startupCopy(locale).authWindowTitle;
  }
  return { theme, locale } as const;
}

export function rememberStartupTheme(theme: "dark" | "light") {
  try {
    window.localStorage.setItem(STARTUP_THEME_KEY, theme);
  } catch {
    // A missed first-paint hint must not block theme persistence or app startup.
  }
}
