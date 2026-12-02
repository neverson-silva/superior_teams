import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  ArrowDownRegular,
  ArrowUpRegular,
  DeleteRegular,
  DismissRegular,
  EditRegular,
  FolderRegular,
  SpinnerIosRegular,
} from "@fluentui/react-icons";
import type { ChatSection, SectionChange } from "./useChatSections";

export type SectionDialog =
  | { kind: "create" }
  | { kind: "rename" | "delete" | "section"; section: ChatSection }
  | { kind: "chat"; id: string; title: string; section: ChatSection };

const actionClass = "flex min-h-9 w-full items-center gap-2 rounded-md px-3 text-left text-sm text-app-text hover:bg-surface-3 disabled:opacity-50";
const secondaryClass = "min-h-8 rounded-md border border-line px-3 text-xs font-semibold text-app-text hover:bg-surface-3 disabled:opacity-50";

export function ChatSectionDialog({ dialog, sections, saving, issue, onClose, onChange, onAction }: {
  dialog: SectionDialog;
  sections: ChatSection[];
  saving: boolean;
  issue: string;
  onClose: () => void;
  onChange: (change: SectionChange) => void;
  onAction: (dialog: SectionDialog) => void;
}) {
  const { t } = useLocale();
  const element = useRef<HTMLDialogElement>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const [name, setName] = useState(dialog.kind === "rename" ? dialog.section.title : "");

  useEffect(() => {
    const current = element.current;
    const focused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    current?.showModal();
    nameInput.current?.focus();
    return () => {
      current?.close();
      focused?.focus();
    };
  }, []);

  const section = dialog.kind === "create" ? null : dialog.section;
  const isNameForm = dialog.kind === "create" || dialog.kind === "rename";
  const title = {
    create: t("chat-sections.createSection"),
    rename: t("chat-sections.renameSection"),
    delete: t("chat-sections.deleteSection"),
    section: t("chat-sections.organizeSectionDialog"),
    chat: t("chat-sections.organizeConversation"),
  }[dialog.kind];
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (dialog.kind === "delete") onChange({ kind: "delete", sectionId: dialog.section.id });
    if (dialog.kind === "create" && name.trim()) onChange({ kind: "create", name });
    if (dialog.kind === "rename" && name.trim()) onChange({ kind: "rename", sectionId: dialog.section.id, name });
  };

  return (
    <dialog
      ref={element}
      className="fixed inset-0 m-auto max-h-[85vh] w-[calc(100%_-_2rem)] max-w-sm overflow-y-auto rounded-lg border border-line bg-surface-2 p-4 text-app-text shadow-xl backdrop:bg-overlay-modal"
      aria-labelledby="chat-section-dialog-title"
      onCancel={(event) => { event.preventDefault(); if (!saving) onClose(); }}
      onClick={(event) => { if (event.target === event.currentTarget && !saving) onClose(); }}
    >
      <div className="flex items-center justify-between gap-2 pb-3">
        <h2 id="chat-section-dialog-title" className="text-sm font-semibold">{title}</h2>
        <button className="grid size-7 place-items-center rounded-md text-muted hover:bg-surface-3" type="button" aria-label={t("chat-sections.close")} disabled={saving} onClick={onClose}><DismissRegular fontSize={16} /></button>
      </div>
      {issue && <p className="mb-3 rounded-md bg-warning/10 px-3 py-2 text-xs text-warning" role="alert">{issue}</p>}
      <fieldset disabled={saving}>
        {(isNameForm || dialog.kind === "delete") && (
          <form onSubmit={submit} className="flex flex-col gap-3">
            {isNameForm ? (
              <label className="flex flex-col gap-1.5 text-xs">
                {t("chat-sections.sectionName")}
                <input ref={nameInput} value={name} onChange={(event) => setName(event.target.value)} maxLength={50} required className="min-h-9 rounded-md border border-line bg-surface-1 px-3 text-sm outline-none focus:border-brand-bright" />
              </label>
            ) : (
              <p className="text-sm text-muted">{t("chat-sections.sectionDeleteExplanation", { arg1: section?.title ?? "" })}</p>
            )}
            <div className="flex justify-end gap-2">
              <button className={secondaryClass} type="button" onClick={onClose}>{t("chat-sections.cancel")}</button>
              <button className={`inline-flex min-h-8 items-center gap-2 rounded-md px-3 text-xs font-semibold disabled:opacity-50 ${dialog.kind === "delete" ? "bg-danger text-text-on-accent" : "bg-brand text-text-on-accent hover:bg-brand-hover"}`} type="submit" disabled={isNameForm && !name.trim()}>
                {saving && <SpinnerIosRegular fontSize={13} className="animate-spin" />}
                {dialog.kind === "delete" ? t("chat-sections.deleteSection") : dialog.kind === "rename" ? t("chat-sections.saveName") : t("chat-sections.create")}
              </button>
            </div>
          </form>
        )}
        {dialog.kind === "chat" && (
          <div className="flex flex-col gap-1">
            <p className="mb-2 truncate text-xs text-muted" title={dialog.title}>{dialog.title}</p>
            {sections.filter((target) => target.id !== dialog.section.id).map((target) => (
              <button key={target.id} type="button" className={actionClass} onClick={() => onChange({
                kind: "moveChat", chatId: dialog.id, sectionId: target.kind === "conversations" ? null : target.id,
              })}>
                <FolderRegular fontSize={15} className="shrink-0 text-brand-bright" />
                <span className="min-w-0 truncate">{t("chat-sections.moveTo", { arg1: target.title })}</span>
              </button>
            ))}
            {dialog.section.kind !== "conversations" && <OrderActions
              ids={dialog.section.chatIds}
              id={dialog.id}
              onMove={(chatId, after) => onChange({ kind: "moveChat", chatId: dialog.id, sectionId: dialog.section.id, anchor: { chatId, after } })}
            />}
          </div>
        )}
        {dialog.kind === "section" && (
          <div className="flex flex-col gap-1">
            <p className="mb-2 truncate text-xs text-muted">{dialog.section.title}</p>
            <OrderActions ids={sections.map((entry) => entry.id)} id={dialog.section.id}
              onMove={(targetId) => onChange({ kind: "moveSection", sectionId: dialog.section.id, targetId })} />
            {dialog.section.kind === "custom" && <>
              <button type="button" className={actionClass} onClick={() => onAction({ kind: "rename", section: dialog.section })}><EditRegular fontSize={15} /> {t("chat-sections.rename")}</button>
              <button type="button" className={actionClass} onClick={() => onAction({ kind: "delete", section: dialog.section })}><DeleteRegular fontSize={15} className="text-danger" /> {t("chat-sections.deleteSection")}</button>
            </>}
          </div>
        )}
      </fieldset>
      {saving && !isNameForm && dialog.kind !== "delete" && <p className="mt-2 text-xs text-muted" role="status">{t("chat-sections.savingChange")}</p>}
    </dialog>
  );
}

function OrderActions({ ids, id, onMove }: { ids: string[]; id: string; onMove: (anchor: string, after: boolean) => void }) {
  const { t } = useLocale();

  const index = ids.indexOf(id);
  if (index < 0) return null;
  return <>
    {index > 0 && <button type="button" className={actionClass} onClick={() => onMove(ids[index - 1], false)}><ArrowUpRegular fontSize={15} /> {t("chat-sections.moveUp")}</button>}
    {index < ids.length - 1 && <button type="button" className={actionClass} onClick={() => onMove(ids[index + 1], true)}><ArrowDownRegular fontSize={15} /> {t("chat-sections.moveDown")}</button>}
  </>;
}
