import { invoke } from "@tauri-apps/api/core";
import { useAuthStore, type AuthIssue } from "../../stores/auth.store";
import type { MessageReactionSummary } from "../../components/MessageReactions";
export type { AuthIssue } from "../../stores/auth.store";

export type Team = {
  id: string;
  displayName: string;
  description: string | null;
  isArchived: boolean;
};

export type TeamsCatalog = { items: Team[]; truncated: boolean };
export type TeamSettings = {
  allowCreateUpdateChannels: boolean;
  allowCreatePrivateChannels: boolean;
  allowDeleteChannels: boolean;
  allowUserEditMessages: boolean;
  allowUserDeleteMessages: boolean;
};

export type TeamMember = {
  membershipId: string;
  userId: string | null;
  displayName: string;
  email: string | null;
  roles: string[];
  isIndirect: boolean;
};

export type TeamMemberPage = { items: TeamMember[]; nextCursor: string | null };
export type TeamTag = {
  id: string;
  displayName: string;
  description: string | null;
  memberCount: number | null;
  tagType: string | null;
};
export type TeamTagMember = { id: string; userId: string; displayName: string | null };
export type TeamTagCollection = { items: TeamTag[]; truncated: boolean };
export type TeamTagMemberPage = { items: TeamTagMember[]; nextCursor: string | null };
export type SharedChannelTeam = {
  id: string;
  displayName: string | null;
  tenantId: string | null;
  isHostTeam: boolean;
};
export type SharedChannelTeamPage = { items: SharedChannelTeam[]; nextCursor: string | null };
export type SharedChannelAllowedMember = {
  membershipId: string;
  userId: string | null;
  displayName: string | null;
  email: string | null;
  tenantId: string | null;
  roles: string[];
};
export type SharedChannelAllowedMemberPage = { items: SharedChannelAllowedMember[]; nextCursor: string | null };
export type TeamDirectoryPerson = {
  id: string;
  displayName: string | null;
  mail: string | null;
  userPrincipalName: string | null;
};
export type ChannelMention = { start: number; length: number; kind?: "user" | "team"; userId: string; displayName: string };

export type TeamChannel = {
  id: string;
  teamId: string;
  displayName: string;
  description: string | null;
  membershipType: string;
  isArchived: boolean;
};

export type TeamChannelPage = { items: TeamChannel[]; nextCursor: string | null };
export type TeamChannelTab = {
  id: string;
  displayName: string;
  appName: string | null;
  webUrl: string | null;
};

export type ChannelFile = {
  id: string;
  name: string;
  webUrl: string | null;
  size: number;
  lastModifiedAt: string | null;
  isFolder: boolean;
  childCount: number | null;
  mimeType: string | null;
};

export type ChannelFilesPage = {
  driveId: string;
  folderId: string;
  folderName: string;
  items: ChannelFile[];
  nextCursor: string | null;
};

export type ChannelMessage = {
  id: string;
  teamId: string;
  channelId: string;
  senderId: string | null;
  senderName: string;
  body: string;
  createdAt: string;
  isMine: boolean;
  deliveryState: string;
  isImportant: boolean;
  isUrgent: boolean;
  reactions: MessageReactionSummary[];
  attachments: ChannelMessageAttachment[];
  content?: import("../chat/MessageContentView").MessageContent;
};

export type ChannelMessageAttachment = {
  id: string;
  name: string;
  webUrl: string | null;
};

export type ChannelMessagePage = { items: ChannelMessage[]; hasMoreOlder: boolean };

export type ChannelReply = {
  id: string;
  teamId: string;
  channelId: string;
  parentMessageId: string;
  senderId: string | null;
  senderName: string;
  body: string;
  createdAt: string;
  isMine: boolean;
  deliveryState: string;
  isImportant: boolean;
  isUrgent: boolean;
  reactions: MessageReactionSummary[];
  content?: import("../chat/MessageContentView").MessageContent;
};

export type ChannelReplyPage = { items: ChannelReply[]; hasMoreOlder: boolean };

export function fetchJoinedTeams() {
  return invoke<TeamsCatalog>("list_joined_teams");
}

export function createTeam(name: string, description: string, firstChannelName: string) {
  return invoke<Team>("create_team", { name, description, firstChannelName: firstChannelName || null });
}

export function updateTeamDetails(teamId: string, name: string, description: string) {
  return invoke<void>("update_team_details", { teamId, name, description });
}

export function setTeamArchived(teamId: string, archived: boolean) {
  return invoke<void>("set_team_archived", { teamId, archived });
}

export function setChannelArchived(teamId: string, channelId: string, archived: boolean) {
  return invoke<void>("set_channel_archived", { teamId, channelId, archived });
}

export function fetchTeamSettings(teamId: string) {
  return invoke<TeamSettings>("get_team_settings", { teamId });
}

export function updateTeamSettings(teamId: string, settings: TeamSettings) {
  return invoke<void>("update_team_settings", { teamId, settings });
}

export function fetchTeamMembers(teamId: string, cursor: string | null = null) {
  return invoke<TeamMemberPage>("list_team_members", { teamId, cursor });
}

export function fetchTeamTags(teamId: string) {
  return invoke<TeamTagCollection>("list_team_tags", { teamId });
}

export function fetchTeamTagMembers(teamId: string, tagId: string, cursor: string | null = null) {
  return invoke<TeamTagMemberPage>("list_team_tag_members", { teamId, tagId, cursor });
}

export function createTeamTag(teamId: string, displayName: string, memberUserIds: string[]) {
  return invoke<TeamTag>("create_team_tag", { teamId, displayName, memberUserIds });
}

export function updateTeamTag(teamId: string, tagId: string, displayName: string) {
  return invoke<TeamTag>("update_team_tag", { teamId, tagId, displayName });
}

export function deleteTeamTag(teamId: string, tagId: string) {
  return invoke<void>("delete_team_tag", { teamId, tagId });
}

export function removeTeamTagMember(teamId: string, tagId: string, memberId: string) {
  return invoke<void>("remove_team_tag_member", { teamId, tagId, memberId });
}

export function searchTeamDirectory(query: string) {
  return invoke<TeamDirectoryPerson[]>("search_directory_people", { query });
}

export function addTeamMember(teamId: string, userId: string) {
  return invoke<TeamMember>("add_team_member", { teamId, userId });
}

export function inviteTeamGuest(teamId: string, email: string) {
  return invoke<TeamMember>("invite_team_guest", { teamId, email });
}

export function promoteTeamMember(teamId: string, membershipId: string) {
  return invoke<TeamMember>("promote_team_member", { teamId, membershipId });
}

export function removeTeamMember(teamId: string, membershipId: string) {
  return invoke<void>("remove_team_member", { teamId, membershipId });
}

export function fetchChannelMembers(teamId: string, channelId: string, cursor: string | null = null) {
  return invoke<TeamMemberPage>("list_channel_members", { teamId, channelId, cursor });
}

export function fetchSharedChannelTeams(teamId: string, channelId: string, cursor: string | null = null) {
  return invoke<SharedChannelTeamPage>("list_shared_channel_teams", { teamId, channelId, cursor });
}

export function fetchSharedChannelAllowedMembers(teamId: string, channelId: string, sharedTeamId: string, cursor: string | null = null) {
  return invoke<SharedChannelAllowedMemberPage>("list_shared_channel_allowed_members", { teamId, channelId, sharedTeamId, cursor });
}

export function unshareChannelFromTeam(teamId: string, channelId: string, sharedTeamId: string) {
  return invoke<void>("unshare_channel_from_team", { teamId, channelId, sharedTeamId });
}

export function addChannelMember(teamId: string, channelId: string, userId: string) {
  return invoke<TeamMember>("add_channel_member", { teamId, channelId, userId });
}

export function promoteChannelMember(teamId: string, channelId: string, membershipId: string) {
  return invoke<TeamMember>("promote_channel_member", { teamId, channelId, membershipId });
}

export function removeChannelMember(teamId: string, channelId: string, membershipId: string) {
  return invoke<void>("remove_channel_member", { teamId, channelId, membershipId });
}

export function fetchTeamChannels(teamId: string, cursor: string | null = null) {
  return invoke<TeamChannelPage>("list_team_channels", { teamId, cursor });
}

export function fetchPinnedChannels() {
  return invoke<string[]>("list_pinned_channels");
}

export function setTeamChannelPinned(channelId: string, pinned: boolean) {
  return invoke<string[]>("set_channel_pinned", { channelId, pinned });
}

export function createTeamChannel(teamId: string, name: string, membershipType: "standard" | "private" | "shared") {
  return invoke<TeamChannel>("create_team_channel", { teamId, name, membershipType });
}

export function renameTeamChannel(teamId: string, channelId: string, name: string, description: string) {
  return invoke<TeamChannel>("rename_team_channel", { teamId, channelId, name, description });
}

export function deleteTeamChannel(teamId: string, channelId: string) {
  return invoke<void>("delete_team_channel", { teamId, channelId });
}

export function fetchChannelFiles(
  teamId: string,
  channelId: string,
  location?: Pick<ChannelFilesPage, "driveId" | "folderId" | "folderName">,
  cursor: string | null = null,
) {
  return invoke<ChannelFilesPage>("list_channel_files", {
    teamId,
    channelId,
    driveId: location?.driveId ?? null,
    folderId: location?.folderId ?? null,
    folderName: location?.folderName ?? null,
    cursor,
  });
}

export function fetchChannelTabs(teamId: string, channelId: string) {
  return invoke<TeamChannelTab[]>("list_channel_tabs", { teamId, channelId });
}

export function deleteChannelTab(teamId: string, channelId: string, tabId: string) {
  return invoke<void>("delete_channel_tab", { teamId, channelId, tabId });
}

export function addChannelWebsiteTab(teamId: string, channelId: string, displayName: string, websiteUrl: string) {
  return invoke<TeamChannelTab>("add_channel_website_tab", { teamId, channelId, displayName, websiteUrl });
}

export function openChannelTab(webUrl: string) {
  return invoke<void>("open_channel_tab", { webUrl });
}

export function openChannelFile(webUrl: string) {
  return invoke<void>("open_channel_file", { webUrl });
}

export function uploadChannelFile(driveId: string, folderId: string, path: string, name: string) {
  return invoke<ChannelFile>("upload_channel_file", { driveId, folderId, path, name });
}

export function createChannelFolder(driveId: string, parentFolderId: string, name: string) {
  return invoke<ChannelFile>("create_channel_folder", { driveId, parentFolderId, name });
}

export function renameChannelFile(driveId: string, itemId: string, name: string) {
  return invoke<ChannelFile>("rename_channel_file", { driveId, itemId, name });
}

export function deleteChannelFile(driveId: string, itemId: string) {
  return invoke<void>("delete_channel_file", { driveId, itemId });
}

export function fetchCachedChannelMessages(teamId: string, channelId: string) {
  return invoke<ChannelMessagePage>("get_cached_channel_messages", { teamId, channelId });
}

export function syncChannelMessages(teamId: string, channelId: string, channelTitle: string) {
  return invoke<ChannelMessagePage>("sync_channel_messages", { teamId, channelId, channelTitle });
}

export function fetchOlderChannelMessages(teamId: string, channelId: string, beforeCreatedAt: string, beforeId: string) {
  return invoke<ChannelMessagePage>("load_older_channel_messages", { teamId, channelId, beforeCreatedAt, beforeId });
}

export type ChannelMessageImportance = "normal" | "high" | "urgent";

export function postChannelMessage(teamId: string, channelId: string, channelTitle: string, body: string, mentions: ChannelMention[], importance: ChannelMessageImportance = "normal") {
  return invoke<ChannelMessage>("send_channel_message", { teamId, channelId, channelTitle, body, mentions, isImportant: importance === "high", isUrgent: importance === "urgent" });
}

export function postChannelFileMessage(teamId: string, channelId: string, channelTitle: string, body: string, mentions: ChannelMention[], path: string, name: string, importance: ChannelMessageImportance = "normal") {
  return invoke<ChannelMessage>("send_channel_file_message", { teamId, channelId, channelTitle, body, mentions, path, name, isImportant: importance === "high", isUrgent: importance === "urgent" });
}

export function fetchCachedChannelReplies(teamId: string, channelId: string, parentMessageId: string) {
  return invoke<ChannelReplyPage>("get_cached_channel_replies", { teamId, channelId, parentMessageId });
}

export function syncChannelReplies(teamId: string, channelId: string, parentMessageId: string) {
  return invoke<ChannelReplyPage>("sync_channel_replies", { teamId, channelId, parentMessageId });
}

export function fetchOlderChannelReplies(
  teamId: string,
  channelId: string,
  parentMessageId: string,
  beforeCreatedAt: string,
  beforeId: string,
) {
  return invoke<ChannelReplyPage>("load_older_channel_replies", {
    teamId,
    channelId,
    parentMessageId,
    beforeCreatedAt,
    beforeId,
  });
}

export function postChannelReply(teamId: string, channelId: string, parentMessageId: string, body: string, mentions: ChannelMention[], importance: ChannelMessageImportance = "normal") {
  return invoke<ChannelReply>("send_channel_reply", { teamId, channelId, parentMessageId, body, mentions, isImportant: importance === "high", isUrgent: importance === "urgent" });
}

export function deleteChannelMessage(teamId: string, channelId: string, messageId: string) {
  return invoke<ChannelMessage>("delete_channel_message", { teamId, channelId, messageId });
}

export function editChannelMessage(teamId: string, channelId: string, messageId: string, body: string) {
  return invoke<ChannelMessage>("edit_channel_message", { teamId, channelId, messageId, body });
}

export function deleteChannelReply(teamId: string, channelId: string, parentMessageId: string, replyId: string) {
  return invoke<ChannelReply>("delete_channel_reply", { teamId, channelId, parentMessageId, replyId });
}

export function editChannelReply(
  teamId: string,
  channelId: string,
  parentMessageId: string,
  replyId: string,
  body: string,
) {
  return invoke<ChannelReply>("edit_channel_reply", { teamId, channelId, parentMessageId, replyId, body });
}

export function updateChannelMessageReaction(
  teamId: string,
  channelId: string,
  messageId: string,
  reactionType: string,
  remove: boolean,
) {
  return invoke<ChannelMessage>("change_channel_message_reaction", {
    teamId, channelId, messageId, reactionType, remove,
  });
}

export function updateChannelReplyReaction(
  teamId: string,
  channelId: string,
  parentMessageId: string,
  replyId: string,
  reactionType: string,
  remove: boolean,
) {
  return invoke<ChannelReply>("change_channel_reply_reaction", {
    teamId, channelId, parentMessageId, replyId, reactionType, remove,
  });
}

export function teamsIssue(error: unknown, fallback: string): AuthIssue {
  if (error && typeof error === "object" && "message" in error && typeof error.message === "string") {
    const value = error as { code?: unknown; message: string };
    const issue = { code: typeof value.code === "string" ? value.code : undefined, message: value.message };
    if (issue.code === "auth_required") useAuthStore.getState().expireSession(issue);
    return issue;
  }
  if (typeof error === "string") {
    try {
      const value = JSON.parse(error) as { code?: string; message?: string };
      if (value.message) {
        const issue = { code: value.code, message: value.message };
        if (issue.code === "auth_required") useAuthStore.getState().expireSession(issue);
        return issue;
      }
    } catch { /* Tauri can return a plain error message. */ }
    return { message: error };
  }
  return { message: fallback };
}

