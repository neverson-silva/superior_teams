import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Clock3, Repeat2, X } from "lucide-react";
import { eventDayBounds, type CalendarEvent } from "./calendar";
import { calendarEventAppearance } from "./calendarEventAppearance";

const dayTitle = new Intl.DateTimeFormat("pt-BR", { weekday: "short", day: "numeric", month: "short" });
const timeFormat = new Intl.DateTimeFormat("pt-BR", { hour: "2-digit", minute: "2-digit" });
const weekdayNames = new Map(["dom.", "seg.", "ter.", "qua.", "qui.", "sex.", "sáb."].map((name) => [name, name.replace(".", "").replace(/^./, (letter) => letter.toLocaleUpperCase("pt-BR"))]));
const monthNames = new Map(["jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.", "dez."].map((name) => [name, name.replace(".", "").replace(/^./, (letter) => letter.toLocaleUpperCase("pt-BR"))]));

function formattedDayTitle(date: Date) {
  return dayTitle.format(date)
    .replace(/^(\S+),/, (_, day: string) => `${weekdayNames.get(day) ?? day.replace(".", "").replace(/^./, (letter) => letter.toLocaleUpperCase("pt-BR"))},`)
    .replace(/\b(jan|fev|mar|abr|mai|jun|jul|ago|set|out|nov|dez)\./, (_, month: string) => monthNames.get(`${month}.`) ?? month);
}

function durationLabel(event: CalendarEvent) {
  if (event.allDay) return "Dia todo";
  const [start, end] = eventDayBounds(event);
  const minutes = Math.max(0, Math.round((end.getTime() - start.getTime()) / 60_000));
  const hours = Math.floor(minutes / 60);
  const remainder = minutes % 60;
  if (hours && remainder) return `${hours} h ${remainder} min`;
  if (hours) return `${hours} h`;
  return `${minutes} min`;
}

export function CalendarDayOverflowPopover({ date, events, anchor, onClose, onSelect }: {
  date: Date;
  events: CalendarEvent[];
  anchor: HTMLElement;
  onClose: (restoreFocus?: boolean) => void;
  onSelect: (event: CalendarEvent, anchor?: HTMLElement) => void;
}) {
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
      aria-label={`Eventos de ${formattedDayTitle(date)}`}
      className="fixed z-[80] flex max-h-[min(560px,calc(100dvh-16px))] w-[min(480px,calc(100vw-16px))] flex-col overflow-visible rounded-xl border border-line bg-calendar-popover text-app-text shadow-xl transition-[opacity,transform] duration-150 ease-out motion-reduce:transition-none"
      style={{ top: position.top, left: position.left, opacity: position.ready ? 1 : 0, transform: position.ready ? "translateY(0)" : "translateY(4px)" }}
    >
      <span aria-hidden="true" className={`pointer-events-none absolute top-5 z-[-1] size-3 rotate-45 border border-line bg-calendar-popover ${position.side === "right" ? "-left-1.5 border-r-0 border-t-0" : "-right-1.5 border-b-0 border-l-0"}`} />
      <header className="flex h-12 shrink-0 items-center border-b border-divider px-4">
        <h2 className="m-0 truncate text-base font-semibold text-app-text">{formattedDayTitle(date)}</h2>
      </header>
      <div className="min-h-0 overflow-y-auto rounded-b-xl p-1">
        <ul className="m-0 grid list-none gap-0.5 p-0">
          {events.map((event) => {
            const [start] = eventDayBounds(event);
            const time = event.allDay ? "Dia todo" : timeFormat.format(start);
            const status = calendarEventAppearance(event);
            return <li key={event.id}>
              <button
                type="button"
                title={event.title}
                aria-label={`${time}, ${durationLabel(event)}: ${event.title}; ${status.label}${event.cancelled ? ", cancelado" : ""}${event.isRecurring ? ", recorrente" : ""}${event.joinUrl ? ", reunião do Teams" : ""}`}
                className={`grid min-h-14 w-full cursor-pointer grid-cols-[4px_58px_minmax(0,1fr)_auto] items-center gap-2.5 rounded-md border border-transparent px-3 py-2 text-left transition-[border-color,filter] hover:border-line hover:brightness-110 focus-visible:border-line focus-visible:outline-2 focus-visible:outline-brand-bright ${status.fill} ${event.cancelled ? "opacity-75" : ""}`}
                onClick={() => { onSelect(event, anchor); onClose(); }}
              >
                <span className={`my-0.5 min-h-10 w-1 rounded-sm ${status.pill}`} aria-hidden="true" />
                <span className="flex flex-col justify-center gap-0.5 text-xs leading-4 text-muted">
                  <span>{time}</span>
                  <span>{durationLabel(event)}</span>
                </span>
                <span className={`min-w-0 truncate text-sm font-medium text-app-text ${event.cancelled ? "line-through" : ""}`}>{event.title}</span>
                <span className="flex items-center gap-1">
                  {event.isRecurring && <Repeat2 size={14} className="text-muted" aria-label="Recorrente" />}
                  {event.cancelled && <X size={14} className="text-danger" aria-label="Cancelado" />}
                  {!event.allDay && <Clock3 size={14} className="sr-only" aria-hidden="true" />}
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
