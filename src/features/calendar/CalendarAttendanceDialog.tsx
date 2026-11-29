import { useLocale } from "../../i18n/LocaleProvider";
import { formatMessage } from "../../i18n/format";
import { useEffect, useState } from "react";
import { ArrowClockwiseRegular, ClockRegular, PeopleRegular } from "@fluentui/react-icons";
import { CalendarDialog } from "./CalendarDialog";
import { formatDate as formatLocalizedDate } from "../../i18n/format";

import {
  calendarIssue,
  listCalendarAttendanceRecords,
  listCalendarAttendanceReports,
  type CalendarAttendanceRecord,
  type CalendarAttendanceReport,
} from "./calendar";

function formatDate(value: string | null, locale: ReturnType<typeof useLocale>["locale"]) {

  if (!value) return formatMessage(locale, "calendar-attendance.unavailable");
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? formatMessage(locale, "calendar-attendance.unavailable") : formatLocalizedDate(date, { dateStyle: "medium", timeStyle: "short" }, locale);
}

function formatDuration(seconds: number | null, locale: ReturnType<typeof useLocale>["locale"]) {

  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return formatMessage(locale, "calendar-attendance.durationUnavailable");
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const remainingSeconds = seconds % 60;
  if (hours) return formatMessage(locale, "calendar-attendance.hours", { hours: String(hours), minutes: String(minutes) });
  if (minutes) return formatMessage(locale, "calendar-attendance.minutes", { minutes: String(minutes) });
  return formatMessage(locale, "calendar-attendance.seconds", { seconds: String(remainingSeconds) });
}

function reportLabel(report: CalendarAttendanceReport, locale: ReturnType<typeof useLocale>["locale"]) {

  const start = formatDate(report.meetingStartDateTime, locale);
  const end = report.meetingEndDateTime ? formatDate(report.meetingEndDateTime, locale) : null;
  return end ? `${start} · ${formatMessage(locale, "calendar-attendance.until")} ${end}` : start;
}

export function CalendarAttendanceDialog({ joinUrl, onClose }: { joinUrl: string; onClose: () => void }) {
  const { t, locale } = useLocale();

  const [reports, setReports] = useState<CalendarAttendanceReport[]>([]);
  const [truncatedReports, setTruncatedReports] = useState(false);
  const [selected, setSelected] = useState<CalendarAttendanceReport | null>(null);
  const [records, setRecords] = useState<CalendarAttendanceRecord[]>([]);
  const [truncatedRecords, setTruncatedRecords] = useState(false);
  const [issue, setIssue] = useState("");
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let active = true;
    void listCalendarAttendanceReports(joinUrl).then(
      (result) => {
        if (!active) return;
        setReports(result.reports);
        setTruncatedReports(result.truncated);
      },
      (error: unknown) => { if (active) setIssue(calendarIssue(error, t("calendar-attendance.loadReportsError"))); },
    ).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [joinUrl, locale]);

  async function openReport(report: CalendarAttendanceReport) {
    setSelected(report);
    setRecords([]);
    setTruncatedRecords(false);
    setIssue("");
    setLoading(true);
    try {
      const result = await listCalendarAttendanceRecords(joinUrl, report.id);
      setRecords(result.records);
      setTruncatedRecords(result.truncated);
    } catch (error) {
      setIssue(calendarIssue(error, t("calendar-attendance.loadParticipantsError")));
    } finally {
      setLoading(false);
    }
  }

  return (
    <CalendarDialog title={selected ? t("calendar-attendance.title") : t("calendar-attendance.reports")} busy={loading} onClose={onClose}>
      <div className="grid max-h-[min(70vh,_620px)] gap-3 overflow-auto p-4">
        {loading && <p className="flex items-center gap-2 text-sm text-muted" role="status"><ArrowClockwiseRegular fontSize={15} className="animate-spin" /> {t("calendar-attendance.loading")}</p>}
        {issue && <p className="text-sm text-danger" role="alert">{issue}</p>}
        {!loading && selected && <button type="button" className="w-fit text-sm font-medium text-brand hover:underline" onClick={() => { setSelected(null); setRecords([]); setIssue(""); }}>{t("calendar-attendance.allReports")}</button>}
        {!loading && !issue && selected && <>
          <p className="text-xs text-muted">{reportLabel(selected, locale)} · {selected.totalParticipantCount ?? records.length} {(selected.totalParticipantCount ?? records.length) === 1 ? t("calendar-attendance.participant") : t("calendar-attendance.participants")}</p>
          {!records.length && <p className="text-sm text-muted">{t("calendar-attendance.noRecords")}</p>}
          <ul className="grid gap-2">
            {records.map((record, index) => (
              <li key={`${record.emailAddress ?? record.displayName ?? "participant"}-${index}`} className="grid gap-1 rounded-md border border-line bg-surface-2 px-3 py-2">
                <span className="truncate text-sm font-medium text-app-text">{record.displayName || record.emailAddress || t("calendar-attendance.unidentified")}</span>
                {record.emailAddress && record.displayName && <span className="truncate text-xs text-muted">{record.emailAddress}</span>}
                <span className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
                  {record.role && <span className="inline-flex items-center gap-1"><PeopleRegular fontSize={12} /> {record.role}</span>}
                  <span className="inline-flex items-center gap-1"><ClockRegular fontSize={12} /> {formatDuration(record.totalAttendanceInSeconds, locale)}</span>
                  {record.intervals.length > 0 && <span>{formatDate(record.intervals[0].joinedAt, locale)} – {formatDate(record.intervals[record.intervals.length - 1]?.leftAt ?? null, locale)}</span>}
                </span>
              </li>
            ))}
          </ul>
          {truncatedRecords && <p className="text-xs text-muted">{t("calendar-attendance.truncated")}</p>}
          <p className="text-xs text-muted">{t("calendar-attendance.localOnly")}</p>
        </>}
        {!loading && !issue && !selected && reports.length === 0 && <p className="text-sm text-muted">{t("calendar-attendance.noReports")}</p>}
        {!selected && reports.length > 0 && <ul className="grid gap-2">
          {reports.map((report) => (
            <li key={report.id}>
              <button type="button" className="flex min-h-11 w-full items-center justify-between gap-3 rounded-md border border-line bg-surface-2 px-3 text-left text-sm text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={loading} onClick={() => void openReport(report)}>
                <span className="min-w-0 truncate">{reportLabel(report, locale)}</span>
                <span className="shrink-0 text-xs text-muted">{report.totalParticipantCount ?? "—"} {t("calendar-attendance.participants")}</span>
              </button>
            </li>
          ))}
        </ul>}
        {truncatedReports && !selected && <p className="text-xs text-muted">{t("calendar-attendance.reportsLimit")}</p>}
      </div>
    </CalendarDialog>
  );
}
