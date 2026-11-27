import { invoke } from "@tauri-apps/api/core";
import { useAuthStore } from "../../stores/auth.store";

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
export type CachedCalendarRange = { range: CalendarRange; complete: boolean };

type CalendarSnapshot = {
  accountId: string;
  startsAt: number;
  endsAt: number;
  data: CalendarRange;
};

// A small session cache makes calendar navigation instant without retaining an
// unbounded copy of the user's calendar in React or Zustand.
const calendarSnapshots: CalendarSnapshot[] = [];
const MAX_CALENDAR_SNAPSHOTS = 24;
const MAX_SNAPSHOTS_PER_ACCOUNT = 8;

function eventOverlapsRange(event: CalendarEvent, startsAt: number, endsAt: number) {
  const eventStart = Date.parse(event.startsAt);
  const eventEnd = Date.parse(event.endsAt);
  return Number.isFinite(eventStart) && Number.isFinite(eventEnd) && eventStart < endsAt && eventEnd > startsAt;
}

export function rememberCalendarRange(accountId: string, startsAt: Date, endsAt: Date, data: CalendarRange) {
  if (!accountId || startsAt >= endsAt) return;
  const snapshot: CalendarSnapshot = {
    accountId,
    startsAt: startsAt.getTime(),
    endsAt: endsAt.getTime(),
    data: { events: [...data.events], truncated: data.truncated },
  };
  const exact = calendarSnapshots.findIndex((entry) => entry.accountId === accountId && entry.startsAt === snapshot.startsAt && entry.endsAt === snapshot.endsAt);
  if (exact >= 0) calendarSnapshots.splice(exact, 1);
  calendarSnapshots.push(snapshot);

  let accountEntries = calendarSnapshots.filter((entry) => entry.accountId === accountId);
  while (accountEntries.length > MAX_SNAPSHOTS_PER_ACCOUNT) {
    const oldest = accountEntries.shift();
    if (oldest) calendarSnapshots.splice(calendarSnapshots.indexOf(oldest), 1);
  }
  while (calendarSnapshots.length > MAX_CALENDAR_SNAPSHOTS) calendarSnapshots.shift();
}

export function readCalendarMemoryRange(accountId: string, startsAt: Date, endsAt: Date): CalendarRange | undefined {
  if (!accountId || startsAt >= endsAt) return undefined;
  const start = startsAt.getTime();
  const end = endsAt.getTime();
  const matching = calendarSnapshots.filter((entry) => entry.accountId === accountId && entry.startsAt < end && entry.endsAt > start);
  if (!matching.length) return undefined;

  const sources = matching;
  const eventsById = new Map<string, CalendarEvent>();
  for (const source of sources) {
    for (const event of source.data.events) {
      if (eventOverlapsRange(event, start, end)) eventsById.set(event.id, event);
    }
  }
  // Touch all contributing snapshots together, without mutating the array
  // while iterating it. This keeps the per-account memory cache bounded/LRU.
  const touched = new Set(sources);
  const retained = calendarSnapshots.filter((snapshot) => !touched.has(snapshot));
  calendarSnapshots.splice(0, calendarSnapshots.length, ...retained, ...sources);
  return {
    events: [...eventsById.values()].sort(compareCalendarEventStart),
    truncated: sources.some((source) => source.data.truncated),
  };
}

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
export type CalendarAvailability = { schedules: { email: string; conflicts: CalendarScheduleConflict[] }[] };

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

export function loadCalendarRange(startsAt: Date, endsAt: Date) {
  return invoke<CalendarRange>("list_calendar_range", {
    startsAt: startsAt.toISOString(),
    endsAt: endsAt.toISOString(),
  });
}

export function loadCachedCalendarRange(startsAt: Date, endsAt: Date) {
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

export function openMeeting(joinUrl: string) {
  return invoke<void>("open_calendar_meeting", { joinUrl });
}

export function calendarIssue(error: unknown, fallback: string) {
  if (error && typeof error === "object" && "message" in error && typeof error.message === "string") {
    if ("code" in error && error.code === "auth_required") {
      useAuthStore.getState().expireSession({ code: error.code, message: error.message });
    }
    return error.message;
  }
  return typeof error === "string" ? error : fallback;
}

export function addDays(day: Date, count: number) {
  return new Date(day.getFullYear(), day.getMonth(), day.getDate() + count);
}

export function localDateKey(day: Date) {
  return `${day.getFullYear()}-${String(day.getMonth() + 1).padStart(2, "0")}-${String(day.getDate()).padStart(2, "0")}`;
}

export function parseLocalDateKey(key: string) {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(key);
  if (!match) return new Date(new Date().getFullYear(), new Date().getMonth(), new Date().getDate());
  const [, year, month, day] = match;
  const parsed = new Date(Number(year), Number(month) - 1, Number(day));
  if (parsed.getFullYear() !== Number(year) || parsed.getMonth() !== Number(month) - 1 || parsed.getDate() !== Number(day)) {
    return new Date(new Date().getFullYear(), new Date().getMonth(), new Date().getDate());
  }
  return parsed;
}

export function weekStart(day: Date) {
  return addDays(day, -day.getDay());
}

export function monthGridStart(day: Date) {
  const first = new Date(day.getFullYear(), day.getMonth(), 1);
  return addDays(first, -first.getDay());
}

export function monthGridDayCount(day: Date) {
  const first = new Date(day.getFullYear(), day.getMonth(), 1);
  const daysInMonth = new Date(day.getFullYear(), day.getMonth() + 1, 0).getDate();
  return Math.ceil((first.getDay() + daysInMonth) / 7) * 7;
}

export function addMonths(day: Date, count: number) {
  const target = new Date(day.getFullYear(), day.getMonth() + count, 1);
  const lastDay = new Date(target.getFullYear(), target.getMonth() + 1, 0).getDate();
  return new Date(target.getFullYear(), target.getMonth(), Math.min(day.getDate(), lastDay));
}

export function localDateTime(date: Date) {
  const offset = date.getTimezoneOffset() * 60_000;
  return new Date(date.getTime() - offset).toISOString().slice(0, 16);
}

export function eventDayBounds(event: CalendarEvent) {
  if (event.allDay) {
    return [new Date(event.startsAt.slice(0, 10) + "T00:00"), new Date(event.endsAt.slice(0, 10) + "T00:00")] as const;
  }
  return [new Date(event.startsAt), new Date(event.endsAt)] as const;
}

export function compareCalendarEventStart(a: CalendarEvent, b: CalendarEvent) {
  const aTime = Date.parse(a.startsAt);
  const bTime = Date.parse(b.startsAt);
  if (Number.isFinite(aTime) && Number.isFinite(bTime) && aTime !== bTime) return aTime - bTime;
  return a.startsAt.localeCompare(b.startsAt) || a.id.localeCompare(b.id);
}

export function calendarEventDayRange(event: CalendarEvent) {
  const [start, end] = eventDayBounds(event);
  const startDay = new Date(start.getFullYear(), start.getMonth(), start.getDate());
  let endExclusive = new Date(end.getFullYear(), end.getMonth(), end.getDate());
  if (!event.allDay && (end.getHours() !== 0 || end.getMinutes() !== 0 || end.getSeconds() !== 0 || end.getMilliseconds() !== 0)) {
    endExclusive = addDays(endExclusive, 1);
  }
  if (endExclusive <= startDay) endExclusive = addDays(startDay, 1);
  return { startDay, endExclusive };
}

export function calendarWeekSpans(days: Date[], events: CalendarEvent[]) {
  if (!days.length) return [] as { event: CalendarEvent; startColumn: number; endColumn: number; lane: number; startsHere: boolean; endsHere: boolean }[];
  const weekStart = new Date(days[0].getFullYear(), days[0].getMonth(), days[0].getDate());
  const weekEnd = addDays(weekStart, days.length);
  const candidates = events.flatMap(event => {
    const { startDay, endExclusive } = calendarEventDayRange(event);
    const spansDays = endExclusive > addDays(startDay, 1);
    if (!event.allDay && !spansDays) return [];
    if (startDay >= weekEnd || endExclusive <= weekStart) return [];
    const visibleStart = startDay < weekStart ? weekStart : startDay;
    const visibleEnd = endExclusive > weekEnd ? weekEnd : endExclusive;
    const dayOffset = (date: Date) => Math.round((Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) - Date.UTC(weekStart.getFullYear(), weekStart.getMonth(), weekStart.getDate())) / 86_400_000);
    const startColumn = Math.max(0, dayOffset(visibleStart));
    const endColumn = Math.min(days.length, dayOffset(visibleEnd));
    if (endColumn <= startColumn) return [];
    return [{ event, startColumn, endColumn, lane: 0, startsHere: startDay >= weekStart, endsHere: endExclusive <= weekEnd, allDay: event.allDay }];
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

export const clockTime = new Intl.DateTimeFormat("pt-BR", { hour: "2-digit", minute: "2-digit" });
