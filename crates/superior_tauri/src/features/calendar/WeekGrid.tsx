import { useLocale } from "../../i18n/LocaleProvider";
import { useLayoutEffect, useMemo, useRef } from "react";
import type { Dayjs } from "dayjs";
import { accountDate } from "../../lib/date-time";
import { addDays, calendarWeekSpans, compareCalendarEventStart, localDateKey, type CalendarEvent, type CalendarEventDayRange } from "./calendar";
import { CalendarEventRow } from "./CalendarEventRow";
import { calendarEventAppearance } from "./calendarEventAppearance";
import { dateTimeFormat } from "../../i18n/format";

const FIRST_HOUR = 0;
const LAST_HOUR = 24;
const SLOT_MINUTES = 30;
const SLOT_HEIGHT = 48;
const SLOT_COUNT = ((LAST_HOUR - FIRST_HOUR) * 60) / SLOT_MINUTES;
type TimedPlacement = { event: CalendarEvent; startMinute: number; endMinute: number; clockEndMinute: number; lane: number; laneCount: number };

function timedPlacements(day: Dayjs, ranges: CalendarEventDayRange[], timeZone: string): TimedPlacement[] {
  const nextDay = addDays(day, 1, timeZone);
  const items = ranges.flatMap(({ event, start, end }) => {
    if (event.allDay) return [];
    if (!(start.valueOf() < nextDay.valueOf() && end.valueOf() > day.valueOf() && end.valueOf() > start.valueOf())) return [];
    const visibleStart = start.valueOf() < day.valueOf() ? day : start;
    const visibleEnd = end.valueOf() > nextDay.valueOf() ? nextDay : end;
    const startMinute = Math.max(FIRST_HOUR * 60, visibleStart.hour() * 60 + visibleStart.minute());
    const clockEndMinute = visibleEnd.valueOf() < nextDay.valueOf() ? visibleEnd.hour() * 60 + visibleEnd.minute() : LAST_HOUR * 60;
    // When a clock hour repeats, the event still occupies a slot even if its
    // ending wall time is earlier than its starting wall time.
    const endMinute = clockEndMinute > startMinute ? clockEndMinute
      : Math.min(LAST_HOUR * 60, startMinute + Math.ceil(visibleEnd.diff(visibleStart, "minute", true)));
    return [{ event, startMinute, endMinute, clockEndMinute, lane: 0, laneCount: 1 }];
  }).sort((a, b) => a.startMinute - b.startMinute || a.endMinute - b.endMinute || compareCalendarEventStart(a.event, b.event));

  // Color each overlapping interval cluster into side-by-side lanes, like a desktop week calendar.
  let clusterStart = 0;
  while (clusterStart < items.length) {
    let clusterEnd = clusterStart + 1;
    let furthestEnd = items[clusterStart].endMinute;
    while (clusterEnd < items.length && items[clusterEnd].startMinute < furthestEnd) {
      furthestEnd = Math.max(furthestEnd, items[clusterEnd].endMinute);
      clusterEnd += 1;
    }
    const laneEnds: number[] = [];
    for (let index = clusterStart; index < clusterEnd; index += 1) {
      const item = items[index];
      let lane = laneEnds.findIndex((laneEnd) => laneEnd <= item.startMinute);
      if (lane < 0) lane = laneEnds.length;
      laneEnds[lane] = item.endMinute;
      item.lane = lane;
      item.laneCount = Math.max(1, laneEnds.length);
    }
    const count = laneEnds.length;
    for (let index = clusterStart; index < clusterEnd; index += 1) items[index].laneCount = count;
    clusterStart = clusterEnd;
  }
  return items;
}

export function WeekGrid({ days, ranges, onSelect, selectedEventId, selectedDay, onSelectDay, showAllDayRow = false }: {
  days: Dayjs[];
  ranges: CalendarEventDayRange[];
  onSelect: (event: CalendarEvent, anchor?: HTMLElement) => void;
  selectedEventId?: string | null;
  selectedDay: Dayjs;
  onSelectDay: (date: Dayjs) => void;
  showAllDayRow?: boolean;
}) {
  const { t, locale, timeZone, formatDate, formatNumber } = useLocale();

  const today = accountDate(undefined, timeZone);
  const todayKey = localDateKey(today);
  const selectedKey = localDateKey(selectedDay);
  const scrollRef = useRef<HTMLDivElement>(null);
  const spans = useMemo(() => calendarWeekSpans(days, ranges, timeZone), [days, ranges, timeZone]);
  const allDayLanes = spans.reduce((highest, segment) => Math.max(highest, segment.lane + 1), 0);
  const placements = useMemo(() => days.map((day) => timedPlacements(day, ranges, timeZone)), [days, ranges, timeZone]);
  const gridColumns = `56px repeat(${days.length}, minmax(${days.length === 1 ? "280px" : "132px"}, 1fr))`;
  const spanAllDay = showAllDayRow || allDayLanes > 0;
  const currentMinutes = today.hour() * 60 + today.minute();
  const showCurrentLine = currentMinutes >= FIRST_HOUR * 60 && currentMinutes < LAST_HOUR * 60;
  const currentTop = ((currentMinutes - FIRST_HOUR * 60) / SLOT_MINUTES) * SLOT_HEIGHT;

  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const now = accountDate(undefined, timeZone);
    const minutesFromStart = now.hour() * 60 + now.minute() - FIRST_HOUR * 60 - 60;
    element.scrollTop = Math.max(0, (minutesFromStart / SLOT_MINUTES) * SLOT_HEIGHT);
  }, [days.length, timeZone]);

  return <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden" aria-label={days.length === 1 ? t("calendar-screen.dailyCalendar") : t("calendar-screen.weeklyCalendar")}>
    <div className="grid shrink-0 border-b border-line bg-surface-1" style={{ gridTemplateColumns: gridColumns }}>
        <div className="flex items-end justify-center border-r border-line px-1 pb-2 text-[10px] text-muted-2">{timeZoneLabel(selectedDay, timeZone, locale)}</div>
      {days.map((day) => {
        const key = localDateKey(day);
        const isToday = key === todayKey;
        const selected = key === selectedKey;
        return <button key={key} type="button" onClick={() => onSelectDay(day)} aria-label={formatDate(day, { dateStyle: "full" })} aria-pressed={selected} aria-current={isToday ? "date" : undefined} className={`flex h-[58px] min-w-0 cursor-pointer flex-col justify-center border-r border-line px-3 text-left transition-colors hover:bg-surface-2 focus-visible:z-10 focus-visible:outline-2 focus-visible:outline-brand-bright ${isToday ? "bg-surface-2" : "bg-surface-1"}`}>
          <span className="flex items-baseline gap-2"><strong className={`text-[19px] font-medium leading-6 ${isToday ? "text-brand-bright" : "text-app-text"}`}>{formatNumber(day.date())}</strong><span className={`truncate text-[11px] capitalize ${isToday ? "text-brand-bright" : "text-muted"}`}>{formatDate(day, { weekday: "short" }).replace(/[.]$/, "")}</span></span>
        </button>;
      })}
    </div>

    <div ref={scrollRef} className="min-h-0 flex-1 overflow-auto bg-surface-1">
      {spanAllDay && <div className="grid border-b border-line bg-surface-1" style={{ gridTemplateColumns: gridColumns, gridTemplateRows: `repeat(${Math.max(1, allDayLanes)}, 28px)` }}>
        <div className="row-span-full flex items-center justify-center border-r border-line px-1 text-[10px] text-muted-2">{t("calendar-screen.allDayRow")}</div>
        {days.map((day, index) => <div key={`allday-${localDateKey(day)}`} className={`border-r border-line ${localDateKey(day) === selectedKey ? "bg-surface-2/50" : ""}`} style={{ gridColumn: index + 2, gridRow: `1 / span ${Math.max(1, allDayLanes)}` }} />)}
        {spans.map(({ event, startColumn, endColumn, lane, startsHere, endsHere }) => <CalendarEventRow key={event.id} event={event} selected={selectedEventId === event.id} onSelect={onSelect} density="week" segment={{ startColumn: startColumn + 1, endColumn: endColumn + 1, lane, startsHere, endsHere }} />)}
      </div>}

      <div className="grid min-w-full" style={{ gridTemplateColumns: gridColumns, gridTemplateRows: `repeat(${SLOT_COUNT}, ${SLOT_HEIGHT}px)` }}>
        {Array.from({ length: SLOT_COUNT }, (_, slot) => {
          const minute = FIRST_HOUR * 60 + slot * SLOT_MINUTES;
          const isHour = minute % 60 === 0;
          return <div key={`time-${slot}`} className={`sticky left-0 z-[3] flex -translate-y-px justify-center border-r border-line bg-surface-1 pr-2 pt-0.5 text-[10px] text-muted-2 ${isHour ? "border-t border-line" : "border-t border-dashed border-line/60"}`} style={{ gridColumn: 1, gridRow: slot + 1 }}>
            {isHour ? `${String(Math.floor(minute / 60)).padStart(2, "0")}:00` : null}
          </div>;
        })}

        {days.flatMap((day, dayIndex) => {
          const key = localDateKey(day);
          return Array.from({ length: SLOT_COUNT }, (_, slot) => <div key={`cell-${key}-${slot}`} className={`border-r ${slot % 2 === 0 ? "border-t border-line" : "border-t border-dashed border-line/60"} ${key === selectedKey ? "bg-surface-2/25" : "bg-surface-1"}`} style={{ gridColumn: dayIndex + 2, gridRow: slot + 1 }} />);
        })}

        {days.map((day, dayIndex) => <div key={`events-${localDateKey(day)}`} className="pointer-events-none relative z-[1]" style={{ gridColumn: dayIndex + 2, gridRow: `1 / span ${SLOT_COUNT}` }}>
          {placements[dayIndex].map(({ event, startMinute, endMinute, clockEndMinute, lane, laneCount }) => {
            const appearance = calendarEventAppearance(event, locale);
            const top = ((startMinute - FIRST_HOUR * 60) / SLOT_MINUTES) * SLOT_HEIGHT + 2;
            const height = Math.max(20, ((endMinute - startMinute) / SLOT_MINUTES) * SLOT_HEIGHT - 4);
            const width = 100 / laneCount;
            return <button key={event.id} type="button" aria-label={`${clockLabel(startMinute)} · ${event.title} · ${appearance.label}${event.isRecurring ? ` · ${t("calendar-screen.recurring")}` : ""}${event.cancelled ? ` · ${t("calendar-screen.cancelled")}` : ""}`} aria-pressed={selectedEventId === event.id} title={event.title} onClick={(ev) => onSelect(event, ev.currentTarget)} className={`pointer-events-auto absolute flex min-h-0 cursor-pointer items-start gap-1.5 overflow-hidden rounded-md border border-line/70 px-2 py-1 text-left transition-[border-color,filter,box-shadow] hover:border-brand/50 hover:brightness-110 focus-visible:z-10 focus-visible:outline-2 focus-visible:outline-brand-bright ${appearance.text} ${appearance.fill} ${event.cancelled ? "line-through opacity-60" : ""} ${selectedEventId === event.id ? "ring-2 ring-brand-bright" : ""}`} style={{ top, height, left: `calc(${width * lane}% + 3px)`, width: `calc(${width}% - 6px)` }}>
              {appearance.pill && <span aria-hidden="true" className={`mt-0.5 h-full min-h-4 w-1 shrink-0 rounded-sm ${appearance.pill}`} />}
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[13px] font-semibold leading-4">{event.title}</span>
                <span className="mt-0.5 block truncate text-[11px] text-muted">{clockLabel(startMinute)} – {clockLabel(clockEndMinute)}{event.isRecurring ? ` · ${t("calendar-screen.series")}` : ""}</span>
                {height >= 64 && event.location && <span className="mt-0.5 block truncate text-[11px] text-muted">{event.location}</span>}
              </span>
            </button>;
          })}
          {showCurrentLine && localDateKey(day) === todayKey && <div aria-hidden="true" className="pointer-events-none absolute left-0 right-0 z-[2] flex items-center" style={{ top: currentTop }}><span className="-ml-1.5 h-3 w-3 rounded-full bg-brand-bright" /><span className="h-[2px] flex-1 bg-brand-bright" /></div>}
        </div>)}
      </div>
    </div>
  </div>;
}

function clockLabel(minutes: number) {
  return `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;
}

function timeZoneLabel(day: Dayjs, timeZone: string, locale: ReturnType<typeof useLocale>["locale"]) {
  return dateTimeFormat({ timeZone, timeZoneName: "short" }, locale).formatToParts(day.valueOf()).find((part) => part.type === "timeZoneName")?.value ?? "";
}
