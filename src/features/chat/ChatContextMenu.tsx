import { useEffect, useRef, useState } from "react";
import {
  AppWindow, Bell, BellOff, ChevronRight, ExternalLink, EyeOff, Folder,
  FolderMinus, Link, LogOut, Mail, MailOpen, Workflow,
} from "lucide-react";
import type { Conversation } from "./chat-types";
import type { ChatSection } from "./useChatSections";

type Props = {
  chat: Conversation;
  x: number;
  y: number;
  sections: ChatSection[];
  currentSection: ChatSection | undefined;
  muted: boolean;
  muteReady: boolean;
  onClose: () => void;
  onOpenWindow: () => void;
  onMarkUnread: () => void;
  onMarkRead: () => void;
  onMove: (sectionId: string | null) => void;
  onCreateSection: () => void;
  onMute: () => void;
  onManageApps: () => void;
  onWorkflows: () => void;
  onCopyLink: () => void;
  onLeave: () => void;
  onHide: () => void;
};

const itemClass = "flex min-h-9 w-full items-center gap-2.5 rounded-md px-2 text-left text-[13px] text-app-text hover:bg-surface-3 focus-visible:bg-surface-3 focus-visible:outline-none disabled:opacity-50";
const divider = "my-1 h-px bg-line";

export function ChatContextMenu(props: Props) {
  const {
    chat, x, y, sections, currentSection, muted, muteReady, onClose, onOpenWindow,
    onMarkUnread, onMarkRead, onMove, onCreateSection, onMute, onManageApps,
    onWorkflows, onCopyLink, onLeave, onHide,
  } = props;
  const menuRef = useRef<HTMLDivElement>(null);
  const [moveOpen, setMoveOpen] = useState(false);
  const [position, setPosition] = useState({ x, y });
  useEffect(() => {
    const width = 216;
    const height = chat.chatType === "group" ? 440 : 398;
    setPosition({
      x: Math.max(8, Math.min(x, window.innerWidth - width - 8)),
      y: Math.max(8, Math.min(y, window.innerHeight - height - 8)),
    });
    const closeOutside = (event: PointerEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) onClose();
    };
    const closeEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") { event.preventDefault(); onClose(); }
    };
    window.addEventListener("pointerdown", closeOutside);
    window.addEventListener("keydown", closeEscape);
    return () => {
      window.removeEventListener("pointerdown", closeOutside);
      window.removeEventListener("keydown", closeEscape);
    };
  }, [chat.chatType, onClose, x, y]);
  useEffect(() => {
    menuRef.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
  }, []);

  const action = (label: string, Icon: typeof Link, onClick: () => void, danger = false) => (
    <button type="button" role="menuitem" className={`${itemClass} ${danger ? "text-danger" : ""}`} onClick={() => { onClick(); onClose(); }}>
      <Icon size={15} className="shrink-0" aria-hidden="true" /><span>{label}</span>
    </button>
  );
  const moveTargets = sections.filter((section) => section.kind !== "conversations" && section.id !== currentSection?.id);

  return (
    <div ref={menuRef} className="fixed z-[100] w-54 rounded-md border border-line bg-chat-menu-background p-1.5 text-app-text shadow-xl" style={{ left: position.x, top: position.y }} role="menu" aria-label={`Ações para ${chat.title}`} onContextMenu={(event) => event.preventDefault()}>
      {action("Abrir em uma nova janela", ExternalLink, onOpenWindow)}
      <div className={divider} />
      {chat.isUnread === true
        ? action("Marcar como lida", MailOpen, onMarkRead)
        : action("Marcar como não lida", Mail, onMarkUnread)}
      <div className="relative">
        <button type="button" role="menuitem" aria-haspopup="menu" aria-expanded={moveOpen} className={`${itemClass} ${moveOpen ? "bg-surface-3" : ""}`} onClick={() => setMoveOpen((open) => !open)} onMouseEnter={() => setMoveOpen(true)}>
          <Folder size={15} className="shrink-0 text-brand-bright" aria-hidden="true" />
          <span className="flex-1">Mover para a seção</span><ChevronRight size={14} aria-hidden="true" />
        </button>
        {moveOpen && <div className={`absolute top-0 z-[101] w-44 rounded-md border border-line bg-chat-menu-background p-1.5 shadow-xl ${position.x > window.innerWidth - 420 ? "right-[calc(100%_+_6px)]" : "left-[calc(100%_+_6px)]"}`} role="menu" aria-label="Mover para a seção">
          {moveTargets.map((section) => <button key={section.id} type="button" role="menuitem" className={`${itemClass} ${section.id === currentSection?.id ? "bg-surface-3" : ""}`} onClick={() => { onMove(section.id); onClose(); }}><Folder size={14} aria-hidden="true" /><span className="truncate">{section.title}</span></button>)}
          <div className={divider} />
          <button type="button" role="menuitem" className={itemClass} onClick={() => { onCreateSection(); onClose(); }}><Folder size={14} aria-hidden="true" /><span>Nova seção</span></button>
        </div>}
      </div>
      {currentSection && currentSection.kind !== "conversations" && action("Remover da seção", FolderMinus, () => onMove(null))}
      <button type="button" role="menuitem" className={itemClass} disabled={!muteReady} onClick={() => { onMute(); onClose(); }}>
        {muted ? <Bell size={15} aria-hidden="true" /> : <BellOff size={15} aria-hidden="true" />}
        <span>{muteReady ? muted ? "Desativar mudo" : "Ativar mudo" : "Consultando notificações…"}</span>
      </button>
      {action("Gerenciar aplicativos", AppWindow, onManageApps)}
      {action("Definir fluxos de trabalho", Workflow, onWorkflows)}
      {action("Copiar link", Link, onCopyLink)}
      {chat.chatType === "group" && <><div className={divider} />{action("Sair", LogOut, onLeave, true)}</>}
      <div className={divider} />
      {action("Ocultar", EyeOff, onHide)}
    </div>
  );
}
