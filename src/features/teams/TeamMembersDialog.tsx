import { useVirtualizer } from "@tanstack/react-virtual";
import { AlertCircle, Building2, Check, LoaderCircle, Search, ShieldCheck, Unlink, UserMinus, UserPlus, Users, X } from "lucide-react";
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
  const loadPage = useCallback((cursor: string | null) => fetchTeamMembers(teamId, cursor), [teamId]);
  const searchPeople = useCallback(searchTeamDirectory, []);
  const addPerson = useCallback((person: TeamDirectoryPerson) => addTeamMember(teamId, person.id), [teamId]);
  const inviteGuestPerson = useCallback((email: string) => inviteTeamGuest(teamId, email), [teamId]);
  const promotePerson = useCallback((membershipId: string) => promoteTeamMember(teamId, membershipId), [teamId]);
  const removePerson = useCallback((membershipId: string) => removeTeamMember(teamId, membershipId), [teamId]);
  return <MembersDialog
    title="Membros da equipe"
    subtitle={teamName}
    onClose={onClose}
    loadPage={loadPage}
    allowManagement={!isArchived}
    searchPeople={searchPeople}
    addPerson={addPerson}
    inviteGuestPerson={isArchived ? undefined : inviteGuestPerson}
    promotePerson={isArchived ? undefined : promotePerson}
    removePerson={isArchived ? undefined : removePerson}
    managementTitle="Adicionar à equipe"
    searchPeopleLabel="Buscar pessoas para adicionar à equipe"
    alreadyMemberLabel="Já é membro"
    removeScope="da equipe"
    allowManualUpn={!isArchived}
    manualUpnDescription="Adicionar um membro existente do tenant pelo UPN. Este fluxo não cria nem convida contas de convidados."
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
  const loadPage = useCallback((cursor: string | null) => fetchChannelMembers(teamId, channelId, cursor), [teamId, channelId]);
  const canManage = membershipType === "private" || membershipType === "shared";
  const searchPeople = useCallback(searchTeamDirectory, []);
  const addPerson = useCallback((person: TeamDirectoryPerson) => addChannelMember(teamId, channelId, person.id), [teamId, channelId]);
  const promotePerson = useCallback((membershipId: string) => promoteChannelMember(teamId, channelId, membershipId), [teamId, channelId]);
  const removePerson = useCallback((membershipId: string) => removeChannelMember(teamId, channelId, membershipId), [teamId, channelId]);
  return <MembersDialog
    title="Membros do canal"
    subtitle={channelName}
    onClose={onClose}
    loadPage={loadPage}
    allowManagement={canManage}
    searchPeople={canManage ? searchPeople : undefined}
    addPerson={canManage ? addPerson : undefined}
    promotePerson={canManage ? promotePerson : undefined}
    removePerson={canManage ? removePerson : undefined}
    managementTitle="Adicionar ao canal"
    searchPeopleLabel="Buscar pessoas para adicionar ao canal"
    alreadyMemberLabel="Já tem acesso"
    removeScope={membershipType === "shared" ? "do canal (vínculo direto)" : "do canal"}
    managementNote={membershipType === "shared" ? "Quem também recebe acesso por uma equipe compartilhada pode continuar vendo o canal após a remoção do vínculo direto." : undefined}
    allowManualUpn={membershipType === "shared"}
    manualUpnDescription="Adicionar ao canal compartilhado pelo UPN, inclusive de outro tenant."
    standardChannelNotice={membershipType === "standard"}
    topContent={membershipType === "shared" ? <SharedChannelTeamsPanel teamId={teamId} channelId={channelId} /> : undefined}
  />;
}

function SharedChannelTeamsPanel({ teamId, channelId }: { teamId: string; channelId: string }) {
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
      if (requestId.current === id) setIssue(teamsIssue(error, "Não foi possível carregar as equipes vinculadas."));
    } finally {
      if (requestId.current === id) {
        setIsLoading(false);
        setIsLoadingMore(false);
      }
    }
  }, [channelId, teamId]);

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
      setIssue(teamsIssue(error, "Não foi possível remover o vínculo desta equipe."));
    } finally {
      setSavingTeamId(null);
    }
  }, [channelId, teamId]);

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
      setMemberIssue(teamsIssue(error, "Não foi possível carregar os membros permitidos."));
    } finally {
      setLoadingMembersId(null);
    }
  }, [channelId, teamId]);

  useEffect(() => {
    void load(null, false);
    return () => { requestId.current += 1; };
  }, [load]);

  return <section className="mx-4 mb-3 grid gap-1.5 rounded-md border border-line bg-surface-0 p-3" aria-label="Equipes com acesso ao canal compartilhado">
    <h3 className="m-0 flex items-center gap-1.5 text-[11px] font-semibold text-app-text"><Building2 size={13} />Equipes vinculadas</h3>
    {isLoading && <p className="m-0 text-[10px] text-muted" role="status">Carregando equipes…</p>}
    {issue && <p className="m-0 text-[10px] text-danger" role="alert">{issue.message} <button type="button" className="text-brand-bright hover:underline" onClick={() => void load(null, false)}>Tentar novamente</button></p>}
    {!isLoading && !issue && items.length === 0 && <p className="m-0 text-[10px] text-muted">O Graph não retornou equipes vinculadas.</p>}
    {items.length > 0 && <ul className="m-0 grid max-h-48 gap-1 overflow-auto p-0">
      {items.map((team) => <li key={`${team.tenantId ?? "tenant"}:${team.id}`} className="grid gap-1 text-[10px]">
        <div className="flex min-h-7 items-center gap-2">
          <span className="min-w-0 flex-1 truncate text-app-text">{team.displayName ?? "Equipe sem nome"}</span>
          <button type="button" className="min-h-7 shrink-0 rounded px-2 text-brand-bright hover:bg-surface-2 disabled:opacity-60" aria-expanded={expandedTeamId === team.id} onClick={() => {
            const expanding = expandedTeamId !== team.id;
            setExpandedTeamId(expanding ? team.id : null);
            setMemberIssue(null);
            if (expanding && !allowedMembers[team.id] && loadingMembersId === null) void loadAllowedMembers(team.id);
          }} disabled={loadingMembersId !== null}>{expandedTeamId === team.id ? "Ocultar membros" : "Ver membros"}</button>
          {team.isHostTeam
            ? <span className="shrink-0 rounded-full bg-surface-2 px-2 py-1 text-[9px] text-muted">Anfitriã</span>
            : <button type="button" aria-label={`Remover acesso de ${team.displayName ?? "equipe"}`} className="inline-flex min-h-7 items-center gap-1 rounded border border-line px-2 text-muted hover:bg-surface-2 disabled:opacity-60" onClick={() => setConfirmingTeamId((current) => current === team.id ? null : team.id)} disabled={savingTeamId !== null}>
              <Unlink size={12} />Remover vínculo
            </button>}
        </div>
        {expandedTeamId === team.id && <div className="grid gap-1 rounded bg-surface-1 p-2 text-muted">
          <p className="m-0">Membros da equipe que podem acessar este canal. Convidados e usuários autenticados externamente não aparecem nesta lista do Graph.</p>
          {loadingMembersId === team.id && <span role="status">Carregando membros…</span>}
          {memberIssue && <p className="m-0 text-danger" role="alert">{memberIssue.message} <button type="button" className="text-brand-bright hover:underline" onClick={() => void loadAllowedMembers(team.id)}>Tentar novamente</button></p>}
          {allowedMembers[team.id]?.items.length === 0 && loadingMembersId !== team.id && !memberIssue && <span>Nenhum membro retornado pelo Graph.</span>}
          {Boolean(allowedMembers[team.id]?.items.length) && <ul className="m-0 grid max-h-28 gap-1 overflow-auto p-0">
            {allowedMembers[team.id].items.map((member) => <li key={member.membershipId} className="flex min-h-6 items-center gap-2">
              <span className="min-w-0 flex-1 truncate text-app-text">{member.displayName ?? member.email ?? "Usuário sem nome"}</span>
              {member.email && member.displayName && <span className="min-w-0 truncate">{member.email}</span>}
              {member.roles.includes("owner") && <span className="shrink-0 rounded-full bg-surface-2 px-2 py-0.5 text-[9px]">Proprietário</span>}
            </li>)}
          </ul>}
          {allowedMembers[team.id]?.nextCursor && <button type="button" className="min-h-7 justify-self-start rounded border border-line px-2 text-[10px] text-muted hover:bg-surface-2 disabled:opacity-60" onClick={() => void loadAllowedMembers(team.id, allowedMembers[team.id].nextCursor)} disabled={loadingMembersId !== null}>Carregar mais membros</button>}
        </div>}
        {confirmingTeamId === team.id && !team.isHostTeam && <div className="flex flex-wrap items-center gap-2 rounded bg-surface-1 p-2 text-muted">
          <span className="min-w-0 flex-1">Membros desta equipe perderão o acesso concedido por este vínculo.</span>
          <button type="button" className="min-h-7 rounded border border-line px-2 text-app-text hover:bg-surface-2 disabled:opacity-60" onClick={() => void unshare(team.id)} disabled={savingTeamId !== null}>
            {savingTeamId === team.id ? "Removendo…" : "Confirmar remoção"}
          </button>
          <button type="button" className="min-h-7 rounded px-2 hover:bg-surface-2 disabled:opacity-60" onClick={() => setConfirmingTeamId(null)} disabled={savingTeamId !== null}>Cancelar</button>
        </div>}
      </li>)}
    </ul>}
    {cursor && <button type="button" className="min-h-7 justify-self-start rounded border border-line px-2 text-[10px] text-muted hover:bg-surface-2 disabled:opacity-60" onClick={() => void load(cursor, true)} disabled={isLoadingMore}>{isLoadingMore ? "Carregando…" : "Carregar mais equipes"}</button>}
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
  managementTitle = "Adicionar à equipe",
  searchPeopleLabel = "Buscar pessoas",
  alreadyMemberLabel = "Já é membro",
  removeScope = "da equipe",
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
      if (requestId.current === id) setIssue(teamsIssue(error, "Não foi possível carregar os membros."));
    } finally {
      if (requestId.current === id) {
        setIsLoading(false);
        setIsLoadingMore(false);
      }
    }
  }, [loadPage]);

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
        (error: unknown) => { if (active) { setDirectoryPeople([]); setDirectoryIssue(teamsIssue(error, "Não foi possível buscar pessoas no diretório.")); } },
      ).finally(() => { if (active) setIsSearchingDirectory(false); });
    }, 250);
    return () => { active = false; window.clearTimeout(timeout); };
  }, [directoryQuery, searchPeople]);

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
      setDirectoryIssue(teamsIssue(error, "Não foi possível adicionar este membro."));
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
      setDirectoryIssue(teamsIssue(error, "Não foi possível convidar esta pessoa para a equipe."));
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
      setDirectoryIssue(teamsIssue(error, "Não foi possível remover este membro."));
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
      setDirectoryIssue(teamsIssue(error, "Não foi possível alterar o papel deste membro."));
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
          <span className="grid size-9 shrink-0 place-items-center rounded-full bg-brand-wash text-brand-bright"><Users size={17} /></span>
          <div className="min-w-0 flex-1">
            <h2 id="team-members-title" className="m-0 truncate text-sm font-semibold text-app-text">{title}</h2>
            <p className="m-0 truncate text-xs text-muted" title={subtitle}>{subtitle}</p>
          </div>
          <button ref={focusRef} type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label={`Fechar ${title.toLocaleLowerCase()}`} onClick={onClose}><X size={16} /></button>
        </header>
        {topContent}
        <label className="mx-4 my-3 flex min-h-9 items-center gap-2 rounded-md border border-line bg-surface-2 px-2.5 text-muted focus-within:border-brand">
          <Search size={14} aria-hidden="true" />
          <input className="min-w-0 flex-1 bg-transparent text-xs text-app-text outline-none placeholder:text-muted" value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Buscar membro" aria-label="Buscar membros por nome ou e-mail" />
        </label>
        {standardChannelNotice && <p className="mx-4 mb-3 rounded-md border border-line bg-surface-0 px-3 py-2 text-[11px] leading-4 text-muted">As pessoas deste canal padrão são os membros da equipe. Gerencie a participação pela lista de membros da equipe.</p>}
        {searchPeople && addPerson && allowManagement && (
          <section className="mx-4 mb-3 grid gap-2 rounded-md border border-line bg-surface-0 p-3" aria-label={managementTitle}>
            <label className="flex items-center gap-2 text-xs font-medium text-app-text"><UserPlus size={14} /> {managementTitle}</label>
            <input className="min-h-9 rounded-md border border-line bg-surface-1 px-3 text-xs text-app-text outline-none placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" value={directoryQuery} onChange={(event) => setDirectoryQuery(event.target.value)} placeholder="Buscar por nome ou e-mail" aria-label={searchPeopleLabel} />
            {isSearchingDirectory && <p className="m-0 text-[11px] text-muted" role="status">Buscando no diretório…</p>}
            {directoryIssue && <p className="m-0 text-[11px] text-danger" role="alert">{directoryIssue.message}</p>}
            {directoryPeople.length > 0 && <ul className="m-0 grid max-h-36 list-none gap-1 overflow-auto p-0">
              {directoryPeople.map((person) => {
                const identity = person.mail ?? person.userPrincipalName;
                const alreadyMember = members.some((member) => member.userId?.toLocaleLowerCase() === person.id.toLocaleLowerCase());
                return <li key={person.id} className="flex min-h-9 items-center gap-2 rounded px-2 hover:bg-surface-2">
                  <UserProfileHoverTarget person={{ id: person.id, displayName: person.displayName }}>{(hoverProps) => <span {...hoverProps} className="min-w-0 flex-1 cursor-pointer"><span className="block truncate text-xs text-app-text">{person.displayName ?? identity ?? "Pessoa do diretório"}</span>{identity && <span className="block truncate text-[10px] text-muted">{identity}</span>}</span>}</UserProfileHoverTarget>
                  <button type="button" className="inline-flex min-h-7 shrink-0 items-center gap-1 rounded border border-line px-2 text-[10px] text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={alreadyMember || isAddingDirectoryPerson !== null} onClick={() => void handleAddPerson(person)}>
                    {alreadyMember ? <><Check size={12} /> {alreadyMemberLabel}</> : isAddingDirectoryPerson === person.id ? <><LoaderCircle size={12} className="animate-spin" /> Adicionando…</> : <><UserPlus size={12} /> Adicionar</>}
                  </button>
                </li>;
              })}
            </ul>}
            {!isSearchingDirectory && !directoryIssue && directoryQuery.trim().length >= 2 && directoryPeople.length === 0 && <p className="m-0 text-[11px] text-muted">Nenhuma pessoa encontrada.</p>}
            {allowManualUpn && isPlausibleUpn(normalizedManualUpn) && !manualUpnAlreadySuggested && <div className="flex flex-wrap items-center justify-between gap-2 rounded border border-line px-2 py-1.5">
              <p className="m-0 min-w-0 flex-1 text-[10px] leading-4 text-muted">{manualUpnDescription ?? "Adicionar ao canal compartilhado pelo UPN, inclusive de outro tenant."}</p>
              <button type="button" className="inline-flex min-h-7 shrink-0 items-center gap-1 rounded border border-line px-2 text-[10px] text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={isAddingDirectoryPerson !== null || manualUpnAlreadyMember} onClick={() => void handleAddPerson({ id: normalizedManualUpn, displayName: null, mail: normalizedManualUpn, userPrincipalName: normalizedManualUpn })}>
                {manualUpnAlreadyMember ? <><Check size={12} /> Já é membro</> : isAddingDirectoryPerson === normalizedManualUpn ? <><LoaderCircle size={12} className="animate-spin" /> Adicionando…</> : <><UserPlus size={12} /> Adicionar por UPN</>}
              </button>
            </div>}
            {inviteGuestPerson && isPlausibleUpn(normalizedManualUpn) && !manualUpnAlreadySuggested && !isSearchingDirectory && !directoryIssue && <div className="grid gap-2 rounded border border-line px-2 py-2">
              {!guestInviteConfirmationFor || guestInviteConfirmationFor !== normalizedManualUpn ? <div className="flex flex-wrap items-center justify-between gap-2">
                <p className="m-0 min-w-0 flex-1 text-[10px] leading-4 text-muted">Se o endereço for externo, você pode criar uma conta convidada e adicioná-la à equipe.</p>
                <button type="button" className="inline-flex min-h-7 shrink-0 items-center gap-1 rounded border border-line px-2 text-[10px] text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" disabled={isAddingDirectoryPerson !== null} onClick={() => setGuestInviteConfirmationFor(normalizedManualUpn)}>
                  <UserPlus size={12} />Convidar externo
                </button>
              </div> : <>
                <p className="m-0 text-[10px] leading-4 text-warning">O Graph criará uma conta convidada no tenant e enviará um e-mail para <strong>{normalizedManualUpn}</strong>. A pessoa precisará resgatar o convite para acessar a equipe. Requer o consentimento administrativo de `User.Invite.All` e uma função do Entra que permita convidar usuários.</p>
                <div className="flex flex-wrap justify-end gap-2">
                  <button type="button" className="min-h-7 rounded px-2 text-[10px] text-muted hover:bg-surface-2 disabled:opacity-60" disabled={isAddingDirectoryPerson !== null} onClick={() => setGuestInviteConfirmationFor(null)}>Cancelar</button>
                  <button type="button" className="inline-flex min-h-7 items-center gap-1 rounded border border-brand bg-brand px-2 text-[10px] font-semibold text-text-on-accent hover:bg-brand-hover disabled:opacity-60" disabled={isAddingDirectoryPerson !== null} onClick={() => void handleInviteGuest(normalizedManualUpn)}>
                    {isAddingDirectoryPerson === normalizedManualUpn ? <><LoaderCircle size={12} className="animate-spin" /> Enviando convite…</> : <><Check size={12} /> Confirmar convite</>}
                  </button>
                </div>
              </>}
            </div>}
            <p className="m-0 text-[10px] leading-4 text-muted">As permissões para gerenciar membros e papéis dependem do consentimento do administrador do tenant.</p>
            {managementNote && <p className="m-0 text-[10px] leading-4 text-muted">{managementNote}</p>}
          </section>
        )}
        {issue && (
          <div className="mx-4 mb-3 flex items-start gap-2 rounded-md border border-danger/35 bg-danger-subtle px-3 py-2.5 text-xs text-danger" role="alert">
            <AlertCircle size={15} className="mt-0.5 shrink-0" />
            <span className="min-w-0 flex-1">{issue.message}</span>
            <button type="button" className="shrink-0 text-brand-bright hover:underline" onClick={() => void load(null, false)}>Tentar novamente</button>
          </div>
        )}
        <div ref={scrollRef} className="min-h-0 flex-1 overflow-auto px-3" aria-live="polite" aria-busy={isLoading || isLoadingMore}>
          {isLoading && members.length === 0 ? (
            <div className="flex min-h-40 items-center justify-center gap-2 text-xs text-muted" role="status"><LoaderCircle size={16} className="animate-spin text-brand-bright" />Carregando membros…</div>
          ) : filteredMembers.length === 0 ? (
            <div className="flex min-h-32 items-center justify-center text-center text-xs text-muted">{members.length === 0 ? "Nenhum membro foi retornado." : "Nenhum membro corresponde à busca."}</div>
          ) : (
            <div className="relative w-full" style={{ height: `${virtualizer.getTotalSize()}px` }}>
              {virtualizer.getVirtualItems().map((virtualRow) => {
                const member = filteredMembers[virtualRow.index];
                const role = member.roles.includes("owner") ? "Proprietário" : member.roles.includes("guest") ? "Convidado" : "Membro";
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
                    <span className="shrink-0 rounded-full bg-surface-2 px-2 py-1 text-[9px] text-muted">{member.isIndirect ? `${role} · indireto` : role}</span>
                    {allowManagement && !member.isIndirect && <span className="flex shrink-0 items-center gap-1">
                      {promotePerson && !member.roles.some((value) => ["owner", "guest"].includes(value.toLocaleLowerCase())) && (ownerTarget === member.membershipId ? <>
                        <span className="text-[9px] text-warning">Tornar proprietário?</span>
                        <button type="button" className="grid size-7 place-items-center rounded border border-brand/30 text-brand-bright hover:bg-brand-wash disabled:opacity-60" aria-label={`Confirmar promoção de ${member.displayName} a proprietário`} disabled={isPromotingMember !== null} onClick={() => void handlePromoteMember(member)}>{isPromotingMember === member.membershipId ? <LoaderCircle size={12} className="animate-spin" /> : <Check size={12} />}</button>
                        <button type="button" className="grid size-7 place-items-center rounded border border-line text-muted hover:bg-surface-3 disabled:opacity-60" aria-label="Cancelar promoção" disabled={isPromotingMember !== null} onClick={() => setOwnerTarget(null)}><X size={12} /></button>
                      </> : <button type="button" className="grid size-7 place-items-center rounded border border-line text-muted transition-colors hover:border-brand/30 hover:text-brand-bright" aria-label={`Tornar ${member.displayName} proprietário`} title="Tornar proprietário" onClick={() => { setOwnerTarget(member.membershipId); setRemoveTarget(null); }}><ShieldCheck size={13} /></button>)}
                      {removePerson && !member.roles.some((value) => value.toLocaleLowerCase() === "owner") && (removeTarget === member.membershipId ? <>
                        <span className="text-[9px] text-warning">Remover?</span>
                        <button type="button" className="grid size-7 place-items-center rounded border border-danger/30 text-danger hover:bg-danger/10 disabled:opacity-60" aria-label={`Confirmar remoção de ${member.displayName} ${removeScope}`} disabled={isRemovingMember !== null} onClick={() => void handleRemoveMember(member)}>{isRemovingMember === member.membershipId ? <LoaderCircle size={12} className="animate-spin" /> : <Check size={12} />}</button>
                        <button type="button" className="grid size-7 place-items-center rounded border border-line text-muted hover:bg-surface-3 disabled:opacity-60" aria-label="Cancelar remoção" disabled={isRemovingMember !== null} onClick={() => setRemoveTarget(null)}><X size={12} /></button>
                      </> : <button type="button" className="grid size-7 place-items-center rounded border border-line text-muted transition-colors hover:border-danger/30 hover:text-danger" aria-label={`Remover ${member.displayName} ${removeScope}`} onClick={() => { setRemoveTarget(member.membershipId); setOwnerTarget(null); }}><UserMinus size={13} /></button>)}
                    </span>}
                  </div>
                );
              })}
            </div>
          )}
        </div>
        <footer className="flex min-h-12 shrink-0 items-center justify-between gap-3 border-t border-line px-4 text-[10px] text-muted">
          <span>{members.length} {members.length === 1 ? "membro carregado" : "membros carregados"}</span>
          {cursor && <button type="button" className="inline-flex min-h-8 items-center gap-2 rounded-md border border-line px-3 text-xs text-app-text transition-colors hover:bg-surface-2 disabled:opacity-60" onClick={() => void load(cursor, true)} disabled={isLoadingMore}>
            {isLoadingMore && <LoaderCircle size={13} className="animate-spin" />}{isLoadingMore ? "Carregando…" : "Carregar mais"}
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
