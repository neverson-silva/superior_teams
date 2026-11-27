import { useEffect, useState } from "react";
import { Clock3, RefreshCw, Users } from "lucide-react";
import { CalendarDialog } from "./CalendarDialog";
import {
  calendarIssue,
  listCalendarAttendanceRecords,
  listCalendarAttendanceReports,
  type CalendarAttendanceRecord,
  type CalendarAttendanceReport,
} from "./calendar";

const attendanceDate = new Intl.DateTimeFormat("pt-BR", { dateStyle: "medium", timeStyle: "short" });

function formatDate(value: string | null) {
  if (!value) return "Horário indisponível";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "Horário indisponível" : attendanceDate.format(date);
}

function formatDuration(seconds: number | null) {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return "Duração indisponível";
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const remainingSeconds = seconds % 60;
  if (hours) return `${hours} h ${minutes} min`;
  if (minutes) return `${minutes} min`;
  return `${remainingSeconds} s`;
}

function reportLabel(report: CalendarAttendanceReport) {
  const start = formatDate(report.meetingStartDateTime);
  const end = report.meetingEndDateTime ? formatDate(report.meetingEndDateTime) : null;
  return end ? `${start} · até ${end}` : start;
}

export function CalendarAttendanceDialog({ joinUrl, onClose }: { joinUrl: string; onClose: () => void }) {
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
      (error: unknown) => { if (active) setIssue(calendarIssue(error, "Não foi possível carregar os relatórios de presença.")); },
    ).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [joinUrl]);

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
      setIssue(calendarIssue(error, "Não foi possível carregar os participantes presentes."));
    } finally {
      setLoading(false);
    }
  }

  return (
    <CalendarDialog title={selected ? "Presença na reunião" : "Relatórios de presença"} busy={loading} onClose={onClose}>
      <div className="grid max-h-[min(70vh,_620px)] gap-3 overflow-auto p-4">
        {loading && <p className="flex items-center gap-2 text-sm text-muted" role="status"><RefreshCw size={15} className="animate-spin" /> Carregando…</p>}
        {issue && <p className="text-sm text-danger" role="alert">{issue}</p>}
        {!loading && selected && <button type="button" className="w-fit text-sm font-medium text-brand hover:underline" onClick={() => { setSelected(null); setRecords([]); setIssue(""); }}>← Todos os relatórios</button>}
        {!loading && !issue && selected && <>
          <p className="text-xs text-muted">{reportLabel(selected)} · {selected.totalParticipantCount ?? records.length} participante(s)</p>
          {!records.length && <p className="text-sm text-muted">Este relatório não contém registros de presença.</p>}
          <ul className="grid gap-2">
            {records.map((record, index) => (
              <li key={`${record.emailAddress ?? record.displayName ?? "participante"}-${index}`} className="grid gap-1 rounded-md border border-line bg-surface-2 px-3 py-2">
                <span className="truncate text-sm font-medium text-app-text">{record.displayName || record.emailAddress || "Participante sem identificação"}</span>
                {record.emailAddress && record.displayName && <span className="truncate text-xs text-muted">{record.emailAddress}</span>}
                <span className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
                  {record.role && <span className="inline-flex items-center gap-1"><Users size={12} /> {record.role}</span>}
                  <span className="inline-flex items-center gap-1"><Clock3 size={12} /> {formatDuration(record.totalAttendanceInSeconds)}</span>
                  {record.intervals.length > 0 && <span>{formatDate(record.intervals[0].joinedAt)} – {formatDate(record.intervals[record.intervals.length - 1]?.leftAt ?? null)}</span>}
                </span>
              </li>
            ))}
          </ul>
          {truncatedRecords && <p className="text-xs text-muted">Exibindo até 500 registros de presença.</p>}
          <p className="text-xs text-muted">Os registros ficam somente nesta visualização.</p>
        </>}
        {!loading && !issue && !selected && reports.length === 0 && <p className="text-sm text-muted">Nenhum relatório disponível para esta reunião. O Teams gera relatórios após reuniões que registram presença.</p>}
        {!selected && reports.length > 0 && <ul className="grid gap-2">
          {reports.map((report) => (
            <li key={report.id}>
              <button type="button" className="flex min-h-11 w-full items-center justify-between gap-3 rounded-md border border-line bg-surface-2 px-3 text-left text-sm text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={loading} onClick={() => void openReport(report)}>
                <span className="min-w-0 truncate">{reportLabel(report)}</span>
                <span className="shrink-0 text-xs text-muted">{report.totalParticipantCount ?? "—"} participantes</span>
              </button>
            </li>
          ))}
        </ul>}
        {truncatedReports && !selected && <p className="text-xs text-muted">O Graph disponibiliza os 50 relatórios mais recentes.</p>}
      </div>
    </CalendarDialog>
  );
}
