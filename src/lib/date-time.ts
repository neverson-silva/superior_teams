import dayjs, { type ConfigType } from "dayjs";
import customParseFormat from "dayjs/plugin/customParseFormat.js";
import timezone from "dayjs/plugin/timezone.js";
import utc from "dayjs/plugin/utc.js";
import { createStore } from "zustand/vanilla";
import { windowsTimeZones } from "./windows-time-zones.ts";

dayjs.extend(utc);
dayjs.extend(timezone);
dayjs.extend(customParseFormat);

export { dayjs };

const DAY_FORMAT = "YYYY-MM-DD";
const WALL_TIME_FORMAT = "YYYY-MM-DD[T]HH:mm:ss.SSS";
const wallTimePattern = /^(\d{4}-\d{2}-\d{2})(?:[T ](\d{2}:\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?)?$/;

export function normalizeTimeZone(value: string | null | undefined): string | undefined {
  const name = value?.trim();
  if (!name) return undefined;
  try {
    return new Intl.DateTimeFormat("en-US", { timeZone: windowsTimeZones.get(name) ?? name }).resolvedOptions().timeZone;
  } catch {
    return undefined;
  }
}

export const accountTimeZoneStore = createStore(() => ({ timeZone: dayjs.tz.guess() || "UTC" }));

export function getAccountTimeZone() {
  return accountTimeZoneStore.getState().timeZone;
}

export function setAccountTimeZone(timeZone?: string) {
  const next = timeZone ?? (dayjs.tz.guess() || "UTC");
  if (getAccountTimeZone() !== next) accountTimeZoneStore.setState({ timeZone: next });
}

/** Convert a service timestamp to the account's clock, treating offset-less timestamps as UTC. */
export function accountDate(value?: ConfigType, timeZone = getAccountTimeZone()) {
  const instant = dayjs.utc(value);
  if (!instant.isValid()) return instant;
  const zoned = instant.tz(timeZone);
  // A host DST gap can normalize the intermediate civil time in Day.js's conversion.
  if (zoned.valueOf() === instant.valueOf()) return zoned;
  const fixedOffset = instant.utcOffset(zoned.utcOffset());
  return fixedOffset.valueOf() === instant.valueOf() ? fixedOffset : instant;
}

/** Interpret a date or a datetime-local input in the requested zone. */
export function accountWallTime(value: string, timeZone = getAccountTimeZone()) {
  const match = wallTimePattern.exec(value);
  if (!match) return dayjs(NaN);
  const [, date, time = "00:00", seconds = "00", fraction = ""] = match;
  const wallTime = `${date}T${time}:${seconds}.${fraction.padEnd(3, "0").slice(0, 3)}`;
  const parsed = dayjs.utc(wallTime, WALL_TIME_FORMAT, true);
  return parsed.isValid() ? dayjs.tz(wallTime, WALL_TIME_FORMAT, timeZone) : parsed;
}

export function accountDayBoundary(key: string, next: boolean, timeZone = getAccountTimeZone()) {
  const day = dayjs.utc(key, DAY_FORMAT, true);
  if (!day.isValid()) return day;
  // Move the civil date before converting to an instant. A local day can be 23 or 25 hours.
  return accountWallTime((next ? day.add(1, "day") : day).format(DAY_FORMAT), timeZone);
}

export function dateForFormatting(value: ConfigType, timeZone: string) {
  if (value == null) return dayjs(NaN);
  return typeof value === "string" && /^\d{4}-\d{2}-\d{2}$/.test(value)
    ? accountWallTime(value, timeZone)
    : dayjs.utc(value);
}
