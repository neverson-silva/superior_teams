import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { Conversation } from "./chat-types";
import type { ChatSection } from "./useChatSections";

import { TeamsFluentIcon } from "./TeamsFluentIcon";

type Props = {
  chat: Conversation;
  x: number;
  y: number;
  anchor: "pointer" | "end";
  sections: ChatSection[];
  currentSection: ChatSection | undefined;
  muted: boolean;
  muteReady: boolean;
  availabilityFollowSupported: boolean;
  availabilityFollowed: boolean;
  onClose: () => void;
  onOpenWindow: () => void;
  onMarkUnread: () => void;
  onMarkRead: () => void;
  onMove: (sectionId: string | null) => void;
  onCreateSection: () => void;
  onMute: () => void;
  onToggleAvailabilityFollow: () => void;
  onManageApps: () => void;
  onWorkflows: () => void;
  onCopyLink: () => void;
  onRemoveHistory: () => void;
  onHide: () => void;
};

const itemClass = "flex min-h-5 w-full cursor-pointer items-center gap-1 rounded-[4px] px-1.5 text-left text-[8px] leading-[10px] font-normal text-app-text transition-colors duration-100 hover:bg-surface-3 focus-visible:bg-surface-3 focus-visible:outline-none disabled:cursor-default disabled:opacity-55";
const divider = "my-0.5 h-px shrink-0 bg-line";

export function ChatContextMenu(props: Props) {
  const { t } = useLocale();
  const {
    chat, x, y, anchor, sections, currentSection, muted, muteReady,
    availabilityFollowSupported, availabilityFollowed, onClose, onOpenWindow,
    onMarkUnread, onMarkRead, onMove, onCreateSection, onMute,
    onToggleAvailabilityFollow, onManageApps, onWorkflows, onCopyLink,
    onRemoveHistory, onHide,
  } = props;

  const menuRef = useRef<HTMLDivElement>(null);
  const moveItemRef = useRef<HTMLDivElement>(null);
  const submenuRef = useRef<HTMLDivElement>(null);
  const keyboardOpenedMoveRef = useRef(false);
  const submenuCloseTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [moveOpen, setMoveOpen] = useState(false);
  const [position, setPosition] = useState({ x, y });
  const [submenuPosition, setSubmenuPosition] = useState({ top: 0, left: 0 });
  const moveTargets = sections.filter((section) => section.kind !== "conversations" && section.id !== currentSection?.id);
  const keepSubmenuOpen = () => {
    if (submenuCloseTimer.current) clearTimeout(submenuCloseTimer.current);
    submenuCloseTimer.current = null;
    setMoveOpen(true);
  };
  const scheduleSubmenuClose = () => {
    if (submenuCloseTimer.current) clearTimeout(submenuCloseTimer.current);
    submenuCloseTimer.current = setTimeout(() => {
      submenuCloseTimer.current = null;
      setMoveOpen(false);
    }, 200);
  };

  useLayoutEffect(() => {
    const updatePosition = () => {
      const bounds = menuRef.current?.getBoundingClientRect();
      const width = bounds?.width ?? 227;
      const height = bounds?.height ?? 373;
      const left = anchor === "end" ? x - width : x;
      const preferredTop = anchor === "end" ? y - height - 6 : y;
      const fallbackTop = anchor === "end" ? y + 6 : y;
      const top = preferredTop >= 8 ? preferredTop : fallbackTop;
      setPosition({
        x: Math.max(8, Math.min(left, window.innerWidth - width - 8)),
        y: Math.max(8, Math.min(top, window.innerHeight - height - 8)),
      });
    };
    updatePosition();
    window.addEventListener("resize", updatePosition);
    return () => window.removeEventListener("resize", updatePosition);
  }, [anchor, x, y]);

  useLayoutEffect(() => {
    if (!moveOpen) return;
    const updatePosition = () => {
      const row = moveItemRef.current?.getBoundingClientRect();
      const submenu = submenuRef.current?.getBoundingClientRect();
      if (!row || !submenu) return;
      const width = submenu.width || 220;
      const height = submenu.height;
      const left = row.right + width <= window.innerWidth - 8
        ? row.right
        : Math.max(8, row.left - width);
      const top = Math.max(8, Math.min(row.top, window.innerHeight - height - 8));
      setSubmenuPosition((current) => current.top === top && current.left === left ? current : { top, left });
    };
    updatePosition();
    const menu = menuRef.current;
    window.addEventListener("resize", updatePosition);
    menu?.addEventListener("scroll", updatePosition, { passive: true });
    return () => {
      window.removeEventListener("resize", updatePosition);
      menu?.removeEventListener("scroll", updatePosition);
    };
  }, [moveOpen, position, moveTargets.length]);

  useEffect(() => {
    const closeOutside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!menuRef.current?.contains(target) && !submenuRef.current?.contains(target)) {
        if (submenuCloseTimer.current) clearTimeout(submenuCloseTimer.current);
        submenuCloseTimer.current = null;
        onClose();
      }
    };
    const closeEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        if (moveOpen) {
          if (submenuCloseTimer.current) clearTimeout(submenuCloseTimer.current);
          submenuCloseTimer.current = null;
          setMoveOpen(false);
          moveItemRef.current?.querySelector<HTMLElement>("button")?.focus();
        }
        else onClose();
      }
      if (event.key === "ArrowLeft" && moveOpen) {
        if (submenuCloseTimer.current) clearTimeout(submenuCloseTimer.current);
        submenuCloseTimer.current = null;
        setMoveOpen(false);
        moveItemRef.current?.querySelector<HTMLElement>("button")?.focus();
      }
    };
    window.addEventListener("pointerdown", closeOutside);
    window.addEventListener("keydown", closeEscape);
    return () => {
      window.removeEventListener("pointerdown", closeOutside);
      window.removeEventListener("keydown", closeEscape);
    };
  }, [moveOpen, onClose]);

  useEffect(() => () => {
    if (submenuCloseTimer.current) clearTimeout(submenuCloseTimer.current);
  }, []);

  useLayoutEffect(() => {
    if (!moveOpen || !keyboardOpenedMoveRef.current) return;
    keyboardOpenedMoveRef.current = false;
    submenuRef.current?.querySelector<HTMLElement>("[role='menuitem']")?.focus();
  }, [moveOpen]);

  useEffect(() => {
    menuRef.current?.querySelector<HTMLElement>("[role='menuitem']")?.focus();
  }, []);

  const action = (label: string, icon: "windowNew" | "mailUnread" | "star" | "alertOff" | "alert" | "available" | "apps" | "workflow" | "link" | "delete" | "eyeOff", onClick: () => void, options: { danger?: boolean; accent?: boolean } = {}) => (
    <button
      key={label}
      type="button"
      role="menuitem"
      className={`${itemClass} ${options.danger ? "text-danger" : ""}`}
      onClick={() => { onClick(); onClose(); }}
    >
      <TeamsFluentIcon name={icon} size={10} className={`shrink-0 ${options.accent ? "text-brand-bright" : options.danger ? "text-danger" : "text-muted"}`} />
      <span className="min-w-0 flex-1 truncate">{label}</span>
    </button>
  );

  const menu = (
    <div
      ref={menuRef}
      className="fixed z-[12000] h-[373px] w-[227px] max-h-[calc(100dvh-16px)] max-w-[calc(100vw-16px)] overflow-y-auto overscroll-contain rounded-[6px] border border-line bg-chat-menu-background p-1 text-[8px] leading-[10px] font-normal text-app-text shadow-2xl animate-profile-menu-enter motion-reduce:animate-none"
      style={{ left: position.x, top: position.y }}
      role="menu"
      aria-label={t("chat-context.actionsFor", { arg1: chat.title })}
      onContextMenu={(event) => event.preventDefault()}
    >
      {action(t("chat-context.openWindow"), "windowNew", onOpenWindow)}
      <div className={divider} />
      {chat.isUnread === true
        ? action(t("chat-context.markRead"), "mailUnread", onMarkRead)
        : action(t("chat-context.markUnread"), "mailUnread", onMarkUnread)}
      <div ref={moveItemRef} className="relative" onMouseEnter={keepSubmenuOpen} onMouseLeave={(event) => {
        if (!submenuRef.current?.contains(event.relatedTarget as Node | null)) scheduleSubmenuClose();
      }}>
        <button
          type="button"
          role="menuitem"
          aria-haspopup="menu"
          aria-expanded={moveOpen}
          className={`${itemClass} ${moveOpen ? "bg-surface-3" : ""}`}
          onClick={() => setMoveOpen((open) => !open)}
          onKeyDown={(event) => {
            if (event.key === "ArrowRight") {
              event.preventDefault();
              keyboardOpenedMoveRef.current = true;
              setMoveOpen(true);
            }
          }}
        >
          <TeamsFluentIcon name="star" size={10} className="shrink-0 text-muted" />
          <span className="min-w-0 flex-1 truncate">{t("chat-context.moveToSection")}</span>
          <TeamsFluentIcon name="chevronRight" size={10} className="shrink-0 text-muted" />
        </button>
        {moveOpen && createPortal(<div
          ref={submenuRef}
          className="fixed z-[12001] max-h-[calc(100dvh-16px)] w-[200px] max-w-[calc(100vw-16px)] overflow-y-auto overscroll-contain rounded-[6px] border border-line bg-chat-menu-background p-1 text-[8px] leading-[10px] font-normal text-app-text shadow-2xl animate-profile-submenu-enter motion-reduce:animate-none"
          style={{ top: submenuPosition.top, left: submenuPosition.left }}
          role="menu"
          aria-label={t("chat-context.moveToSection")}
          onMouseEnter={keepSubmenuOpen}
          onMouseLeave={(event) => {
            if (!moveItemRef.current?.contains(event.relatedTarget as Node | null)) scheduleSubmenuClose();
          }}
        >
          {moveTargets.map((section) => (
            <button key={section.id} type="button" role="menuitem" className={`${itemClass} ${section.id === currentSection?.id ? "bg-surface-3" : ""}`} onClick={() => { onMove(section.id); onClose(); }}>
              <TeamsFluentIcon name="star" size={10} className="shrink-0 text-muted" />
              <span className="min-w-0 flex-1 truncate">{section.title}</span>
            </button>
          ))}
          <div className={divider} />
          <button type="button" role="menuitem" className={itemClass} onClick={() => { onCreateSection(); onClose(); }}>
            <TeamsFluentIcon name="star" size={10} className="shrink-0 text-muted" />
            <span className="min-w-0 flex-1 truncate">{t("chat-context.newSection")}</span>
          </button>
        </div>, document.body)}
      </div>
      <button type="button" role="menuitem" className={itemClass} disabled={!muteReady} onClick={() => { onMute(); onClose(); }}>
        <TeamsFluentIcon name={muted ? "alert" : "alertOff"} size={10} className="shrink-0 text-muted" />
        <span className="min-w-0 flex-1 truncate">{muteReady ? muted ? t("chat-context.unmute") : t("chat-context.mute") : t("chat-context.loadingMute")}</span>
      </button>
      {availabilityFollowSupported && action(
        availabilityFollowed ? t("chat-context.stopAvailabilityNotifications") : t("chat-context.notifyWhenAvailable"),
        "available",
        onToggleAvailabilityFollow,
        { accent: availabilityFollowed },
      )}
      {action(t("chat-context.manageApps"), "apps", onManageApps)}
      {action(t("chat-context.workflows"), "workflow", onWorkflows)}
      {action(t("chat-context.copyLink"), "link", onCopyLink)}
      <div className={divider} />
      {action(t("chat-context.removeHistory"), "delete", onRemoveHistory, { danger: true })}
      {action(t("chat-context.hide"), "eyeOff", onHide)}
    </div>
  );

  return createPortal(menu, document.body);
}
