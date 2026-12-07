import { useLocale } from "../../i18n/LocaleProvider";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from "react";
import {
  AddRegular,
  ArrowClockwiseRegular,
  CheckmarkRegular,
  DeleteRegular,
  DismissRegular,
  PersonSubtractRegular,
  SpinnerIosRegular,
  TagRegular,
} from "@fluentui/react-icons";
import { UserProfileHoverTarget } from "../chat/UserProfileHoverCard";
import {
  createTeamTag, deleteTeamTag, fetchTeamMembers, fetchTeamTagMembers, fetchTeamTags, removeTeamTagMember, teamsIssue, updateTeamTag,
  type TeamMember, type TeamTag, type TeamTagMember,
} from "./teams";

export function TeamTagsDialog({ teamId, teamName, isArchived, onClose }: {
  teamId: string;
  teamName: string;
  isArchived: boolean;
  onClose: () => void;
}) {
  const { t } = useLocale();

  const dialogRef = useRef<HTMLDialogElement>(null);
  const [tags, setTags] = useState<TeamTag[]>([]);
  const [selectedTagId, setSelectedTagId] = useState("");
  const [members, setMembers] = useState<TeamTagMember[]>([]);
  const [membersCursor, setMembersCursor] = useState<string | null>(null);
  const [teamMembers, setTeamMembers] = useState<TeamMember[]>([]);
  const [teamMembersCursor, setTeamMembersCursor] = useState<string | null>(null);
  const [memberQuery, setMemberQuery] = useState("");
  const [selectedUserIds, setSelectedUserIds] = useState<string[]>([]);
  const [newName, setNewName] = useState("");
  const [editedName, setEditedName] = useState("");
  const [loading, setLoading] = useState(true);
  const [loadingMembers, setLoadingMembers] = useState(false);
  const [loadingTeamMembers, setLoadingTeamMembers] = useState(false);
  const [issue, setIssue] = useState("");
  const [pending, setPending] = useState("");
  const [confirmDeleteTag, setConfirmDeleteTag] = useState(false);
  const [confirmRemoveMember, setConfirmRemoveMember] = useState("");
  const previousFocus = useRef<HTMLElement | null>(null);

  useLayoutEffect(() => {
    previousFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    dialogRef.current?.showModal();
    return () => {
      dialogRef.current?.close();
      if (previousFocus.current?.isConnected) previousFocus.current.focus();
    };
  }, []);

  const selectedTag = tags.find((tag) => tag.id === selectedTagId) ?? null;
  const canManageSelectedTag = Boolean(selectedTag && !isArchived && (selectedTag.tagType == null || selectedTag.tagType === "standard"));
  const visibleTeamMembers = useMemo(() => teamMembers.filter((member) =>
    member.userId && !member.isIndirect && `${member.displayName} ${member.email ?? ""}`.toLocaleLowerCase().includes(memberQuery.trim().toLocaleLowerCase()),
  ), [memberQuery, teamMembers]);

  const loadTags = useCallback(async () => {
    setLoading(true);
    setIssue("");
    try {
      const result = await fetchTeamTags(teamId);
      setTags(result.items);
      setSelectedTagId((current) => result.items.some((tag) => tag.id === current) ? current : result.items[0]?.id ?? "");
      if (result.truncated) setIssue(t("team-tags.limited"));
    } catch (error) {
      setIssue(teamsIssue(error, t("team-tags.loadTagsError")).message);
    } finally {
      setLoading(false);
    }
  }, [teamId, t("team-tags.limited"), t("team-tags.loadTagsError")]);

  const loadTeamMembers = useCallback(async (cursor: string | null = null, append = false) => {
    setLoadingTeamMembers(true);
    if (!append) setIssue("");
    try {
      const page = await fetchTeamMembers(teamId, cursor);
      setTeamMembers((current) => append ? [...current, ...page.items] : page.items);
      setTeamMembersCursor(page.nextCursor);
    } catch (error) {
      setIssue(teamsIssue(error, t("team-tags.loadMembersError")).message);
    } finally {
      setLoadingTeamMembers(false);
    }
  }, [teamId, t("team-tags.loadMembersError")]);

  useEffect(() => {
    void loadTags();
    void loadTeamMembers();
  }, [loadTags, loadTeamMembers]);

  const loadTagMembers = useCallback(async (tagId: string, cursor: string | null = null, append = false) => {
    setLoadingMembers(true);
    setIssue("");
    try {
      const page = await fetchTeamTagMembers(teamId, tagId, cursor);
      setMembers((current) => append ? [...current, ...page.items] : page.items);
      setMembersCursor(page.nextCursor);
    } catch (error) {
      setIssue(teamsIssue(error, t("team-tags.loadTagPeopleError")).message);
    } finally {
      setLoadingMembers(false);
    }
  }, [teamId, t("team-tags.loadTagPeopleError")]);

  useEffect(() => {
    if (!selectedTagId) {
      setMembers([]);
      setMembersCursor(null);
      setEditedName("");
      return;
    }
    setEditedName(tags.find((tag) => tag.id === selectedTagId)?.displayName ?? "");
    void loadTagMembers(selectedTagId);
    setConfirmDeleteTag(false);
    setConfirmRemoveMember("");
  }, [loadTagMembers, selectedTagId, selectedTag?.displayName]);

  async function submitCreate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending || isArchived) return;
    setPending("create");
    setIssue("");
    try {
      const created = await createTeamTag(teamId, newName.trim(), selectedUserIds);
      setTags((current) => [...current, created]);
      setSelectedTagId(created.id);
      setNewName("");
      setSelectedUserIds([]);
    } catch (error) {
      setIssue(teamsIssue(error, t("team-tags.createError")).message);
    } finally {
      setPending("");
    }
  }

  async function saveName() {
    if (!selectedTag || pending || !canManageSelectedTag || !editedName.trim()) return;
    setPending("rename");
    setIssue("");
    try {
      const updated = await updateTeamTag(teamId, selectedTag.id, editedName.trim());
      setTags((current) => current.map((tag) => tag.id === updated.id ? updated : tag));
    } catch (error) {
      setIssue(teamsIssue(error, t("team-tags.renameError")).message);
    } finally {
      setPending("");
    }
  }

  async function removeTag() {
    if (!selectedTag || pending || !canManageSelectedTag) return;
    setPending("delete-tag");
    setIssue("");
    try {
      await deleteTeamTag(teamId, selectedTag.id);
      const remaining = tags.filter((tag) => tag.id !== selectedTag.id);
      setTags(remaining);
      setSelectedTagId(remaining[0]?.id ?? "");
      setMembers([]);
      setConfirmDeleteTag(false);
    } catch (error) {
      setIssue(teamsIssue(error, t("team-tags.deleteError")).message);
    } finally {
      setPending("");
    }
  }

  async function removeMember(member: TeamTagMember) {
    if (!selectedTag || pending || !canManageSelectedTag) return;
    setPending(`member:${member.id}`);
    setIssue("");
    try {
      await removeTeamTagMember(teamId, selectedTag.id, member.id);
      setMembers((current) => current.filter((item) => item.id !== member.id));
      setConfirmRemoveMember("");
      setTags((current) => current.map((tag) => tag.id === selectedTag.id && tag.memberCount != null
        ? { ...tag, memberCount: Math.max(0, tag.memberCount - 1) }
        : tag));
    } catch (error) {
      setIssue(teamsIssue(error, t("team-tags.removeMemberError")).message);
    } finally {
      setPending("");
    }
  }

  function toggleMember(userId: string) {
    setSelectedUserIds((current) => current.includes(userId)
      ? current.filter((id) => id !== userId)
      : current.length < 25 ? [...current, userId] : current);
  }

  return <dialog
    ref={dialogRef}
    className="fixed inset-0 m-auto max-h-[calc(100%-32px)] w-[min(720px,calc(100%-32px))] overflow-hidden rounded-[14px] border border-line bg-surface-1 text-app-text shadow-2xl [&::backdrop]:bg-message-change-dialog-backdrop-background"
    aria-labelledby="team-tags-title"
    onCancel={(event) => { event.preventDefault(); if (!pending) onClose(); }}
  >
    <header className="flex min-h-14 items-center gap-3 border-b border-line px-4 py-3">
      <TagRegular fontSize={17} className="shrink-0 text-brand-bright" />
      <div className="min-w-0 flex-1">
        <h2 id="team-tags-title" className="m-0 truncate text-sm font-semibold">{t("team-tags.title")}</h2>
        <p className="m-0 truncate text-xs text-muted">{teamName}</p>
      </div>
      <button type="button" className="grid size-8 place-items-center rounded-md text-muted hover:bg-surface-2 hover:text-app-text" aria-label={t("team-tags.close")} disabled={Boolean(pending)} onClick={onClose}><DismissRegular fontSize={16} /></button>
    </header>
    <div className="grid max-h-[min(690px,calc(100vh_-_96px))] gap-4 overflow-y-auto p-4 lg:grid-cols-[0.9fr_1.1fr]">
      <section className="flex min-w-0 flex-col gap-3">
        <div className="flex items-center justify-between gap-2">
          <h3 className="m-0 text-xs font-semibold">{t("team-tags.existing", { count: String(tags.length) })}</h3>
          <button type="button" className="inline-flex min-h-7 items-center gap-1 rounded-md border border-line px-2 text-xs text-muted hover:bg-surface-2 hover:text-app-text" aria-label={t("team-tags.refreshAria")} onClick={() => void loadTags()} disabled={loading || Boolean(pending)}><ArrowClockwiseRegular fontSize={12} /> {t("team-tags.refresh")}</button>
        </div>
        {loading ? <p className="m-0 flex items-center gap-2 text-xs text-muted"><SpinnerIosRegular fontSize={14} className="animate-spin" />{t("team-tags.loadingTags")}</p> : tags.length === 0 ? <p className="m-0 text-xs text-muted">{t("team-tags.noTags")}</p> : (
          <ul className="m-0 flex max-h-56 flex-col gap-1 overflow-y-auto p-0">
            {tags.map((tag) => <li key={tag.id}>
              <button type="button" className={`flex min-h-10 w-full items-center gap-2 rounded-md px-2 text-left text-xs ${tag.id === selectedTagId ? "bg-surface-2 text-app-text" : "text-muted hover:bg-surface-2 hover:text-app-text"}`} aria-pressed={tag.id === selectedTagId} onClick={() => setSelectedTagId(tag.id)}>
                <TagRegular fontSize={13} className="shrink-0" /><span className="min-w-0 flex-1 truncate">{tag.displayName}</span><span className="shrink-0 text-[10px]">{tag.memberCount ?? "—"}</span>
              </button>
            </li>)}
          </ul>
        )}
        {selectedTag && <div className="flex flex-col gap-2 rounded-md border border-line p-3">
          <label className="grid gap-1 text-[10px] font-medium text-muted">{t("team-tags.tagName")}
            <input value={editedName} onChange={(event) => setEditedName(event.target.value)} maxLength={40} disabled={Boolean(pending) || isArchived} className="min-h-8 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright disabled:opacity-60" />
          </label>
          <div className="flex flex-wrap items-center gap-2">
            <button type="button" className="inline-flex min-h-7 items-center gap-1 rounded-md border border-brand bg-brand px-2 text-[10px] font-semibold text-text-on-accent disabled:opacity-60" onClick={() => void saveName()} disabled={Boolean(pending) || !canManageSelectedTag || !editedName.trim() || editedName.trim() === selectedTag.displayName}>{pending === "rename" ? <SpinnerIosRegular fontSize={12} className="animate-spin" /> : <CheckmarkRegular fontSize={12} />}{t("team-tags.saveName")}</button>
            {!confirmDeleteTag ? <button type="button" className="inline-flex min-h-7 items-center gap-1 rounded-md border border-danger/30 px-2 text-[10px] text-danger hover:bg-danger/10 disabled:opacity-60" onClick={() => setConfirmDeleteTag(true)} disabled={Boolean(pending) || !canManageSelectedTag}><DeleteRegular fontSize={12} />{t("team-tags.deleteTag")}</button> : <>
              <span className="text-[10px] text-danger">{t("team-tags.permanentDelete")}</span>
              <button type="button" className="min-h-7 rounded-md border border-danger/30 px-2 text-[10px] text-danger disabled:opacity-60" onClick={() => void removeTag()} disabled={Boolean(pending) || !canManageSelectedTag}>{pending === "delete-tag" ? t("team-tags.deleting") : t("team-tags.confirm")}</button>
              <button type="button" className="min-h-7 rounded-md px-2 text-[10px] text-muted hover:bg-surface-2" onClick={() => setConfirmDeleteTag(false)} disabled={Boolean(pending)}>{t("team-tags.cancel")}</button>
            </>}
          </div>
          <h4 className="mb-0 mt-2 text-[10px] font-semibold">{t("team-tags.tagMembers", { count: String(selectedTag.memberCount ?? members.length) })}</h4>
          {loadingMembers && members.length === 0 ? <p className="m-0 text-xs text-muted">{t("team-tags.loadingPeople")}</p> : members.length === 0 ? <p className="m-0 text-xs text-muted">{t("team-tags.noPeople")}</p> : <ul className="m-0 flex max-h-36 flex-col gap-1 overflow-y-auto p-0">
            {members.map((member) => <li key={member.id} className="flex min-h-8 items-center gap-2 rounded-md bg-surface-1 px-2 text-xs">
              <UserProfileHoverTarget person={{ id: member.userId, displayName: member.displayName }}>{(hoverProps) => <span {...hoverProps} className="min-w-0 flex-1 cursor-pointer truncate">{member.displayName || member.userId}</span>}</UserProfileHoverTarget>
              {!confirmRemoveMember && canManageSelectedTag ? <button type="button" className="grid size-7 place-items-center rounded border border-line text-muted hover:border-danger/30 hover:text-danger" aria-label={t("team-tags.removePerson", { name: member.displayName || member.userId })} onClick={() => setConfirmRemoveMember(member.id)} disabled={Boolean(pending)}><PersonSubtractRegular fontSize={13} /></button> : confirmRemoveMember === member.id && canManageSelectedTag ? <>
                <button type="button" className="min-h-7 rounded border border-danger/30 px-2 text-[10px] text-danger" onClick={() => void removeMember(member)} disabled={Boolean(pending)}>{pending === `member:${member.id}` ? t("team-tags.removing") : t("team-tags.confirm")}</button>
                <button type="button" className="min-h-7 rounded px-1 text-[10px] text-muted" onClick={() => setConfirmRemoveMember("")} disabled={Boolean(pending)}>{t("team-tags.cancel")}</button>
              </> : null}
            </li>)}
          </ul>}
          {membersCursor && <button type="button" className="min-h-7 self-start rounded-md border border-line px-2 text-[10px] text-muted hover:bg-surface-2" onClick={() => void loadTagMembers(selectedTag.id, membersCursor, true)} disabled={loadingMembers}>{loadingMembers ? t("team-tags.loading") : t("team-tags.loadMore")}</button>}
          <p className="m-0 text-[10px] leading-4 text-muted">{t("team-tags.addExistingUnsupported")}</p>
        </div>}
      </section>
      <form className="flex min-w-0 flex-col gap-2 rounded-md border border-line p-3" onSubmit={(event) => void submitCreate(event)}>
        <h3 className="m-0 text-xs font-semibold">{t("team-tags.create")}</h3>
        <label className="grid gap-1 text-[10px] font-medium text-muted">{t("team-tags.nameLimit")}
          <input value={newName} onChange={(event) => setNewName(event.target.value)} maxLength={40} required disabled={Boolean(pending) || isArchived} className="min-h-8 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright disabled:opacity-60" />
        </label>
        <div className="flex items-center gap-2">
          <label className="min-w-0 flex-1">
            <span className="sr-only">{t("team-tags.filterMembers")}</span>
            <input value={memberQuery} onChange={(event) => setMemberQuery(event.target.value)} placeholder={t("team-tags.filterMembers")} disabled={Boolean(pending)} className="min-h-8 w-full rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" />
          </label>
          <span className="shrink-0 text-[10px] text-muted">{selectedUserIds.length}/25</span>
        </div>
        {loadingTeamMembers && teamMembers.length === 0 ? <p className="m-0 text-xs text-muted">{t("team-tags.loadingMembers")}</p> : <ul className="m-0 flex max-h-52 flex-col gap-0.5 overflow-y-auto p-0">
          {visibleTeamMembers.map((member) => <li key={member.userId}>
            <label className="flex min-h-8 items-center gap-2 rounded px-1.5 text-xs hover:bg-surface-2">
              <input type="checkbox" checked={selectedUserIds.includes(member.userId!)} onChange={() => toggleMember(member.userId!)} disabled={Boolean(pending) || isArchived || (!selectedUserIds.includes(member.userId!) && selectedUserIds.length >= 25)} />
              <span className="min-w-0 flex-1 truncate">{member.displayName}</span><span className="min-w-0 max-w-32 truncate text-[10px] text-muted">{member.email}</span>
            </label>
          </li>)}
          {visibleTeamMembers.length === 0 && <li className="px-1.5 py-2 text-xs text-muted">{t("team-tags.noMembers")}</li>}
        </ul>}
        {teamMembersCursor && <button type="button" className="min-h-7 self-start rounded-md border border-line px-2 text-[10px] text-muted hover:bg-surface-2" onClick={() => void loadTeamMembers(teamMembersCursor, true)} disabled={loadingTeamMembers || Boolean(pending)}>{loadingTeamMembers ? t("team-tags.loading") : t("team-tags.loadMoreMembers")}</button>}
        <p className="m-0 text-[10px] leading-4 text-muted">{t("team-tags.createLimit")}</p>
        {issue && <p className="m-0 text-xs text-danger" role="alert">{issue}</p>}
        {isArchived && <p className="m-0 text-xs text-muted">{t("team-tags.archivedReadOnly")}</p>}
        <button type="submit" className="inline-flex min-h-8 items-center justify-center gap-1.5 self-start rounded-md border border-brand bg-brand px-3 text-xs font-semibold text-text-on-accent disabled:opacity-60" disabled={Boolean(pending) || isArchived || !newName.trim() || !selectedUserIds.length || selectedUserIds.length > 25}>
          {pending === "create" ? <SpinnerIosRegular fontSize={13} className="animate-spin" /> : <AddRegular fontSize={13} />}{pending === "create" ? t("team-tags.creating") : t("team-tags.create")}
        </button>
      </form>
    </div>
  </dialog>;
}
