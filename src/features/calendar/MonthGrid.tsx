import { useLocale } from "../../i18n/LocaleProvider";
import { useMemo, useState } from "react";
import { addDays, calendarEventDayRange, calendarWeekSpans, calendarWeekdayDate, compareCalendarEventStart, type CalendarEvent } from "./calendar";
import { CalendarEventRow } from "./CalendarEventRow";
import { CalendarDayOverflowPopover } from "./CalendarDayOverflowPopover";
import { formatDate } from "../../i18n/format";

const sameDay = (a: Date, b: Date) => a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();

export function MonthGrid({ days, events, selectedDay, onSelect, selectedEventId, onSelectDay }: { days: Date[]; events: CalendarEvent[]; selectedDay: Date; onSelect: (event: CalendarEvent, anchor?: HTMLElement) => void; selectedEventId?: string | null; onSelectDay: (date: Date) => void }) {
  const { t, locale } = useLocale();

  const today = new Date();
  const [overflow, setOverflow] = useState<{ key: string; date: Date; anchor: HTMLElement } | null>(null);
  const weeks = useMemo(() => Array.from({ length: Math.ceil(days.length / 7) }, (_, index) => days.slice(index * 7, index * 7 + 7)), [days]);
  const byDay = useMemo(() => days.map(day => events.filter(event => {
    const { startDay, endExclusive } = calendarEventDayRange(event);
    return startDay < addDays(day, 1) && endExclusive > day;
  }).sort((a, b) => Number(b.allDay) - Number(a.allDay) || compareCalendarEventStart(a, b))), [days, events]);
  const currentMonth = days.find(day => day.getDate() === 15)?.getMonth();

  return <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden" aria-label={t("calendar-screen.monthlyCalendar")}>
    <div className="min-h-0 min-w-0 flex-1 overflow-x-auto overflow-y-hidden">
      <div className="flex h-full min-h-0 min-w-0 flex-col max-[760px]:min-w-[760px]">
        <div className="sticky top-0 z-10 grid shrink-0 grid-cols-7 border-b border-line bg-surface-1">{Array.from({ length: 7 }, (_, index) => <div key={index} className="px-2 py-1.5 text-center text-[10px] font-semibold text-muted">{formatDate(calendarWeekdayDate(index, locale), { weekday: "short" }, locale).replace(/[.]$/, "")}</div>)}</div>
        <div className={`grid min-h-0 flex-1 border-l border-line ${weeks.length === 4 ? "grid-rows-4" : weeks.length === 5 ? "grid-rows-5" : "grid-rows-6"}`}>
      {weeks.map((week, weekIndex) => {
        const weekEvents = calendarWeekSpans(week, events);
        const laneCount = weekEvents.reduce((highest, segment) => Math.max(highest, segment.lane + 1), 0);
        const weekKey = `${week[0]?.toDateString() ?? weekIndex}`;
        return <div key={weekKey} className="relative grid min-h-0 min-w-0 grid-cols-7 grid-rows-1 border-b border-line">
          {week.map((day, dayIndex) => {
            const globalIndex = weekIndex * 7 + dayIndex;
            const items = byDay[globalIndex] ?? [];
            const key = day.toDateString();
            const spanningIds = new Set(weekEvents.filter(segment => segment.startColumn <= dayIndex && segment.endColumn > dayIndex).map(segment => segment.event.id));
            const timedItems = items.filter(event => !spanningIds.has(event.id));
            const daySpans = weekEvents.filter(segment => segment.startColumn <= dayIndex && segment.endColumn > dayIndex).length;
            const capacity = Math.max(0, 4 - daySpans);
            const visible = timedItems.slice(0, capacity);
            const hiddenCount = timedItems.length - visible.length;
            const current = currentMonth === day.getMonth();
            const selected = sameDay(day, selectedDay);
            const isToday = sameDay(day, today);
            return <section key={day.getTime()} aria-label={formatDate(day, { dateStyle: "full" }, locale)} className={`flex min-h-0 min-w-0 flex-col border-r border-line px-1 pb-1 ${selected ? "bg-surface-2" : "bg-surface-1"} ${current ? "" : "opacity-60"}`}>
              <button type="button" onClick={() => onSelectDay(day)} aria-pressed={selected} aria-current={isToday ? "date" : undefined} className="mb-0.5 flex h-6 shrink-0 cursor-pointer items-center gap-1 rounded px-1 text-left hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand-bright">
                <strong className={`text-[11px] ${isToday ? "text-brand-bright" : "text-app-text"}`}>{day.getDate()}</strong>
                <span className="text-[9px] capitalize text-muted">{formatDate(day, { weekday: "short" }, locale).replace(/[.]$/, "")}</span>
              </button>
              <div className="flex min-h-0 flex-col gap-0.5 overflow-y-auto" style={{ paddingTop: laneCount * 22 }}>
                {visible.map(event => <CalendarEventRow key={event.id} event={event} selected={selectedEventId === event.id} onSelect={onSelect} density="month" />)}
                {hiddenCount > 0 && <button type="button" aria-haspopup="dialog" aria-label={t("calendar-screen.showMore", { arg1: hiddenCount, arg2: formatDate(day, { dateStyle: "full" }, locale) })} className="flex h-5 shrink-0 cursor-pointer items-center justify-center rounded bg-calendar-overflow px-1 text-center text-[9px] font-semibold text-brand-bright hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={ev => setOverflow({ key, date: day, anchor: ev.currentTarget })}>+{hiddenCount}</button>}
              </div>
              {overflow?.key === key && <CalendarDayOverflowPopover date={overflow.date} events={items} anchor={overflow.anchor} onClose={(restoreFocus) => { if (restoreFocus) overflow.anchor.focus(); setOverflow(null); }} onSelect={onSelect} />}
            </section>;
          })}
          {laneCount > 0 && <div aria-label={t("calendar-screen.allDaySpanning")} className="pointer-events-none absolute inset-x-0 top-6 z-[2] grid grid-cols-7 auto-rows-[20px] gap-y-0.5">
            {weekEvents.map(({ event, startColumn, endColumn, lane, startsHere, endsHere }) => {
              return <CalendarEventRow key={`${event.id}-${weekIndex}`} event={event} selected={selectedEventId === event.id} onSelect={onSelect} density="month" segment={{ startColumn, endColumn, lane, startsHere, endsHere }} />;
            })}
          </div>}
        </div>;
      })}
        </div>
      </div>
    </div>
  </div>;
}
