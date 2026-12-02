import { useLocale } from "../../i18n/LocaleProvider";
import { useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { DismissRegular, SpinnerIosRegular } from "@fluentui/react-icons";

export function RenameGroupChatDialog({
  currentTopic,
  isSaving,
  issue,
  onClose,
  onSave,
}: {
  currentTopic: string;
  isSaving: boolean;
  issue: string | null;
  onClose: () => void;
  onSave: (topic: string) => void;
}) {
  const { t } = useLocale();

  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [topic, setTopic] = useState(currentTopic);
  const trimmedTopic = topic.trim();
  const invalidTopic = !trimmedTopic || trimmedTopic.length > 250 || trimmedTopic.includes(":") || /[\u0000-\u001f\u007f]/u.test(trimmedTopic);

  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    const previousFocus = document.activeElement;
    dialog?.showModal();
    inputRef.current?.focus();
    inputRef.current?.select();
    return () => {
      dialog?.close();
      if (previousFocus instanceof HTMLElement && previousFocus.isConnected) previousFocus.focus();
    };
  }, []);

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (isSaving || invalidTopic || trimmedTopic === currentTopic) return;
    onSave(trimmedTopic);
  };

  return (
    <dialog
      ref={dialogRef}
      className="fixed inset-0 m-auto max-h-[calc(100%-2rem)] w-[min(410px,calc(100%-2rem))] overflow-auto rounded-[14px] border border-line bg-surface-1 p-0 text-app-text shadow-lg backdrop:bg-overlay-image"
      aria-labelledby="rename-group-chat-title"
      aria-busy={isSaving}
      onCancel={(event) => {
        event.preventDefault();
        if (!isSaving) onClose();
      }}
    >
      <form className="flex flex-col gap-4 p-5" onSubmit={submit}>
        <div className="flex items-center justify-between gap-3">
          <h2 id="rename-group-chat-title" className="m-0 text-sm font-semibold">{t("rename-group-chat.title")}</h2>
          <button type="button" className="inline-flex size-8 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label={t("rename-group-chat.close")} disabled={isSaving} onClick={onClose}><DismissRegular fontSize={16} /></button>
        </div>
        <label className="flex flex-col gap-1.5 text-xs font-medium text-muted">
          <span>{t("rename-group-chat.name")}</span>
          <input
            ref={inputRef}
            value={topic}
            onChange={(event) => setTopic(event.target.value)}
            maxLength={250}
            readOnly={isSaving}
            aria-invalid={invalidTopic}
            className="min-h-10 rounded-md border border-line bg-surface-2 px-3 text-sm text-app-text outline-none focus:border-brand-bright"
          />
          <span className="font-normal">{t("rename-group-chat.hint")}</span>
        </label>
        {issue && <p className="m-0 text-xs text-danger" role="alert">{issue}</p>}
        <footer className="flex justify-end gap-2">
          <button type="button" className="min-h-9 rounded-md border border-line bg-surface-2 px-3 text-xs font-medium text-app-text transition-colors hover:bg-surface-3" onClick={onClose} disabled={isSaving}>{t("rename-group-chat.cancel")}</button>
          <button type="submit" className="inline-flex min-h-9 items-center justify-center gap-2 rounded-md border border-brand bg-brand px-3 text-xs font-semibold text-text-on-accent transition-colors hover:bg-brand-hover disabled:cursor-not-allowed disabled:opacity-50" disabled={isSaving || invalidTopic || trimmedTopic === currentTopic}>
            {isSaving && <SpinnerIosRegular fontSize={14} className="animate-spin" />}
            {isSaving ? t("rename-group-chat.saving") : t("rename-group-chat.save")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
