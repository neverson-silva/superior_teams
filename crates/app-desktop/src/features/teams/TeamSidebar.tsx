import { useLocale } from "../../i18n/LocaleProvider";
import { useState, type FormEvent } from "react";
import {
  AddRegular,
  ArchiveRegular,
  ArrowClockwiseRegular,
  ChevronDownRegular,
  ChevronRightRegular,
  DeleteRegular,
  EditRegular,
  ErrorCircleRegular,
  NumberSymbolRegular,
  PeopleRegular,
  PinFilled,
  PinRegular,
  SpinnerIosRegular,
  TagRegular,
} from "@fluentui/react-icons";
import type { AuthIssue } from "../../stores/auth.store";
import { TeamAvatar } from "./TeamAvatar";
import { teamsIssue as teamsIssueFromError, type Team, type TeamChannel } from "./teams";

export function TeamSidebar({
  teams,
  channels,
  selectedTeamId,
  selectedChannelId,
  isLoadingTeams,
  isLoadingChannels,
  teamsIssue,
  channelsIssue,
  pinnedChannelIds,
  isLoadingPinnedChannels,
  pinningChannelId,
  pinnedChannelsIssue,
  channelCursor,
  isLoadingMoreChannels,
  truncated,
  onRefresh,
  onShowMembers,
  onShowTags,
  onSelectTeam,
  onSelectChannel,
  onRetryChannels,
  onRetryPinnedChannels,
  onToggleChannelPin,
  onLoadMoreChannels,
  onCreateTeam,
  onCreateChannel,
  onRenameChannel,
  onDeleteChannel,
  onSetChannelArchived,
  onUpdateTeam,
  onSetTeamArchived,
  onOpenTeamSettings,
}: {
  teams: Team[];
  channels: TeamChannel[];
  selectedTeamId: string;
  selectedChannelId: string;
  isLoadingTeams: boolean;
  isLoadingChannels: boolean;
  teamsIssue: AuthIssue | null;
  channelsIssue: AuthIssue | null;
  pinnedChannelIds: string[];
  isLoadingPinnedChannels: boolean;
  pinningChannelId: string | null;
  pinnedChannelsIssue: AuthIssue | null;
  channelCursor: string | null;
  isLoadingMoreChannels: boolean;
  truncated: boolean;
  onRefresh: () => void;
  onShowMembers: (teamId: string) => void;
  onShowTags: (teamId: string) => void;
  onSelectTeam: (teamId: string) => void;
  onSelectChannel: (channelId: string) => void;
  onRetryChannels: () => void;
  onRetryPinnedChannels: () => void;
  onToggleChannelPin: (channelId: string, pinned: boolean) => void;
  onLoadMoreChannels: () => void;
  onCreateTeam: (name: string, description: string, firstChannelName: string) => Promise<Team>;
  onCreateChannel: (teamId: string, name: string, membershipType: "standard" | "private" | "shared") => Promise<TeamChannel>;
  onRenameChannel: (teamId: string, channelId: string, name: string, description: string) => Promise<TeamChannel>;
  onDeleteChannel: (teamId: string, channelId: string) => Promise<void>;
  onSetChannelArchived: (teamId: string, channelId: string, archived: boolean) => Promise<void>;
  onUpdateTeam: (teamId: string, name: string, description: string) => Promise<void>;
  onSetTeamArchived: (teamId: string, archived: boolean) => Promise<void>;
  onOpenTeamSettings: (team: Team) => void;
}) {
  const { t, locale } = useLocale();

  const [creatingForTeamId, setCreatingForTeamId] = useState<string | null>(null);
  const [creatingTeam, setCreatingTeam] = useState(false);
  const [newTeamName, setNewTeamName] = useState("");
  const [newTeamDescription, setNewTeamDescription] = useState("");
  const [newFirstChannelName, setNewFirstChannelName] = useState("");
  const [isSubmittingNewTeam, setIsSubmittingNewTeam] = useState(false);
  const [newTeamIssue, setNewTeamIssue] = useState<string | null>(null);
  const [newChannelName, setNewChannelName] = useState("");
  const [newChannelType, setNewChannelType] = useState<"standard" | "private" | "shared">("standard");
  const [isSavingChannel, setIsSavingChannel] = useState(false);
  const [createChannelIssue, setCreateChannelIssue] = useState<string | null>(null);
  const [editingTeam, setEditingTeam] = useState<Team | null>(null);
  const [editedTeamName, setEditedTeamName] = useState("");
  const [editedTeamDescription, setEditedTeamDescription] = useState("");
  const [isSavingTeam, setIsSavingTeam] = useState(false);
  const [editTeamIssue, setEditTeamIssue] = useState<string | null>(null);
  const [teamArchiveConfirm, setTeamArchiveConfirm] = useState(false);
  const [renamingChannel, setRenamingChannel] = useState<TeamChannel | null>(null);
  const [renamedChannelName, setRenamedChannelName] = useState("");
  const [renamedChannelDescription, setRenamedChannelDescription] = useState("");
  const [isSavingChannelName, setIsSavingChannelName] = useState(false);
  const [renameChannelIssue, setRenameChannelIssue] = useState<string | null>(null);
  const [deletingChannelId, setDeletingChannelId] = useState<string | null>(null);
  const [isDeletingChannel, setIsDeletingChannel] = useState(false);
  const [deleteChannelIssue, setDeleteChannelIssue] = useState<string | null>(null);
  const [deleteChannelNotice, setDeleteChannelNotice] = useState<string | null>(null);
  const [channelArchiveConfirmId, setChannelArchiveConfirmId] = useState<string | null>(null);
  const [archivingChannelId, setArchivingChannelId] = useState<string | null>(null);

  const submitNewChannel = async (event: FormEvent<HTMLFormElement>, teamId: string) => {
    event.preventDefault();
    if (isSavingChannel) return;
    setIsSavingChannel(true);
    setCreateChannelIssue(null);
    try {
      await onCreateChannel(teamId, newChannelName, newChannelType);
      setCreatingForTeamId(null);
      setNewChannelName("");
    } catch (error) {
      setCreateChannelIssue(teamsIssueFromError(error, t("team-sidebar.createChannelFailed")).message);
    } finally {
      setIsSavingChannel(false);
    }
  };

  const submitNewTeam = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (isSubmittingNewTeam) return;
    setIsSubmittingNewTeam(true);
    setNewTeamIssue(null);
    try {
      await onCreateTeam(newTeamName, newTeamDescription, newFirstChannelName);
      setCreatingTeam(false);
      setNewTeamName("");
      setNewTeamDescription("");
      setNewFirstChannelName("");
    } catch (error) {
      setNewTeamIssue(teamsIssueFromError(error, t("team-sidebar.createTeamFailed")).message);
    } finally {
      setIsSubmittingNewTeam(false);
    }
  };

  const submitTeamEdit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!editingTeam || isSavingTeam) return;
    setIsSavingTeam(true);
    setEditTeamIssue(null);
    try {
      await onUpdateTeam(editingTeam.id, editedTeamName, editedTeamDescription);
      setEditingTeam(null);
      setTeamArchiveConfirm(false);
    } catch (error) {
      setEditTeamIssue(teamsIssueFromError(error, t("team-sidebar.updateTeamFailed")).message);
    } finally {
      setIsSavingTeam(false);
    }
  };

  const confirmTeamArchive = async (team: Team) => {
    if (isSavingTeam) return;
    setIsSavingTeam(true);
    setEditTeamIssue(null);
    try {
      await onSetTeamArchived(team.id, !team.isArchived);
      setEditingTeam({ ...team, isArchived: !team.isArchived });
      setTeamArchiveConfirm(false);
    } catch (error) {
      setEditTeamIssue(teamsIssueFromError(error, t("team-sidebar.updateTeamStateFailed")).message);
    } finally {
      setIsSavingTeam(false);
    }
  };

  const submitChannelRename = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!renamingChannel || isSavingChannelName) return;
    setIsSavingChannelName(true);
    setRenameChannelIssue(null);
    try {
      await onRenameChannel(renamingChannel.teamId, renamingChannel.id, renamedChannelName, renamedChannelDescription);
      setRenamingChannel(null);
      setRenamedChannelName("");
    } catch (error) {
      setRenameChannelIssue(teamsIssueFromError(error, t("team-sidebar.renameChannelFailed")).message);
    } finally {
      setIsSavingChannelName(false);
    }
  };

  const confirmDeleteChannel = async (channel: TeamChannel) => {
    if (isDeletingChannel) return;
    setIsDeletingChannel(true);
    setDeleteChannelIssue(null);
    setDeleteChannelNotice(null);
    try {
      await onDeleteChannel(channel.teamId, channel.id);
      setDeletingChannelId(null);
      if (selectedTeamId === channel.teamId) setDeleteChannelNotice(t("team-sidebar.deletedChannel", { arg1: channel.displayName }));
    } catch (error) {
      setDeleteChannelIssue(teamsIssueFromError(error, t("team-sidebar.deleteChannelFailed")).message);
    } finally {
      setIsDeletingChannel(false);
    }
  };

  const confirmArchiveChannel = async (channel: TeamChannel) => {
    if (archivingChannelId) return;
    setArchivingChannelId(channel.id);
    setDeleteChannelIssue(null);
    setDeleteChannelNotice(null);
    try {
      await onSetChannelArchived(channel.teamId, channel.id, !channel.isArchived);
      setChannelArchiveConfirmId(null);
      setDeleteChannelNotice(t("team-sidebar.changedChannelState", { arg1: channel.displayName, arg2: channel.isArchived }));
    } catch (error) {
      setDeleteChannelIssue(teamsIssueFromError(error, t("team-sidebar.updateChannelStateFailed")).message);
    } finally {
      setArchivingChannelId(null);
    }
  };

  const pinOrder = new Map(pinnedChannelIds.map((channelId, index) => [channelId, index]));
  const channelRows = [...channels].sort((left, right) => {
    const leftPosition = pinOrder.get(left.id);
    const rightPosition = pinOrder.get(right.id);
    if (leftPosition === undefined) return rightPosition === undefined ? 0 : 1;
    if (rightPosition === undefined) return -1;
    return leftPosition - rightPosition;
  });
  const favoriteChannels = channelRows.filter((channel) => pinOrder.has(channel.id));
  const otherChannels = channelRows.filter((channel) => !pinOrder.has(channel.id));
  const renderChannelRow = (channel: TeamChannel) => {
    const isPinned = pinOrder.has(channel.id);
    const isTeamArchived = teams.find((team) => team.id === channel.teamId)?.isArchived ?? false;
    if (renamingChannel?.id === channel.id) return <form className="flex min-w-0 flex-wrap items-center gap-1 rounded-md border border-line bg-surface-2 p-1" key={channel.id} onSubmit={(event) => void submitChannelRename(event)}>
      <label className="sr-only" htmlFor={`rename-channel-${channel.id}`}>{t("team-sidebar.newName")}: {channel.displayName}</label>
      <input id={`rename-channel-${channel.id}`} autoFocus value={renamedChannelName} onChange={(event) => setRenamedChannelName(event.target.value)} maxLength={50} disabled={isSavingChannelName || isTeamArchived || channel.isArchived} className="min-h-8 min-w-0 flex-1 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright" />
      <label className="sr-only" htmlFor={`describe-channel-${channel.id}`}>Descrição do canal {channel.displayName}</label>
      <textarea id={`describe-channel-${channel.id}`} value={renamedChannelDescription} onChange={(event) => setRenamedChannelDescription(event.target.value)} maxLength={1024} rows={2} disabled={isSavingChannelName || isTeamArchived || channel.isArchived} className="min-h-8 min-w-0 basis-full resize-y rounded-md border border-line bg-surface-1 px-2 py-1 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright" placeholder={t("team-sidebar.channelDescription")} />
      <button type="submit" className="min-h-8 rounded-md border border-brand bg-brand px-2 text-[10px] font-semibold text-text-on-accent disabled:opacity-60" disabled={isSavingChannelName || isTeamArchived || channel.isArchived || !renamedChannelName.trim()}>{isSavingChannelName ? <SpinnerIosRegular fontSize={12} className="animate-spin" /> : t("team-sidebar.save")}</button>
      <button type="button" className="min-h-8 rounded-md border border-line px-2 text-[10px] text-muted" onClick={() => { setRenamingChannel(null); setRenameChannelIssue(null); }} disabled={isSavingChannelName}>{t("team-sidebar.cancel")}</button>
      {renameChannelIssue && <span className="basis-full text-[10px] text-danger" role="alert">{renameChannelIssue}</span>}
    </form>;
    return <div className="min-w-0" key={channel.id}>
      <div className="flex min-w-0 items-center gap-0.5">
      <button
        type="button"
        className={`flex min-h-[34px] min-w-0 flex-1 items-center gap-2 overflow-hidden rounded-md border border-transparent px-2 text-left text-muted hover:bg-team-channel-row-hover-background hover:text-app-text max-[680px]:gap-1 max-[680px]:px-[3px] [&>svg]:shrink-0 [&>svg]:text-muted-2 ${channel.id === selectedChannelId ? "border-brand/55 bg-brand-wash text-brand-bright [&>svg]:text-brand-bright" : ""}`}
        onClick={() => onSelectChannel(channel.id)}
        title={`${channel.displayName}${channel.description ? ` · ${channel.description}` : ""}${channel.membershipType !== "standard" ? ` · ${channel.membershipType}` : ""}`}
      >
        <NumberSymbolRegular fontSize={14} />
        <span className="flex-1 truncate text-[11px] max-[680px]:text-[9px]">{channel.displayName}</span>
        {channel.membershipType !== "standard" && <small className="text-[9px] text-muted-2 max-[680px]:hidden">{channel.membershipType === "private" ? t("team-sidebar.private") : t("team-sidebar.shared")}</small>}
        {channel.isArchived && <small className="text-[9px] text-muted-2 max-[680px]:hidden">{t("team-sidebar.archived")}</small>}
      </button>
      <button
        type="button"
        className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright"
        aria-label={t("team-sidebar.renameChannelAria", { arg1: channel.displayName })}
        title={t("team-sidebar.rename")}
        onClick={() => { setRenamingChannel(channel); setRenamedChannelName(channel.displayName); setRenamedChannelDescription(channel.description ?? ""); setRenameChannelIssue(null); setDeletingChannelId(null); }}
        disabled={isTeamArchived || channel.isArchived}
      ><EditRegular fontSize={13} /></button>
      <button
        type="button"
        className={`inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-50 ${channel.isArchived ? "text-brand-bright" : ""}`}
        aria-label={t("team-sidebar.archiveChannelAria", { arg1: channel.displayName, arg2: channel.isArchived })}
        aria-pressed={channel.isArchived}
        title={channel.isArchived ? t("team-sidebar.restore") : t("team-sidebar.archive")}
        onClick={() => { setChannelArchiveConfirmId(channel.id); setDeleteChannelIssue(null); setDeleteChannelNotice(null); setDeletingChannelId(null); setRenamingChannel(null); }}
        disabled={isTeamArchived || Boolean(archivingChannelId)}
      ><ArchiveRegular fontSize={13} /></button>
      <button
        type="button"
        className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-danger/10 hover:text-danger focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-50"
        aria-label={t("team-sidebar.deleteChannelAria", { arg1: channel.displayName })}
        title={t("team-sidebar.delete")}
        onClick={() => { setDeletingChannelId(channel.id); setDeleteChannelIssue(null); setDeleteChannelNotice(null); setRenamingChannel(null); }}
        disabled={isTeamArchived || isDeletingChannel}
      ><DeleteRegular fontSize={13} /></button>
      <button
        type="button"
        className={`inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-50 ${isPinned ? "text-brand-bright" : ""}`}
        aria-label={t("team-sidebar.pinChannelAria", { arg1: channel.displayName, arg2: isPinned })}
        aria-pressed={isPinned}
        title={isPinned ? t("team-sidebar.unpin") : t("team-sidebar.pin")}
        disabled={isLoadingPinnedChannels || pinningChannelId === channel.id}
        onClick={() => onToggleChannelPin(channel.id, !isPinned)}
      >
        {pinningChannelId === channel.id ? <SpinnerIosRegular fontSize={13} className="animate-spin" /> : isPinned ? <PinFilled fontSize={13} /> : <PinRegular fontSize={13} />}
      </button>
      </div>
      {deletingChannelId === channel.id && selectedTeamId === channel.teamId && <div className="ml-1 mt-1 flex flex-wrap items-center gap-1.5 rounded-md border border-danger/35 bg-danger-subtle p-2" role="group" aria-label={t("team-sidebar.deleteChannelConfirmAria", { arg1: channel.displayName })}>
        <p className="m-0 min-w-0 flex-1 text-[10px] leading-4 text-danger">{t("team-sidebar.deleteChannelQuestion", { arg1: channel.displayName })}</p>
        {deleteChannelIssue && <span className="basis-full text-[10px] text-danger" role="alert">{deleteChannelIssue}</span>}
        <button type="button" className="inline-flex min-h-7 items-center justify-center gap-1 rounded-md border border-danger bg-danger px-2 text-[10px] font-semibold text-text-on-accent disabled:cursor-wait disabled:opacity-60" onClick={() => void confirmDeleteChannel(channel)} disabled={isDeletingChannel}>
          {isDeletingChannel && <SpinnerIosRegular fontSize={11} className="animate-spin" />}{isDeletingChannel ? t("team-sidebar.deleting") : t("team-sidebar.delete")}
        </button>
        <button type="button" className="min-h-7 rounded-md border border-line px-2 text-[10px] text-muted hover:bg-surface-3 disabled:opacity-60" onClick={() => { setDeletingChannelId(null); setDeleteChannelIssue(null); }} disabled={isDeletingChannel}>{t("team-sidebar.cancel")}</button>
      </div>}
      {channelArchiveConfirmId === channel.id && selectedTeamId === channel.teamId && <div className="ml-1 mt-1 flex flex-wrap items-center gap-1.5 rounded-md border border-warning/35 bg-warning/10 p-2" role="group" aria-label={t("team-sidebar.archiveChannelConfirmAria", { arg1: channel.displayName, arg2: channel.isArchived })}>
        <p className="m-0 min-w-0 flex-1 text-[10px] leading-4 text-warning">{channel.isArchived ? t("team-sidebar.restoreChannelQuestion") : t("team-sidebar.archiveChannelQuestion")} {t("team-sidebar.activeTeamRequirement")}</p>
        {deleteChannelIssue && <span className="basis-full text-[10px] text-danger" role="alert">{deleteChannelIssue}</span>}
        <button type="button" className="inline-flex min-h-7 items-center justify-center gap-1 rounded-md border border-warning bg-warning px-2 text-[10px] font-semibold text-text-on-accent disabled:cursor-wait disabled:opacity-60" onClick={() => void confirmArchiveChannel(channel)} disabled={Boolean(archivingChannelId)}>
          {archivingChannelId === channel.id && <SpinnerIosRegular fontSize={11} className="animate-spin" />}{archivingChannelId === channel.id ? t("team-sidebar.waitingGraph") : channel.isArchived ? t("team-sidebar.restore") : t("team-sidebar.archive")}
        </button>
        <button type="button" className="min-h-7 rounded-md border border-line px-2 text-[10px] text-muted disabled:opacity-60" onClick={() => { setChannelArchiveConfirmId(null); setDeleteChannelIssue(null); }} disabled={archivingChannelId === channel.id}>{t("team-sidebar.cancel")}</button>
      </div>}
    </div>;
  };

  return (
    <aside className="flex min-w-0 min-h-0 flex-col bg-chat-list" aria-label={`${t("team-sidebar.teams")} e ${t("team-sidebar.channels").toLocaleLowerCase(locale)}`}>
      <header className="flex h-14 basis-14 shrink-0 items-center justify-between border-b border-line px-3 pl-[17px] max-[680px]:h-[50px] max-[680px]:basis-[50px] max-[680px]:px-2">
        <div className="flex items-center gap-[9px]"><PeopleRegular fontSize={17} className="text-brand-bright" /><h1 className="m-0 text-lg font-semibold tracking-[-0.04em] max-[680px]:text-sm">{t("team-sidebar.teams")}</h1></div>
        <div className="flex items-center gap-1">
          <button type="button" className={`relative inline-flex !size-[30px] !min-w-[30px] items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent !p-0 text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:opacity-65 ${creatingTeam ? "text-brand-bright" : ""}`} aria-label={t("team-sidebar.createTeam")} aria-pressed={creatingTeam} onClick={() => { setCreatingTeam((current) => !current); setNewTeamIssue(null); }} disabled={isSubmittingNewTeam}>
            <AddRegular fontSize={16} />
          </button>
          <button type="button" className="relative inline-flex !size-[30px] !min-w-[30px] items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent !p-0 text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:opacity-65" aria-label={t("team-sidebar.refreshTeams")} onClick={onRefresh} disabled={isLoadingTeams}>
            <ArrowClockwiseRegular fontSize={15} className={isLoadingTeams ? "animate-spin" : ""} />
          </button>
        </div>
      </header>
      {creatingTeam && <form className="mx-2 mt-2 flex flex-col gap-1.5 rounded-md border border-line bg-surface-2 p-2" onSubmit={(event) => void submitNewTeam(event)}>
        <h2 className="m-0 text-[11px] font-semibold text-app-text">{t("team-sidebar.createTeam")}</h2>
        <label className="text-[10px] font-medium text-muted" htmlFor="new-team-name">{t("team-sidebar.teamName")}</label>
        <input id="new-team-name" autoFocus value={newTeamName} onChange={(event) => setNewTeamName(event.target.value)} maxLength={256} disabled={isSubmittingNewTeam} required className="min-h-8 min-w-0 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright" />
        <label className="text-[10px] font-medium text-muted" htmlFor="new-team-description">{t("team-sidebar.optionalDescription")}</label>
        <textarea id="new-team-description" value={newTeamDescription} onChange={(event) => setNewTeamDescription(event.target.value)} maxLength={1024} rows={2} disabled={isSubmittingNewTeam} className="min-h-8 min-w-0 resize-y rounded-md border border-line bg-surface-1 px-2 py-1 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright" />
        <label className="text-[10px] font-medium text-muted" htmlFor="new-team-first-channel">{t("team-sidebar.firstChannel")}</label>
        <input id="new-team-first-channel" value={newFirstChannelName} onChange={(event) => setNewFirstChannelName(event.target.value)} maxLength={50} disabled={isSubmittingNewTeam} className="min-h-8 min-w-0 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright" />
        <p className="m-0 text-[10px] leading-4 text-muted">{t("team-sidebar.provisionWait")}</p>
        {newTeamIssue && <p className="m-0 text-[10px] text-danger" role="alert">{newTeamIssue}</p>}
        <div className="flex justify-end gap-1.5">
          <button type="button" className="min-h-8 rounded-md border border-line px-2 text-[10px] text-muted disabled:opacity-60" onClick={() => { setCreatingTeam(false); setNewTeamIssue(null); }} disabled={isSubmittingNewTeam}>{t("team-sidebar.cancel")}</button>
          <button type="submit" className="inline-flex min-h-8 items-center justify-center gap-1.5 rounded-md border border-brand bg-brand px-2 text-[10px] font-semibold text-text-on-accent disabled:opacity-60" disabled={isSubmittingNewTeam || !newTeamName.trim()}>{isSubmittingNewTeam && <SpinnerIosRegular fontSize={12} className="animate-spin" />}{isSubmittingNewTeam ? t("team-sidebar.waitingGraph") : t("team-sidebar.createTeam")}</button>
        </div>
      </form>}
      {pinnedChannelsIssue && <div className="mx-2 mt-2 flex items-start justify-between gap-2 rounded-md border border-warning/30 bg-warning/10 px-2.5 py-2 text-[10px] text-warning" role="status" aria-live="polite">
        <span className="min-w-0">Favoritos de canais indisponíveis. {pinnedChannelsIssue.message}</span>
        <button type="button" className="shrink-0 font-semibold text-app-text underline-offset-2 hover:underline" onClick={onRetryPinnedChannels} disabled={isLoadingPinnedChannels}>{t("team-sidebar.retry")}</button>
      </div>}
      <div className="min-h-0 flex-1 overflow-auto px-[7px] pb-4 pt-2 [scrollbar-color:var(--color-surface-3)_transparent] [scrollbar-width:thin]" aria-busy={isLoadingTeams || isLoadingChannels}>
        {isLoadingTeams && teams.length === 0 ? (
          <div className="flex min-h-[120px] items-center justify-center gap-[9px] p-4 text-center text-[11px] text-muted"><SpinnerIosRegular fontSize={18} className="animate-spin" /><span>{t("team-sidebar.loadingTeams")}</span></div>
        ) : teamsIssue ? (
          <div className="flex flex-col items-center gap-[9px] px-3 py-[22px] text-center text-[11px] text-muted [&>svg]:text-danger [&_button]:text-[11px] [&_button]:text-brand-bright [&_button:hover]:underline" role="alert"><ErrorCircleRegular fontSize={17} /><span>{teamsIssue.message}</span><button type="button" onClick={onRefresh}>{t("team-sidebar.retry")}</button></div>
        ) : teams.length === 0 ? (
          <div className="flex min-h-[120px] items-center justify-center gap-[9px] p-4 text-center text-[11px] text-muted">{t("team-sidebar.noTeams")}</div>
        ) : (
          <>
            {teams.map((team) => {
              const isSelected = team.id === selectedTeamId;
              return (
                <section className="my-0.5" key={team.id}>
                  <div className="flex items-center gap-0.5">
                    <button
                      type="button"
                      className={`flex min-h-[42px] min-w-0 flex-1 items-center gap-2 rounded-[7px] border border-transparent bg-transparent px-2 py-1 text-left text-app-text hover:bg-team-tree-team-hover-background ${isSelected ? "bg-surface-2/70" : ""} max-[680px]:gap-[5px] max-[680px]:px-1`}
                      onClick={() => { setDeleteChannelNotice(null); onSelectTeam(team.id); }}
                      aria-expanded={isSelected}
                      title={team.description || team.displayName}
                    >
                      {isSelected ? <ChevronDownRegular fontSize={15} /> : <ChevronRightRegular fontSize={15} />}
                      <TeamAvatar teamId={team.id} teamName={team.displayName} />
                      <span className="truncate text-xs font-semibold max-[680px]:text-[10px]">{team.displayName}</span>
                    </button>
                    <button type="button" className="relative inline-flex !size-7 !min-w-7 shrink-0 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent !p-0 text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label={t("team-sidebar.membersAria", { arg1: team.displayName })} title={t("team-sidebar.manageMembers")} onClick={() => onShowMembers(team.id)}>
                      <PeopleRegular fontSize={14} />
                    </button>
                    <button type="button" className="relative inline-flex !size-7 !min-w-7 shrink-0 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent !p-0 text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label={`${t("team-sidebar.manageTags")}: ${team.displayName}`} title={t("team-sidebar.manageTags")} onClick={() => onShowTags(team.id)}>
                      <TagRegular fontSize={13} />
                    </button>
                    <button type="button" className="relative inline-flex !size-7 !min-w-7 shrink-0 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent !p-0 text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:opacity-60" aria-label={`${t("team-sidebar.teamSettings")}: ${team.displayName}`} title={t("team-sidebar.teamSettings")} onClick={() => { onSelectTeam(team.id); setCreatingForTeamId(null); setEditingTeam(team); setEditedTeamName(team.displayName); setEditedTeamDescription(team.description ?? ""); setEditTeamIssue(null); setTeamArchiveConfirm(false); }} disabled={isSavingTeam}>
                      <EditRegular fontSize={13} />
                    </button>
                    <button type="button" className="relative inline-flex !size-7 !min-w-7 shrink-0 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent !p-0 text-muted transition-colors hover:bg-surface-2 hover:text-app-text disabled:opacity-60" aria-label={t("team-sidebar.createChannelAria", { arg1: team.displayName })} title={t("team-sidebar.newChannel")} onClick={() => { onSelectTeam(team.id); setEditingTeam(null); setCreatingForTeamId(team.id); setNewChannelName(""); setNewChannelType("standard"); setCreateChannelIssue(null); }} disabled={team.isArchived || isSavingChannel || isSavingTeam}>
                      <AddRegular fontSize={14} />
                    </button>
                  </div>
                  {isSelected && (
                    <div className="my-[1px] mb-[7px] ml-[18px] flex flex-col gap-0.5 border-l border-line py-[3px] pl-2.5 max-[680px]:ml-[7px] max-[680px]:pl-1">
                      {editingTeam?.id === team.id && <form className="mb-1 flex flex-col gap-1.5 rounded-md border border-line bg-surface-2 p-2" onSubmit={(event) => void submitTeamEdit(event)}>
                        <label className="text-[10px] font-medium text-muted" htmlFor={`edit-team-name-${team.id}`}>{t("team-sidebar.teamName")}</label>
                        <input id={`edit-team-name-${team.id}`} autoFocus value={editedTeamName} onChange={(event) => setEditedTeamName(event.target.value)} maxLength={256} disabled={isSavingTeam || team.isArchived} className="min-h-8 min-w-0 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright disabled:opacity-60" />
                        <label className="text-[10px] font-medium text-muted" htmlFor={`edit-team-description-${team.id}`}>{t("team-sidebar.description")}</label>
                        <textarea id={`edit-team-description-${team.id}`} value={editedTeamDescription} onChange={(event) => setEditedTeamDescription(event.target.value)} maxLength={1024} rows={3} disabled={isSavingTeam || team.isArchived} className="min-h-8 min-w-0 resize-y rounded-md border border-line bg-surface-1 px-2 py-1 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright disabled:opacity-60" />
                        {team.isArchived && <p className="m-0 text-[10px] leading-4 text-muted">{t("team-sidebar.archivedTeam")}</p>}
                        {!team.isArchived && <button type="button" className="min-h-8 self-start rounded-md border border-line px-2 text-[10px] text-app-text transition-colors hover:bg-surface-3" onClick={() => onOpenTeamSettings(team)} disabled={isSavingTeam}>{t("team-sidebar.teamSettings")}</button>}
                        {teamArchiveConfirm ? <div className="flex flex-wrap items-center gap-2 rounded-md border border-warning/35 bg-warning/10 p-2" role="group" aria-label={t("team-sidebar.teamArchiveConfirmAria", { arg1: team.displayName, arg2: team.isArchived })}>
                          <p className="m-0 basis-full text-[10px] leading-4 text-warning">{team.isArchived ? t("team-sidebar.restoreTeamQuestion") : t("team-sidebar.archiveTeamQuestion")} {t("team-sidebar.graphProvisionWait")}</p>
                          <button type="button" className="min-h-8 rounded-md border border-warning bg-warning px-2 text-[10px] font-semibold text-text-on-accent disabled:opacity-60" onClick={() => void confirmTeamArchive(team)} disabled={isSavingTeam}>{isSavingTeam && <SpinnerIosRegular fontSize={11} className="mr-1 inline animate-spin" />}{isSavingTeam ? t("team-sidebar.waitingGraph") : team.isArchived ? t("team-sidebar.restoreTeam") : t("team-sidebar.archiveTeam")}</button>
                          <button type="button" className="min-h-8 rounded-md border border-line px-2 text-[10px] text-muted disabled:opacity-60" onClick={() => setTeamArchiveConfirm(false)} disabled={isSavingTeam}>{t("team-sidebar.cancel")}</button>
                        </div> : <button type="button" className="min-h-8 self-start rounded-md border border-line px-2 text-[10px] text-app-text transition-colors hover:bg-surface-3 disabled:opacity-60" onClick={() => setTeamArchiveConfirm(true)} disabled={isSavingTeam}>{team.isArchived ? t("team-sidebar.restoreTeam") : t("team-sidebar.archiveTeam")}</button>}
                        {editTeamIssue && <p className="m-0 text-[10px] text-danger" role="alert">{editTeamIssue}</p>}
                        <div className="flex justify-end gap-1.5">
                          <button type="button" className="min-h-8 rounded-md border border-line px-2 text-[10px] text-muted transition-colors hover:bg-surface-3 disabled:opacity-60" onClick={() => { setEditingTeam(null); setEditTeamIssue(null); setTeamArchiveConfirm(false); }} disabled={isSavingTeam}>{t("team-sidebar.cancel")}</button>
                          <button type="submit" className="inline-flex min-h-8 items-center justify-center gap-1.5 rounded-md border border-brand bg-brand px-2 text-[10px] font-semibold text-text-on-accent disabled:opacity-60" disabled={isSavingTeam || team.isArchived || !editedTeamName.trim()}>{isSavingTeam && <SpinnerIosRegular fontSize={12} className="animate-spin" />}{isSavingTeam ? t("team-sidebar.saving") : t("team-sidebar.save")}</button>
                        </div>
                      </form>}
                      {creatingForTeamId === team.id && <form className="mb-1 flex flex-col gap-1.5 rounded-md border border-line bg-surface-2 p-2" onSubmit={(event) => void submitNewChannel(event, team.id)}>
                        <label className="text-[10px] font-medium text-muted" htmlFor={`new-channel-type-${team.id}`}>{t("team-sidebar.channelType")}</label>
                        <select id={`new-channel-type-${team.id}`} value={newChannelType} onChange={(event) => setNewChannelType(event.target.value as "standard" | "private" | "shared")} disabled={isSavingChannel} className="min-h-8 min-w-0 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none focus-visible:outline-2 focus-visible:outline-brand-bright">
                          <option value="standard">{t("team-sidebar.standardDescription")}</option>
                          <option value="private">{t("team-sidebar.privateDescription")}</option>
                          <option value="shared">{t("team-sidebar.sharedDescription")}</option>
                        </select>
                        <label className="text-[10px] font-medium text-muted" htmlFor={`new-channel-${team.id}`}>{t("team-sidebar.channelName")} {newChannelType === "private" ? t("team-sidebar.privateName") : newChannelType === "shared" ? t("team-sidebar.sharedName") : t("team-sidebar.standard")}</label>
                        <input id={`new-channel-${team.id}`} autoFocus value={newChannelName} onChange={(event) => setNewChannelName(event.target.value)} maxLength={50} disabled={isSavingChannel} className="min-h-8 min-w-0 rounded-md border border-line bg-surface-1 px-2 text-xs text-app-text outline-none placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright" placeholder={t("team-sidebar.channelName")} />
                        {(newChannelType === "private" || newChannelType === "shared") && <p className="m-0 text-[10px] leading-4 text-muted">{t("team-sidebar.ownerHint")} {newChannelType === "shared" && t("team-sidebar.sharedTeamHint")}</p>}
                        {createChannelIssue && <p className="m-0 text-[10px] text-danger" role="alert">{createChannelIssue}</p>}
                        <div className="flex justify-end gap-1.5">
                          <button type="button" className="min-h-8 rounded-md border border-line px-2 text-[10px] text-muted transition-colors hover:bg-surface-3 disabled:opacity-60" onClick={() => { setCreatingForTeamId(null); setNewChannelName(""); setCreateChannelIssue(null); }} disabled={isSavingChannel}>{t("team-sidebar.cancel")}</button>
                          <button type="submit" className="inline-flex min-h-8 items-center justify-center gap-1.5 rounded-md border border-brand bg-brand px-2 text-[10px] font-semibold text-text-on-accent transition-colors hover:bg-brand-hover disabled:cursor-wait disabled:opacity-60" disabled={isSavingChannel || !newChannelName.trim()}>
                            {isSavingChannel && <SpinnerIosRegular fontSize={12} className="animate-spin" />}{isSavingChannel ? t("team-sidebar.creating") : t("team-sidebar.create")}
                          </button>
                        </div>
                      </form>}
                      {isLoadingChannels ? (
                        <div className="flex min-h-[34px] items-center gap-[9px] px-[9px] py-1.5 text-[10px] text-muted"><SpinnerIosRegular fontSize={15} className="animate-spin" />{t("team-sidebar.loadingChannels")}</div>
                      ) : channelsIssue ? (
                        <div className="flex min-h-[34px] flex-col items-start gap-[9px] px-[9px] py-1.5 text-[10px] text-danger [&_button]:text-[11px] [&_button]:text-brand-bright [&_button:hover]:underline" role="alert"><span>{channelsIssue.message}</span><button type="button" onClick={onRetryChannels}>{t("team-sidebar.retry")}</button></div>
                      ) : (
                        <>
                          {deleteChannelNotice && <p className="m-0 px-2 py-1 text-[10px] text-good" role="status">{deleteChannelNotice}</p>}
                          {channels.length === 0 ? <div className="flex min-h-[34px] items-center gap-[9px] px-[9px] py-1.5 text-[10px] text-muted">{t("team-sidebar.noChannels")}</div> : <>
                            {favoriteChannels.length > 0 && <>
                              <div className="px-2 pb-1 pt-2 text-[9px] font-semibold tracking-[0.07em] text-muted">{t("team-sidebar.favorites")}</div>
                              {favoriteChannels.map(renderChannelRow)}
                            </>}
                            {otherChannels.length > 0 && <>
                              <div className="px-2 pb-1 pt-2 text-[9px] font-semibold tracking-[0.07em] text-muted">{t("team-sidebar.channels")}</div>
                              {otherChannels.map(renderChannelRow)}
                            </>}
                          </>}
                          {channelCursor && <button type="button" className="mx-[3px] mt-[3px] min-h-[30px] rounded-md border border-line bg-transparent text-[10px] text-muted hover:bg-surface-2 hover:text-app-text disabled:cursor-progress disabled:opacity-65" onClick={onLoadMoreChannels} disabled={isLoadingMoreChannels}>{isLoadingMoreChannels ? t("team-sidebar.loadingMore") : t("team-sidebar.loadMore")}</button>}
                        </>
                      )}
                    </div>
                  )}
                </section>
              );
            })}
            {truncated && <p className="p-[9px] text-[10px] leading-[1.45] text-muted-2">{t("team-sidebar.truncated")}</p>}
          </>
        )}
      </div>
    </aside>
  );
}

