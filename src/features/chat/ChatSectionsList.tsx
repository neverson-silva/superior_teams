import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useLayoutEffect, useRef, useState, type DragEvent, type ReactNode } from "react";
import { ChevronRightRegular } from "@fluentui/react-icons";
import { ChatSectionDialog, type SectionDialog } from "./ChatSectionDialog";
import { compareConversationsByActivity, type Conversation } from "./chat-types";
import type { ChatAnchor, ChatSection, ChatSectionsState, SectionChange } from "./useChatSections";

type DragItem = { kind: "chat" | "section"; id: string };
type DropTarget = { sectionId: string; anchor?: ChatAnchor };

export function ChatSectionsList({ state, chats, renderChat, fetchingChats }: {
  state: ChatSectionsState;
  chats: Conversation[];
  renderChat: (chat: Conversation) => ReactNode;
  fetchingChats: boolean;
}) {
  const { t } = useLocale();

  const { sections, loading, saving, issue, change, clearIssue } = state;
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [mountedSections, setMountedSections] = useState<Record<string, boolean>>({});
  const [dialog, setDialog] = useState<SectionDialog | null>(null);
  const [dragged, setDragged] = useState<DragItem | null>(null);
  const [target, setTarget] = useState<DropTarget | null>(null);
  const draggedRef = useRef<DragItem | null>(null);
  const sectionPositionsBeforeMove = useRef<Map<string, number> | null>(null);

  useEffect(() => {
    if (sections === null) {
      setExpanded({});
      setMountedSections({});
      setDialog(null);
    }
  }, [sections]);

  const ordered = [...(sections ?? [])];
  if (!ordered.some((section) => section.kind === "favorites")) ordered.unshift({ id: "local:favorites", title: t("chat-sections.favorites"), kind: "favorites", expanded: true, chatIds: [] });
  if (!ordered.some((section) => section.kind === "conversations")) ordered.push({ id: "local:conversations", title: t("chat-sections.conversations"), kind: "conversations", expanded: true, chatIds: [] });
  const byId = new Map(chats.map((chat) => [chat.id, chat]));
  const assigned = new Set(ordered.flatMap((section) => section.chatIds));
  const available = ordered.filter((section) => section.kind === "conversations" || !isFallback(section));
  const canOrganize = sections !== null && !saving;

  useLayoutEffect(() => {
    const previous = sectionPositionsBeforeMove.current;
    if (!previous) return;
    sectionPositionsBeforeMove.current = null;
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;

    for (const element of document.querySelectorAll<HTMLElement>("[data-chat-section-id]")) {
      const id = element.dataset.chatSectionId;
      const oldTop = id ? previous.get(id) : undefined;
      if (oldTop === undefined) continue;
      const deltaY = oldTop - element.getBoundingClientRect().top;
      if (Math.abs(deltaY) < 1) continue;
      element.animate(
        [{ transform: `translateY(${deltaY}px)` }, { transform: "translateY(0)" }],
        { duration: 190, easing: "cubic-bezier(0.2, 0, 0, 1)" },
      );
    }
  }, [sections]);

  const openDialog = (next: SectionDialog) => {
    clearIssue();
    setDialog(next);
  };
  const closeDialog = () => {
    clearIssue();
    setDialog(null);
  };
  const submit = async (edit: SectionChange) => {
    if (await change(edit)) setDialog(null);
  };
  const clearDrag = () => {
    draggedRef.current = null;
    setDragged(null);
    setTarget(null);
  };
  const startDrag = (event: DragEvent, item: DragItem) => {
    if (!canOrganize) {
      event.preventDefault();
      return;
    }
    event.stopPropagation();
    draggedRef.current = item;
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData("application/x-superior-teams-sidebar", item.kind);
    event.dataTransfer.setData("text/plain", JSON.stringify(item));
    setDragged(item);
  };
  const canDrop = (section: ChatSection, anchor?: ChatAnchor) => {
    const item = draggedRef.current;
    if (!item || !canOrganize) return false;
    if (item.kind === "section") return !anchor && !isFallback(section) && item.id !== section.id;
    if (section.kind === "conversations") return assigned.has(item.id);
    return !isFallback(section) && item.id !== anchor?.chatId;
  };
  const over = (event: DragEvent, section: ChatSection, anchor?: ChatAnchor) => {
    if (!canDrop(section, anchor)) return;
    event.stopPropagation();
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    setTarget((current) => current?.sectionId === section.id && current.anchor?.chatId === anchor?.chatId
      && current.anchor?.after === anchor?.after ? current : { sectionId: section.id, anchor });
  };
  const drop = (event: DragEvent, section: ChatSection, anchor?: ChatAnchor) => {
    const item = draggedRef.current;
    if (!item || !canDrop(section, anchor)) return;
    event.stopPropagation();
    event.preventDefault();
    clearDrag();
    if (item.kind === "section") {
      sectionPositionsBeforeMove.current = new Map(
        [...document.querySelectorAll<HTMLElement>("[data-chat-section-id]")]
          .flatMap((element) => element.dataset.chatSectionId
            ? [[element.dataset.chatSectionId, element.getBoundingClientRect().top] as const]
            : []),
      );
      void change({ kind: "moveSection", sectionId: item.id, targetId: section.id });
      return;
    }
    const sectionId = section.kind === "conversations" ? null : section.id;
    void change({ kind: "moveChat", chatId: item.id, sectionId, anchor: sectionId ? anchor : undefined });
  };

  return (
    <div className="mt-3 flex flex-col gap-1.5" onDragLeave={(event) => {
      if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setTarget(null);
    }}>
      {issue && !dialog && <p className="mx-2 rounded-md bg-warning/10 px-3 py-2 text-xs text-warning" role="alert">{issue}</p>}
      {saving && !dialog && <span className="sr-only" role="status">{t("chat-sections.saving")}</span>}
      {ordered.map((section) => {
        const rows = section.kind === "conversations"
          ? chats.filter((chat) => !assigned.has(chat.id)).sort(compareConversationsByActivity)
          : section.chatIds.flatMap((id) => {
            const chat = byId.get(id);
            return chat ? [chat] : [];
          });
        const isOpen = expanded[section.id] ?? section.expanded;
        const hasMountedRows = mountedSections[section.id] ?? isOpen;
        return (
          <section
            key={section.id}
            data-chat-section-id={section.id}
            aria-label={section.title}
            className="rounded-lg"
            onDragOver={(event) => over(event, section)}
            onDrop={(event) => drop(event, section)}
          >
            <div className={`group flex min-h-8 items-center rounded-md px-1.5 transition-colors ${target?.sectionId === section.id && !target.anchor ? "bg-brand/20 ring-1 ring-inset ring-brand" : ""}`}>
              <div
                className={`min-w-0 flex-1 cursor-pointer rounded-md ${dragged?.kind === "section" && dragged.id === section.id ? "opacity-50" : ""}`}
                title={!isFallback(section) ? t("chat-sections.sectionMoveHint") : undefined}
                draggable={!isFallback(section) && canOrganize}
                onDragStart={(event) => {
                  if (!isFallback(section)) startDrag(event, { kind: "section", id: section.id });
                }}
                onDragEnd={clearDrag}
                onContextMenu={(event) => {
                  if (isFallback(section) || !canOrganize) return;
                  event.preventDefault();
                  openDialog({ kind: "section", section });
                }}
              >
                <button
                  type="button"
                  className="flex min-h-8 w-full min-w-0 cursor-pointer items-center gap-1.5 rounded-md pl-1 text-left text-[10px] font-semibold tracking-widest text-muted uppercase transition-colors duration-200 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright motion-reduce:transition-none"
                  aria-expanded={isOpen}
                  aria-label={`${isFallback(section) ? section.kind === "favorites" ? t("chat-sections.favorites") : t("chat-sections.conversations") : section.title}${!isFallback(section) ? t("chat-sections.sectionEditHint") : ""}`}
                  onClick={() => {
                    const nextOpen = !isOpen;
                    const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
                    setMountedSections((current) => ({
                      ...current,
                      [section.id]: nextOpen || !reduceMotion,
                    }));
                    setExpanded((current) => ({ ...current, [section.id]: nextOpen }));
                  }}
                >
                  <ChevronRightRegular fontSize={14} className={`shrink-0 transition-transform duration-200 ease-out motion-reduce:transition-none ${isOpen ? "rotate-90" : ""}`} aria-hidden="true" />
                  <span className="truncate" title={section.title}>{isFallback(section) ? section.kind === "favorites" ? t("chat-sections.favorites") : t("chat-sections.conversations") : section.title}</span>
                </button>
              </div>
            </div>
            <div
              className={`grid transition-[grid-template-rows,opacity] duration-200 ease-out motion-reduce:transition-none ${isOpen ? "grid-rows-[1fr] opacity-100" : "grid-rows-[0fr] opacity-0"}`}
              aria-hidden={!isOpen}
              inert={!isOpen}
              onTransitionEnd={(event) => {
                if (event.target !== event.currentTarget || event.propertyName !== "grid-template-rows" || isOpen) return;
                setMountedSections((current) => ({ ...current, [section.id]: false }));
              }}
            >
              <div className="min-h-0 overflow-hidden px-3">
                {hasMountedRows && rows.map((chat) => {
                  const rowAnchor = (event: DragEvent) => {
                    const bounds = event.currentTarget.getBoundingClientRect();
                    return { chatId: chat.id, after: event.clientY > bounds.top + bounds.height / 2 };
                  };
                  const marker = target?.sectionId === section.id && target.anchor?.chatId === chat.id ? target.anchor : null;
                  return (
                    <div
                      key={chat.id}
                      className={`relative py-px ${dragged?.kind === "chat" && dragged.id === chat.id ? "opacity-50" : ""}`}
                      draggable={canOrganize}
                      onDragStart={(event) => {
                        startDrag(event, { kind: "chat", id: chat.id });
                      }}
                      onDragEnd={clearDrag}
                      onDragOver={(event) => {
                        if (section.kind === "conversations" || dragged?.kind !== "chat") return;
                        event.stopPropagation();
                        if (dragged.id === chat.id) setTarget(null);
                        else over(event, section, rowAnchor(event));
                      }}
                      onDrop={(event) => {
                        if (section.kind === "conversations" || dragged?.kind !== "chat") return;
                        event.stopPropagation();
                        drop(event, section, rowAnchor(event));
                      }}
                    >
                      {marker && <span className={`pointer-events-none absolute inset-x-2 z-1 h-0.5 rounded-full bg-brand-bright ${marker.after ? "bottom-0" : "top-0"}`} aria-hidden="true" />}
                      {renderChat(chat)}
                    </div>
                  );
                })}
                {hasMountedRows && rows.length === 0 && section.kind !== "conversations" && (
                  <p className="px-3 py-1.5 text-[11px] text-muted">
                    {fetchingChats && section.chatIds.length ? t("chat-sections.loadingChats")
                      : loading && sections === null ? t("chat-sections.loadingSections")
                        : section.chatIds.length || !canOrganize ? t("chat-sections.noVisibleChats") : t("chat-sections.dropChat")}
                  </p>
                )}
              </div>
            </div>
          </section>
        );
      })}
      {dialog && (
        <ChatSectionDialog
          key={dialog.kind}
          dialog={dialog}
          sections={dialog.kind === "section" ? available.filter((section) => !isFallback(section)) : available}
          saving={saving}
          issue={issue}
          onClose={closeDialog}
          onChange={(change) => void submit(change)}
          onAction={openDialog}
        />
      )}
    </div>
  );
}

function isFallback(section: ChatSection) {
  return section.id === "local:favorites" || section.id === "local:conversations";
}
