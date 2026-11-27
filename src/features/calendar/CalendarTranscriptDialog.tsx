import { useEffect, useState } from "react";
import { FileText, RefreshCw } from "lucide-react";
import { CalendarDialog } from "./CalendarDialog";
import { calendarIssue, getCalendarTranscriptContent, listCalendarTranscripts, type CalendarTranscript } from "./calendar";

const transcriptDate = new Intl.DateTimeFormat("pt-BR", { dateStyle: "medium", timeStyle: "short" });

export function CalendarTranscriptDialog({ joinUrl, onClose }: { joinUrl: string; onClose: () => void }) {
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
      (error: unknown) => { if (active) setIssue(calendarIssue(error, "Não foi possível carregar as transcrições.")); },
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
      setIssue(calendarIssue(error, "Não foi possível abrir esta transcrição."));
    } finally {
      setLoading(false);
    }
  }

  const title = selected ? "Transcrição da reunião" : "Transcrições da reunião";
  return (
    <CalendarDialog title={title} busy={loading} onClose={onClose}>
      <div className="grid gap-3 p-4">
        {loading && <p className="flex items-center gap-2 text-sm text-muted" role="status"><RefreshCw size={15} className="animate-spin" /> Carregando…</p>}
        {issue && <p className="text-sm text-danger" role="alert">{issue}</p>}
        {!loading && !issue && selected && (
          <>
            <button type="button" className="w-fit text-sm font-medium text-brand hover:underline" onClick={() => { setSelected(null); setContent(""); }}>← Todas as transcrições</button>
            <pre className="max-h-[min(60vh,_560px)] overflow-auto whitespace-pre-wrap break-words rounded-md border border-line bg-surface-0 p-3 text-xs leading-5 text-app-text">{content || "A transcrição está vazia."}</pre>
            <p className="text-xs text-muted">Conteúdo mantido apenas nesta visualização; limite de 1 MB.</p>
          </>
        )}
        {!loading && !issue && !selected && items.length === 0 && <p className="text-sm text-muted">Nenhuma transcrição disponível. O organizador e o administrador do Teams controlam o acesso pelo Graph.</p>}
        {!selected && items.length > 0 && (
          <ul className="grid gap-2">
            {items.map((item) => (
              <li key={item.id}>
                <button type="button" className="flex min-h-11 w-full items-center gap-3 rounded-md border border-line bg-surface-2 px-3 text-left text-sm text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={loading} onClick={() => void openTranscript(item)}>
                  <FileText size={16} />
                  <span>{item.createdAt ? transcriptDate.format(new Date(item.createdAt)) : "Transcrição"}{item.endedAt ? ` · até ${transcriptDate.format(new Date(item.endedAt))}` : ""}</span>
                </button>
              </li>
            ))}
          </ul>
        )}
        {truncated && <p className="text-xs text-muted">Exibindo as primeiras 20 transcrições.</p>}
      </div>
    </CalendarDialog>
  );
}
