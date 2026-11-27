import { useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { LoaderCircle, X } from "lucide-react";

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
      className="message-change-dialog fixed [inset:0] [width:min(410px,_calc(100%_-_32px))] [max-height:calc(100%_-_32px)] [margin:auto] overflow-auto [border:1px_solid_var(--line)] [border-radius:14px] text-app-text bg-surface-1"
      aria-labelledby="message-change-title"
      aria-busy={isSaving}
      onCancel={(event) => {
        event.preventDefault();
        if (!isSaving) onClose();
      }}
    >
      <form className="new-chat-form" onSubmit={submit}>
        <div className="flex items-center justify-between">
          <h2 id="message-change-title" className="text-sm font-semibold">
            {isEdit ? "Editar mensagem" : "Excluir mensagem?"}
          </h2>
          <button type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label="Fechar" disabled={isSaving} onClick={onClose}>
            <X size={16} />
          </button>
        </div>
        {isEdit ? (
          <>
            {description && <p className="text-xs text-muted">{description}</p>}
            <label className="new-chat-field block [min-width:0]">
              <span>Mensagem</span>
              <textarea ref={bodyRef} value={body} onChange={(event) => setBody(event.target.value)} rows={4} readOnly={isSaving} />
            </label>
          </>
        ) : (
          <p>A mensagem será removida para os participantes desta conversa.</p>
        )}
        {issue && <p className="new-chat-error" role="alert">{issue}</p>}
        <footer className="new-chat-actions">
          <button ref={cancelRef} type="button" className="new-chat-cancel [padding:0_12px] [border:1px_solid_var(--line)] [border-radius:7px] text-app-text bg-surface-2 cursor-pointer" onClick={onClose} disabled={isSaving}>Cancelar</button>
          <button type="submit" className="inline-flex min-h-[34px] items-center justify-center gap-2 whitespace-nowrap rounded-[7px] border border-brand bg-brand px-3 font-semibold text-text-on-accent transition-colors hover:border-brand-hover hover:bg-brand-hover active:bg-brand-pressed" disabled={isSaving || (isEdit && (!body.trim() || body.trim() === originalBody))}>
            {isSaving && <LoaderCircle className="animate-spin" size={15} />}
            {isEdit ? "Salvar" : "Excluir"}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
