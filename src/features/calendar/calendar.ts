import { invoke } from "@tauri-apps/api/core";
import type { Dayjs } from "dayjs";
import { useAuthStore } from "../../stores/auth.store";
import { useAppStore } from "../../stores/app.store";
import { firstDayOfWeek, useLocaleStore, type AppLocale } from "../../i18n/locale";
import { readAppError } from "../../lib/app-error";
import { accountDate, accountDayBoundary, dayjs, getAccountTimeZone } from "../../lib/date-time";

export type CalendarEvent = {
  id: string;
  title: string;
  startsAt: string;
  endsAt: string;
  allDay: boolean;
  cancelled: boolean;
  isOrganizer: boolean;
  organizerName: string | null;
  isRecurring: boolean;
  showAs: "busy" | "free" | "tentative" | "outOfOffice" | "workingElsewhere" | "unknown";
  categories: string[];
  sensitivity: "normal" | "personal" | "private" | "confidential";
  seriesMasterId: string | null;
  description: string | null;
  threadId: string | null;
  location: string | null;
  joinUrl: string | null;
  reminderMinutesBeforeStart: number | null;
  response: string | null;
};

export type CalendarRange = { events: CalendarEvent[]; truncated: boolean };
export type CachedCalendarRange = { range: CalendarRange; complete: boolean; fresh: boolean };
export type CalendarSyncSummary = { eventCount: number | null; skippedFreshCache: boolean };

const calendarSyncsInFlight = new Map<string, Promise<CalendarSyncSummary>>();

export type CalendarTranscript = { id: string; createdAt: string | null; endedAt: string | null };
export type CalendarTranscriptList = { transcripts: CalendarTranscript[]; truncated: boolean };
export type CalendarAttendanceReport = {
  id: string;
  totalParticipantCount: number | null;
  meetingStartDateTime: string | null;
  meetingEndDateTime: string | null;
};
export type CalendarAttendanceReportList = { reports: CalendarAttendanceReport[]; truncated: boolean };
export type CalendarAttendanceRecord = {
  displayName: string | null;
  emailAddress: string | null;
  role: string | null;
  totalAttendanceInSeconds: number | null;
  intervals: { joinedAt: string | null; leftAt: string | null }[];
};
export type CalendarAttendanceRecordList = { records: CalendarAttendanceRecord[]; truncated: boolean };
export type CalendarAttendee = { name: string | null; email: string | null; attendeeType: string | null; response: string | null };
export type CalendarEventAttendees = { attendees: CalendarAttendee[]; hiddenByEvent: boolean; truncated: boolean };
export type CalendarScheduleConflict = { status: string; startsAt: string; endsAt: string };
export type CalendarWorkingHours = {
  daysOfWeek: string[];
  startTime: string;
  endTime: string;
  timeZone: string | null;
};
export type CalendarSchedule = {
  email: string;
  conflicts: CalendarScheduleConflict[];
  workingHours?: CalendarWorkingHours;
};
export type CalendarAvailability = { schedules: CalendarSchedule[] };

export function loadCalendarEventAttendees(eventId: string) {
  return invoke<CalendarEventAttendees>("get_calendar_event_attendees", { eventId });
}

export function loadCalendarAvailability(addresses: string[], startsAt: string, endsAt: string) {
  return invoke<CalendarAvailability>("get_calendar_availability", {
    addresses,
    startsAt,
    endsAt,
  });
}

export function listCalendarTranscripts(joinUrl: string) {
  return invoke<CalendarTranscriptList>("list_calendar_transcripts", { joinUrl });
}

export function getCalendarTranscriptContent(joinUrl: string, transcriptId: string) {
  return invoke<string>("get_calendar_transcript_content", { joinUrl, transcriptId });
}

export function listCalendarAttendanceReports(joinUrl: string) {
  return invoke<CalendarAttendanceReportList>("list_calendar_attendance_reports", { joinUrl });
}

export function listCalendarAttendanceRecords(joinUrl: string, reportId: string) {
  return invoke<CalendarAttendanceRecordList>("list_calendar_attendance_records", { joinUrl, reportId });
}

type MeetingDraft = {
  title: string;
  startsAt: string;
  endsAt: string;
  attendees: string[];
  transactionId: string;
  reminderMinutesBeforeStart: number | null;
};

type CalendarEventUpdate = Pick<CalendarEvent, "id" | "title" | "startsAt" | "endsAt" | "reminderMinutesBeforeStart">;

export function loadCalendarRange(startsAt: Dayjs, endsAt: Dayjs) {
  return invoke<CalendarRange>("list_calendar_range", {
    startsAt: startsAt.toISOString(),
    endsAt: endsAt.toISOString(),
  });
}

export function syncCalendarRangeToCache(startsAt: Dayjs, endsAt: Dayjs, forceRefresh = false) {
  const key = `${startsAt.toISOString()}:${endsAt.toISOString()}:${forceRefresh}`;
  const existing = calendarSyncsInFlight.get(key);
  if (existing) return existing;
  const request = invoke<CalendarSyncSummary>("sync_calendar_range_cache", {
    startsAt: startsAt.toISOString(),
    endsAt: endsAt.toISOString(),
    forceRefresh,
  }).finally(() => {
    if (calendarSyncsInFlight.get(key) === request) calendarSyncsInFlight.delete(key);
  });
  calendarSyncsInFlight.set(key, request);
  return request;
}

export async function syncPreferredCalendarRangeToCache() {
  if (!useAppStore.persist.hasHydrated()) {
    await new Promise<void>((resolve) => {
      let unsubscribe = () => {};
      const timeout = window.setTimeout(() => {
        unsubscribe();
        resolve();
      }, 1_500);
      unsubscribe = useAppStore.persist.onFinishHydration(() => {
        window.clearTimeout(timeout);
        unsubscribe();
        resolve();
      });
    });
  }
  const { calendarView: view } = useAppStore.getState();
  const timeZone = getAccountTimeZone();
  const locale = useLocaleStore.getState().locale;
  const selected = addDays(accountDate(undefined, timeZone), 0, timeZone);
  const start = view === "month" ? monthGridStart(selected, locale, timeZone) : view === "day" ? selected : weekStart(selected, locale, timeZone);
  const end = addDays(start, view === "month" ? monthGridDayCount(selected, locale) : view === "day" ? 1 : 7, timeZone);
  return syncCalendarRangeToCache(start, end);
}

export function loadCachedCalendarRange(startsAt: Dayjs, endsAt: Dayjs) {
  return invoke<CachedCalendarRange | null>("get_cached_calendar_range", {
    startsAt: startsAt.toISOString(),
    endsAt: endsAt.toISOString(),
  });
}

export function scheduleMeeting(input: MeetingDraft) {
  return invoke<CalendarEvent>("schedule_calendar_meeting", { input });
}

export function updateCalendarEvent(input: CalendarEventUpdate) {
  return invoke<CalendarEvent>("update_calendar_event", {
    input: {
      eventId: input.id,
      title: input.title,
      startsAt: input.startsAt,
      endsAt: input.endsAt,
      reminderMinutesBeforeStart: input.reminderMinutesBeforeStart,
    },
  });
}

export function deleteCalendarEvent(eventId: string) {
  return invoke<void>("delete_calendar_event", { eventId });
}

export type CalendarCategory = { name: string; color: string };

export function loadCalendarCategories() {
  return invoke<CalendarCategory[]>("list_calendar_categories");
}

export function updateCalendarPersonalFields(input: { eventId: string; showAs?: string; categories?: string[]; sensitivity?: string }) {
  return invoke<CalendarEvent>("update_calendar_personal_fields", { input });
}

export function forwardCalendarEvent(input: { eventId: string; recipients: string[]; comment: string }) {
  return invoke<void>("forward_calendar_event", { input });
}

export function duplicateCalendarEvent(eventId: string) {
  return invoke<CalendarEvent>("duplicate_calendar_event", { eventId });
}

export type CalendarResponse = "accept" | "tentativelyAccept" | "decline";

export function respondToCalendarEvent(eventId: string, response: CalendarResponse, comment?: string, sendResponse = true) {
  return invoke<void>("respond_to_calendar_event", { eventId, response, comment: comment?.trim() || null, sendResponse });
}

export function calendarIssue(error: unknown, fallback: string) {
  const issue = readAppError(error, fallback);
  if (issue.code === "auth_required") useAuthStore.getState().expireSession(issue);
  return issue.message;
}

export function localDateKey(day: Dayjs) {
  return day.format("YYYY-MM-DD");
}

function civilDate(day: Dayjs) {
  return dayjs.utc(localDateKey(day));
}

export function addDays(day: Dayjs, count: number, timeZone = getAccountTimeZone()) {
  const target = civilDate(day).add(count, "day");
  return accountDayBoundary(localDateKey(target), false, timeZone);
}

export function parseLocalDateKey(key: string, timeZone = getAccountTimeZone()) {
  const day = accountDayBoundary(key, false, timeZone);
  return day.isValid() ? day : addDays(accountDate(undefined, timeZone), 0, timeZone);
}

export function weekStart(day: Dayjs, locale: AppLocale, timeZone = getAccountTimeZone()) {
  return addDays(day, -((day.day() - firstDayOfWeek(locale) + 7) % 7), timeZone);
}

export function monthStart(day: Dayjs, timeZone = getAccountTimeZone()) {
  return accountDayBoundary(localDateKey(civilDate(day).startOf("month")), false, timeZone);
}

export function monthGridStart(day: Dayjs, locale: AppLocale, timeZone = getAccountTimeZone()) {
  return weekStart(monthStart(day, timeZone), locale, timeZone);
}

export function monthGridDayCount(day: Dayjs, locale: AppLocale) {
  const first = civilDate(day).startOf("month");
  const offset = (first.day() - firstDayOfWeek(locale) + 7) % 7;
  return Math.ceil((offset + first.daysInMonth()) / 7) * 7;
}

export function calendarWeekdayDate(index: number, locale: AppLocale, timeZone = getAccountTimeZone()) {
  const day = dayjs.utc("2024-01-07").add(firstDayOfWeek(locale) + index, "day");
  return accountDayBoundary(localDateKey(day), false, timeZone);
}

export function addMonths(day: Dayjs, count: number, timeZone = getAccountTimeZone()) {
  const target = civilDate(day).add(count, "month");
  return accountDayBoundary(localDateKey(target), false, timeZone);
}

export function localDateTime(date: Dayjs) {
  return date.format("YYYY-MM-DDTHH:mm");
}

export function eventDayBounds(event: CalendarEvent, timeZone = getAccountTimeZone()) {
  if (event.allDay) {
    // Calendar transport and existing cache entries preserve these date-only labels in UTC.
    return [
      accountDayBoundary(event.startsAt.slice(0, 10), false, timeZone),
      accountDayBoundary(event.endsAt.slice(0, 10), false, timeZone),
    ] as const;
  }
  return [accountDate(event.startsAt, timeZone), accountDate(event.endsAt, timeZone)] as const;
}

export function compareCalendarEventStart(a: CalendarEvent, b: CalendarEvent) {
  const aTime = dayjs.utc(a.startsAt).valueOf();
  const bTime = dayjs.utc(b.startsAt).valueOf();
  if (Number.isFinite(aTime) && Number.isFinite(bTime) && aTime !== bTime) return aTime - bTime;
  return a.startsAt.localeCompare(b.startsAt) || a.id.localeCompare(b.id);
}

export type CalendarEventDayRange = {
  event: CalendarEvent;
  start: Dayjs;
  end: Dayjs;
  startDay: Dayjs;
  endExclusive: Dayjs;
};

export function calendarEventDayRange(event: CalendarEvent, timeZone = getAccountTimeZone()): CalendarEventDayRange {
  const [start, end] = eventDayBounds(event, timeZone);
  const startDay = event.allDay ? start : addDays(start, 0, timeZone);
  let endExclusive = event.allDay ? end : addDays(end, 0, timeZone);
  if (end.valueOf() > endExclusive.valueOf()) endExclusive = addDays(endExclusive, 1, timeZone);
  if (endExclusive.valueOf() <= startDay.valueOf()) endExclusive = addDays(startDay, 1, timeZone);
  return { event, start, end, startDay, endExclusive };
}

export function calendarWeekSpans(days: Dayjs[], ranges: CalendarEventDayRange[], timeZone = getAccountTimeZone()) {
  if (!days.length) return [] as { event: CalendarEvent; startColumn: number; endColumn: number; lane: number; startsHere: boolean; endsHere: boolean }[];
  const weekStart = days[0];
  const weekEnd = addDays(weekStart, days.length, timeZone);
  const firstCivilDay = civilDate(weekStart);
  const dayOffset = (day: Dayjs) => civilDate(day).diff(firstCivilDay, "day");
  const candidates = ranges.flatMap(({ event, startDay, endExclusive }) => {
    const spansDays = civilDate(endExclusive).diff(civilDate(startDay), "day") > 1;
    if (!event.allDay && !spansDays) return [];
    if (!(startDay.valueOf() < weekEnd.valueOf() && endExclusive.valueOf() > weekStart.valueOf())) return [];
    const startColumn = Math.max(0, dayOffset(startDay));
    const endColumn = Math.min(days.length, dayOffset(endExclusive));
    if (endColumn <= startColumn) return [];
    return [{ event, startColumn, endColumn, lane: 0, startsHere: startDay.valueOf() >= weekStart.valueOf(), endsHere: endExclusive.valueOf() <= weekEnd.valueOf(), allDay: event.allDay }];
  }).sort((a, b) => Number(b.allDay) - Number(a.allDay) || a.startColumn - b.startColumn || compareCalendarEventStart(a.event, b.event));

  const laneEnds: number[] = [];
  return candidates.map(segment => {
    let lane = laneEnds.findIndex(end => end <= segment.startColumn);
    if (lane < 0) lane = laneEnds.length;
    laneEnds[lane] = segment.endColumn;
    const { allDay: _allDay, ...result } = segment;
    return { ...result, lane };
  });
}
