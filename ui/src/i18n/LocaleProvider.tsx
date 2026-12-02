import { createContext, useContext, useEffect, useLayoutEffect, useMemo, type ReactNode } from "react";
import { IntlProvider, useIntl } from "react-intl";
import type { ConfigType } from "dayjs";
import { dateForFormatting, getAccountTimeZone } from "../lib/date-time";
import { useAccountTimeZone, useSyncAccountTimeZone } from "../stores/time-zone.store";
import { messages, type MessageId } from "./messages";
import { localeTag, useLocaleStore, type AppLocale } from "./locale";

const LocaleContext = createContext<AppLocale>("pt-BR");

export function LocaleProvider({ children }: { children: ReactNode }) {
  const locale = useLocaleStore((state) => state.locale);
  const timeZone = useAccountTimeZone();
  useSyncAccountTimeZone();

  useLayoutEffect(() => {
    document.documentElement.lang = locale;
    document.documentElement.dir = "ltr";
  }, [locale]);

  useEffect(() => {
    const refresh = () => useLocaleStore.getState().refreshSystemLocale();
    const onStorage = (event: StorageEvent) => {
      if (event.key === "superior-teams.locale-preference.v1") useLocaleStore.getState().syncPreference(event.newValue);
    };
    const channel = typeof BroadcastChannel === "undefined" ? null : new BroadcastChannel("superior-teams.locale.v1");
    if (channel) channel.onmessage = (event: MessageEvent<unknown>) => {
      if (event.data && typeof event.data === "object" && "preference" in event.data) {
        const preference = (event.data as { preference?: unknown }).preference;
        useLocaleStore.getState().syncPreference(typeof preference === "string" ? preference : null);
      }
    };
    window.addEventListener("languagechange", refresh);
    window.addEventListener("storage", onStorage);
    return () => {
      window.removeEventListener("languagechange", refresh);
      window.removeEventListener("storage", onStorage);
      channel?.close();
    };
  }, []);

  return <LocaleContext.Provider value={locale}>
    <IntlProvider locale={localeTag(locale)} defaultLocale="pt-BR" messages={messages[locale]} timeZone={timeZone}>
      {children}
    </IntlProvider>
  </LocaleContext.Provider>;
}

/** The sole React API for UI copy and locale-aware formatting. */
export function useLocale() {
  const locale = useContext(LocaleContext);
  const intl = useIntl();
  const timeZone = intl.timeZone ?? getAccountTimeZone();
  const preference = useLocaleStore((state) => state.preference);
  const setLocale = useLocaleStore((state) => state.setLocale);
  const useSystemLocale = useLocaleStore((state) => state.useSystemLocale);
  const t = (id: MessageId, values?: Record<string, string | number | Date | boolean | null | undefined>) =>
    intl.formatMessage({ id }, values);
  return useMemo(() => {
    return {
    locale,
    timeZone,
    preference,
    setLocale,
    useSystemLocale,
    t,
    formatDate: (value: ConfigType, options?: Intl.DateTimeFormatOptions) => {
      const zone = options?.timeZone ?? timeZone;
      const date = dateForFormatting(value, zone);
      return date.isValid() ? intl.formatDate(date.valueOf(), { ...options, timeZone: zone }) : "";
    },
    formatTime: (value: ConfigType, options?: Intl.DateTimeFormatOptions) => {
      const zone = options?.timeZone ?? timeZone;
      const date = dateForFormatting(value, zone);
      return date.isValid() ? intl.formatTime(date.valueOf(), { ...options, timeZone: zone }) : "";
    },
    formatNumber: (value: number, options?: Intl.NumberFormatOptions) => intl.formatNumber(value, options),
    formatRelativeTime: (value: number, unit: Intl.RelativeTimeFormatUnit, options?: Intl.RelativeTimeFormatOptions) => intl.formatRelativeTime(value, unit, options),
  };
  }, [intl, locale, timeZone, preference, setLocale, useSystemLocale]);
}

/** Kept for non-React startup and native error boundaries. React components should use useLocale(). */
export function useAppLocale() {
  return useContext(LocaleContext);
}

export { localeTag };
