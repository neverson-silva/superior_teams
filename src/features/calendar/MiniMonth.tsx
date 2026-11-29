import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useState } from "react";
import { ChevronLeftRegular, ChevronRightRegular } from "@fluentui/react-icons";
import { addDays, calendarWeekdayDate } from "./calendar";
import { firstDayOfWeek } from "../../i18n/locale";
import { formatDate } from "../../i18n/format";

function sameDay(a: Date, b: Date) {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

export function MiniMonth({ days, selectedDay, onSelect, highlightDays = true }: { days: Date[]; selectedDay: Date; onSelect: (date: Date) => void; highlightDays?: boolean }) {
  const { t, locale } = useLocale();

  const [month, setMonth] = useState(() => new Date(selectedDay.getFullYear(), selectedDay.getMonth(), 1));
  const length = new Date(month.getFullYear(), month.getMonth() + 1, 0).getDate();
  const offset = (new Date(month.getFullYear(), month.getMonth(), 1).getDay() - firstDayOfWeek(locale) + 7) % 7;
  const today = new Date();
  const week = new Set(days.map((day) => day.toDateString()));

  useEffect(() => {
    setMonth(new Date(selectedDay.getFullYear(), selectedDay.getMonth(), 1));
  }, [selectedDay.getFullYear(), selectedDay.getMonth()]);

  function changeMonth(amount: number) {
    setMonth((date) => new Date(date.getFullYear(), date.getMonth() + amount, 1));
  }

  return (
    <section className="rounded-xl border border-line bg-surface-1 p-3" aria-label={t("calendar-screen.calendarMonth")}>
      <header className="mb-2 flex items-center justify-between gap-2">
        <b className="truncate text-xs font-semibold capitalize text-app-text">{formatDate(month, { month: "long", year: "numeric" }, locale)}</b>
        <div className="flex items-center">
          <button type="button" className="grid h-7 w-7 cursor-pointer place-items-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={t("calendar-screen.previousMonth")} onClick={() => changeMonth(-1)}><ChevronLeftRegular fontSize={15} /></button>
          <button type="button" className="grid h-7 w-7 cursor-pointer place-items-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={t("calendar-screen.nextMonth")} onClick={() => changeMonth(1)}><ChevronRightRegular fontSize={15} /></button>
        </div>
      </header>
      <div className="grid grid-cols-7 text-center" aria-hidden="true">
        {Array.from({ length: 7 }, (_, index) => <span key={index} className="grid h-6 place-items-center text-[9px] font-semibold text-muted-2">{formatDate(calendarWeekdayDate(index, locale), { weekday: "narrow" }, locale)}</span>)}
      </div>
      <div className="grid grid-cols-7 gap-y-0.5 text-center">
        {Array.from({ length: offset }, (_, index) => <span key={`blank-${index}`} className="h-7" />)}
        {Array.from({ length }, (_, index) => {
          const date = addDays(month, index);
          const isToday = sameDay(date, today);
          const isSelected = sameDay(date, selectedDay);
          const isInWeek = highlightDays && week.has(date.toDateString());
          return <button key={date.getTime()} type="button"
            className={`mx-auto grid h-7 w-7 cursor-pointer place-items-center rounded-full text-[10px] transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-brand-bright ${isToday ? "bg-surface-3 text-app-text hover:bg-brand-hover" : isSelected ? "bg-surface-3 font-semibold text-brand-bright" : isInWeek ? "bg-surface-3 text-app-text" : "text-muted hover:bg-surface-2 hover:text-app-text"}`}
            aria-label={formatDate(date, { dateStyle: "full" }, locale)} aria-current={isToday ? "date" : undefined}
            aria-pressed={isSelected} onClick={() => onSelect(date)}>
            {date.getDate()}
          </button>;
        })}
      </div>
    </section>
  );
}
