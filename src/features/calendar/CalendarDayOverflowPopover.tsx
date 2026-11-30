import { useLocale } from "../../i18n/LocaleProvider";
import type { MessageId } from "../../i18n/messages";
import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { Dayjs } from "dayjs";
import { ArrowRepeatAllRegular, ClockRegular, DismissRegular } from "@fluentui/react-icons";
import { eventDayBounds, type CalendarEvent } from "./calendar";
import { calendarEventAppearance } from "./calendarEventAppearance";

type Translator = ReturnType<typeof useLocale>["t"];
type DateFormatter = ReturnType<typeof useLocale>["formatDate"];

function formattedDayTitle(date: Dayjs, formatDate: DateFormatter) {
  return formatDate(date, { weekday: "short", day: "numeric", month: "short" });
}

function durationLabel(event: CalendarEvent, start: Dayjs, end: Dayjs, t: Translator) {
  if (event.allDay) return t("calendar-screen.allDay");
  const minutes = Math.max(0, Math.round(end.diff(start, "minute", true)));
  const hours = Math.floor(minutes / 60);
  const remainder = minutes % 60;
  const id: MessageId = hours && remainder
    ? "calendar.dayOverflow.durationHoursAndMinutes"
    : hours ? "calendar.dayOverflow.durationHours" : "calendar.dayOverflow.durationMinutes";
  return t(id, hours && remainder ? { hours, minutes: remainder } : hours ? { hours } : { minutes });
}

export function CalendarDayOverflowPopover({ date, events, anchor, onClose, onSelect }: {
  date: Dayjs;
  events: CalendarEvent[];
  anchor: HTMLElement;
  onClose: (restoreFocus?: boolean) => void;
  onSelect: (event: CalendarEvent, anchor?: HTMLElement) => void;
}) {
  const { t, locale, timeZone, formatDate, formatTime } = useLocale();

  const panelRef = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<{ top: number; left: number; side: "left" | "right"; ready: boolean }>({ top: 8, left: 8, side: "right", ready: false });

  useLayoutEffect(() => {
    const place = () => {
      const panel = panelRef.current;
      if (!panel || !anchor.isConnected) return;
      const anchorRect = anchor.getBoundingClientRect();
      const width = panel.offsetWidth;
      const height = panel.offsetHeight;
      const margin = 8;
      const gap = 8;
      const rightCandidate = anchorRect.right + gap;
      const leftCandidate = anchorRect.left - width - gap;
      const side = rightCandidate + width <= window.innerWidth - margin ? "right" : leftCandidate >= margin ? "left" : "right";
      const left = side === "right"
        ? Math.max(margin, Math.min(rightCandidate, window.innerWidth - width - margin))
        : leftCandidate;
      const top = Math.max(margin, Math.min(anchorRect.top, window.innerHeight - height - margin));
      setPosition({ top, left, side, ready: true });
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [anchor, events.length]);

  useLayoutEffect(() => {
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target;
      if (target instanceof Node && !panelRef.current?.contains(target) && !anchor.contains(target)) onClose();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose(true);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [anchor, onClose]);

  return createPortal(
    <div
      ref={panelRef}
      role="dialog"
      aria-label={`${t("calendar-screen.eventsFor")} ${formattedDayTitle(date, formatDate)}`}
      className="fixed z-[80] flex max-h-[min(560px,calc(100dvh-16px))] w-[min(480px,calc(100vw-16px))] flex-col overflow-visible rounded-xl border border-line bg-calendar-popover text-app-text shadow-xl transition-[opacity,transform] duration-150 ease-out motion-reduce:transition-none"
      style={{ top: position.top, left: position.left, opacity: position.ready ? 1 : 0, transform: position.ready ? "translateY(0)" : "translateY(4px)" }}
    >
      <span aria-hidden="true" className={`pointer-events-none absolute top-5 z-[-1] size-3 rotate-45 border border-line bg-calendar-popover ${position.side === "right" ? "-left-1.5 border-r-0 border-t-0" : "-right-1.5 border-b-0 border-l-0"}`} />
      <header className="flex h-12 shrink-0 items-center border-b border-divider px-4">
        <h2 className="m-0 truncate text-base font-semibold text-app-text">{formattedDayTitle(date, formatDate)}</h2>
      </header>
      <div className="min-h-0 overflow-y-auto rounded-b-xl p-1">
        <ul className="m-0 grid list-none gap-0.5 p-0">
          {events.map((event) => {
            const [start, end] = eventDayBounds(event, timeZone);
            const time = event.allDay ? t("calendar-screen.allDay") : formatTime(start, { hour: "2-digit", minute: "2-digit" });
            const duration = durationLabel(event, start, end, t);
            const status = calendarEventAppearance(event, locale);
            return <li key={event.id}>
              <button
                type="button"
                title={event.title}
                aria-label={`${time}, ${duration}: ${event.title}; ${status.label}${event.cancelled ? `, ${t("calendar-screen.cancelled")}` : ""}${event.isRecurring ? `, ${t("calendar-screen.recurring")}` : ""}${event.joinUrl ? `, ${t("calendar-screen.meeting")}` : ""}`}
                className={`grid min-h-14 w-full cursor-pointer grid-cols-[4px_58px_minmax(0,1fr)_auto] items-center gap-2.5 rounded-md border border-transparent px-3 py-2 text-left transition-[border-color,filter] hover:border-line hover:brightness-110 focus-visible:border-line focus-visible:outline-2 focus-visible:outline-brand-bright ${status.fill} ${event.cancelled ? "opacity-75" : ""}`}
                onClick={() => { onSelect(event, anchor); onClose(); }}
              >
                <span className={`my-0.5 min-h-10 w-1 rounded-sm ${status.pill}`} aria-hidden="true" />
                <span className="flex flex-col justify-center gap-0.5 text-xs leading-4 text-muted">
                  <span>{time}</span>
                  <span>{duration}</span>
                </span>
                <span className={`min-w-0 truncate text-sm font-medium text-app-text ${event.cancelled ? "line-through" : ""}`}>{event.title}</span>
                <span className="flex items-center gap-1">
                  {event.isRecurring && <ArrowRepeatAllRegular fontSize={14} className="text-muted" aria-label={t("calendar-screen.recurring")} />}
                  {event.cancelled && <DismissRegular fontSize={14} className="text-danger" aria-label={t("calendar-screen.cancelled")} />}
                  {!event.allDay && <ClockRegular fontSize={14} className="sr-only" aria-hidden="true" />}
                </span>
              </button>
            </li>;
          })}
        </ul>
      </div>
    </div>,
    document.body,
  );
}
