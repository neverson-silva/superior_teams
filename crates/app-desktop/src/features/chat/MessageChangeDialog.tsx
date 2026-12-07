import { useLocale } from "../../i18n/LocaleProvider";
import { useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { DismissRegular, SpinnerIosRegular } from "@fluentui/react-icons";
import { chatUiStyles } from "./chat-ui-styles";

export type MessageChangeKind = "edit" | "delete";

export function MessageChangeDialog({
  kind,
  originalBody,
  description,
  isSaving,
  issue,
  onClose,
  onSave,
}: {
  kind: MessageChangeKind;
  originalBody: string;
  description?: string;
  isSaving: boolean;
  issue: string | null;
  onClose: () => void;
  onSave: (body: string) => void;
}) {
  const { t } = useLocale();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const bodyRef = useRef<HTMLTextAreaElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const [body, setBody] = useState(originalBody);
  const isEdit = kind === "edit";


  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    const previousFocus = document.activeElement;
    dialog?.showModal();
    (bodyRef.current ?? cancelRef.current)?.focus();
    return () => {
      dialog?.close();
      if (previousFocus instanceof HTMLElement && previousFocus.isConnected) previousFocus.focus();
    };
  }, []);

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSaving || (isEdit && (!body.trim() || body.trim() === originalBody))) return;
    onSave(body);
  }

  return (
    <dialog
      ref={dialogRef}
      className="fixed inset-0 m-auto max-h-[calc(100%-32px)] w-[min(410px,calc(100%-32px))] overflow-auto rounded-[14px] border border-line bg-surface-1 p-4 text-app-text shadow-2xl [&::backdrop]:bg-message-change-dialog-backdrop-background"
      aria-labelledby="message-change-title"
      aria-busy={isSaving}
      onCancel={(event) => {
        event.preventDefault();
        if (!isSaving) onClose();
      }}
    >
      <form className="grid gap-3" onSubmit={submit}>
        <div className="flex items-center justify-between">
          <h2 id="message-change-title" className="text-sm font-semibold">
            {isEdit ? t("message-dialog.editMessage") : t("message-dialog.deleteMessage")}
          </h2>
          <button type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label={t("message-dialog.close")} disabled={isSaving} onClick={onClose}>
            <DismissRegular fontSize={16} />
          </button>
        </div>
        {isEdit ? (
          <>
            {description && <p className="text-xs text-muted">{description}</p>}
            <label className={`${chatUiStyles.dialogs.field} block`}>
              <span>{t("message-dialog.message")}</span>
              <textarea className={chatUiStyles.dialogs.textarea} ref={bodyRef} value={body} onChange={(event) => setBody(event.target.value)} rows={4} readOnly={isSaving} />
            </label>
          </>
        ) : (
          <p>{t("message-dialog.deleteExplanation")}</p>
        )}
        {issue && <p className={chatUiStyles.dialogs.error} role="alert">{issue}</p>}
        <footer className={chatUiStyles.dialogs.actions}>
          <button ref={cancelRef} type="button" className={chatUiStyles.dialogs.cancel} onClick={onClose} disabled={isSaving}>{t("message-dialog.cancel")}</button>
          <button type="submit" className="inline-flex min-h-[34px] items-center justify-center gap-2 whitespace-nowrap rounded-[7px] border border-brand bg-brand px-3 font-semibold text-text-on-accent transition-colors hover:border-brand-hover hover:bg-brand-hover active:bg-brand-pressed" disabled={isSaving || (isEdit && (!body.trim() || body.trim() === originalBody))}>
            {isSaving && <SpinnerIosRegular className="animate-spin" fontSize={15} />}
            {isEdit ? t("message-dialog.save") : t("message-dialog.delete")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
