import { useLayoutEffect, useRef, type ReactNode } from "react";
import { X } from "lucide-react";

export function CalendarDialog({ title, busy = false, onClose, children }: {
  title: string;
  busy?: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    const previousFocus = document.activeElement;
    dialog?.showModal();
    return () => {
      dialog?.close();
      if (previousFocus instanceof HTMLElement && previousFocus.isConnected) previousFocus.focus();
    };
  }, []);

  return (
    <dialog
      ref={dialogRef}
      className="message-change-dialog fixed [inset:0] [width:min(410px,_calc(100%_-_32px))] [max-height:calc(100%_-_32px)] [margin:auto] overflow-auto [border:1px_solid_var(--line)] [border-radius:14px] text-app-text bg-surface-1"
      aria-labelledby="calendar-dialog-title"
      aria-busy={busy}
      onCancel={(event) => {
        event.preventDefault();
        if (!busy) onClose();
      }}
    >
      <header className="chat-members-heading flex [min-height:68px] [align-items:center] [gap:11px] [padding:13px_15px] [border-bottom:1px_solid_var(--line)]">
        <h2 className="min-w-0 flex-1 wrap-break-word" id="calendar-dialog-title">{title}</h2>
        <button type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label="Fechar" disabled={busy} onClick={onClose}><X size={17} /></button>
      </header>
      {children}
    </dialog>
  );
}
