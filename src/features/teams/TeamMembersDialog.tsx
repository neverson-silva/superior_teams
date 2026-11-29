import { useLocale } from "../../i18n/LocaleProvider";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  BuildingRegular,
  CheckmarkRegular,
  DismissRegular,
  ErrorCircleRegular,
  LinkDismissRegular,
  PeopleRegular,
  PersonAddRegular,
  PersonSubtractRegular,
  SearchRegular,
  ShieldCheckmarkRegular,
  SpinnerIosRegular,
} from "@fluentui/react-icons";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { ProfilePhoto } from "../../components/ProfilePhoto";
import { UserProfileHoverTarget } from "../chat/UserProfileHoverCard";

import {
  addChannelMember, addTeamMember, fetchChannelMembers, fetchSharedChannelAllowedMembers, fetchSharedChannelTeams, fetchTeamMembers, inviteTeamGuest, promoteChannelMember, promoteTeamMember, removeChannelMember, removeTeamMember, searchTeamDirectory, teamsIssue, unshareChannelFromTeam,
  type AuthIssue, type SharedChannelAllowedMemberPage, type SharedChannelTeamPage, type TeamDirectoryPerson, type TeamMember, type TeamMemberPage,
} from "./teams";

export function TeamMembersDialog({
  teamId,
  teamName,
  isArchived,
  onClose,
}: {
  teamId: string;
  teamName: string;
  isArchived: boolean;
  onClose: () => void;
}) {
  const { t } = useLocale();

  const loadPage = useCallback((cursor: string | null) => fetchTeamMembers(teamId, cursor), [teamId]);
  const searchPeople = useCallback(searchTeamDirectory, []);
  const addPerson = useCallback((person: TeamDirectoryPerson) => addTeamMember(teamId, person.id), [teamId]);
  const inviteGuestPerson = useCallback((email: string) => inviteTeamGuest(teamId, email), [teamId]);
  const promotePerson = useCallback((membershipId: string) => promoteTeamMember(teamId, membershipId), [teamId]);
  const removePerson = useCallback((membershipId: string) => removeTeamMember(teamId, membershipId), [teamId]);
  return <MembersDialog
    title={t("team-members.teamMembers")}
    subtitle={teamName}
    onClose={onClose}
    loadPage={loadPage}
    allowManagement={!isArchived}
    searchPeople={searchPeople}
    addPerson={addPerson}
    inviteGuestPerson={isArchived ? undefined : inviteGuestPerson}
    promotePerson={isArchived ? undefined : promotePerson}
    removePerson={isArchived ? undefined : removePerson}
    managementTitle={t("team-members.addToTeam")}
    searchPeopleLabel={t("team-members.searchTeam")}
    alreadyMemberLabel={t("team-members.alreadyMember")}
    removeScope={t("team-members.teamScope")}
    allowManualUpn={!isArchived}
    manualUpnDescription={t("team-members.manualTeam")}
  />;
}

export function ChannelMembersDialog({
  teamId,
  channelId,
  channelName,
  membershipType,
  onClose,
}: {
  teamId: string;
  channelId: string;
  channelName: string;
  membershipType: string;
  onClose: () => void;
}) {
  const { t } = useLocale();

  const loadPage = useCallback((cursor: string | null) => fetchChannelMembers(teamId, channelId, cursor), [teamId, channelId]);
  const canManage = membershipType === "private" || membershipType === "shared";
  const searchPeople = useCallback(searchTeamDirectory, []);
  const addPerson = useCallback((person: TeamDirectoryPerson) => addChannelMember(teamId, channelId, person.id), [teamId, channelId]);
  const promotePerson = useCallback((membershipId: string) => promoteChannelMember(teamId, channelId, membershipId), [teamId, channelId]);
  const removePerson = useCallback((membershipId: string) => removeChannelMember(teamId, channelId, membershipId), [teamId, channelId]);
  return <MembersDialog
    title={t("team-members.channelMembers")}
    subtitle={channelName}
    onClose={onClose}
    loadPage={loadPage}
    allowManagement={canManage}
    searchPeople={canManage ? searchPeople : undefined}
    addPerson={canManage ? addPerson : undefined}
    promotePerson={canManage ? promotePerson : undefined}
    removePerson={canManage ? removePerson : undefined}
    managementTitle={t("team-members.addToChannel")}
    searchPeopleLabel={t("team-members.searchChannel")}
    alreadyMemberLabel={t("team-members.hasAccess")}
    removeScope={membershipType === "shared" ? t("team-members.directChannelScope") : t("team-members.channelScope")}
    managementNote={membershipType === "shared" ? t("team-members.sharedAccessNote") : undefined}
    allowManualUpn={membershipType === "shared"}
    manualUpnDescription={t("team-members.manualChannel")}
    standardChannelNotice={membershipType === "standard"}
    topContent={membershipType === "shared" ? <SharedChannelTeamsPanel teamId={teamId} channelId={channelId} /> : undefined}
  />;
}

function SharedChannelTeamsPanel({ teamId, channelId }: { teamId: string; channelId: string }) {
  const { t } = useLocale();

  const [items, setItems] = useState<SharedChannelTeamPage["items"]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [issue, setIssue] = useState<AuthIssue | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [isLoadingMore, setIsLoadingMore] = useState(false);
  const [confirmingTeamId, setConfirmingTeamId] = useState<string | null>(null);
  const [savingTeamId, setSavingTeamId] = useState<string | null>(null);
  const [expandedTeamId, setExpandedTeamId] = useState<string | null>(null);
  const [allowedMembers, setAllowedMembers] = useState<Record<string, SharedChannelAllowedMemberPage>>({});
  const [loadingMembersId, setLoadingMembersId] = useState<string | null>(null);
  const [memberIssue, setMemberIssue] = useState<AuthIssue | null>(null);
  const requestId = useRef(0);
  const load = useCallback(async (nextCursor: string | null, append: boolean) => {
    const id = ++requestId.current;
    if (append) setIsLoadingMore(true);
    else setIsLoading(true);
    setIssue(null);
    try {
      const page = await fetchSharedChannelTeams(teamId, channelId, nextCursor);
      if (requestId.current !== id) return;
      setItems((current) => append ? [...current, ...page.items] : page.items);
      setCursor(page.nextCursor);
    } catch (error) {
      if (requestId.current === id) setIssue(teamsIssue(error, t("team-members.loadTeamsError")));
    } finally {
      if (requestId.current === id) {
        setIsLoading(false);
        setIsLoadingMore(false);
      }
    }
  }, [channelId, teamId, t("team-members.loadTeamsError")]);

  const unshare = useCallback(async (sharedTeamId: string) => {
    setSavingTeamId(sharedTeamId);
    setIssue(null);
    try {
      await unshareChannelFromTeam(teamId, channelId, sharedTeamId);
      setItems((current) => current.filter((item) => item.id !== sharedTeamId));
      setAllowedMembers((current) => {
        const next = { ...current };
        delete next[sharedTeamId];
        return next;
      });
      setExpandedTeamId((current) => current === sharedTeamId ? null : current);
      setConfirmingTeamId(null);
    } catch (error) {
      setIssue(teamsIssue(error, t("team-members.unshareError")));
    } finally {
      setSavingTeamId(null);
    }
  }, [channelId, teamId, t("team-members.unshareError")]);

  const loadAllowedMembers = useCallback(async (sharedTeamId: string, cursor: string | null = null) => {
    setLoadingMembersId(sharedTeamId);
    setMemberIssue(null);
    try {
      const page = await fetchSharedChannelAllowedMembers(teamId, channelId, sharedTeamId, cursor);
      setAllowedMembers((current) => ({
        ...current,
        [sharedTeamId]: cursor
          ? { items: [...(current[sharedTeamId]?.items ?? []), ...page.items], nextCursor: page.nextCursor }
          : page,
      }));
    } catch (error) {
      setMemberIssue(teamsIssue(error, t("team-members.loadAllowedError")));
    } finally {
      setLoadingMembersId(null);
    }
  }, [channelId, teamId, t("team-members.loadAllowedError")]);

  useEffect(() => {
    void load(null, false);
    return () => { requestId.current += 1; };
  }, [load]);

  return <section className="mx-4 mb-3 grid gap-1.5 rounded-md border border-line bg-surface-0 p-3" aria-label={t("team-members.sharedTeams")}>
    <h3 className="m-0 flex items-center gap-1.5 text-[11px] font-semibold text-app-text"><BuildingRegular fontSize={13} />{t("team-members.linkedTeams")}</h3>
    {isLoading && <p className="m-0 text-[10px] text-muted" role="status">{t("team-members.loadingTeams")}</p>}
    {issue && <p className="m-0 text-[10px] text-danger" role="alert">{issue.message} <button type="button" className="text-brand-bright hover:underline" onClick={() => void load(null, false)}>{t("team-members.retry")}</button></p>}
    {!isLoading && !issue && items.length === 0 && <p className="m-0 text-[10px] text-muted">{t("team-members.noLinkedTeams")}</p>}
    {items.length > 0 && <ul className="m-0 grid max-h-48 gap-1 overflow-auto p-0">
      {items.map((team) => <li key={`${team.tenantId ?? "tenant"}:${team.id}`} className="grid gap-1 text-[10px]">
        <div className="flex min-h-7 items-center gap-2">
          <span className="min-w-0 flex-1 truncate text-app-text">{team.displayName ?? t("team-members.unnamedTeam")}</span>
          <button type="button" className="min-h-7 shrink-0 rounded px-2 text-brand-bright hover:bg-surface-2 disabled:opacity-60" aria-expanded={expandedTeamId === team.id} onClick={() => {
            const expanding = expandedTeamId !== team.id;
            setExpandedTeamId(expanding ? team.id : null);
            setMemberIssue(null);
            if (expanding && !allowedMembers[team.id] && loadingMembersId === null) void loadAllowedMembers(team.id);
          }} disabled={loadingMembersId !== null}>{expandedTeamId === team.id ? t("team-members.hideMembers") : t("team-members.viewMembers")}</button>
          {team.isHostTeam
            ? <span className="shrink-0 rounded-full bg-surface-2 px-2 py-1 text-[9px] text-muted">{t("team-members.host")}</span>
            : <button type="button" aria-label={t("team-members.removeTeamAccess", { team: team.displayName ?? t("team-members.genericTeam") })} className="inline-flex min-h-7 items-center gap-1 rounded border border-line px-2 text-muted hover:bg-surface-2 disabled:opacity-60" onClick={() => setConfirmingTeamId((current) => current === team.id ? null : team.id)} disabled={savingTeamId !== null}>
              <LinkDismissRegular fontSize={12} />{t("team-members.removeLink")}
            </button>}
        </div>
        {expandedTeamId === team.id && <div className="grid gap-1 rounded bg-surface-1 p-2 text-muted">
          <p className="m-0">{t("team-members.linkedMembersHelp")}</p>
          {loadingMembersId === team.id && <span role="status">{t("team-members.loadingMembers")}</span>}
          {memberIssue && <p className="m-0 text-danger" role="alert">{memberIssue.message} <button type="button" className="text-brand-bright hover:underline" onClick={() => void loadAllowedMembers(team.id)}>{t("team-members.retry")}</button></p>}
          {allowedMembers[team.id]?.items.length === 0 && loadingMembersId !== team.id && !memberIssue && <span>{t("team-members.noGraphMembers")}</span>}
          {Boolean(allowedMembers[team.id]?.items.length) && <ul className="m-0 grid max-h-28 gap-1 overflow-auto p-0">
            {allowedMembers[team.id].items.map((member) => <li key={member.membershipId} className="flex min-h-6 items-center gap-2">
              <span className="min-w-0 flex-1 truncate text-app-text">{member.displayName ?? member.email ?? t("team-members.unnamedUser")}</span>
              {member.email && member.displayName && <span className="min-w-0 truncate">{member.email}</span>}
              {member.roles.includes("owner") && <span className="shrink-0 rounded-full bg-surface-2 px-2 py-0.5 text-[9px]">{t("team-members.owner")}</span>}
            </li>)}
          </ul>}
          {allowedMembers[team.id]?.nextCursor && <button type="button" className="min-h-7 justify-self-start rounded border border-line px-2 text-[10px] text-muted hover:bg-surface-2 disabled:opacity-60" onClick={() => void loadAllowedMembers(team.id, allowedMembers[team.id].nextCursor)} disabled={loadingMembersId !== null}>{t("team-members.loadMoreMembers")}</button>}
        </div>}
        {confirmingTeamId === team.id && !team.isHostTeam && <div className="flex flex-wrap items-center gap-2 rounded bg-surface-1 p-2 text-muted">
          <span className="min-w-0 flex-1">{t("team-members.unshareWarning")}</span>
          <button type="button" className="min-h-7 rounded border border-line px-2 text-app-text hover:bg-surface-2 disabled:opacity-60" onClick={() => void unshare(team.id)} disabled={savingTeamId !== null}>
            {savingTeamId === team.id ? t("team-members.removing") : t("team-members.confirmRemoval")}
          </button>
          <button type="button" className="min-h-7 rounded px-2 hover:bg-surface-2 disabled:opacity-60" onClick={() => setConfirmingTeamId(null)} disabled={savingTeamId !== null}>{t("team-members.cancel")}</button>
        </div>}
      </li>)}
    </ul>}
    {cursor && <button type="button" className="min-h-7 justify-self-start rounded border border-line px-2 text-[10px] text-muted hover:bg-surface-2 disabled:opacity-60" onClick={() => void load(cursor, true)} disabled={isLoadingMore}>{isLoadingMore ? t("team-members.loading") : t("team-members.loadMoreTeams")}</button>}
  </section>;
}

function MembersDialog({
  title,
  subtitle,
  onClose,
  loadPage,
  allowManagement = false,
  searchPeople,
  addPerson,
  inviteGuestPerson,
  promotePerson,
  removePerson,
  managementTitle,
  searchPeopleLabel,
  alreadyMemberLabel,
  removeScope,
  managementNote,
  standardChannelNotice = false,
  allowManualUpn = false,
  manualUpnDescription,
  topContent,
}: {
  title: string;
  subtitle: string;
  onClose: () => void;
  loadPage: (cursor: string | null) => Promise<TeamMemberPage>;
  allowManagement?: boolean;
  searchPeople?: (query: string) => Promise<TeamDirectoryPerson[]>;
  addPerson?: (person: TeamDirectoryPerson) => Promise<TeamMember>;
  inviteGuestPerson?: (email: string) => Promise<TeamMember>;
  promotePerson?: (membershipId: string) => Promise<TeamMember>;
  removePerson?: (membershipId: string) => Promise<void>;
  managementTitle?: string;
  searchPeopleLabel?: string;
  alreadyMemberLabel?: string;
  removeScope?: string;
  managementNote?: string;
  standardChannelNotice?: boolean;
  allowManualUpn?: boolean;
  manualUpnDescription?: string;
  topContent?: ReactNode;
}) {
  const { t } = useLocale();

  const resolvedManagementTitle = managementTitle ?? t("team-members.addToTeam");
  const resolvedSearchPeopleLabel = searchPeopleLabel ?? t("team-members.searchByNameEmail");
  const resolvedAlreadyMemberLabel = alreadyMemberLabel ?? t("team-members.alreadyMember");
  const resolvedRemoveScope = removeScope ?? t("team-members.teamScope");
  const [members, setMembers] = useState<TeamMember[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [issue, setIssue] = useState<AuthIssue | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [isLoadingMore, setIsLoadingMore] = useState(false);
  const [directoryQuery, setDirectoryQuery] = useState("");
  const [guestInviteConfirmationFor, setGuestInviteConfirmationFor] = useState<string | null>(null);
  const [directoryPeople, setDirectoryPeople] = useState<TeamDirectoryPerson[]>([]);
  const [directoryIssue, setDirectoryIssue] = useState<AuthIssue | null>(null);
  const [isSearchingDirectory, setIsSearchingDirectory] = useState(false);
  const [isAddingDirectoryPerson, setIsAddingDirectoryPerson] = useState<string | null>(null);
  const [removeTarget, setRemoveTarget] = useState<string | null>(null);
  const [ownerTarget, setOwnerTarget] = useState<string | null>(null);
  const [isPromotingMember, setIsPromotingMember] = useState<string | null>(null);
  const [isRemovingMember, setIsRemovingMember] = useState<string | null>(null);
  const requestId = useRef(0);
  const onCloseRef = useRef(onClose);
  const dialogRef = useRef<HTMLElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const focusRef = useRef<HTMLButtonElement>(null);
  onCloseRef.current = onClose;
  const filteredMembers = members.filter((member) =>
    `${member.displayName} ${member.email ?? ""}`.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()),
  );
  const normalizedManualUpn = directoryQuery.trim();
  const manualUpnAlreadySuggested = directoryPeople.some((person) =>
    [person.mail, person.userPrincipalName].some((value) => value?.toLocaleLowerCase() === normalizedManualUpn.toLocaleLowerCase()),
  );
  const manualUpnAlreadyMember = members.some((member) =>
    [member.email, member.userId].some((value) => value?.toLocaleLowerCase() === normalizedManualUpn.toLocaleLowerCase()),
  );
  const virtualizer = useVirtualizer({
    count: filteredMembers.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 48,
    overscan: 6,
  });

  const load = useCallback(async (nextCursor: string | null, append: boolean) => {
    const id = ++requestId.current;
    if (append) setIsLoadingMore(true);
    else {
      setIsLoading(true);
      setMembers([]);
    }
    setIssue(null);
    try {
      const page: TeamMemberPage = await loadPage(nextCursor);
      if (requestId.current !== id) return;
      setMembers((current) => append ? [...current, ...page.items] : page.items);
      setCursor(page.nextCursor);
    } catch (error) {
      if (requestId.current === id) setIssue(teamsIssue(error, t("team-members.loadMembersError")));
    } finally {
      if (requestId.current === id) {
        setIsLoading(false);
        setIsLoadingMore(false);
      }
    }
  }, [loadPage, t("team-members.loadMembersError")]);

  useEffect(() => {
    void load(null, false);
    const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    focusRef.current?.focus();
    return () => {
      requestId.current += 1;
      if (previousFocus?.isConnected) previousFocus.focus();
    };
  }, [load]);

  useEffect(() => {
    if (!searchPeople || directoryQuery.trim().length < 2) {
      setDirectoryPeople([]);
      setDirectoryIssue(null);
      setIsSearchingDirectory(false);
      return;
    }
    let active = true;
    setIsSearchingDirectory(true);
    const timeout = window.setTimeout(() => {
      void searchPeople(directoryQuery.trim()).then(
        (people) => { if (active) { setDirectoryPeople(people); setDirectoryIssue(null); } },
        (error: unknown) => { if (active) { setDirectoryPeople([]); setDirectoryIssue(teamsIssue(error, t("team-members.directoryError"))); } },
      ).finally(() => { if (active) setIsSearchingDirectory(false); });
    }, 250);
    return () => { active = false; window.clearTimeout(timeout); };
  }, [directoryQuery, searchPeople, t("team-members.directoryError")]);

  const handleAddPerson = async (person: TeamDirectoryPerson) => {
    if (!addPerson || isAddingDirectoryPerson) return;
    setIsAddingDirectoryPerson(person.id);
    setDirectoryIssue(null);
    try {
      const added = await addPerson(person);
      setMembers((current) => current.some((member) => member.membershipId === added.membershipId)
        ? current
        : [...current, added]);
      setDirectoryQuery("");
      setDirectoryPeople([]);
    } catch (error) {
      setDirectoryIssue(teamsIssue(error, t("team-members.addMemberError")));
    } finally {
      setIsAddingDirectoryPerson(null);
    }
  };

  const handleInviteGuest = async (email: string) => {
    if (!inviteGuestPerson || isAddingDirectoryPerson) return;
    setIsAddingDirectoryPerson(email);
    setDirectoryIssue(null);
    try {
      const added = await inviteGuestPerson(email);
      setMembers((current) => current.some((member) => member.membershipId === added.membershipId)
        ? current
        : [...current, added]);
      setDirectoryQuery("");
      setDirectoryPeople([]);
      setGuestInviteConfirmationFor(null);
    } catch (error) {
      setDirectoryIssue(teamsIssue(error, t("team-members.inviteError")));
    } finally {
      setIsAddingDirectoryPerson(null);
    }
  };

  const handleRemoveMember = async (member: TeamMember) => {
    if (!removePerson || isRemovingMember) return;
    setIsRemovingMember(member.membershipId);
    setDirectoryIssue(null);
    try {
      await removePerson(member.membershipId);
      setMembers((current) => current.filter((item) => item.membershipId !== member.membershipId));
      setRemoveTarget(null);
    } catch (error) {
      setDirectoryIssue(teamsIssue(error, t("team-members.removeMemberError")));
      setRemoveTarget(null);
    } finally {
      setIsRemovingMember(null);
    }
  };

  const handlePromoteMember = async (member: TeamMember) => {
    if (!promotePerson || isPromotingMember) return;
    setIsPromotingMember(member.membershipId);
    setDirectoryIssue(null);
    try {
      const updated = await promotePerson(member.membershipId);
      setMembers((current) => current.map((item) => item.membershipId === updated.membershipId ? updated : item));
      setOwnerTarget(null);
    } catch (error) {
      setDirectoryIssue(teamsIssue(error, t("team-members.changeRoleError")));
      setOwnerTarget(null);
    } finally {
      setIsPromotingMember(null);
    }
  };

  const handleDialogKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key === "Escape") {
      event.stopPropagation();
      onCloseRef.current();
      return;
    }
    if (event.key !== "Tab") return;

    const focusable = dialogRef.current?.querySelectorAll<HTMLElement>(
      'button:not([disabled]), input:not([disabled]), [href], [tabindex]:not([tabindex="-1"])',
    );
    if (!focusable?.length) {
      event.preventDefault();
      dialogRef.current?.focus();
      return;
    }

    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (!dialogRef.current?.contains(document.activeElement)) {
      event.preventDefault();
      (event.shiftKey ? last : first).focus();
    } else if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-overlay-modal p-4" onMouseDown={(event) => {
      if (event.target === event.currentTarget) onClose();
    }}>
      <section ref={dialogRef} className="flex max-h-[min(680px,86vh)] w-[min(520px,100%)] min-h-[280px] flex-col overflow-hidden rounded-xl border border-line bg-surface-1 shadow-panel focus:outline-none" role="dialog" aria-modal="true" aria-labelledby="team-members-title" tabIndex={-1} onKeyDown={handleDialogKeyDown}>
        <header className="flex shrink-0 items-center gap-3 border-b border-line px-4 py-3">
          <span className="grid size-9 shrink-0 place-items-center rounded-full bg-brand-wash text-brand-bright"><PeopleRegular fontSize={17} /></span>
          <div className="min-w-0 flex-1">
            <h2 id="team-members-title" className="m-0 truncate text-sm font-semibold text-app-text">{title}</h2>
            <p className="m-0 truncate text-xs text-muted" title={subtitle}>{subtitle}</p>
          </div>
          <button ref={focusRef} type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label={t("team-members.closeDialog", { title: title.toLocaleLowerCase() })} onClick={onClose}><DismissRegular fontSize={16} /></button>
        </header>
        {topContent}
        <label className="mx-4 my-3 flex min-h-9 items-center gap-2 rounded-md border border-line bg-surface-2 px-2.5 text-muted focus-within:border-brand">
          <SearchRegular fontSize={14} aria-hidden="true" />
          <input className="min-w-0 flex-1 bg-transparent text-xs text-app-text outline-none placeholder:text-muted" value={query} onChange={(event) => setQuery(event.target.value)} placeholder={t("team-members.searchMember")} aria-label={t("team-members.searchMembersAria")} />
        </label>
        {standardChannelNotice && <p className="mx-4 mb-3 rounded-md border border-line bg-surface-0 px-3 py-2 text-[11px] leading-4 text-muted">{t("team-members.standardNotice")}</p>}
        {searchPeople && addPerson && allowManagement && (
          <section className="mx-4 mb-3 grid gap-2 rounded-md border border-line bg-surface-0 p-3" aria-label={resolvedManagementTitle}>
            <label className="flex items-center gap-2 text-xs font-medium text-app-text"><PersonAddRegular fontSize={14} /> {resolvedManagementTitle}</label>
            <input className="min-h-9 rounded-md border border-line bg-surface-1 px-3 text-xs text-app-text outline-none placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" value={directoryQuery} onChange={(event) => setDirectoryQuery(event.target.value)} placeholder={t("team-members.searchByNameEmail")} aria-label={resolvedSearchPeopleLabel} />
            {isSearchingDirectory && <p className="m-0 text-[11px] text-muted" role="status">{t("team-members.searchingDirectory")}</p>}
            {directoryIssue && <p className="m-0 text-[11px] text-danger" role="alert">{directoryIssue.message}</p>}
            {directoryPeople.length > 0 && <ul className="m-0 grid max-h-36 list-none gap-1 overflow-auto p-0">
              {directoryPeople.map((person) => {
                const identity = person.mail ?? person.userPrincipalName;
                const alreadyMember = members.some((member) => member.userId?.toLocaleLowerCase() === person.id.toLocaleLowerCase());
                return <li key={person.id} className="flex min-h-9 items-center gap-2 rounded px-2 hover:bg-surface-2">
                  <UserProfileHoverTarget person={{ id: person.id, displayName: person.displayName }}>{(hoverProps) => <span {...hoverProps} className="min-w-0 flex-1 cursor-pointer"><span className="block truncate text-xs text-app-text">{person.displayName ?? identity ?? t("team-members.directoryPerson")}</span>{identity && <span className="block truncate text-[10px] text-muted">{identity}</span>}</span>}</UserProfileHoverTarget>
                  <button type="button" className="inline-flex min-h-7 shrink-0 items-center gap-1 rounded border border-line px-2 text-[10px] text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={alreadyMember || isAddingDirectoryPerson !== null} onClick={() => void handleAddPerson(person)}>
                    {alreadyMember ? <><CheckmarkRegular fontSize={12} /> {resolvedAlreadyMemberLabel}</> : isAddingDirectoryPerson === person.id ? <><SpinnerIosRegular fontSize={12} className="animate-spin" /> {t("team-members.adding")}</> : <><PersonAddRegular fontSize={12} /> {t("team-members.add")}</>}
                  </button>
                </li>;
              })}
            </ul>}
            {!isSearchingDirectory && !directoryIssue && directoryQuery.trim().length >= 2 && directoryPeople.length === 0 && <p className="m-0 text-[11px] text-muted">{t("team-members.noPersonFound")}</p>}
            {allowManualUpn && isPlausibleUpn(normalizedManualUpn) && !manualUpnAlreadySuggested && <div className="flex flex-wrap items-center justify-between gap-2 rounded border border-line px-2 py-1.5">
              <p className="m-0 min-w-0 flex-1 text-[10px] leading-4 text-muted">{manualUpnDescription ?? t("team-members.manualSharedDefault")}</p>
              <button type="button" className="inline-flex min-h-7 shrink-0 items-center gap-1 rounded border border-line px-2 text-[10px] text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={isAddingDirectoryPerson !== null || manualUpnAlreadyMember} onClick={() => void handleAddPerson({ id: normalizedManualUpn, displayName: null, mail: normalizedManualUpn, userPrincipalName: normalizedManualUpn })}>
                {manualUpnAlreadyMember ? <><CheckmarkRegular fontSize={12} /> {t("team-members.alreadyMemberShort")}</> : isAddingDirectoryPerson === normalizedManualUpn ? <><SpinnerIosRegular fontSize={12} className="animate-spin" /> {t("team-members.adding")}</> : <><PersonAddRegular fontSize={12} /> {t("team-members.addByUpn")}</>}
              </button>
            </div>}
            {inviteGuestPerson && isPlausibleUpn(normalizedManualUpn) && !manualUpnAlreadySuggested && !isSearchingDirectory && !directoryIssue && <div className="grid gap-2 rounded border border-line px-2 py-2">
              {!guestInviteConfirmationFor || guestInviteConfirmationFor !== normalizedManualUpn ? <div className="flex flex-wrap items-center justify-between gap-2">
                <p className="m-0 min-w-0 flex-1 text-[10px] leading-4 text-muted">{t("team-members.externalInviteHelp")}</p>
                <button type="button" className="inline-flex min-h-7 shrink-0 items-center gap-1 rounded border border-line px-2 text-[10px] text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={isAddingDirectoryPerson !== null} onClick={() => setGuestInviteConfirmationFor(normalizedManualUpn)}>
                  <PersonAddRegular fontSize={12} />{t("team-members.inviteExternal")}
                </button>
              </div> : <>
                <p className="m-0 text-[10px] leading-4 text-warning">{t("team-members.inviteWarning", { email: normalizedManualUpn })}</p>
                <div className="flex flex-wrap justify-end gap-2">
                  <button type="button" className="min-h-7 rounded px-2 text-[10px] text-muted hover:bg-surface-2 disabled:opacity-60" disabled={isAddingDirectoryPerson !== null} onClick={() => setGuestInviteConfirmationFor(null)}>{t("team-members.cancel")}</button>
                  <button type="button" className="inline-flex min-h-7 items-center gap-1 rounded border border-brand bg-brand px-2 text-[10px] font-semibold text-text-on-accent hover:bg-brand-hover disabled:opacity-60" disabled={isAddingDirectoryPerson !== null} onClick={() => void handleInviteGuest(normalizedManualUpn)}>
                    {isAddingDirectoryPerson === normalizedManualUpn ? <><SpinnerIosRegular fontSize={12} className="animate-spin" /> {t("team-members.sendingInvite")}</> : <><CheckmarkRegular fontSize={12} /> {t("team-members.confirmInvite")}</>}
                  </button>
                </div>
              </>}
            </div>}
            <p className="m-0 text-[10px] leading-4 text-muted">{t("team-members.memberPermissionNote")}</p>
            {managementNote && <p className="m-0 text-[10px] leading-4 text-muted">{managementNote}</p>}
          </section>
        )}
        {issue && (
          <div className="mx-4 mb-3 flex items-start gap-2 rounded-md border border-danger/35 bg-danger-subtle px-3 py-2.5 text-xs text-danger" role="alert">
            <ErrorCircleRegular fontSize={15} className="mt-0.5 shrink-0" />
            <span className="min-w-0 flex-1">{issue.message}</span>
            <button type="button" className="shrink-0 text-brand-bright hover:underline" onClick={() => void load(null, false)}>{t("team-members.retry")}</button>
          </div>
        )}
        <div ref={scrollRef} className="min-h-0 flex-1 overflow-auto px-3" aria-live="polite" aria-busy={isLoading || isLoadingMore}>
          {isLoading && members.length === 0 ? (
            <div className="flex min-h-40 items-center justify-center gap-2 text-xs text-muted" role="status"><SpinnerIosRegular fontSize={16} className="animate-spin text-brand-bright" />{t("team-members.loadingMembers")}</div>
          ) : filteredMembers.length === 0 ? (
            <div className="flex min-h-32 items-center justify-center text-center text-xs text-muted">{members.length === 0 ? t("team-members.noMembersReturned") : t("team-members.noMemberMatches")}</div>
          ) : (
            <div className="relative w-full" style={{ height: `${virtualizer.getTotalSize()}px` }}>
              {virtualizer.getVirtualItems().map((virtualRow) => {
                const member = filteredMembers[virtualRow.index];
                const role = member.roles.includes("owner") ? t("team-members.owner") : member.roles.includes("guest") ? t("team-members.guestRole") : t("team-members.memberRole");
                return (
                  <div key={member.membershipId} className="absolute left-0 top-0 flex min-h-12 w-full items-center gap-2.5 px-1" style={{ transform: `translateY(${virtualRow.start}px)` }}>
                    <UserProfileHoverTarget person={{ id: member.userId, displayName: member.displayName }}>{(hoverProps) => <span {...hoverProps} className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 rounded-sm">
                      <span className="relative grid size-8 shrink-0 place-items-center overflow-hidden rounded-full bg-surface-3 text-[10px] font-semibold text-app-text" aria-hidden="true">
                        <ProfilePhoto userId={member.userId} displayName={member.displayName} />
                      </span>
                      <span className="flex min-w-0 flex-1 flex-col">
                        <span className="truncate text-xs font-medium text-app-text">{member.displayName}</span>
                        {member.email && <span className="truncate text-[10px] text-muted">{member.email}</span>}
                      </span>
                    </span>}</UserProfileHoverTarget>
                    <span className="shrink-0 rounded-full bg-surface-2 px-2 py-1 text-[9px] text-muted">{member.isIndirect ? t("team-members.indirectRole", { role: role }) : role}</span>
                    {allowManagement && !member.isIndirect && <span className="flex shrink-0 items-center gap-1">
                      {promotePerson && !member.roles.some((value) => ["owner", "guest"].includes(value.toLocaleLowerCase())) && (ownerTarget === member.membershipId ? <>
                        <span className="text-[9px] text-warning">{t("team-members.makeOwnerQuestion")}</span>
                        <button type="button" className="grid size-7 place-items-center rounded border border-brand/30 text-brand-bright hover:bg-brand-wash disabled:opacity-60" aria-label={t("team-members.confirmPromote", { name: member.displayName })} disabled={isPromotingMember !== null} onClick={() => void handlePromoteMember(member)}>{isPromotingMember === member.membershipId ? <SpinnerIosRegular fontSize={12} className="animate-spin" /> : <CheckmarkRegular fontSize={12} />}</button>
                        <button type="button" className="grid size-7 place-items-center rounded border border-line text-muted hover:bg-surface-3 disabled:opacity-60" aria-label={t("team-members.cancelPromotion")} disabled={isPromotingMember !== null} onClick={() => setOwnerTarget(null)}><DismissRegular fontSize={12} /></button>
                      </> : <button type="button" className="grid size-7 place-items-center rounded border border-line text-muted transition-colors hover:border-brand/30 hover:text-brand-bright" aria-label={t("team-members.makeOwner", { name: member.displayName })} title={t("team-members.makeOwnerTitle")} onClick={() => { setOwnerTarget(member.membershipId); setRemoveTarget(null); }}><ShieldCheckmarkRegular fontSize={13} /></button>)}
                      {removePerson && !member.roles.some((value) => value.toLocaleLowerCase() === "owner") && (removeTarget === member.membershipId ? <>
                        <span className="text-[9px] text-warning">{t("team-members.removeQuestion")}</span>
                        <button type="button" className="grid size-7 place-items-center rounded border border-danger/30 text-danger hover:bg-danger/10 disabled:opacity-60" aria-label={t("team-members.confirmRemove", { name: member.displayName, scope: resolvedRemoveScope })} disabled={isRemovingMember !== null} onClick={() => void handleRemoveMember(member)}>{isRemovingMember === member.membershipId ? <SpinnerIosRegular fontSize={12} className="animate-spin" /> : <CheckmarkRegular fontSize={12} />}</button>
                        <button type="button" className="grid size-7 place-items-center rounded border border-line text-muted hover:bg-surface-3 disabled:opacity-60" aria-label={t("team-members.cancelRemoval")} disabled={isRemovingMember !== null} onClick={() => setRemoveTarget(null)}><DismissRegular fontSize={12} /></button>
                      </> : <button type="button" className="grid size-7 place-items-center rounded border border-line text-muted transition-colors hover:border-danger/30 hover:text-danger" aria-label={t("team-members.removeMember", { name: member.displayName, scope: resolvedRemoveScope })} onClick={() => { setRemoveTarget(member.membershipId); setOwnerTarget(null); }}><PersonSubtractRegular fontSize={13} /></button>)}
                    </span>}
                  </div>
                );
              })}
            </div>
          )}
        </div>
        <footer className="flex min-h-12 shrink-0 items-center justify-between gap-3 border-t border-line px-4 text-[10px] text-muted">
          <span>{members.length} {members.length === 1 ? t("team-members.memberLoaded") : t("team-members.membersLoaded")}</span>
          {cursor && <button type="button" className="inline-flex min-h-8 items-center gap-2 rounded-md border border-line px-3 text-xs text-app-text transition-colors hover:bg-surface-2 disabled:opacity-60" onClick={() => void load(cursor, true)} disabled={isLoadingMore}>
            {isLoadingMore && <SpinnerIosRegular fontSize={13} className="animate-spin" />}{isLoadingMore ? t("team-members.loading") : t("team-members.loadMoreMembers")}
          </button>}
        </footer>
      </section>
    </div>
  );
}

function isPlausibleUpn(value: string) {
  const [localPart, domain, ...extra] = value.split("@");
  if (extra.length > 0 || !localPart || !domain || localPart.length > 64 || value.length > 256) return false;
  if (!/^[A-Za-z0-9._+-]+$/.test(localPart)) return false;
  const labels = domain.split(".");
  return labels.length >= 2 && labels.every((label) => label.length > 0 && label.length <= 63 && /^[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?$/.test(label));
}
