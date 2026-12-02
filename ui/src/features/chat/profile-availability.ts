import { dayjs, getAccountTimeZone, normalizeTimeZone } from "../../lib/date-time";
import type { CalendarSchedule } from "../calendar/calendar";

export const profileTimeZone = normalizeTimeZone;

export function profileTimeZoneOffsetMinutes(timeZone: string, now: number, localZone = getAccountTimeZone()): number | null {
  const instant = dayjs.utc(now);
  if (!instant.isValid()) return null;
  return instant.tz(timeZone).utcOffset() - instant.tz(localZone).utcOffset();
}

export function profileCalendarBusyUntil(schedule: CalendarSchedule, now: number): number | null {
  const busyPeriods = schedule.conflicts
    .filter(({ status }) => status === "busy" || status === "oof")
    .map(({ startsAt, endsAt }) => ({ start: dayjs.utc(startsAt).valueOf(), end: dayjs.utc(endsAt).valueOf() }))
    .filter(({ start, end }) => Number.isFinite(start) && end > Math.max(now, start))
    .sort((left, right) => left.start - right.start);

  let busyUntil = now;
  for (const { start, end } of busyPeriods) {
    if (start > busyUntil) break;
    busyUntil = Math.max(busyUntil, end);
  }
  return busyUntil > now ? busyUntil : null;
}
