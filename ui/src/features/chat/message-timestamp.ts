import type { useLocale } from "../../i18n/LocaleProvider";
import type { ConfigType } from "dayjs";
import { accountDate, accountDayBoundary, dayjs } from "../../lib/date-time.ts";

type MessageTimestampLocale = Pick<ReturnType<typeof useLocale>, "formatDate" | "formatTime" | "t"> &
  Partial<Pick<ReturnType<typeof useLocale>, "timeZone">>;

const TIME_STYLE = { hour: "2-digit", minute: "2-digit" } as const;
const DATE_STYLE = { day: "2-digit", month: "2-digit" } as const;

export function localStartOfDay(value: ConfigType, timeZone?: string) {
  return accountDayBoundary(accountDate(value, timeZone).format("YYYY-MM-DD"), false, timeZone).valueOf();
}

export function formatMessageTimestamp(value: ConfigType, now: ConfigType, { formatDate, formatTime, t, timeZone }: MessageTimestampLocale) {
  const date = accountDate(value, timeZone);
  if (!date.isValid()) return "";
  const today = accountDate(now, timeZone);
  const daysAgo = dayjs.utc(today.format("YYYY-MM-DD")).diff(dayjs.utc(date.format("YYYY-MM-DD")), "day");
  const time = formatTime(date.valueOf(), TIME_STYLE);
  if (daysAgo === 0) return time;
  if (daysAgo === 1) return t("chat-screen.timestampWithDay", { day: t("chat-screen.yesterday"), time });
  if (daysAgo > 1 && daysAgo < 7) {
    return t("chat-screen.timestampWithDay", { day: formatDate(date.valueOf(), { weekday: "long" }), time });
  }
  const day = formatDate(date.valueOf(), {
    ...DATE_STYLE,
    ...(date.year() !== today.year() ? { year: "numeric" } : {}),
  });
  return t("chat-screen.timestampWithDay", { day, time });
}

export function messageTimestampProps(value: ConfigType, locale: MessageTimestampLocale) {
  const date = dayjs.utc(value);
  if (!date.isValid()) return {};
  return {
    dateTime: date.toISOString(),
    title: locale.formatDate(date.valueOf(), { dateStyle: "full", timeStyle: "short" }),
  };
}
