use std::{future::Future, pin::Pin};

use crate::{
    domain::teams::{
        ChannelFilesPage, ChannelMention, ChannelMessage, ChannelReply,
        SharedChannelAllowedMemberPage, TeamChannel, TeamChannelPage, TeamChannelTab, TeamMember,
        TeamMemberPage, TeamSettings, TeamTag, TeamTagCollection, TeamTagMemberPage, TeamsCatalog,
    },
    errors::AppError,
};

pub type TeamsRemoteFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AppError>> + Send + 'a>>;

#[derive(Debug)]
pub struct RemoteChannelMessagePage {
    pub items: Vec<ChannelMessage>,
    pub next_link: Option<String>,
}

#[derive(Debug)]
pub struct RemoteChannelReplyPage {
    pub items: Vec<ChannelReply>,
    pub next_link: Option<String>,
}

pub trait TeamsRemote: Clone + Send + Sync + 'static {
    fn current_user_id(&self) -> TeamsRemoteFuture<'_, String>;
    fn joined_teams(&self) -> TeamsRemoteFuture<'_, TeamsCatalog>;
    fn create_team(
        &self,
        display_name: String,
        description: String,
        first_channel_name: Option<String>,
    ) -> TeamsRemoteFuture<'_, crate::domain::teams::Team>;
    fn update_team_details(
        &self,
        team_id: String,
        display_name: String,
        description: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn set_team_archived(&self, team_id: String, archived: bool) -> TeamsRemoteFuture<'_, ()>;
    fn team_settings(&self, team_id: String) -> TeamsRemoteFuture<'_, TeamSettings>;
    fn update_team_settings(
        &self,
        team_id: String,
        settings: TeamSettings,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn team_members(
        &self,
        team_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, TeamMemberPage>;
    fn team_tags(&self, team_id: String) -> TeamsRemoteFuture<'_, TeamTagCollection>;
    fn team_tag_members(
        &self,
        team_id: String,
        tag_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, TeamTagMemberPage>;
    fn create_team_tag(
        &self,
        team_id: String,
        display_name: String,
        member_user_ids: Vec<String>,
    ) -> TeamsRemoteFuture<'_, TeamTag>;
    fn update_team_tag(
        &self,
        team_id: String,
        tag_id: String,
        display_name: String,
    ) -> TeamsRemoteFuture<'_, TeamTag>;
    fn delete_team_tag(&self, team_id: String, tag_id: String) -> TeamsRemoteFuture<'_, ()>;
    fn remove_team_tag_member(
        &self,
        team_id: String,
        tag_id: String,
        member_id: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn get_team_member(
        &self,
        team_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember>;
    fn add_team_member(
        &self,
        team_id: String,
        user_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember>;
    fn invite_guest_to_organization(&self, email: String) -> TeamsRemoteFuture<'_, String>;
    fn promote_team_member(
        &self,
        team_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember>;
    fn team_member_exists(&self, team_id: String, user_id: String) -> TeamsRemoteFuture<'_, bool>;
    fn remove_team_member(
        &self,
        team_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn channel_members(
        &self,
        team_id: String,
        channel_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, TeamMemberPage>;
    fn shared_channel_teams(
        &self,
        team_id: String,
        channel_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, crate::domain::teams::SharedChannelTeamPage>;
    fn shared_channel_allowed_members(
        &self,
        team_id: String,
        channel_id: String,
        shared_team_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, SharedChannelAllowedMemberPage>;
    fn unshare_channel_from_team(
        &self,
        team_id: String,
        channel_id: String,
        shared_team_id: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn channel_membership_type(
        &self,
        team_id: String,
        channel_id: String,
    ) -> TeamsRemoteFuture<'_, String>;
    fn set_channel_archived(
        &self,
        team_id: String,
        channel_id: String,
        archived: bool,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn get_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember>;
    fn promote_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember>;
    fn add_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        user_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember>;
    fn channel_member_has_access(
        &self,
        team_id: String,
        channel_id: String,
        user_id: String,
    ) -> TeamsRemoteFuture<'_, bool>;
    fn remove_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn channels(
        &self,
        team_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, TeamChannelPage>;
    fn pinned_channel_ids(&self) -> TeamsRemoteFuture<'_, Vec<String>>;
    fn set_channel_pinned(
        &self,
        channel_id: String,
        pinned: bool,
    ) -> TeamsRemoteFuture<'_, Vec<String>>;
    fn create_channel(
        &self,
        team_id: String,
        display_name: String,
        membership_type: String,
        owner_user_id: String,
    ) -> TeamsRemoteFuture<'_, TeamChannel>;
    fn rename_channel(
        &self,
        team_id: String,
        channel_id: String,
        display_name: String,
        description: String,
    ) -> TeamsRemoteFuture<'_, TeamChannel>;
    fn delete_channel(&self, team_id: String, channel_id: String) -> TeamsRemoteFuture<'_, ()>;
    fn channel_files(
        &self,
        team_id: String,
        channel_id: String,
        drive_id: Option<String>,
        folder_id: Option<String>,
        folder_name: Option<String>,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, ChannelFilesPage>;
    fn channel_tabs(
        &self,
        team_id: String,
        channel_id: String,
    ) -> TeamsRemoteFuture<'_, Vec<TeamChannelTab>>;
    fn delete_channel_tab(
        &self,
        team_id: String,
        channel_id: String,
        tab_id: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn add_channel_website_tab(
        &self,
        team_id: String,
        channel_id: String,
        display_name: String,
        website_url: String,
    ) -> TeamsRemoteFuture<'_, TeamChannelTab>;
    fn channel_messages(
        &self,
        team_id: String,
        channel_id: String,
        cursor: Option<String>,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, RemoteChannelMessagePage>;
    fn channel_replies(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        cursor: Option<String>,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, RemoteChannelReplyPage>;
    fn channel_hosted_image(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: Option<String>,
        message_id: String,
        hosted_id: String,
    ) -> TeamsRemoteFuture<'_, Vec<u8>>;
    fn send_channel_message(
        &self,
        team_id: String,
        channel_id: String,
        body: String,
        mentions: Vec<ChannelMention>,
        is_important: bool,
        is_urgent: bool,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelMessage>;
    fn send_channel_file_message(
        &self,
        team_id: String,
        channel_id: String,
        body: String,
        mentions: Vec<ChannelMention>,
        is_important: bool,
        is_urgent: bool,
        path: String,
        name: String,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelMessage>;
    fn send_channel_reply(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        body: String,
        mentions: Vec<ChannelMention>,
        is_important: bool,
        is_urgent: bool,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelReply>;
    fn delete_channel_message(
        &self,
        team_id: String,
        channel_id: String,
        message_id: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn delete_channel_reply(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        reply_id: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn edit_channel_message(
        &self,
        team_id: String,
        channel_id: String,
        message_id: String,
        body: String,
        expected_body: String,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn edit_channel_reply(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        reply_id: String,
        body: String,
        expected_body: String,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ()>;
    fn change_channel_message_reaction(
        &self,
        team_id: String,
        channel_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelMessage>;
    fn change_channel_reply_reaction(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        reply_id: String,
        reaction_type: String,
        remove: bool,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelReply>;
}
