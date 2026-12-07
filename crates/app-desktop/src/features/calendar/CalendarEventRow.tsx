import { useLocale } from "../../i18n/LocaleProvider";
import { eventDayBounds, type CalendarEvent } from "./calendar";
import { calendarEventAppearance } from "./calendarEventAppearance";

export type CalendarEventSegment = {
  startColumn: number;
  endColumn: number;
  lane: number;
  startsHere: boolean;
  endsHere: boolean;
};

export function CalendarEventRow({ event, selected, onSelect, density = "week", segment }: {
  event: CalendarEvent;
  selected: boolean;
  onSelect: (event: CalendarEvent, anchor?: HTMLElement) => void;
  density?: "month" | "week";
  segment?: CalendarEventSegment;
}) {
  const { t, locale, timeZone, formatTime } = useLocale();
  const [start] = eventDayBounds(event, timeZone);
  const appearance = calendarEventAppearance(event, locale);
  const allDayLabel = t("calendar-screen.allDayRow");
  const recurringLabel = t("calendar-screen.recurring");
  const cancelledLabel = t("calendar-screen.cancelled");
  const label = `${event.allDay ? allDayLabel : formatTime(start, { hour: "2-digit", minute: "2-digit" })} · ${event.title} · ${appearance.label}${event.isRecurring ? ` · ${recurringLabel}` : ""}${event.cancelled ? ` · ${cancelledLabel}` : ""}`;
  const size = segment
    ? density === "month" ? "pointer-events-auto h-7 px-1.5 text-[11px] leading-5" : "pointer-events-auto h-7 px-1.5 text-xs leading-5"
    : "h-8 px-2 text-xs leading-5";
  const segmentStyle = segment ? {
    gridColumn: `${segment.startColumn + 1} / ${segment.endColumn + 1}`,
    gridRow: segment.lane + 1,
  } : undefined;

  return <button type="button" data-calendar-event-id={event.id} aria-label={label} aria-pressed={selected} title={label} onClick={ev => onSelect(event, ev.currentTarget)} style={segmentStyle} className={`flex ${size} min-w-0 shrink-0 cursor-pointer items-center gap-1 overflow-hidden text-left ${appearance.text} transition-[filter,box-shadow] hover:brightness-110 focus-visible:z-10 focus-visible:outline-2 focus-visible:outline-brand-bright ${segment ? `${segment.startsHere ? "rounded-l" : "rounded-l-none"} ${segment.endsHere ? "rounded-r" : "rounded-r-none"}` : "rounded"} ${appearance.fill} ${event.cancelled ? "line-through opacity-60" : ""} ${selected ? "ring-1 ring-brand-bright" : ""}`}>
    {!event.allDay && appearance.pill && <span aria-hidden="true" className={`h-full w-1 shrink-0 rounded-sm ${appearance.pill}`} />}
    {!event.allDay && (!segment || segment.startsHere) && <span className="shrink-0 font-medium text-muted">{formatTime(start, { hour: "2-digit", minute: "2-digit" })}</span>}
    {event.isRecurring && <span aria-label={recurringLabel} className="shrink-0 text-muted">↻</span>}
    <span className="truncate">{event.title}</span>
  </button>;
}
