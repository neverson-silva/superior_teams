import { type FluentIcon, MoreHorizontalRegular } from "@fluentui/react-icons";
import { useEffect, useId, useRef, useState, type RefObject } from "react";

const iconButtonBaseClass = "grid size-8 shrink-0 cursor-pointer place-items-center rounded-md transition-colors focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-50";
export const chatHeaderIconButtonClass = `${iconButtonBaseClass} text-muted hover:bg-surface-2 hover:text-app-text`;

export type ChatHeaderAction = {
  icon: FluentIcon;
  label: string;
  onSelect: () => void;
  className?: string;
  disabled?: boolean;
};

export function ChatHeaderActionMenu({
  label, actions, triggerRef, neutralTrigger = false,
}: {
  label: string;
  actions: ChatHeaderAction[];
  triggerRef?: RefObject<HTMLButtonElement | null>;
  neutralTrigger?: boolean;
}) {
  const id = useId();
  const rootRef = useRef<HTMLDivElement>(null);
  const ownTriggerRef = useRef<HTMLButtonElement>(null);
  const buttonRef = triggerRef ?? ownTriggerRef;
  const [open, setOpen] = useState(false);

  useEffect(() => {
    if (!open) return;
    const closeOutside = (event: PointerEvent) => {
      if (event.target instanceof Node && !rootRef.current?.contains(event.target)) setOpen(false);
    };
    window.addEventListener("pointerdown", closeOutside, true);
    return () => window.removeEventListener("pointerdown", closeOutside, true);
  }, [open]);

  return <div
    ref={rootRef}
    className="relative shrink-0"
    onBlur={(event) => {
      if (!event.currentTarget.contains(event.relatedTarget)) setOpen(false);
    }}
    onKeyDown={(event) => {
      if (!open || event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
      buttonRef.current?.focus();
    }}
  >
    <button
      ref={buttonRef}
      type="button"
      className={neutralTrigger ? `${iconButtonBaseClass} hover:bg-chat-menu-background` : chatHeaderIconButtonClass}
      title={label}
      aria-label={label}
      aria-controls={id}
      aria-expanded={open}
      onClick={() => setOpen((value) => !value)}
    ><MoreHorizontalRegular fontSize={17} aria-hidden="true" /></button>
    {open && <div id={id} role="group" aria-label={label} className="absolute right-0 top-full z-40 mt-1 grid min-w-48 max-w-[min(18rem,calc(100vw-2rem))] gap-0.5 rounded-md border border-line bg-chat-menu-background p-1 shadow-lg">
      {actions.map(({ label, icon: Icon, onSelect, disabled, className }) => <button
        key={label}
        type="button"
        className={`flex min-h-8 w-full cursor-pointer items-center gap-2 rounded-sm px-2 py-1 text-left text-xs text-app-text hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-50 ${className ?? ""}`}
        disabled={disabled}
        onClick={() => {
          setOpen(false);
          buttonRef.current?.focus();
          onSelect();
        }}
      ><Icon fontSize={15} className="shrink-0 text-muted" aria-hidden="true" />{label}</button>)}
    </div>}
  </div>;
}
