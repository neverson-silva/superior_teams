import type { useLocale } from "../../i18n/LocaleProvider";

type MessageTimestampLocale = Pick<ReturnType<typeof useLocale>, "formatDate" | "formatTime" | "t">;

const TIME_STYLE = { hour: "2-digit", minute: "2-digit" } as const;
const DATE_STYLE = { day: "2-digit", month: "2-digit" } as const;

export function localStartOfDay(date: Date) {
  return new Date(date.getTime()).setHours(0, 0, 0, 0);
}

function localCalendarDay(date: Date) {
  return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / 86_400_000;
}

export function formatMessageTimestamp(date: Date, now: Date, { formatDate, formatTime, t }: MessageTimestampLocale) {
  if (!Number.isFinite(date.getTime())) return "";
  const daysAgo = localCalendarDay(now) - localCalendarDay(date);
  const time = formatTime(date, TIME_STYLE);
  if (daysAgo === 0) return time;
  if (daysAgo === 1) return t("chat-screen.timestampWithDay", { day: t("chat-screen.yesterday"), time });
  if (daysAgo > 1 && daysAgo < 7) {
    return t("chat-screen.timestampWithDay", { day: formatDate(date, { weekday: "long" }), time });
  }
  const day = formatDate(date, {
    ...DATE_STYLE,
    ...(date.getFullYear() !== now.getFullYear() ? { year: "numeric" } : {}),
  });
  return t("chat-screen.timestampWithDay", { day, time });
}

export function messageTimestampProps(date: Date, locale: MessageTimestampLocale) {
  if (!Number.isFinite(date.getTime())) return {};
  return {
    dateTime: date.toISOString(),
    title: locale.formatDate(date, { dateStyle: "full", timeStyle: "short" }),
  };
}
