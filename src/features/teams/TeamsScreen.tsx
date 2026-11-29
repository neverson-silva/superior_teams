import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type FormEvent, type KeyboardEvent, type PointerEvent } from "react";
import { MessageChangeDialog, type MessageChangeKind } from "../chat/MessageChangeDialog";
import { ChannelConversation } from "./ChannelConversation";
import { TeamSidebar } from "./TeamSidebar";
import { ChannelMembersDialog, TeamMembersDialog } from "./TeamMembersDialog";
import { TeamTagsDialog } from "./TeamTagsDialog";
import { TeamSettingsDialog } from "./TeamSettingsDialog";
import {
  fetchCachedChannelMessages,
  fetchCachedChannelReplies,
  fetchOlderChannelReplies,
  fetchOlderChannelMessages,
  fetchJoinedTeams,
  createTeam,
  fetchPinnedChannels,
  fetchTeamChannels,
  createTeamChannel,
  renameTeamChannel,
  deleteTeamChannel,
  updateTeamDetails,
  setTeamArchived,
  setChannelArchived,
  setTeamChannelPinned,
  postChannelMessage,
  postChannelFileMessage,
  postChannelReply,
  editChannelMessage,
  editChannelReply,
  deleteChannelMessage,
  deleteChannelReply,
  syncChannelReplies,
  syncChannelMessages,
  updateChannelMessageReaction,
  updateChannelReplyReaction,
  teamsIssue as teamsIssueFromError,
  type AuthIssue,
  type ChannelMention,
  type ChannelMessage,
  type ChannelMessageImportance,
  type ChannelReply,
  type Team,
  type TeamChannel,
} from "./teams";

const DEFAULT_TEAMS_WIDTH = 270;
const MAX_TEAMS_WIDTH = 420;
const MAX_CHANNEL_MESSAGES = 150;
const MAX_CHANNEL_REPLIES = 150;
const MAX_CHANNEL_NAVIGATION_PAGES_PER_TEAM = 20;
const MAX_CHANNEL_NAVIGATION_PAGES_TOTAL = 100;

type ChannelNavigationRequest = { channelId: string; messageId?: string; requestId: string };
type ChannelNavigationFeedback = { kind: "searching" | "success" | "error"; message: string };

type ChannelChangeTarget =
  | { kind: "message"; action: MessageChangeKind; item: ChannelMessage }
  | { kind: "reply"; action: MessageChangeKind; item: ChannelReply };

function minTeamsWidth() {
  return window.matchMedia("(max-width: 680px)").matches ? 130 : 220;
}

function maxTeamsWidth(layout: HTMLElement | null) {
  const min = minTeamsWidth();
  const compact = min < 220;
  const available = layout?.clientWidth ?? window.innerWidth;
  return Math.max(min, Math.min(MAX_TEAMS_WIDTH, available - (compact ? 151 : 401)));
}

function initialTeamsWidth() {
  const min = minTeamsWidth();
  const compact = min < 220;
  const max = maxTeamsWidth(null);
  const savedValue = window.localStorage.getItem("superior-teams.teams-list-width");
  const saved = savedValue === null ? Number.NaN : Number(savedValue);
  if (!Number.isFinite(saved)) return compact ? 150 : DEFAULT_TEAMS_WIDTH;
  return clamp(saved, min, max);
}

export function TeamsScreen({
  channelNavigationRequest = null,
  onChannelNavigationHandled = () => {},
}: {
  channelNavigationRequest?: ChannelNavigationRequest | null;
  onChannelNavigationHandled?: (requestId: string) => void;
} = {}) {
  const [teams, setTeams] = useState<Team[]>([]);
  const [teamsTruncated, setTeamsTruncated] = useState(false);
  const [channels, setChannels] = useState<TeamChannel[]>([]);
  const [channelCursor, setChannelCursor] = useState<string | null>(null);
  const [messages, setMessages] = useState<ChannelMessage[]>([]);
  const [pendingSearchMessage, setPendingSearchMessage] = useState<{ channelId: string; messageId: string; requestId: string } | null>(null);
  const [highlightMessageId, setHighlightMessageId] = useState("");
  const [activeThreadId, setActiveThreadId] = useState<string | null>(null);
  const [threadReplies, setThreadReplies] = useState<ChannelReply[]>([]);
  const [hasOlderThreadReplies, setHasOlderThreadReplies] = useState(false);
  const [isLoadingThread, setIsLoadingThread] = useState(false);
  const [isLoadingOlderThread, setIsLoadingOlderThread] = useState(false);
  const [isSendingThreadReply, setIsSendingThreadReply] = useState(false);
  const [threadIssue, setThreadIssue] = useState<AuthIssue | null>(null);
  const [threadSendIssue, setThreadSendIssue] = useState<AuthIssue | null>(null);
  const [threadDraft, setThreadDraft] = useState("");
  const [isChangingChannelReaction, setIsChangingChannelReaction] = useState(false);
  const [channelReactionIssue, setChannelReactionIssue] = useState<AuthIssue | null>(null);
  const [channelChangeTarget, setChannelChangeTarget] = useState<ChannelChangeTarget | null>(null);
  const [channelChangeIssue, setChannelChangeIssue] = useState<AuthIssue | null>(null);
  const [isChangingChannelMessage, setIsChangingChannelMessage] = useState(false);
  const [hasOlderMessages, setHasOlderMessages] = useState(false);
  const [selectedTeamId, setSelectedTeamId] = useState("");
  const [selectedChannelId, setSelectedChannelId] = useState("");
  const [membersTeam, setMembersTeam] = useState<Team | null>(null);
  const [tagsTeam, setTagsTeam] = useState<Team | null>(null);
  const [settingsTeam, setSettingsTeam] = useState<Team | null>(null);
  const [membersChannel, setMembersChannel] = useState<TeamChannel | null>(null);
  const [draft, setDraft] = useState("");
  const [isLoadingTeams, setIsLoadingTeams] = useState(true);
  const [isLoadingChannels, setIsLoadingChannels] = useState(false);
  const [isLoadingMoreChannels, setIsLoadingMoreChannels] = useState(false);
  const [isLoadingMessages, setIsLoadingMessages] = useState(false);
  const [isLoadingOlder, setIsLoadingOlder] = useState(false);
  const [isSending, setIsSending] = useState(false);
  const [teamsIssue, setTeamsIssue] = useState<AuthIssue | null>(null);
  const [channelsIssue, setChannelsIssue] = useState<AuthIssue | null>(null);
  const [pinnedChannelIds, setPinnedChannelIds] = useState<string[]>([]);
  const [isLoadingPinnedChannels, setIsLoadingPinnedChannels] = useState(false);
  const [pinningChannelId, setPinningChannelId] = useState<string | null>(null);
  const [pinnedChannelsIssue, setPinnedChannelsIssue] = useState<AuthIssue | null>(null);
  const [messagesIssue, setMessagesIssue] = useState<AuthIssue | null>(null);
  const [sendIssue, setSendIssue] = useState<AuthIssue | null>(null);
  const [channelNavigationFeedback, setChannelNavigationFeedback] = useState<ChannelNavigationFeedback | null>(null);
  const [teamsWidth, setTeamsWidth] = useState(initialTeamsWidth);
  const [isResizing, setIsResizing] = useState(false);
  const layoutRef = useRef<HTMLDivElement>(null);
  const resizeStart = useRef({ pointerX: 0, width: DEFAULT_TEAMS_WIDTH });
  const teamRequestId = useRef(0);
  const channelRequestId = useRef(0);
  const messageRequestId = useRef(0);
  const threadRequestId = useRef(0);
  const pinnedChannelsRequestId = useRef(0);
  const selectedTeamRef = useRef("");
  const selectedChannelRef = useRef("");
  const activeThreadRef = useRef<string | null>(null);
  const handledChannelNavigationRef = useRef("");
  const loadingSearchMessageRef = useRef<string | null>(null);
  const isLoadingMessagesRef = useRef(false);
  const preserveLoadedChannelsForTeamRef = useRef("");
  const changingChannelReactionRef = useRef(false);
  const changingChannelMessageRef = useRef(false);

  useEffect(() => { selectedTeamRef.current = selectedTeamId; }, [selectedTeamId]);
  useEffect(() => { selectedChannelRef.current = selectedChannelId; }, [selectedChannelId]);
  useEffect(() => { window.localStorage.setItem("superior-teams.teams-list-width", String(teamsWidth)); }, [teamsWidth]);

  const selectedTeam = useMemo(() => teams.find((team) => team.id === selectedTeamId), [teams, selectedTeamId]);
  const selectedChannel = useMemo(() => channels.find((channel) => channel.id === selectedChannelId), [channels, selectedChannelId]);

  const loadTeams = useCallback(async () => {
    const requestId = ++teamRequestId.current;
    setIsLoadingTeams(true);
    setTeamsIssue(null);
    try {
      const result = await fetchJoinedTeams();
      if (requestId !== teamRequestId.current) return;
      setTeams(result.items);
      setTeamsTruncated(result.truncated);
      setSelectedTeamId((current) => result.items.some((team) => team.id === current) ? current : result.items[0]?.id ?? "");
    } catch (error) {
      if (requestId === teamRequestId.current) setTeamsIssue(teamsIssueFromError(error, "Não foi possível carregar as equipes."));
    } finally {
      if (requestId === teamRequestId.current) setIsLoadingTeams(false);
    }
  }, []);

  useEffect(() => { void loadTeams(); return () => { teamRequestId.current += 1; }; }, [loadTeams]);

  const loadPinnedChannels = useCallback(async () => {
    const requestId = ++pinnedChannelsRequestId.current;
    setIsLoadingPinnedChannels(true);
    setPinnedChannelsIssue(null);
    try {
      const ids = await fetchPinnedChannels();
      if (requestId === pinnedChannelsRequestId.current) setPinnedChannelIds(ids);
    } catch (error) {
      if (requestId === pinnedChannelsRequestId.current) {
        setPinnedChannelsIssue(teamsIssueFromError(error, "Não foi possível carregar os canais favoritos."));
      }
    } finally {
      if (requestId === pinnedChannelsRequestId.current) setIsLoadingPinnedChannels(false);
    }
  }, []);

  useEffect(() => {
    void loadPinnedChannels();
    return () => { pinnedChannelsRequestId.current += 1; };
  }, [loadPinnedChannels]);

  const toggleChannelPin = useCallback(async (channelId: string, pinned: boolean) => {
    if (pinningChannelId) return;
    setPinningChannelId(channelId);
    setPinnedChannelsIssue(null);
    try {
      const ids = await setTeamChannelPinned(channelId, pinned);
      setPinnedChannelIds(ids);
    } catch (error) {
      setPinnedChannelsIssue(teamsIssueFromError(error, "Não foi possível alterar os canais favoritos."));
    } finally {
      setPinningChannelId(null);
    }
  }, [pinningChannelId]);

  useEffect(() => {
    const request = channelNavigationRequest;
    if (!request || request.requestId === handledChannelNavigationRef.current || isLoadingTeams) return;

    handledChannelNavigationRef.current = request.requestId;
    let active = true;
    setChannelNavigationFeedback({ kind: "searching", message: "Localizando o canal desta menção nas equipes acessíveis…" });

    void (async () => {
      try {
        if (teams.length === 0) {
          throw new Error(teamsIssue?.message ?? "Esta conta não retornou equipes acessíveis para localizar o canal.");
        }

        let nextTeamIndex = 0;
        let visitedPageCount = 0;
        let lookupIncomplete = teamsTruncated;
        let stopSearching = false;
        const searchTeam = async (): Promise<{ team: Team; channel: TeamChannel; channels: TeamChannel[]; nextCursor: string | null } | null> => {
          while (active && !stopSearching) {
            const team = teams[nextTeamIndex];
            if (!team) return null;
            nextTeamIndex += 1;

            let cursor: string | null = null;
            let loadedChannels: TeamChannel[] = [];
            for (let pageIndex = 0; pageIndex < MAX_CHANNEL_NAVIGATION_PAGES_PER_TEAM; pageIndex += 1) {
              if (!active || stopSearching) return null;
              if (visitedPageCount >= MAX_CHANNEL_NAVIGATION_PAGES_TOTAL) {
                lookupIncomplete = true;
                return null;
              }
              visitedPageCount += 1;
              const page = await fetchTeamChannels(team.id, cursor);
              loadedChannels = mergeChannels(loadedChannels, page.items);
              const channel = page.items.find((item) => item.id === request.channelId);
              if (channel) {
                stopSearching = true;
                return { team, channel, channels: loadedChannels, nextCursor: page.nextCursor };
              }
              if (!page.nextCursor) return null;
              if (pageIndex === MAX_CHANNEL_NAVIGATION_PAGES_PER_TEAM - 1) {
                lookupIncomplete = true;
                return null;
              }
              cursor = page.nextCursor;
            }
          }
          return null;
        };

        const searchResults = await Promise.all(Array.from({ length: Math.min(5, teams.length) }, () => searchTeam()));
        const found = searchResults.find((result) => result !== null) ?? null;
        if (!active) return;

        if (!found) {
          setChannelNavigationFeedback({
            kind: "error",
            message: lookupIncomplete
              ? "Não foi possível localizar este canal dentro do limite de busca. Selecione a equipe e o canal manualmente."
              : "O canal desta menção não está entre os canais que esta conta pode acessar. Selecione um canal manualmente.",
          });
          return;
        }

        channelRequestId.current += 1;
        const teamId = found.team.id;
        if (selectedTeamRef.current !== teamId) preserveLoadedChannelsForTeamRef.current = teamId;
        else preserveLoadedChannelsForTeamRef.current = "";
        selectedTeamRef.current = teamId;
        selectedChannelRef.current = found.channel.id;
        activeThreadRef.current = null;
        threadRequestId.current += 1;
        setSelectedTeamId(teamId);
        setSelectedChannelId(found.channel.id);
        setChannels(found.channels);
        setChannelCursor(found.nextCursor);
        setIsLoadingChannels(false);
        setIsLoadingMoreChannels(false);
        setMessages([]);
        setHighlightMessageId("");
        setPendingSearchMessage(request.messageId ? { channelId: found.channel.id, messageId: request.messageId, requestId: request.requestId } : null);
        setHasOlderMessages(false);
        setMessagesIssue(null);
        setSendIssue(null);
        setActiveThreadId(null);
        setThreadReplies([]);
        setHasOlderThreadReplies(false);
        setThreadIssue(null);
        setThreadSendIssue(null);
        setThreadDraft("");
        setChannelNavigationFeedback({
          kind: "success",
          message: `Canal “${found.channel.displayName}” aberto em “${found.team.displayName}”.`,
        });
      } catch (error) {
        if (active) {
          setChannelNavigationFeedback({
            kind: "error",
            message: teamsIssueFromError(error, "Não foi possível localizar o canal desta menção.").message,
          });
        }
      } finally {
        if (active) onChannelNavigationHandled(request.requestId);
      }
    })();

    return () => { active = false; };
  }, [channelNavigationRequest, isLoadingTeams, onChannelNavigationHandled, teams, teamsIssue, teamsTruncated]);

  const loadChannels = useCallback(async (teamId: string, cursor: string | null = null, append = false) => {
    const requestId = ++channelRequestId.current;
    if (append) setIsLoadingMoreChannels(true);
    else {
      setChannels([]);
      setChannelCursor(null);
      setSelectedChannelId("");
      setMessages([]);
      setHasOlderMessages(false);
      threadRequestId.current += 1;
      activeThreadRef.current = null;
      setActiveThreadId(null);
      setThreadReplies([]);
      setHasOlderThreadReplies(false);
      setIsLoadingThread(false);
      setIsLoadingOlderThread(false);
      setThreadIssue(null);
      setThreadSendIssue(null);
      setThreadDraft("");
      setChannelReactionIssue(null);
      setDraft("");
      setIsLoadingMoreChannels(false);
      setIsLoadingOlder(false);
      setMessagesIssue(null);
      setSendIssue(null);
      setIsLoadingChannels(true);
    }
    setChannelsIssue(null);
    try {
      const page = await fetchTeamChannels(teamId, cursor);
      if (requestId !== channelRequestId.current || selectedTeamRef.current !== teamId) return;
      setChannels((current) => append ? mergeChannels(current, page.items) : page.items);
      setChannelCursor(page.nextCursor);
      if (!append) setSelectedChannelId(page.items[0]?.id ?? "");
    } catch (error) {
      if (requestId === channelRequestId.current) setChannelsIssue(teamsIssueFromError(error, "Não foi possível carregar os canais desta equipe."));
    } finally {
      if (requestId === channelRequestId.current) {
        setIsLoadingChannels(false);
        setIsLoadingMoreChannels(false);
      }
    }
  }, []);

  useEffect(() => {
    if (!selectedTeamId) {
      setChannels([]);
      setSelectedChannelId("");
      return;
    }
    if (preserveLoadedChannelsForTeamRef.current === selectedTeamId) {
      preserveLoadedChannelsForTeamRef.current = "";
      return;
    }
    void loadChannels(selectedTeamId);
  }, [selectedTeamId, loadChannels]);

  const loadMessages = useCallback(async (teamId: string, channelId: string, channelTitle: string) => {
    const requestId = ++messageRequestId.current;
    setMessages([]);
    setHasOlderMessages(false);
    setIsLoadingOlder(false);
    setIsLoadingMessages(true);
    isLoadingMessagesRef.current = true;
    setMessagesIssue(null);
    try {
      try {
        const cached = await fetchCachedChannelMessages(teamId, channelId);
        if (requestId !== messageRequestId.current || selectedTeamRef.current !== teamId || selectedChannelRef.current !== channelId) return;
        setMessages(cached.items);
        setHasOlderMessages(cached.hasMoreOlder);
      } catch (error) {
        const cachedIssue = teamsIssueFromError(error, "Não foi possível abrir o histórico local.");
        if (cachedIssue.code === "auth_required") {
          setMessagesIssue(cachedIssue);
          return;
        }
      }
      if (requestId !== messageRequestId.current || selectedTeamRef.current !== teamId || selectedChannelRef.current !== channelId) return;
      const page = await syncChannelMessages(teamId, channelId, channelTitle);
      if (requestId !== messageRequestId.current || selectedTeamRef.current !== teamId || selectedChannelRef.current !== channelId) return;
      setMessages(page.items);
      setHasOlderMessages(page.hasMoreOlder);
    } catch (error) {
      if (requestId === messageRequestId.current) setMessagesIssue(teamsIssueFromError(error, "Não foi possível carregar as mensagens deste canal."));
    } finally {
      if (requestId === messageRequestId.current) {
        isLoadingMessagesRef.current = false;
        setIsLoadingMessages(false);
      }
    }
  }, []);

  useEffect(() => {
    if (!selectedTeamId || !selectedChannelId) {
      setMessages([]);
      setHasOlderMessages(false);
      return;
    }
    void loadMessages(selectedTeamId, selectedChannelId, selectedChannel?.displayName ?? "Canal");
  }, [selectedTeamId, selectedChannelId, selectedChannel?.displayName, loadMessages]);

  const refreshMessages = useCallback(() => {
    if (selectedTeamId && selectedChannelId) {
      void loadMessages(selectedTeamId, selectedChannelId, selectedChannel?.displayName ?? "Canal");
    }
  }, [selectedTeamId, selectedChannelId, selectedChannel?.displayName, loadMessages]);

  const loadOlderMessages = useCallback(async () => {
    const first = messages[0];
    if (!selectedTeamId || !selectedChannelId || !first || !hasOlderMessages || isLoadingOlder) return;
    const teamId = selectedTeamId;
    const channelId = selectedChannelId;
    const requestId = messageRequestId.current;
    setIsLoadingOlder(true);
    setMessagesIssue(null);
    try {
      const page = await fetchOlderChannelMessages(teamId, channelId, first.createdAt, first.id);
      if (requestId !== messageRequestId.current || selectedTeamRef.current !== teamId || selectedChannelRef.current !== channelId) return;
      setMessages((current) => mergeMessages(page.items, current).slice(0, MAX_CHANNEL_MESSAGES));
      setHasOlderMessages(page.hasMoreOlder);
    } catch (error) {
      if (requestId === messageRequestId.current) setMessagesIssue(teamsIssueFromError(error, "Não foi possível carregar mais mensagens."));
    } finally {
      if (requestId === messageRequestId.current) setIsLoadingOlder(false);
    }
  }, [selectedTeamId, selectedChannelId, messages, hasOlderMessages, isLoadingOlder]);

  useEffect(() => {
    const target = pendingSearchMessage;
    if (!target || !selectedChannelId) return;
    if (target.channelId !== selectedChannelId) {
      setPendingSearchMessage(null);
      setHighlightMessageId("");
      loadingSearchMessageRef.current = null;
      return;
    }
    if (messages.some((message) => message.id === target.messageId)) {
      setHighlightMessageId(target.messageId);
      setPendingSearchMessage(null);
      loadingSearchMessageRef.current = null;
      return;
    }
    if (isLoadingMessages || isLoadingMessagesRef.current || isLoadingOlder) return;
    if (!messages.length) {
      setPendingSearchMessage(null);
      setChannelNavigationFeedback({ kind: "error", message: "A mensagem foi encontrada no índice local, mas o canal não retornou mensagens para exibição." });
      return;
    }
    if (!hasOlderMessages) {
      setPendingSearchMessage(null);
      setChannelNavigationFeedback({ kind: "error", message: "A mensagem foi encontrada no índice local, mas não está mais disponível no histórico do canal." });
      return;
    }
    if (loadingSearchMessageRef.current === target.requestId) return;
    loadingSearchMessageRef.current = target.requestId;
    void loadOlderMessages().finally(() => {
      if (loadingSearchMessageRef.current === target.requestId) loadingSearchMessageRef.current = null;
    });
  }, [hasOlderMessages, isLoadingMessages, isLoadingOlder, loadOlderMessages, messages, pendingSearchMessage, selectedChannelId]);

  const loadThread = useCallback(async (teamId: string, channelId: string, parentMessageId: string) => {
    const requestId = ++threadRequestId.current;
    activeThreadRef.current = parentMessageId;
    setActiveThreadId(parentMessageId);
    setThreadReplies([]);
    setHasOlderThreadReplies(false);
    setThreadIssue(null);
    setThreadSendIssue(null);
    setThreadDraft("");
    setIsLoadingOlderThread(false);
    setIsLoadingThread(true);

    const isCurrent = () => requestId === threadRequestId.current
      && selectedTeamRef.current === teamId
      && selectedChannelRef.current === channelId
      && activeThreadRef.current === parentMessageId;

    try {
      try {
        const cached = await fetchCachedChannelReplies(teamId, channelId, parentMessageId);
        if (!isCurrent()) return;
        setThreadReplies(cached.items);
        setHasOlderThreadReplies(cached.hasMoreOlder);
      } catch (error) {
        const cachedIssue = teamsIssueFromError(error, "Não foi possível abrir as respostas locais.");
        if (cachedIssue.code === "auth_required") {
          setThreadIssue(cachedIssue);
          return;
        }
      }

      if (!isCurrent()) return;
      const page = await syncChannelReplies(teamId, channelId, parentMessageId);
      if (!isCurrent()) return;
      setThreadReplies(page.items);
      setHasOlderThreadReplies(page.hasMoreOlder);
      setThreadIssue(null);
    } catch (error) {
      if (isCurrent()) setThreadIssue(teamsIssueFromError(error, "Não foi possível carregar as respostas desta conversa."));
    } finally {
      if (isCurrent()) setIsLoadingThread(false);
    }
  }, []);

  const toggleThread = useCallback((parentMessageId: string) => {
    if (!selectedTeamId || !selectedChannelId) return;
    if (activeThreadRef.current === parentMessageId) {
      threadRequestId.current += 1;
      activeThreadRef.current = null;
      setActiveThreadId(null);
      setThreadReplies([]);
      setHasOlderThreadReplies(false);
      setIsLoadingThread(false);
      setIsLoadingOlderThread(false);
      setThreadIssue(null);
      setThreadSendIssue(null);
      setThreadDraft("");
      return;
    }
    void loadThread(selectedTeamId, selectedChannelId, parentMessageId);
  }, [selectedTeamId, selectedChannelId, loadThread]);

  const loadOlderThreadReplies = useCallback(async () => {
    const first = threadReplies[0];
    const parentMessageId = activeThreadRef.current;
    if (!selectedTeamId || !selectedChannelId || !parentMessageId || !first || !hasOlderThreadReplies || isLoadingOlderThread) return;
    const teamId = selectedTeamId;
    const channelId = selectedChannelId;
    const requestId = threadRequestId.current;
    setIsLoadingOlderThread(true);
    setThreadIssue(null);
    try {
      const page = await fetchOlderChannelReplies(teamId, channelId, parentMessageId, first.createdAt, first.id);
      if (requestId !== threadRequestId.current || activeThreadRef.current !== parentMessageId
        || selectedTeamRef.current !== teamId || selectedChannelRef.current !== channelId) return;
      setThreadReplies((current) => mergeReplies(page.items, current).slice(0, MAX_CHANNEL_REPLIES));
      setHasOlderThreadReplies(page.hasMoreOlder);
    } catch (error) {
      if (requestId === threadRequestId.current) setThreadIssue(teamsIssueFromError(error, "Não foi possível carregar respostas anteriores."));
    } finally {
      if (requestId === threadRequestId.current) setIsLoadingOlderThread(false);
    }
  }, [selectedTeamId, selectedChannelId, threadReplies, hasOlderThreadReplies, isLoadingOlderThread]);

  const sendThreadReply = useCallback(async (event: FormEvent<HTMLFormElement>, mentions: ChannelMention[], importance: ChannelMessageImportance) => {
    event.preventDefault();
    const teamId = selectedTeamId;
    const channelId = selectedChannelId;
    const parentMessageId = activeThreadRef.current;
    const body = threadDraft;
    if (!teamId || !channelId || !parentMessageId || !body.trim() || isSendingThreadReply) return;
    const requestId = threadRequestId.current;
    setIsSendingThreadReply(true);
    setThreadSendIssue(null);
    try {
      const created = await postChannelReply(teamId, channelId, parentMessageId, body, mentions, importance);
      if (requestId === threadRequestId.current && activeThreadRef.current === parentMessageId
        && selectedTeamRef.current === teamId && selectedChannelRef.current === channelId) {
        setThreadReplies((current) => mergeReplies(current, [created]).slice(-MAX_CHANNEL_REPLIES));
        setThreadDraft((current) => current === body ? "" : current);
      }
    } catch (error) {
      const issue = teamsIssueFromError(error, "Não foi possível enviar a resposta.");
      if (requestId === threadRequestId.current && activeThreadRef.current === parentMessageId) setThreadSendIssue(issue);
    } finally {
      setIsSendingThreadReply(false);
    }
  }, [selectedTeamId, selectedChannelId, threadDraft, isSendingThreadReply]);

  const changeChannelMessageReaction = useCallback(async (messageId: string, reactionType: string, remove: boolean) => {
    const teamId = selectedTeamId;
    const channelId = selectedChannelId;
    if (!teamId || !channelId || changingChannelReactionRef.current) return;
    changingChannelReactionRef.current = true;
    setIsChangingChannelReaction(true);
    setChannelReactionIssue(null);
    try {
      const updated = await updateChannelMessageReaction(teamId, channelId, messageId, reactionType, remove);
      if (selectedTeamRef.current === teamId && selectedChannelRef.current === channelId) {
        setMessages((current) => current.map((message) => message.id === updated.id ? updated : message));
      }
    } catch (error) {
      if (selectedTeamRef.current === teamId && selectedChannelRef.current === channelId) {
        setChannelReactionIssue(teamsIssueFromError(error, "Não foi possível atualizar a reação."));
      }
    } finally {
      changingChannelReactionRef.current = false;
      setIsChangingChannelReaction(false);
    }
  }, [selectedTeamId, selectedChannelId]);

  const changeChannelReplyReaction = useCallback(async (
    parentMessageId: string,
    replyId: string,
    reactionType: string,
    remove: boolean,
  ) => {
    const teamId = selectedTeamId;
    const channelId = selectedChannelId;
    if (!teamId || !channelId || changingChannelReactionRef.current) return;
    changingChannelReactionRef.current = true;
    setIsChangingChannelReaction(true);
    setChannelReactionIssue(null);
    try {
      const updated = await updateChannelReplyReaction(teamId, channelId, parentMessageId, replyId, reactionType, remove);
      if (selectedTeamRef.current === teamId && selectedChannelRef.current === channelId
        && activeThreadRef.current === parentMessageId) {
        setThreadReplies((current) => mergeReplies(current, [updated]));
      }
    } catch (error) {
      if (selectedTeamRef.current === teamId && selectedChannelRef.current === channelId) {
        setChannelReactionIssue(teamsIssueFromError(error, "Não foi possível atualizar a reação."));
      }
    } finally {
      changingChannelReactionRef.current = false;
      setIsChangingChannelReaction(false);
    }
  }, [selectedTeamId, selectedChannelId]);

  const requestChannelMessageChange = useCallback((message: ChannelMessage, action: MessageChangeKind) => {
    setChannelChangeIssue(null);
    setChannelChangeTarget({ kind: "message", action, item: message });
  }, []);

  const requestChannelReplyChange = useCallback((reply: ChannelReply, action: MessageChangeKind) => {
    setChannelChangeIssue(null);
    setChannelChangeTarget({ kind: "reply", action, item: reply });
  }, []);

  const saveChannelMessageChange = useCallback(async (body: string) => {
    const target = channelChangeTarget;
    if (!target || changingChannelMessageRef.current) return;
    changingChannelMessageRef.current = true;
    setIsChangingChannelMessage(true);
    setChannelChangeIssue(null);
    try {
      if (target.kind === "message") {
        const updated = target.action === "edit"
          ? await editChannelMessage(target.item.teamId, target.item.channelId, target.item.id, body)
          : await deleteChannelMessage(target.item.teamId, target.item.channelId, target.item.id);
        if (selectedTeamRef.current === target.item.teamId && selectedChannelRef.current === target.item.channelId) {
          setMessages((current) => current.map((message) => message.id === updated.id ? updated : message));
        }
      } else {
        const updated = target.action === "edit"
          ? await editChannelReply(
            target.item.teamId,
            target.item.channelId,
            target.item.parentMessageId,
            target.item.id,
            body,
          )
          : await deleteChannelReply(
            target.item.teamId,
            target.item.channelId,
            target.item.parentMessageId,
            target.item.id,
          );
        if (selectedTeamRef.current === target.item.teamId
          && selectedChannelRef.current === target.item.channelId
          && activeThreadRef.current === target.item.parentMessageId) {
          setThreadReplies((current) => current.map((reply) => reply.id === updated.id ? updated : reply));
        }
      }
      setChannelChangeTarget(null);
      setChannelChangeIssue(null);
    } catch (error) {
      setChannelChangeIssue(teamsIssueFromError(error, "Não foi possível alterar a mensagem do canal."));
    } finally {
      changingChannelMessageRef.current = false;
      setIsChangingChannelMessage(false);
    }
  }, [channelChangeTarget]);

  const sendMessage = useCallback(async (event: FormEvent<HTMLFormElement>, mentions: ChannelMention[], importance: ChannelMessageImportance) => {
    event.preventDefault();
    const teamId = selectedTeamId;
    const channelId = selectedChannelId;
    const body = draft;
    if (!teamId || !channelId || !body.trim() || isSending) return;
    setIsSending(true);
    setSendIssue(null);
    try {
      const created = await postChannelMessage(teamId, channelId, selectedChannel?.displayName ?? "Canal", body, mentions, importance);
      if (selectedTeamRef.current === teamId && selectedChannelRef.current === channelId) {
        setMessages((current) => mergeMessages(current, [created]).slice(-MAX_CHANNEL_MESSAGES));
        setDraft((current) => current === body ? "" : current);
      }
    } catch (error) {
      const issue = teamsIssueFromError(error, "Não foi possível enviar a mensagem.");
      if (selectedTeamRef.current === teamId && selectedChannelRef.current === channelId) setSendIssue(issue);
    } finally {
      setIsSending(false);
    }
  }, [selectedTeamId, selectedChannelId, selectedChannel?.displayName, draft, isSending]);

  const sendChannelFile = useCallback(async (path: string, name: string, mentions: ChannelMention[], importance: ChannelMessageImportance) => {
    const teamId = selectedTeamId;
    const channelId = selectedChannelId;
    const body = draft;
    if (!teamId || !channelId || isSending) return;
    setIsSending(true);
    setSendIssue(null);
    try {
      const created = await postChannelFileMessage(
        teamId,
        channelId,
        selectedChannel?.displayName ?? "Canal",
        body,
        mentions,
        path,
        name,
        importance,
      );
      if (selectedTeamRef.current === teamId && selectedChannelRef.current === channelId) {
        setMessages((current) => mergeMessages(current, [created]).slice(-MAX_CHANNEL_MESSAGES));
        setDraft((current) => current === body ? "" : current);
      }
    } catch (error) {
      const issue = teamsIssueFromError(
        error,
        "Não foi possível publicar o arquivo. Se o envio terminou, ele pode permanecer na pasta Arquivos do canal.",
      );
      if (selectedTeamRef.current === teamId && selectedChannelRef.current === channelId) setSendIssue(issue);
    } finally {
      setIsSending(false);
    }
  }, [selectedTeamId, selectedChannelId, selectedChannel?.displayName, draft, isSending]);

  const handleSelectTeam = useCallback((teamId: string) => {
    if (teamId === selectedTeamId) return;
    selectedTeamRef.current = teamId;
    selectedChannelRef.current = "";
    activeThreadRef.current = null;
    threadRequestId.current += 1;
    setSelectedTeamId(teamId);
    setSelectedChannelId("");
    setActiveThreadId(null);
    setThreadReplies([]);
    setHasOlderThreadReplies(false);
    setThreadIssue(null);
    setThreadSendIssue(null);
    setThreadDraft("");
    setChannelReactionIssue(null);
    setMessagesIssue(null);
    setSendIssue(null);
  }, [selectedTeamId]);

  const handleSelectChannel = useCallback((channelId: string) => {
    if (channelId === selectedChannelId) return;
    selectedChannelRef.current = channelId;
    activeThreadRef.current = null;
    threadRequestId.current += 1;
    setSelectedChannelId(channelId);
    setActiveThreadId(null);
    setThreadReplies([]);
    setHasOlderThreadReplies(false);
    setThreadIssue(null);
    setThreadSendIssue(null);
    setThreadDraft("");
    setChannelReactionIssue(null);
    setDraft("");
    setMessagesIssue(null);
    setSendIssue(null);
  }, [selectedChannelId]);

  const handleCreateChannel = useCallback(async (teamId: string, name: string, membershipType: "standard" | "private" | "shared") => {
    const created = await createTeamChannel(teamId, name, membershipType);
    if (selectedTeamRef.current === teamId) {
      setChannels((current) => mergeChannels(current, [created]));
      setChannelsIssue(null);
      handleSelectChannel(created.id);
    }
    return created;
  }, [handleSelectChannel]);

  const handleUpdateTeam = useCallback(async (teamId: string, name: string, description: string) => {
    await updateTeamDetails(teamId, name, description);
    const updated = (team: Team) => team.id === teamId ? { ...team, displayName: name.trim(), description: description.trim() || null } : team;
    setTeams((current) => current.map(updated).sort((left, right) => left.displayName.toLocaleLowerCase().localeCompare(right.displayName.toLocaleLowerCase())));
    setMembersTeam((current) => current ? updated(current) : current);
  }, []);

  const handleSetTeamArchived = useCallback(async (teamId: string, archived: boolean) => {
    await setTeamArchived(teamId, archived);
    const updated = (team: Team) => team.id === teamId ? { ...team, isArchived: archived } : team;
    setTeams((current) => current.map(updated));
    setMembersTeam((current) => current ? updated(current) : current);
    if (archived) {
      setChannelChangeTarget(null);
      setChannelChangeIssue(null);
    }
  }, []);

  const handleCreateTeam = useCallback(async (name: string, description: string, firstChannelName: string) => {
    const created = await createTeam(name, description, firstChannelName);
    setTeams((current) => [...current.filter((team) => team.id !== created.id), created]
      .sort((left, right) => left.displayName.localeCompare(right.displayName, "pt-BR", { sensitivity: "base" })));
    setTeamsIssue(null);
    handleSelectTeam(created.id);
    return created;
  }, [handleSelectTeam]);

  const handleRenameChannel = useCallback(async (teamId: string, channelId: string, name: string, description: string) => {
    const renamed = await renameTeamChannel(teamId, channelId, name, description);
    setChannels((current) => current.map((channel) => channel.id === channelId ? { ...channel, displayName: renamed.displayName, description: renamed.description } : channel));
    return renamed;
  }, []);

  const handleSetChannelArchived = useCallback(async (teamId: string, channelId: string, archived: boolean) => {
    await setChannelArchived(teamId, channelId, archived);
    setChannels((current) => current.map((channel) => channel.id === channelId ? { ...channel, isArchived: archived } : channel));
    if (archived) {
      setChannelChangeTarget(null);
      setChannelChangeIssue(null);
    }
  }, []);

  const handleDeleteChannel = useCallback(async (teamId: string, channelId: string) => {
    await deleteTeamChannel(teamId, channelId);
    void setTeamChannelPinned(channelId, false)
      .then(setPinnedChannelIds)
      .catch(() => setPinnedChannelIds((current) => current.filter((id) => id !== channelId)));
    if (selectedTeamRef.current === teamId) {
      const remaining = channels.filter((channel) => channel.id !== channelId);
      setChannels(remaining);
      if (selectedChannelRef.current === channelId) {
        handleSelectChannel(remaining[0]?.id ?? "");
      }
    }
  }, [channels, handleSelectChannel]);

  const refreshAll = useCallback(() => {
    void loadTeams();
    refreshMessages();
  }, [loadTeams, refreshMessages]);

  const resizePointerDown = (event: PointerEvent<HTMLButtonElement>) => {
    if (event.button !== 0) return;
    resizeStart.current = { pointerX: event.clientX, width: teamsWidth };
    setIsResizing(true);
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const resizePointerMove = (event: PointerEvent<HTMLButtonElement>) => {
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
    const layout = layoutRef.current;
    const min = minTeamsWidth();
    const max = maxTeamsWidth(layout);
    setTeamsWidth(clamp(resizeStart.current.width + event.clientX - resizeStart.current.pointerX, min, Math.max(min, max)));
  };
  const stopResizing = (event: PointerEvent<HTMLButtonElement>) => {
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
    setIsResizing(false);
  };
  const resizeByKeyboard = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const layout = layoutRef.current;
    const min = minTeamsWidth();
    const max = maxTeamsWidth(layout);
    setTeamsWidth((current) => clamp(current + (event.key === "ArrowRight" ? 12 : -12), min, Math.max(min, max)));
  };

  return (
    <div ref={layoutRef} className={`relative grid h-full min-h-0 w-full grid-cols-[var(--teams-list-width,_270px)_1px_minmax(0,1fr)] bg-surface-1 max-[680px]:grid-cols-[minmax(120px,var(--teams-list-width))_1px_minmax(0,1fr)] ${isResizing ? "cursor-col-resize select-none [&_*]:cursor-col-resize [&_*]:select-none" : ""}`} style={{ "--teams-list-width": `${teamsWidth}px` } as CSSProperties}>
      {channelNavigationFeedback && <div
        className={`absolute left-3 right-3 top-3 z-20 mx-auto flex max-w-2xl items-center justify-between gap-3 rounded-lg border px-4 py-2.5 text-sm shadow-lg ${channelNavigationFeedback.kind === "error" ? "border-warning/30 bg-surface-2 text-warning" : channelNavigationFeedback.kind === "success" ? "border-good/30 bg-surface-2 text-good" : "border-line bg-surface-2 text-app-text"}`}
        role={channelNavigationFeedback.kind === "error" ? "alert" : "status"}
        aria-live={channelNavigationFeedback.kind === "error" ? "assertive" : "polite"}
      >
        <span className="flex min-w-0 items-center gap-2">
          {channelNavigationFeedback.kind === "searching" && <span className="size-4 shrink-0 animate-spin rounded-full border-2 border-current border-t-transparent" aria-hidden="true" />}
          <span className="min-w-0">{channelNavigationFeedback.message}</span>
        </span>
        {channelNavigationFeedback.kind !== "searching" && <button
          className="shrink-0 rounded px-2 py-1 text-xs font-semibold text-muted transition-colors hover:bg-surface-3 hover:text-app-text"
          type="button"
          onClick={() => setChannelNavigationFeedback(null)}
        >Fechar</button>}
      </div>}
      <TeamSidebar
        teams={teams}
        channels={channels}
        selectedTeamId={selectedTeamId}
        selectedChannelId={selectedChannelId}
        isLoadingTeams={isLoadingTeams}
        isLoadingChannels={isLoadingChannels}
        isLoadingMoreChannels={isLoadingMoreChannels}
        teamsIssue={teamsIssue}
        channelsIssue={channelsIssue}
        pinnedChannelIds={pinnedChannelIds}
        isLoadingPinnedChannels={isLoadingPinnedChannels}
        pinningChannelId={pinningChannelId}
        pinnedChannelsIssue={pinnedChannelsIssue}
        truncated={teamsTruncated}
        channelCursor={channelCursor}
        onRefresh={refreshAll}
        onShowMembers={(teamId) => setMembersTeam(teams.find((team) => team.id === teamId) ?? null)}
        onShowTags={(teamId) => setTagsTeam(teams.find((team) => team.id === teamId) ?? null)}
        onSelectTeam={handleSelectTeam}
        onSelectChannel={handleSelectChannel}
        onRetryChannels={() => selectedTeamId && void loadChannels(selectedTeamId)}
        onRetryPinnedChannels={() => void loadPinnedChannels()}
        onToggleChannelPin={(channelId, pinned) => void toggleChannelPin(channelId, pinned)}
        onLoadMoreChannels={() => selectedTeamId && channelCursor && void loadChannels(selectedTeamId, channelCursor, true)}
        onCreateChannel={handleCreateChannel}
        onCreateTeam={handleCreateTeam}
        onRenameChannel={handleRenameChannel}
        onDeleteChannel={handleDeleteChannel}
        onSetChannelArchived={handleSetChannelArchived}
        onUpdateTeam={handleUpdateTeam}
        onSetTeamArchived={handleSetTeamArchived}
        onOpenTeamSettings={setSettingsTeam}
      />
      <button
        type="button"
        className="relative z-[2] h-full w-px min-h-0 min-w-0 justify-self-stretch border-0 border-l border-line bg-transparent p-0 outline-none cursor-col-resize touch-none"
        role="separator"
        aria-orientation="vertical"
        aria-label="Redimensionar lista de equipes"
        aria-valuenow={teamsWidth}
        aria-valuemin={minTeamsWidth()}
        aria-valuemax={maxTeamsWidth(layoutRef.current)}
        onPointerDown={resizePointerDown}
        onPointerMove={resizePointerMove}
        onPointerUp={stopResizing}
        onPointerCancel={stopResizing}
        onKeyDown={resizeByKeyboard}
      >
        <span className="absolute left-1/2 top-0 z-[3] h-full w-[7px] -translate-x-1/2 cursor-col-resize touch-none" />
      </button>
      <ChannelConversation
        team={selectedTeam}
        channel={selectedChannel}
        readOnly={Boolean(selectedTeam?.isArchived || selectedChannel?.isArchived)}
        messages={messages}
        highlightMessageId={highlightMessageId}
        activeThreadId={activeThreadId}
        threadReplies={threadReplies}
        hasOlderThreadReplies={hasOlderThreadReplies}
        isLoadingThread={isLoadingThread}
        isLoadingOlderThread={isLoadingOlderThread}
        isSendingThreadReply={isSendingThreadReply}
        threadIssue={threadIssue}
        threadSendIssue={threadSendIssue}
        threadDraft={threadDraft}
        isChangingChannelReaction={isChangingChannelReaction}
        isChangingMessage={isChangingChannelMessage}
        reactionIssue={channelReactionIssue}
        hasOlderMessages={hasOlderMessages}
        isLoading={isLoadingMessages}
        isLoadingOlder={isLoadingOlder}
        isSending={isSending}
        issue={messagesIssue}
        sendIssue={sendIssue}
        draft={draft}
        onDraftChange={setDraft}
        onThreadDraftChange={setThreadDraft}
        onRefresh={refreshMessages}
        onShowMembers={() => selectedChannel && setMembersChannel(selectedChannel)}
        onLoadOlder={loadOlderMessages}
        onSend={sendMessage}
        onSendAttachment={sendChannelFile}
        onToggleThread={toggleThread}
        onRetryThread={(parentMessageId) => selectedTeamId && selectedChannelId && void loadThread(selectedTeamId, selectedChannelId, parentMessageId)}
        onLoadOlderThread={loadOlderThreadReplies}
        onSendThreadReply={sendThreadReply}
        onChangeMessageReaction={changeChannelMessageReaction}
        onChangeReplyReaction={changeChannelReplyReaction}
        onChangeMessage={requestChannelMessageChange}
        onChangeReply={requestChannelReplyChange}
      />
      {channelChangeTarget && <MessageChangeDialog
        kind={channelChangeTarget.action}
        originalBody={channelChangeTarget.item.body}
        description={channelChangeTarget.action === "edit"
          ? "A edição substitui o conteúdo por texto simples; formatação será removida. Anexos, links e menções não podem ser editados."
          : undefined}
        isSaving={isChangingChannelMessage}
        issue={channelChangeIssue?.message ?? null}
        onClose={() => setChannelChangeTarget(null)}
        onSave={(body) => void saveChannelMessageChange(body)}
      />}
      {membersTeam && <TeamMembersDialog teamId={membersTeam.id} teamName={membersTeam.displayName} isArchived={membersTeam.isArchived} onClose={() => setMembersTeam(null)} />}
      {tagsTeam && <TeamTagsDialog teamId={tagsTeam.id} teamName={tagsTeam.displayName} isArchived={tagsTeam.isArchived} onClose={() => setTagsTeam(null)} />}
      {settingsTeam && <TeamSettingsDialog team={settingsTeam} onClose={() => setSettingsTeam(null)} />}
      {membersChannel && <ChannelMembersDialog teamId={membersChannel.teamId} channelId={membersChannel.id} channelName={membersChannel.displayName} membershipType={membersChannel.membershipType} onClose={() => setMembersChannel(null)} />}
    </div>
  );
}

function mergeChannels(current: TeamChannel[], incoming: TeamChannel[]) {
  const byId = new Map(current.map((channel) => [channel.id, channel]));
  incoming.forEach((channel) => byId.set(channel.id, channel));
  return [...byId.values()];
}

function mergeMessages(current: ChannelMessage[], incoming: ChannelMessage[]) {
  const byId = new Map(current.map((message) => [message.id, message]));
  incoming.forEach((message) => byId.set(message.id, message));
  return [...byId.values()].sort((left, right) => left.createdAt.localeCompare(right.createdAt) || left.id.localeCompare(right.id));
}

function mergeReplies(current: ChannelReply[], incoming: ChannelReply[]) {
  const byId = new Map(current.map((reply) => [reply.id, reply]));
  incoming.forEach((reply) => byId.set(reply.id, reply));
  return [...byId.values()].sort((left, right) => left.createdAt.localeCompare(right.createdAt) || left.id.localeCompare(right.id));
}

function clamp(value: number, min: number, max: number) {
  return Math.min(max, Math.max(min, value));
}

