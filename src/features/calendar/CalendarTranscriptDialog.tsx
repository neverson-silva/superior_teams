import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useState } from "react";
import { ArrowClockwiseRegular, DocumentTextRegular } from "@fluentui/react-icons";
import { CalendarDialog } from "./CalendarDialog";
import { calendarIssue, getCalendarTranscriptContent, listCalendarTranscripts, type CalendarTranscript } from "./calendar";
import { formatDate } from "../../i18n/format";

export function CalendarTranscriptDialog({ joinUrl, onClose }: { joinUrl: string; onClose: () => void }) {
  const { t, locale } = useLocale();

  const [items, setItems] = useState<CalendarTranscript[]>([]);
  const [truncated, setTruncated] = useState(false);
  const [selected, setSelected] = useState<CalendarTranscript | null>(null);
  const [content, setContent] = useState("");
  const [issue, setIssue] = useState("");
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let active = true;
    void listCalendarTranscripts(joinUrl).then(
      (result) => {
        if (!active) return;
        setItems(result.transcripts);
        setTruncated(result.truncated);
      },
      (error: unknown) => { if (active) setIssue(calendarIssue(error, t("calendar-dialog.transcriptLoadError"))); },
    ).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [joinUrl]);

  async function openTranscript(item: CalendarTranscript) {
    setSelected(item);
    setContent("");
    setIssue("");
    setLoading(true);
    try {
      setContent(await getCalendarTranscriptContent(joinUrl, item.id));
    } catch (error) {
      setIssue(calendarIssue(error, t("calendar-dialog.transcriptOpenError")));
    } finally {
      setLoading(false);
    }
  }

  const title = selected ? t("calendar-dialog.transcript") : t("calendar-dialog.transcripts");
  return (
    <CalendarDialog title={title} busy={loading} onClose={onClose}>
      <div className="grid gap-3 p-4">
        {loading && <p className="flex items-center gap-2 text-sm text-muted" role="status"><ArrowClockwiseRegular fontSize={15} className="animate-spin" /> {t("calendar-dialog.loading")}</p>}
        {issue && <p className="text-sm text-danger" role="alert">{issue}</p>}
        {!loading && !issue && selected && (
          <>
            <button type="button" className="w-fit text-sm font-medium text-brand hover:underline" onClick={() => { setSelected(null); setContent(""); }}>{t("calendar-dialog.allTranscripts")}</button>
            <pre className="max-h-[min(60vh,_560px)] overflow-auto whitespace-pre-wrap break-words rounded-md border border-line bg-surface-0 p-3 text-xs leading-5 text-app-text">{content || t("calendar-dialog.emptyTranscript")}</pre>
            <p className="text-xs text-muted">{t("calendar-dialog.localOnly")}</p>
          </>
        )}
        {!loading && !issue && !selected && items.length === 0 && <p className="text-sm text-muted">{t("calendar-dialog.noTranscripts")}</p>}
        {!selected && items.length > 0 && (
          <ul className="grid gap-2">
            {items.map((item) => (
              <li key={item.id}>
                <button type="button" className="flex min-h-11 w-full items-center gap-3 rounded-md border border-line bg-surface-2 px-3 text-left text-sm text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={loading} onClick={() => void openTranscript(item)}>
                  <DocumentTextRegular fontSize={16} />
                  <span>{item.createdAt ? formatDate(item.createdAt, { dateStyle: "medium", timeStyle: "short" }, locale) : t("calendar-dialog.transcriptShort")}{item.endedAt ? ` · ${t("calendar-dialog.until")} ${formatDate(item.endedAt, { dateStyle: "medium", timeStyle: "short" }, locale)}` : ""}</span>
                </button>
              </li>
            ))}
          </ul>
        )}
        {truncated && <p className="text-xs text-muted">{t("calendar-dialog.truncatedTranscripts")}</p>}
      </div>
    </CalendarDialog>
  );
}
