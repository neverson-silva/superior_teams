import { useLocale } from "../../i18n/LocaleProvider";
import { useLayoutEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { createPortal } from "react-dom";
import {
  ArrowCounterclockwiseRegular,
  ArrowForwardRegular,
  ArrowLeftRegular,
  ArrowUpRightRegular,
  BookmarkRegular,
  ChevronRightRegular,
  DeleteRegular,
  FlagRegular,
  LinkRegular,
  MailReadRegular,
  MailRegular,
  PinRegular,
  TextQuoteRegular,
  TranslateRegular,
} from "@fluentui/react-icons";
import type { Message } from "./ChatScreen";
import { externalTranslationText } from "./message-translation";


export type MessageMenuAnchor =
  | { kind: "rect"; rect: { top: number; right: number; bottom: number; left: number }; trigger?: HTMLElement }
  | { kind: "point"; x: number; y: number };

export type MessageActionsMenuProps = {
  menuId: string;
  anchor: MessageMenuAnchor;
  message: Message;
  canChange: boolean;
  canSave: boolean;
  canPin: boolean;
  canSetImportant: boolean;
  isPinned: boolean;
  isSaved: boolean;
  isSaving: boolean;
  isPinning: boolean;
  isLoadingPinned: boolean;
  isSettingImportant: boolean;
  onClose: () => void;
  onReply: () => void;
  onForward: () => void;
  onCopyLink: () => void;
  onDelete: () => void;
  onPin: (pinned: boolean) => void;
  onMarkUnread: () => void;
  onOutlook: () => void;
  onTranslate: () => void;
  onSave: () => void;
  onImportant: () => void;
  onEdit: () => void;
  onRestore: () => void;
};

type Position = { top: number; left: number; maxHeight: number };

function initialPosition(anchor: MessageMenuAnchor): Position {
  const margin = 8;
  const width = Math.min(300, Math.max(0, window.innerWidth - margin * 2));
  const height = Math.min(480, Math.max(0, window.innerHeight - margin * 2));
  const top = anchor.kind === "rect" ? anchor.rect.top - height - 6 : anchor.y - height - 6;
  const right = anchor.kind === "rect" ? anchor.rect.right : anchor.x;
  return {
    top: Math.max(margin, Math.min(top, window.innerHeight - height - margin)),
    left: Math.max(margin, Math.min(right - width, window.innerWidth - width - margin)),
    maxHeight: Math.max(0, window.innerHeight - margin * 2),
  };
}

export function MessageActionsMenu(props: MessageActionsMenuProps) {
  const { t } = useLocale();
  const { anchor, message, onClose } = props;
  const [position, setPosition] = useState<Position>(() => initialPosition(anchor));
  const [moreOpen, setMoreOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const initialFocusSet = useRef(false);

  useLayoutEffect(() => {
    const menu = menuRef.current;
    if (!menu) return;
    const place = () => {
      const rect = menu.getBoundingClientRect();
      const margin = 8;
      const gap = 6;
      const pane = document.getElementById("conversation-pane")?.getBoundingClientRect();
      const bounds = {
        top: Math.max(margin, (pane?.top ?? 0) + margin),
        right: Math.min(window.innerWidth - margin, (pane?.right ?? window.innerWidth) - margin),
        bottom: Math.min(window.innerHeight - margin, (pane?.bottom ?? window.innerHeight) - margin),
        left: Math.max(margin, (pane?.left ?? 0) + margin),
      };
      const maxHeight = Math.max(0, bounds.bottom - bounds.top);
      const naturalHeight = Math.min(menu.scrollHeight, maxHeight);
      const width = Math.min(rect.width, bounds.right - bounds.left);
      let top: number;
      let left: number;
      let availableHeight: number;
      if (anchor.kind === "rect") {
        const trigger = anchor.trigger?.getBoundingClientRect();
        const triggerTop = trigger?.top ?? anchor.rect.top;
        const triggerBottom = trigger?.bottom ?? anchor.rect.bottom;
        const triggerRight = trigger?.right ?? anchor.rect.right;
        const above = Math.max(0, triggerTop - bounds.top - gap);
        const below = bounds.bottom - triggerBottom - gap;
        const openAbove = above >= naturalHeight || above >= below;
        availableHeight = Math.min(naturalHeight, openAbove ? above : below);
        top = openAbove ? triggerTop - availableHeight - gap : triggerBottom + gap;
        left = triggerRight - width;
      } else {
        const above = Math.max(0, anchor.y - bounds.top - gap);
        const below = bounds.bottom - anchor.y - gap;
        const openAbove = above >= naturalHeight || above >= below;
        availableHeight = Math.min(naturalHeight, openAbove ? above : below);
        top = openAbove ? anchor.y - availableHeight - gap : anchor.y + gap;
        left = anchor.x - width;
      }
      const height = Math.max(0, Math.min(naturalHeight, availableHeight));
      top = Math.max(bounds.top, Math.min(top, bounds.bottom - height));
      left = Math.max(bounds.left, Math.min(left, bounds.right - width));
      setPosition({ top, left, maxHeight: height });
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [anchor, moreOpen]);

  useLayoutEffect(() => {
    if (!position || initialFocusSet.current) return;
    initialFocusSet.current = true;
    menuRef.current?.querySelector<HTMLElement>("[role='menuitem']")?.focus({ preventScroll: true });
  }, [position]);

  useLayoutEffect(() => {
    const closeOutside = (event: PointerEvent) => {
      const path = event.composedPath();
      if (anchor.kind === "rect" && anchor.trigger && path.includes(anchor.trigger)) return;
      if (menuRef.current && path.includes(menuRef.current)) return;
      onClose();
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        if (moreOpen) setMoreOpen(false);
        else {
          onClose();
          if (anchor.kind === "rect" && anchor.trigger?.isConnected) anchor.trigger.focus();
        }
      }
    };
    // The menu is mounted by the trigger's click, after that gesture's
    // pointerdown has already passed. This listener only handles later
    // outside gestures, so it cannot dismiss the portal during opening.
    document.addEventListener("pointerdown", closeOutside);
    window.addEventListener("keydown", closeOnEscape);
    return () => {
      document.removeEventListener("pointerdown", closeOutside);
      window.removeEventListener("keydown", closeOnEscape);
    };
  }, [anchor, moreOpen, onClose]);

  const run = (action: () => void) => {
    onClose();
    action();
  };
  const iconClass = "shrink-0 text-muted";
  const divider = <div className="my-1 border-t border-line" role="separator" />;
  const menu = <div
    ref={menuRef}
    id={props.menuId}
    role="menu"
    aria-label={t("message-actions.menu")}
    className="fixed z-[2147483000] w-[min(300px,calc(100vw-16px))] overflow-y-auto overscroll-contain rounded-md border border-line bg-chat-menu-background p-1 text-xs leading-4 font-normal text-app-text shadow-2xl animate-profile-menu-enter motion-reduce:animate-none"
    style={{ top: position.top, left: position.left, maxHeight: position.maxHeight }}
    onContextMenu={(event) => event.preventDefault()}
  >
    {!moreOpen ? <>
      <MenuItem icon={<TextQuoteRegular className={iconClass} fontSize={16} />} label={t("message-actions.reply")} onClick={() => run(props.onReply)} />
      <MenuItem icon={<ArrowForwardRegular className={iconClass} fontSize={16} />} label={t("message-actions.forward")} trailing={<ChevronRightRegular className={iconClass} fontSize={16} />} onClick={() => run(props.onForward)} />
      <MenuItem icon={<LinkRegular className={iconClass} fontSize={16} />} label={t("message-actions.copyLink")} onClick={() => run(props.onCopyLink)} />
      {props.canChange && <MenuItem icon={<DeleteRegular className="shrink-0 text-danger" fontSize={16} />} label={t("message-actions.delete")} danger onClick={() => run(props.onDelete)} />}
      {props.canPin && <MenuItem icon={<PinRegular className={iconClass} fontSize={16} />} label={props.isPinned ? t("message-actions.unpin") : t("message-actions.pin")} disabled={props.isPinning || props.isLoadingPinned} onClick={() => run(() => props.onPin(!props.isPinned))} />}
      {divider}
      <MenuItem icon={<MailReadRegular className={iconClass} fontSize={16} />} label={t("message-actions.markUnread")} onClick={() => run(props.onMarkUnread)} />
      <MenuItem icon={<MailRegular className={iconClass} fontSize={16} />} label={t("message-actions.shareOutlook")} onClick={() => run(props.onOutlook)} />
      {externalTranslationText(message) && <MenuItem icon={<TranslateRegular className={iconClass} fontSize={16} />} label={t("message-actions.translate")} trailing={<ArrowUpRightRegular className={iconClass} fontSize={14} />} onClick={() => run(props.onTranslate)} />}
      {divider}
      <MenuItem icon={<ArrowUpRightRegular className={iconClass} fontSize={16} />} label={t("message-actions.more")} trailing={<ChevronRightRegular className={iconClass} fontSize={16} />} onClick={() => setMoreOpen(true)} />
    </> : <>
      <MenuItem icon={<ArrowLeftRegular className={iconClass} fontSize={16} />} label={t("message-actions.back")} onClick={() => setMoreOpen(false)} />
      {props.canSave && <MenuItem icon={<BookmarkRegular className={iconClass} fontSize={16} />} label={props.isSaved ? t("message-actions.unsave") : t("message-actions.save")} disabled={props.isSaving} onClick={() => run(props.onSave)} />}
      {props.canSetImportant && <MenuItem icon={<FlagRegular className={iconClass} fontSize={16} />} label={message.isImportant ? t("message-actions.unimportant") : t("message-actions.important")} disabled={props.isSettingImportant} onClick={() => run(props.onImportant)} />}
      {props.canChange && <MenuItem icon={<ArrowUpRightRegular className={iconClass} fontSize={16} />} label={t("message-actions.edit")} onClick={() => run(props.onEdit)} />}
      {message.deliveryState === "deleted" && message.isMine && <MenuItem icon={<ArrowCounterclockwiseRegular className={iconClass} fontSize={16} />} label={t("message-actions.restore")} onClick={() => run(props.onRestore)} />}
    </>}
  </div>;

  return typeof document === "undefined" ? null : createPortal(menu, document.body);
}

function MenuItem({ icon, label, trailing, danger = false, disabled = false, onClick }: {
  icon: ReactNode;
  label: string;
  trailing?: ReactNode;
  danger?: boolean;
  disabled?: boolean;
  onClick: () => void;
}) {
  return <button
    className={`flex min-h-8 w-full cursor-pointer items-center gap-2 rounded-[4px] px-2 text-left text-xs leading-4 font-normal transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright motion-reduce:transition-none ${danger ? "text-danger" : "text-app-text"} disabled:cursor-wait disabled:opacity-50`}
    type="button"
    role="menuitem"
    disabled={disabled}
    onClick={onClick}
  >
    {icon}<span className="min-w-0 flex-1 whitespace-normal">{label}</span>{trailing}
  </button>;
}
