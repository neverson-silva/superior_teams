import { dateTimeFormat } from "../../i18n/format";
import { windowsTimeZones } from "../../lib/windows-time-zones";
import type { CalendarSchedule } from "../calendar/calendar";

export function profileTimeZone(timeZone: string | null | undefined): string | undefined {
  const name = timeZone?.trim();
  if (!name) return undefined;

  const ianaName = windowsTimeZones.get(name) ?? name;
  try {
    return dateTimeFormat({ timeZone: ianaName }, "en-US").resolvedOptions().timeZone;
  } catch {
    return undefined;
  }
}

export function profileTimeZoneOffsetMinutes(timeZone: string, now: number): number | null {
  const instant = new Date(now);
  if (!Number.isFinite(instant.getTime())) return null;

  const formatter = dateTimeFormat({
    timeZone,
    calendar: "iso8601",
    numberingSystem: "latn",
    hourCycle: "h23",
    year: "numeric",
    month: "numeric",
    day: "numeric",
    hour: "numeric",
    minute: "numeric",
  }, "en-US");
  const parts = Object.fromEntries(formatter.formatToParts(now).map(({ type, value }) => [type, Number(value)]));
  const recipientWallClock = Date.UTC(parts.year, parts.month - 1, parts.day, parts.hour, parts.minute);
  const recipientOffset = recipientWallClock / 60_000 - Math.floor(now / 60_000);
  const difference = recipientOffset + instant.getTimezoneOffset();
  return Number.isFinite(difference) ? difference : null;
}

export function profileCalendarBusyUntil(schedule: CalendarSchedule, now: number): number | null {
  const busyPeriods = schedule.conflicts
    .filter(({ status }) => status === "busy" || status === "oof")
    .map(({ startsAt, endsAt }) => ({ start: Date.parse(startsAt), end: Date.parse(endsAt) }))
    .filter(({ start, end }) => Number.isFinite(start) && end > Math.max(now, start))
    .sort((left, right) => left.start - right.start);

  let busyUntil = now;
  for (const { start, end } of busyPeriods) {
    if (start > busyUntil) break;
    busyUntil = Math.max(busyUntil, end);
  }
  return busyUntil > now ? busyUntil : null;
}
