import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { readAppError } from "../../lib/app-error";
import { hydrateSectionSnapshot } from "./chat-sections-model";

export type ChatSection = {
  id: string;
  title: string;
  kind: "favorites" | "custom" | "conversations";
  expanded: boolean;
  chatIds: string[];
};

export type ChatAnchor = { chatId: string; after: boolean };

export type SectionChange =
  | { kind: "create"; name: string }
  | { kind: "rename"; sectionId: string; name: string }
  | { kind: "delete"; sectionId: string }
  | { kind: "moveSection"; sectionId: string; targetId: string }
  | { kind: "moveChat"; chatId: string; sectionId: string | null; anchor?: ChatAnchor };

export function useChatSections(remoteEnabled: boolean, cacheEnabled = remoteEnabled, initialSections: ChatSection[] | null = null) {
  const [sections, setSections] = useState<ChatSection[] | null>(initialSections);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [issue, setIssue] = useState("");
  const requestId = useRef(0);
  const writing = useRef(false);
  const sectionsRef = useRef<ChatSection[] | null>(initialSections);
  const commitSections = useCallback((next: ChatSection[] | null) => {
    sectionsRef.current = next;
    setSections(next);
  }, []);

  const refresh = useCallback(async () => {
    if (!remoteEnabled || writing.current) return;
    const id = ++requestId.current;
    setLoading(true);
    setIssue("");
    try {
      const updated = await invoke<ChatSection[]>("list_chat_sections");
      if (id === requestId.current) commitSections(updated);
    } catch (error) {
      if (id === requestId.current) setIssue(readAppError(error, "Não foi possível carregar as seções.").message);
    } finally {
      if (id === requestId.current) setLoading(false);
    }
  }, [commitSections, remoteEnabled]);

  useEffect(() => {
    let active = true;
    if (cacheEnabled) {
      void invoke<ChatSection[] | null>("get_cached_chat_sections").then((cached) => {
        if (!active) return;
        const hydrated = hydrateSectionSnapshot(sectionsRef.current, cached);
        if (hydrated !== sectionsRef.current) commitSections(hydrated);
      }).catch(() => {});
      if (remoteEnabled) void refresh();
    }
    else {
      commitSections(null);
      setIssue("");
      setLoading(false);
      setSaving(false);
    }
    return () => {
      active = false;
      requestId.current += 1;
    };
  }, [cacheEnabled, commitSections, remoteEnabled, refresh]);

  const change = useCallback(async (edit: SectionChange) => {
    if (!remoteEnabled || writing.current) return false;
    writing.current = true;
    const id = ++requestId.current;
    const previous = sections;
    const optimistic = previous ? applyOptimisticChange(previous, edit) : null;
    if (optimistic) commitSections(optimistic);
    setLoading(false);
    setSaving(true);
    setIssue("");
    try {
      const updated = await invoke<ChatSection[]>("change_chat_sections", { change: edit });
      if (id !== requestId.current) return false;
      commitSections(updated);
      return true;
    } catch (error) {
      if (id === requestId.current) {
        if (optimistic && previous) commitSections(previous);
        setIssue(readAppError(error, "Não foi possível salvar a alteração.").message);
      }
      return false;
    } finally {
      writing.current = false;
      if (id === requestId.current) setSaving(false);
    }
  }, [commitSections, remoteEnabled, sections]);

  const clearIssue = useCallback(() => setIssue(""), []);
  return { sections, loading, saving, issue, refresh, change, clearIssue };
}

export type ChatSectionsState = ReturnType<typeof useChatSections>;

function applyOptimisticChange(sections: ChatSection[], change: SectionChange): ChatSection[] | null {
  switch (change.kind) {
    case "create":
      return null;
    case "rename":
      return sections.map((section) => section.id === change.sectionId
        ? { ...section, title: change.name.trim() }
        : section);
    case "delete":
      return sections.filter((section) => section.id !== change.sectionId);
    case "moveSection": {
      const from = sections.findIndex((section) => section.id === change.sectionId);
      const to = sections.findIndex((section) => section.id === change.targetId);
      if (from < 0 || to < 0 || from === to) return null;
      const next = [...sections];
      const [moved] = next.splice(from, 1);
      next.splice(to, 0, moved);
      return next;
    }
    case "moveChat": {
      const next = sections.map((section) => ({
        ...section,
        chatIds: section.chatIds.filter((id) => id !== change.chatId),
      }));
      if (change.sectionId === null) return next;
      const target = next.find((section) => section.id === change.sectionId);
      if (!target) return null;
      const anchorIndex = change.anchor
        ? target.chatIds.indexOf(change.anchor.chatId)
        : -1;
      const insertAt = anchorIndex < 0
        ? target.chatIds.length
        : anchorIndex + Number(change.anchor?.after ?? false);
      target.chatIds.splice(insertAt, 0, change.chatId);
      return next;
    }
  }
}
