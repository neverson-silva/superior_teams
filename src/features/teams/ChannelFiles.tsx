import { useLocale } from "../../i18n/LocaleProvider";
import {
  ArrowClockwiseRegular,
  ArrowLeftRegular,
  ArrowUploadRegular,
  DeleteRegular,
  DocumentRegular,
  EditRegular,
  FolderAddRegular,
  FolderRegular,
  OpenRegular,
  SpinnerIosRegular,
} from "@fluentui/react-icons";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { compareLocaleText, formatDate as formatLocalizedDate, formatFileSize } from "../../i18n/format";

import { createChannelFolder, deleteChannelFile, fetchChannelFiles, openChannelFile, renameChannelFile, teamsIssue, uploadChannelFile, type AuthIssue, type ChannelFile, type ChannelFilesPage } from "./teams";

type FolderLocation = Pick<ChannelFilesPage, "driveId" | "folderId" | "folderName">;

function formatDate(value: string | null) {
  if (!value) return "";
  return formatLocalizedDate(value, { dateStyle: "short" });
}

export function ChannelFiles({ teamId, channelId }: { teamId: string; channelId: string }) {
  const { t, locale } = useLocale();

  const [folders, setFolders] = useState<FolderLocation[]>([]);
  const [page, setPage] = useState<ChannelFilesPage | null>(null);
  const [items, setItems] = useState<ChannelFile[]>([]);
  const [issue, setIssue] = useState<AuthIssue | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [isLoadingMore, setIsLoadingMore] = useState(false);
  const [isUploading, setIsUploading] = useState(false);
  const [isCreatingFolder, setIsCreatingFolder] = useState(false);
  const [isSavingFolder, setIsSavingFolder] = useState(false);
  const [newFolderName, setNewFolderName] = useState("");
  const [renamingItemId, setRenamingItemId] = useState<string | null>(null);
  const [renamedItemName, setRenamedItemName] = useState("");
  const [isSavingRename, setIsSavingRename] = useState(false);
  const [deletingItemId, setDeletingItemId] = useState<string | null>(null);
  const [isDeleting, setIsDeleting] = useState(false);
  const [uploadSuccess, setUploadSuccess] = useState("");
  const requestId = useRef(0);
  const currentFolder = folders[folders.length - 1];

  const load = useCallback(async (location: FolderLocation | undefined, cursor: string | null, append: boolean) => {
    const id = ++requestId.current;
    if (append) setIsLoadingMore(true);
    else {
      setIsLoading(true);
      setItems([]);
    }
    setIssue(null);
    try {
      const result = await fetchChannelFiles(teamId, channelId, location, cursor);
      if (requestId.current !== id) return;
      setPage(result);
      setItems((current) => append ? [...current, ...result.items] : result.items);
    } catch (error) {
      if (requestId.current === id) setIssue(teamsIssue(error, t("channel-files.loadFailed")));
    } finally {
      if (requestId.current === id) {
        setIsLoading(false);
        setIsLoadingMore(false);
      }
    }
  }, [channelId, t("channel-files.loadFailed"), teamId]);

  useEffect(() => {
    setFolders([]);
    setPage(null);
    setDeletingItemId(null);
    void load(undefined, null, false);
    return () => { requestId.current += 1; };
  }, [channelId, teamId, load]);

  const openFolder = (item: ChannelFile) => {
    if (!page || !item.isFolder) return;
    const next = { driveId: page.driveId, folderId: item.id, folderName: item.name };
    setFolders((current) => [...current, next]);
    void load(next, null, false);
  };

  const goBack = () => {
    const next = folders.slice(0, -1);
    setFolders(next);
    void load(next[next.length - 1], null, false);
  };

  const openFile = async (item: ChannelFile) => {
    if (!item.webUrl) return;
    try {
      await openChannelFile(item.webUrl);
    } catch (error) {
      setIssue(teamsIssue(error, t("channel-files.openFailed")));
    }
  };

  const uploadFile = async () => {
    const location = currentFolder ?? (page ? {
      driveId: page.driveId,
      folderId: page.folderId,
      folderName: page.folderName,
    } : undefined);
    if (!location || isUploading) return;
    setIsUploading(true);
    setIssue(null);
    setUploadSuccess("");
    try {
      const selectedPath = await openFileDialog({ multiple: false, directory: false });
      if (typeof selectedPath !== "string") return;
      const name = selectedPath.split(/[\\/]/).pop() ?? "";
      const uploaded = await uploadChannelFile(location.driveId, location.folderId, selectedPath, name);
      setItems((current) => [uploaded, ...current.filter((item) => item.id !== uploaded.id)]
        .sort((left, right) => compareLocaleText(left.name, right.name, locale)));
      setUploadSuccess(t("channel-files.uploadSuccess", { arg1: uploaded.name, arg2: location.folderName }));
    } catch (error) {
      setIssue(teamsIssue(error, t("channel-files.uploadFailed")));
    } finally {
      setIsUploading(false);
    }
  };

  const submitNewFolder = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const location = currentFolder ?? (page ? {
      driveId: page.driveId,
      folderId: page.folderId,
      folderName: page.folderName,
    } : undefined);
    if (!location || isSavingFolder) return;
    setIsSavingFolder(true);
    setIssue(null);
    setUploadSuccess("");
    try {
      const folder = await createChannelFolder(location.driveId, location.folderId, newFolderName);
      setItems((current) => [folder, ...current.filter((item) => item.id !== folder.id)]
        .sort((left, right) => compareLocaleText(left.name, right.name, locale)));
      setUploadSuccess(t("channel-files.folderSuccess", { arg1: folder.name, arg2: location.folderName }));
      setNewFolderName("");
      setIsCreatingFolder(false);
    } catch (error) {
      setIssue(teamsIssue(error, t("channel-files.createFolderFailed")));
    } finally {
      setIsSavingFolder(false);
    }
  };

  const submitRename = async (event: FormEvent<HTMLFormElement>, item: ChannelFile) => {
    event.preventDefault();
    const location = currentFolder ?? (page ? {
      driveId: page.driveId,
      folderId: page.folderId,
      folderName: page.folderName,
    } : undefined);
    if (!location || isSavingRename) return;
    setIsSavingRename(true);
    setIssue(null);
    setUploadSuccess("");
    try {
      const renamed = await renameChannelFile(location.driveId, item.id, renamedItemName);
      setItems((current) => current.map((entry) => entry.id === item.id
        ? { ...entry, ...renamed, webUrl: renamed.webUrl ?? entry.webUrl, lastModifiedAt: renamed.lastModifiedAt ?? entry.lastModifiedAt, childCount: renamed.childCount ?? entry.childCount }
        : entry)
        .sort((left, right) => compareLocaleText(left.name, right.name, locale)));
      setUploadSuccess(t("channel-files.renameSuccess", { arg1: renamed.name }));
      setRenamingItemId(null);
      setRenamedItemName("");
    } catch (error) {
      setIssue(teamsIssue(error, t("channel-files.renameFailed")));
    } finally {
      setIsSavingRename(false);
    }
  };

  const confirmDelete = async (item: ChannelFile) => {
    const location = currentFolder ?? (page ? {
      driveId: page.driveId,
      folderId: page.folderId,
      folderName: page.folderName,
    } : undefined);
    if (!location || isDeleting) return;
    setIsDeleting(true);
    setIssue(null);
    setUploadSuccess("");
    try {
      await deleteChannelFile(location.driveId, item.id);
      setItems((current) => current.filter((entry) => entry.id !== item.id));
      setDeletingItemId(null);
      setUploadSuccess(t("channel-files.moveSuccess", { arg1: item.name, arg2: item.isFolder }));
    } catch (error) {
      setIssue(teamsIssue(error, t("channel-files.moveFailed")));
    } finally {
      setIsDeleting(false);
    }
  };

  return (
    <section className="flex min-h-0 flex-1 flex-col bg-surface-1" aria-label={t("channel-files.section")}>
      <header className="flex min-h-12 shrink-0 items-center gap-2 border-b border-line px-4">
        {folders.length > 0 && (
        <button type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:opacity-60" aria-label={t("channel-files.back")} onClick={goBack} disabled={isUploading || isCreatingFolder || isSavingFolder || isDeleting}>
            <ArrowLeftRegular fontSize={15} />
          </button>
        )}
        <h3 className="m-0 min-w-0 flex-1 truncate text-xs font-semibold text-app-text">
          {currentFolder?.folderName ?? page?.folderName ?? t("channel-files.section")}
        </h3>
        <button type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:opacity-60" aria-label={t("channel-files.refresh")} onClick={() => void load(currentFolder, null, false)} disabled={isLoading || isUploading || isSavingFolder || isSavingRename || isDeleting}>
          <ArrowClockwiseRegular fontSize={14} className={isLoading ? "animate-spin" : ""} />
        </button>
        <button type="button" className="inline-flex h-8 items-center justify-center gap-1.5 rounded-[7px] border border-line bg-surface-2 px-2 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60" aria-label={t("channel-files.createFolder")} title={t("channel-files.newFolder")} onClick={() => { setIsCreatingFolder((open) => !open); setNewFolderName(""); setIssue(null); }} disabled={!page || isUploading || isSavingFolder || isSavingRename || isDeleting}>
          <FolderAddRegular fontSize={14} />
          <span className="max-[680px]:hidden">{t("channel-files.folder")}</span>
        </button>
        <button type="button" className="inline-flex h-8 items-center justify-center gap-1.5 rounded-[7px] border border-line bg-surface-2 px-2 text-xs font-medium text-app-text transition-colors hover:bg-surface-3 disabled:cursor-wait disabled:opacity-60" aria-label={t("channel-files.uploadLimit")} title={t("channel-files.uploadLimit")} onClick={() => void uploadFile()} disabled={!page || isUploading || isCreatingFolder || isSavingFolder || isSavingRename || isDeleting}>
          {isUploading ? <SpinnerIosRegular fontSize={14} className="animate-spin" /> : <ArrowUploadRegular fontSize={14} />}
          <span className="max-[680px]:hidden">{isUploading ? t("channel-files.uploading") : t("channel-files.upload")}</span>
        </button>
      </header>
      <div className="min-h-0 flex-1 overflow-auto px-4 py-3">
        {isCreatingFolder && <form className="mb-3 flex flex-wrap items-center gap-2 rounded-md border border-line bg-surface-2 p-2" onSubmit={(event) => void submitNewFolder(event)}>
          <input autoFocus value={newFolderName} onChange={(event) => setNewFolderName(event.target.value)} maxLength={255} disabled={isSavingFolder} className="min-h-9 min-w-[160px] flex-1 rounded-md border border-line bg-surface-1 px-3 text-sm text-app-text outline-none placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" placeholder={t("channel-files.folderName")} aria-label={t("channel-files.folderName")} />
          <button type="submit" className="inline-flex min-h-9 items-center justify-center gap-2 rounded-md border border-brand bg-brand px-3 text-xs font-semibold text-text-on-accent transition-colors hover:bg-brand-hover disabled:cursor-wait disabled:opacity-60" disabled={isSavingFolder || !newFolderName.trim()}>
            {isSavingFolder && <SpinnerIosRegular fontSize={14} className="animate-spin" />}{isSavingFolder ? t("channel-files.creating") : t("channel-files.create")}
          </button>
          <button type="button" className="min-h-9 rounded-md border border-line px-3 text-xs text-muted transition-colors hover:bg-surface-3 disabled:opacity-60" onClick={() => { setIsCreatingFolder(false); setNewFolderName(""); }} disabled={isSavingFolder}>{t("channel-files.cancel")}</button>
        </form>}
        {issue && (
          <div className="mb-3 flex items-center gap-2 rounded-md border border-danger/35 bg-danger-subtle px-3 py-2 text-xs text-danger" role="alert">
            <span className="min-w-0 flex-1">{issue.message}</span>
            <button type="button" className="shrink-0 text-brand-bright hover:underline" onClick={() => void load(currentFolder, null, false)}>{t("channel-files.retry")}</button>
          </div>
        )}
        {uploadSuccess && <div className="mb-3 rounded-md border border-good/30 bg-good/10 px-3 py-2 text-xs text-good" role="status">{uploadSuccess}</div>}
        {isLoading && items.length === 0 ? (
          <div className="flex min-h-40 items-center justify-center gap-2 text-xs text-muted" role="status"><SpinnerIosRegular fontSize={15} className="animate-spin text-brand-bright" />{t("channel-files.loading")}</div>
        ) : items.length === 0 ? (
          <div className="flex min-h-40 flex-col items-center justify-center gap-2 text-center text-xs text-muted"><FolderRegular fontSize={22} className="text-brand-bright" />{t("channel-files.empty")}</div>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-1 p-0">
            {items.map((item) => (
              <li key={item.id}>
                <div className="flex min-h-11 items-center gap-1 rounded-md pr-1 transition-colors hover:bg-surface-2">
                  <button
                    type="button"
                    className="flex min-h-11 min-w-0 flex-1 items-center gap-2 rounded-md px-2 text-left focus-visible:outline-2 focus-visible:outline-brand-bright"
                    onClick={() => item.isFolder ? openFolder(item) : void openFile(item)}
                    disabled={isUploading || isCreatingFolder || isSavingFolder || isSavingRename || isDeleting || renamingItemId !== null || deletingItemId !== null || (!item.isFolder && !item.webUrl)}
                  >
                    {item.isFolder ? <FolderRegular fontSize={16} className="shrink-0 text-brand-bright" /> : <DocumentRegular fontSize={16} className="shrink-0 text-muted" />}
                    <span className="min-w-0 flex-1 truncate text-xs text-app-text">{item.name}</span>
                    {item.isFolder ? (
                      <span className="shrink-0 text-[10px] text-muted">{item.childCount == null ? t("channel-files.folder") : t("channel-files.items", { arg1: item.childCount })}</span>
                    ) : (
                      <span className="shrink-0 text-[10px] text-muted">{item.size ? formatFileSize(item.size, locale) : ""}{item.lastModifiedAt ? ` · ${formatDate(item.lastModifiedAt)}` : ""}</span>
                    )}
                    {!item.isFolder && item.webUrl && <OpenRegular fontSize={13} className="shrink-0 text-muted" />}
                  </button>
                  <button type="button" className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md border-0 bg-transparent text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright disabled:opacity-50" aria-label={`${t("channel-files.rename")}: ${item.name}`} title={t("channel-files.rename")} onClick={() => { setRenamingItemId(item.id); setRenamedItemName(item.name); setIssue(null); }} disabled={isUploading || isCreatingFolder || isSavingFolder || isSavingRename || isDeleting || renamingItemId !== null || deletingItemId !== null}>
                    <EditRegular fontSize={14} />
                  </button>
                  <button type="button" className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md border-0 bg-transparent text-muted transition-colors hover:bg-danger/10 hover:text-danger focus-visible:outline-2 focus-visible:outline-brand-bright disabled:opacity-50" aria-label={`${t("channel-files.moveToTrash")}: ${item.name}`} title={t("channel-files.moveToTrash")} onClick={() => { setDeletingItemId(item.id); setRenamingItemId(null); setIssue(null); }} disabled={isUploading || isCreatingFolder || isSavingFolder || isSavingRename || isDeleting || renamingItemId !== null || deletingItemId !== null}>
                    <DeleteRegular fontSize={14} />
                  </button>
                </div>
                {renamingItemId === item.id && <form className="mb-2 flex flex-wrap items-center gap-2 px-2" onSubmit={(event) => void submitRename(event, item)}>
                  <input autoFocus value={renamedItemName} onChange={(event) => setRenamedItemName(event.target.value)} maxLength={255} disabled={isSavingRename} className="min-h-9 min-w-[160px] flex-1 rounded-md border border-line bg-surface-1 px-3 text-sm text-app-text outline-none placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" placeholder={t("channel-files.newName")} aria-label={`${t("channel-files.newName")}: ${item.name}`} />
                  <button type="submit" className="inline-flex min-h-9 items-center justify-center gap-2 rounded-md border border-brand bg-brand px-3 text-xs font-semibold text-text-on-accent transition-colors hover:bg-brand-hover disabled:cursor-wait disabled:opacity-60" disabled={isSavingRename || !renamedItemName.trim()}>
                    {isSavingRename && <SpinnerIosRegular fontSize={14} className="animate-spin" />}{isSavingRename ? t("channel-files.saving") : t("channel-files.save")}
                  </button>
                  <button type="button" className="min-h-9 rounded-md border border-line px-3 text-xs text-muted transition-colors hover:bg-surface-3 disabled:opacity-60" onClick={() => { setRenamingItemId(null); setRenamedItemName(""); }} disabled={isSavingRename}>{t("channel-files.cancel")}</button>
                </form>}
                {deletingItemId === item.id && <div className="mb-2 flex flex-wrap items-center gap-2 rounded-md border border-danger/35 bg-danger-subtle px-2 py-2" role="group" aria-label={`${t("channel-files.confirmRemove")}: ${item.name}`}>
                  <p className="m-0 min-w-0 flex-1 text-[11px] leading-4 text-danger">{t("channel-files.moveToTrashQuestion", { arg1: item.name })} {t("channel-files.trashDetails")}</p>
                  <button type="button" className="inline-flex min-h-8 items-center justify-center gap-2 rounded-md border border-danger bg-danger px-2 text-[10px] font-semibold text-text-on-accent disabled:cursor-wait disabled:opacity-60" onClick={() => void confirmDelete(item)} disabled={isDeleting}>
                    {isDeleting && <SpinnerIosRegular fontSize={12} className="animate-spin" />}{isDeleting ? t("channel-files.moving") : t("channel-files.move")}
                  </button>
                  <button type="button" className="min-h-8 rounded-md border border-line px-2 text-[10px] text-muted hover:bg-surface-3 disabled:opacity-60" onClick={() => setDeletingItemId(null)} disabled={isDeleting}>{t("channel-files.cancel")}</button>
                </div>}
              </li>
            ))}
          </ul>
        )}
        {page?.nextCursor && (
          <button type="button" className="mt-3 flex min-h-9 w-full items-center justify-center gap-2 rounded-md border border-line text-xs text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:opacity-60" onClick={() => void load(currentFolder, page.nextCursor, true)} disabled={isLoadingMore || isUploading || isCreatingFolder || isSavingFolder || isDeleting}>
            {isLoadingMore && <SpinnerIosRegular fontSize={14} className="animate-spin" />}
            {isLoadingMore ? t("channel-files.loadingMore") : t("channel-files.loadMore")}
          </button>
        )}
      </div>
    </section>
  );
}
