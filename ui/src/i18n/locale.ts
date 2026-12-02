import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";

export const SUPPORTED_LOCALES = ["pt-BR", "es", "en-US", "fr"] as const;
export type AppLocale = (typeof SUPPORTED_LOCALES)[number];
export type LocalePreference = { mode: "system" } | { mode: "manual"; locale: AppLocale };

const STORAGE_KEY = "superior-teams.locale-preference.v1";
const FALLBACK_LOCALE: AppLocale = "pt-BR";
const NATIVE_LOCALE_STARTUP_BUDGET_MS = 500;

type NativeLocalePreference = { mode: "system" | "manual"; locale: string; initialized: boolean };

function persistNativePreference(preference: LocalePreference) {
  const locale = preference.mode === "manual" ? preference.locale : currentSystemLocale();
  void invoke("set_application_locale", { mode: preference.mode, locale }).catch(() => {
    // Browser preview and older app versions keep using the local preference.
  });
}

function applyNativePreference(native: NativeLocalePreference, cached: LocalePreference) {
  let preference = cached;
  if (native.initialized) {
    const nativeLocale = localeFromTag(native.locale) ?? currentSystemLocale();
    preference = native.mode === "manual" ? { mode: "manual", locale: nativeLocale } : { mode: "system" };
  }
  const locale = preference.mode === "manual" ? preference.locale : currentSystemLocale();
  try { localStorage.setItem(STORAGE_KEY, JSON.stringify(preference)); } catch { /* Native state remains authoritative. */ }
  useLocaleStore.setState({ preference, locale });
  void invoke("set_application_locale", { mode: preference.mode, locale }).catch(() => {});
}

/** Uses synchronous browser state first, then hydrates native persistence within a bounded startup budget. */
export async function hydrateLocalePreference(): Promise<void> {
  const cached = readPreference();
  useLocaleStore.setState({
    preference: cached,
    locale: cached.mode === "manual" ? cached.locale : currentSystemLocale(),
  });
  try {
    const nativePreference = invoke<NativeLocalePreference>("get_application_locale");
    const native = await Promise.race([
      nativePreference,
      new Promise<null>((resolve) => window.setTimeout(() => resolve(null), NATIVE_LOCALE_STARTUP_BUDGET_MS)),
    ]);
    if (native && JSON.stringify(readPreference()) === JSON.stringify(cached)) applyNativePreference(native, cached);
    else void nativePreference.then((value) => {
      if (JSON.stringify(readPreference()) === JSON.stringify(cached)) applyNativePreference(value, cached);
    }).catch(() => {});
  } catch {
    // Keep startup available when running outside Tauri or before native locale support is present.
  }
}

function broadcastPreference(preference: LocalePreference) {
  try {
    const channel = new BroadcastChannel("superior-teams.locale.v1");
    channel.postMessage({ preference: JSON.stringify(preference) });
    channel.close();
  } catch {
    // Storage events remain the cross-window fallback.
  }
}

function localeFromTag(tag?: string | null): AppLocale | undefined {
  if (!tag) return undefined;
  try {
    const canonical = Intl.getCanonicalLocales(tag)[0];
    if (!canonical) return undefined;
    const lower = canonical.toLowerCase();
    if (lower === "es" || lower.startsWith("es-")) return "es";
    if (lower === "fr" || lower.startsWith("fr-")) return "fr";
    if (lower === "en" || lower.startsWith("en-")) return "en-US";
    if (lower === "pt" || lower.startsWith("pt-")) return "pt-BR";
  } catch {
    return undefined;
  }
  return undefined;
}

export function resolveSystemLocale(languages?: readonly string[] | null): AppLocale {
  for (const tag of languages ?? []) {
    const locale = localeFromTag(tag);
    if (locale) return locale;
  }
  return FALLBACK_LOCALE;
}

function readPreference(): LocalePreference {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const value: unknown = JSON.parse(raw);
      if (value && typeof value === "object" && "mode" in value) {
        const candidate = value as { mode?: unknown; locale?: unknown };
        if (candidate.mode === "system") return { mode: "system" };
        if (candidate.mode === "manual" && typeof candidate.locale === "string") {
          const locale = localeFromTag(candidate.locale);
          if (locale) return { mode: "manual", locale };
        }
      }
    }
  } catch {
    // A corrupt or unavailable preference falls back to the operating-system locale.
  }
  return { mode: "system" };
}

export function parseLocalePreference(raw: string | null): LocalePreference {
  if (!raw) return { mode: "system" };
  try {
    const value: unknown = JSON.parse(raw);
    if (value && typeof value === "object" && "mode" in value) {
      const candidate = value as { mode?: unknown; locale?: unknown };
      if (candidate.mode === "system") return { mode: "system" };
      if (candidate.mode === "manual" && typeof candidate.locale === "string") {
        const locale = localeFromTag(candidate.locale);
        if (locale) return { mode: "manual", locale };
      }
    }
  } catch {
    // Invalid persisted values safely fall back to the system locale.
  }
  return { mode: "system" };
}

function currentSystemLocale(): AppLocale {
  return resolveSystemLocale(typeof navigator === "undefined" ? undefined : navigator.languages);
}

type LocaleState = {
  preference: LocalePreference;
  locale: AppLocale;
  setLocale: (locale: AppLocale) => void;
  useSystemLocale: () => void;
  refreshSystemLocale: () => void;
  syncPreference: (raw: string | null) => void;
};

const initialPreference = readPreference();

export const useLocaleStore = create<LocaleState>((set, get) => ({
  preference: initialPreference,
  locale: initialPreference.mode === "manual" ? initialPreference.locale : currentSystemLocale(),
  setLocale: (locale) => {
    const preference: LocalePreference = { mode: "manual", locale };
    try { localStorage.setItem(STORAGE_KEY, JSON.stringify(preference)); } catch { /* Keep in-memory locale usable. */ }
    broadcastPreference(preference);
    set({ preference, locale });
    persistNativePreference(preference);
  },
  useSystemLocale: () => {
    const preference: LocalePreference = { mode: "system" };
    try { localStorage.setItem(STORAGE_KEY, JSON.stringify(preference)); } catch { /* Keep in-memory locale usable. */ }
    broadcastPreference(preference);
    set({ preference, locale: currentSystemLocale() });
    persistNativePreference(preference);
  },
  refreshSystemLocale: () => {
    if (get().preference.mode === "system") set({ locale: currentSystemLocale() });
  },
  syncPreference: (raw) => {
    const preference = parseLocalePreference(raw);
    set({ preference, locale: preference.mode === "manual" ? preference.locale : currentSystemLocale() });
  },
}));

export function getStartupLocale(): AppLocale {
  const preference = readPreference();
  return preference.mode === "manual" ? preference.locale : currentSystemLocale();
}

export const LOCALE_LABELS: Record<AppLocale, string> = {
  "pt-BR": "Português (Brasil)",
  es: "Español",
  "en-US": "English (United States)",
  fr: "Français",
};

export function localeTag(locale: AppLocale): string {
  return SUPPORTED_LOCALES.includes(locale) ? locale : FALLBACK_LOCALE;
}

/** Returns the locale's first weekday as a JavaScript day index (Sunday = 0). */
export function firstDayOfWeek(locale: AppLocale): number {
  // Keep this aligned with the four supported locale conventions without relying
  // on Intl.Locale.weekInfo, which is missing from older WebKit/ES2020 typings.
  return locale === "pt-BR" || locale === "en-US" ? 0 : 1;
}
