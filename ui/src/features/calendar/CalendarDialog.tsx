import { useLayoutEffect, useRef, type ReactNode } from "react";
import { DismissRegular } from "@fluentui/react-icons";
import { chatUiStyles } from "../chat/chat-ui-styles";
import { useLocale } from "../../i18n/LocaleProvider";

export function CalendarDialog({ title, busy = false, onClose, children }: {
  title: string;
  busy?: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  const { t } = useLocale();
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
      className="fixed inset-0 m-auto max-h-[calc(100%-32px)] w-[min(410px,calc(100%-32px))] overflow-auto rounded-[14px] border border-line bg-surface-1 p-0 text-app-text shadow-2xl [&::backdrop]:bg-message-change-dialog-backdrop-background"
      aria-labelledby="calendar-dialog-title"
      aria-busy={busy}
      onCancel={(event) => {
        event.preventDefault();
        if (!busy) onClose();
      }}
    >
      <header className={chatUiStyles.dialogs.header}>
        <h2 className={`${chatUiStyles.dialogs.title} wrap-break-word`} id="calendar-dialog-title">{title}</h2>
        <button type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label={t("calendar-dialog.close")} disabled={busy} onClick={onClose}><DismissRegular fontSize={17} /></button>
      </header>
      {children}
    </dialog>
  );
}
