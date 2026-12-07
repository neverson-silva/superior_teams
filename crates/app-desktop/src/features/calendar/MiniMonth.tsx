import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useMemo, useState } from "react";
import { ChevronLeftRegular, ChevronRightRegular } from "@fluentui/react-icons";
import type { Dayjs } from "dayjs";
import { accountDate } from "../../lib/date-time";
import { addDays, addMonths, calendarWeekdayDate, localDateKey, parseLocalDateKey } from "./calendar";
import { firstDayOfWeek } from "../../i18n/locale";

export function MiniMonth({ days, selectedDay, onSelect, highlightDays = true }: { days: Dayjs[]; selectedDay: Dayjs; onSelect: (date: Dayjs) => void; highlightDays?: boolean }) {
  const { t, locale, timeZone, formatDate, formatNumber } = useLocale();

  const selectedMonth = selectedDay.format("YYYY-MM-[01]");
  const selectedKey = localDateKey(selectedDay);
  const [monthKey, setMonthKey] = useState(selectedMonth);
  const month = useMemo(() => parseLocalDateKey(monthKey, timeZone), [monthKey, timeZone]);
  const dates = useMemo(() => Array.from({ length: month.daysInMonth() }, (_, index) => addDays(month, index, timeZone)), [month, timeZone]);
  const offset = (month.day() - firstDayOfWeek(locale) + 7) % 7;
  const todayKey = localDateKey(accountDate(undefined, timeZone));
  const week = new Set(days.map(localDateKey));

  useEffect(() => {
    setMonthKey(selectedMonth);
  }, [selectedMonth]);

  function changeMonth(amount: number) {
    setMonthKey(localDateKey(addMonths(month, amount, timeZone)));
  }

  return (
    <section className="rounded-xl border border-line bg-surface-1 p-3" aria-label={t("calendar-screen.calendarMonth")}>
      <header className="mb-2 flex items-center justify-between gap-2">
        <b className="truncate text-xs font-semibold capitalize text-app-text">{formatDate(month, { month: "long", year: "numeric" })}</b>
        <div className="flex items-center">
          <button type="button" className="grid h-7 w-7 cursor-pointer place-items-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={t("calendar-screen.previousMonth")} onClick={() => changeMonth(-1)}><ChevronLeftRegular fontSize={15} /></button>
          <button type="button" className="grid h-7 w-7 cursor-pointer place-items-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={t("calendar-screen.nextMonth")} onClick={() => changeMonth(1)}><ChevronRightRegular fontSize={15} /></button>
        </div>
      </header>
      <div className="grid grid-cols-7 text-center" aria-hidden="true">
        {Array.from({ length: 7 }, (_, index) => <span key={index} className="grid h-6 place-items-center text-[9px] font-semibold text-muted-2">{formatDate(calendarWeekdayDate(index, locale, timeZone), { weekday: "narrow" })}</span>)}
      </div>
      <div className="grid grid-cols-7 gap-y-0.5 text-center">
        {Array.from({ length: offset }, (_, index) => <span key={`blank-${index}`} className="h-7" />)}
        {dates.map((date) => {
          const key = localDateKey(date);
          const isToday = key === todayKey;
          const isSelected = key === selectedKey;
          const isInWeek = highlightDays && week.has(key);
          return <button key={key} type="button"
            className={`mx-auto grid h-7 w-7 cursor-pointer place-items-center rounded-full text-[10px] transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-brand-bright ${isToday ? "bg-surface-3 text-app-text hover:bg-brand-hover" : isSelected ? "bg-surface-3 font-semibold text-brand-bright" : isInWeek ? "bg-surface-3 text-app-text" : "text-muted hover:bg-surface-2 hover:text-app-text"}`}
            aria-label={formatDate(date, { dateStyle: "full" })} aria-current={isToday ? "date" : undefined}
            aria-pressed={isSelected} onClick={() => onSelect(date)}>
            {formatNumber(date.date())}
          </button>;
        })}
      </div>
    </section>
  );
}
