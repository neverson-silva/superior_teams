import { useLocale } from "../../i18n/LocaleProvider";
import { invoke } from "@tauri-apps/api/core";
import { DocumentRegular, FolderOpenRegular, OpenRegular, SpinnerIosRegular } from "@fluentui/react-icons";
import { useState } from "react";
import { formatDate as formatLocalizedDate } from "../../i18n/format";
import type { SharedFile } from "./MessageContentView";

export type SharedChatFile = SharedFile & {
  key: string;
  messageId: string;
  senderName: string;
  createdAt: string;
};

export function ChatSharedFiles({
  files,
  loading,
  hasMore,
  reachedLimit,
  loadingMore,
  issue,
  onLoadMore,
}: {
  files: SharedChatFile[];
  loading: boolean;
  hasMore: boolean;
  reachedLimit: boolean;
  loadingMore: boolean;
  issue: string;
  onLoadMore: () => void;
}) {
  const { t } = useLocale();
  const [openIssue, setOpenIssue] = useState("");
  const locale = useLocale().locale;


  const openFile = async (webUrl: string) => {
    if (!webUrl) return;
    setOpenIssue("");
    try {
      await invoke("open_channel_file", { webUrl });
    } catch {
      setOpenIssue(t("shared-files.openFailed"));
    }
  };

  return (
    <section className="flex min-h-0 flex-1 flex-col overflow-auto px-4 py-3" aria-label={t("shared-files.label")}>
      <p className="m-0 mb-3 text-xs text-muted">{t("shared-files.history")}</p>
      {issue && <div className="mb-3 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning" role="alert">{issue}</div>}
      {openIssue && <div className="mb-3 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning" role="alert">{openIssue}</div>}
      {reachedLimit && <div className="mb-3 rounded-md border border-line bg-surface-2 px-3 py-2 text-xs text-muted" role="status">{t("shared-files.limit")}</div>}
      {loading ? (
        <div className="flex min-h-40 items-center justify-center gap-2 text-xs text-muted" role="status"><SpinnerIosRegular fontSize={15} className="animate-spin text-brand-bright" />{t("shared-files.reading")}</div>
      ) : files.length === 0 ? (
        <div className="flex min-h-40 flex-col items-center justify-center gap-2 text-center text-xs text-muted"><FolderOpenRegular fontSize={22} className="text-brand-bright" />{t("shared-files.empty")}</div>
      ) : (
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {files.map((file) => (
            <li key={file.key}>
              <div className="flex min-h-12 items-center gap-2 rounded-md px-2.5 hover:bg-surface-2">
                <DocumentRegular fontSize={16} className="shrink-0 text-muted" />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-xs text-app-text" title={file.name}>{file.name}</span>
                  <span className="block truncate text-[10px] text-muted">{file.senderName} · {formatFileDate(file.createdAt, locale)}</span>
                </span>
                {file.url && <button type="button" className="inline-flex size-8 shrink-0 items-center justify-center rounded text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={`${t("shared-files.open")} ${file.name}`} title={t("shared-files.open")} onClick={() => void openFile(file.url)}><OpenRegular fontSize={14} /></button>}
              </div>
            </li>
          ))}
        </ul>
      )}
      {hasMore && <button type="button" className="mt-3 flex min-h-9 w-full items-center justify-center gap-2 rounded-md border border-line text-xs text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:cursor-wait disabled:opacity-60" onClick={onLoadMore} disabled={loading || loadingMore}>
        {loadingMore && <SpinnerIosRegular fontSize={14} className="animate-spin" />}
        {loadingMore ? t("shared-files.moreLoading") : issue ? t("shared-files.retry") : t("shared-files.more")}
      </button>}
    </section>
  );
}

function formatFileDate(value: string, locale: ReturnType<typeof useLocale>["locale"]) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "—" : formatLocalizedDate(date, { dateStyle: "short" }, locale);
}
