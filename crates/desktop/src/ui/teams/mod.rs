//! Teams and channel UI. Module filenames mirror the Qt QML components.
mod team_channel_conversation;
mod team_channel_files;
mod team_channel_tabs;
mod team_members_dialog;
mod team_settings_dialog;
mod team_tags_dialog;
mod team_text_area;
mod team_text_field;

pub use team_channel_conversation::{TeamChannelConversation, TeamPost, TeamPostReply};
pub use team_channel_files::{TeamChannelFiles, TeamFileViewModel};
pub use team_channel_tabs::{TeamChannelTabs, TeamTabViewModel};
pub use team_members_dialog::{
    DirectoryPersonViewModel, TeamMemberIntent, TeamMemberViewModel, TeamMembersDialog,
};
pub use team_settings_dialog::{TeamPermissionSettings, TeamSettingsDialog, TeamSettingsIntent};
pub use team_tags_dialog::{
    TeamTagIntent, TeamTagMemberViewModel, TeamTagPersonViewModel, TeamTagViewModel, TeamTagsDialog,
};
pub(crate) use team_text_area::TeamTextArea;
pub(crate) use team_text_field::TeamTextField;

use crate::domain::teams::ChannelPostThread;
use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr, tr_args},
    theme::{Theme, ThemeVariant},
};
use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, SharedString, Window, div, point,
    prelude::*, px, rgb, size,
};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamAction {
    OpenTeam(String),
    OpenChannel {
        team_id: String,
        channel_id: String,
        team_name: String,
        channel_name: String,
        request_id: String,
    },
    CreateTeam {
        name: String,
        description: String,
        first_channel: String,
    },
    CreateChannel {
        name: String,
        description: String,
        membership_type: String,
    },
    UpdateTeam {
        name: String,
        description: String,
    },
    ArchiveTeam {
        team_id: String,
        archived: bool,
    },
    RenameChannel {
        name: String,
        description: String,
    },
    ArchiveChannel {
        team_id: String,
        channel_name: String,
        archived: bool,
    },
    DeleteChannel {
        team_id: String,
        channel_name: String,
    },
    OpenMembers,
    OpenChannelMembers,
    OpenSettings,
    OpenTags,
    PublishPost {
        team_id: String,
        channel_id: String,
        channel_name: String,
        subject: String,
        body: String,
        request_id: String,
    },
    ReplyToPost {
        team_id: String,
        channel_id: String,
        channel_name: String,
        post_id: String,
        body: String,
        request_id: String,
    },
    React {
        post_id: String,
    },
    OpenThread {
        post_id: String,
    },
    SharePost {
        post_id: String,
    },
    LoadChannelFiles {
        team_id: String,
        channel_id: String,
        folder_id: Option<String>,
        request_id: String,
    },
    CreateChannelFileFolder {
        team_id: String,
        channel_id: String,
        drive_id: String,
        parent_folder_id: String,
        name: String,
        request_id: String,
    },
    RenameChannelFile {
        team_id: String,
        channel_id: String,
        drive_id: String,
        parent_folder_id: String,
        item_id: String,
        name: String,
        request_id: String,
    },
    DeleteChannelFile {
        team_id: String,
        channel_id: String,
        drive_id: String,
        parent_folder_id: String,
        item_id: String,
        request_id: String,
    },
    UploadChannelFile {
        team_id: String,
        channel_id: String,
        drive_id: String,
        parent_folder_id: String,
        request_id: String,
    },
    SetChannelNotifications {
        team_id: String,
        channel_id: String,
        folder_id: Option<String>,
        level: String,
        include_replies: bool,
        request_id: String,
    },
    OpenChannelFile {
        web_url: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChannelTab {
    Messages,
    Files,
    Apps,
}

#[derive(Clone, Debug, Default)]
pub struct ChannelViewModel {
    pub id: String,
    pub name: String,
    pub description: String,
    pub archived: bool,
    pub membership_type: String,
    pub pinned: bool,
}

#[derive(Clone, Debug)]
pub struct TeamViewModel {
    pub id: String,
    pub name: String,
    pub description: String,
    pub archived: bool,
    /// Locally persisted team permissions, kept alongside the team model.
    pub permissions: TeamPermissionSettings,
    pub channels: Vec<ChannelViewModel>,
}

impl Default for TeamViewModel {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            archived: false,
            permissions: TeamPermissionSettings::default(),
            channels: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChannelActionKind {
    Publish,
    Reply,
}

type ActionHandler = Rc<dyn Fn(TeamAction)>;
type SidebarWidthHandler = Rc<dyn Fn(f32)>;

/// Main Teams page with the channel rail, publications, files and channel tabs.
pub struct TeamsView {
    theme: Theme,
    locale: Locale,
    on_action: Option<ActionHandler>,
    on_sidebar_width_changed: Option<SidebarWidthHandler>,
    teams: Vec<TeamViewModel>,
    selected_team: Option<usize>,
    selected_channel: Option<usize>,
    selected_tab: ChannelTab,
    team_search: String,
    team_search_input: Option<Entity<team_text_field::TeamTextField>>,
    collapsed_teams: HashSet<String>,
    channel_drafts: HashMap<(String, String), (String, String)>,
    posts: Vec<TeamPost>,
    files: Vec<TeamFileViewModel>,
    channel_busy: bool,
    channel_issue: Option<String>,
    pending_channel_action: Option<(String, ChannelActionKind)>,
    draft: String,
    draft_subject: String,
    inline_reply_post_id: Option<String>,
    inline_reply_draft: String,
    composer_input: Option<Entity<team_text_field::TeamTextField>>,
    composer_subject_input: Option<Entity<team_text_field::TeamTextField>>,
    inline_reply_input: Option<Entity<team_text_field::TeamTextField>>,
    overlay_inputs: [Option<Entity<team_text_field::TeamTextField>>; 3],
    post_edit_input: Option<Entity<team_text_area::TeamTextArea>>,
    post_edit_focus_pending: bool,
    files_path: String,
    tabs: Vec<TeamTabViewModel>,
    files_view: Option<Entity<TeamChannelFiles>>,
    tabs_view: Option<Entity<TeamChannelTabs>>,
    notice: Option<String>,
    overlay: Option<&'static str>,
    active_post_id: String,
    loading: bool,
    issue: Option<String>,
    overlay_fields: [String; 3],
    overlay_focus: Option<FocusHandle>,
    overlay_field_index: usize,
    channel_type_open: bool,
    sidebar_width: f32,
    sidebar_resize_start: Option<(Pixels, f32)>,
}

impl TeamsView {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self::with_action_handler(theme, locale, |_| {})
    }
    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        on_action: impl Fn(TeamAction) + 'static,
    ) -> Self {
        Self {
            theme,
            locale,
            on_action: Some(Rc::new(on_action)),
            on_sidebar_width_changed: None,
            teams: Vec::new(),
            selected_team: None,
            selected_channel: None,
            selected_tab: ChannelTab::Messages,
            team_search: String::new(),
            team_search_input: None,
            collapsed_teams: HashSet::new(),
            channel_drafts: HashMap::new(),
            posts: Vec::new(),
            files: Vec::new(),
            channel_busy: false,
            channel_issue: None,
            pending_channel_action: None,
            draft: String::new(),
            draft_subject: String::new(),
            inline_reply_post_id: None,
            inline_reply_draft: String::new(),
            composer_input: None,
            composer_subject_input: None,
            inline_reply_input: None,
            overlay_inputs: std::array::from_fn(|_| None),
            post_edit_input: None,
            post_edit_focus_pending: false,
            files_path: String::new(),
            tabs: Vec::new(),
            files_view: None,
            tabs_view: None,
            notice: None,
            overlay: None,
            active_post_id: String::new(),
            loading: false,
            issue: None,
            overlay_fields: std::array::from_fn(|_| String::new()),
            overlay_focus: None,
            overlay_field_index: 0,
            channel_type_open: false,
            sidebar_width: 353.,
            sidebar_resize_start: None,
        }
    }

    fn sidebar_resize_down(
        &mut self,
        event: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count > 1 {
            self.sidebar_width = 353.;
            self.sidebar_resize_start = None;
            self.emit_sidebar_width_changed();
            cx.notify();
        } else {
            self.sidebar_resize_start = Some((event.position.x, self.sidebar_width));
        }
    }

    fn sidebar_resize_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((start_x, start_width)) = self.sidebar_resize_start else {
            return;
        };
        if event.dragging() {
            self.sidebar_width =
                (start_width + (event.position.x - start_x) / px(1.)).clamp(280., 500.);
            self.emit_sidebar_width_changed();
            cx.notify();
        }
    }

    fn sidebar_resize_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.sidebar_resize_start = None;
    }
    pub fn set_action_handler(&mut self, handler: impl Fn(TeamAction) + 'static) {
        self.on_action = Some(Rc::new(handler));
    }
    pub fn set_sidebar_width(&mut self, width: f32, cx: &mut Context<Self>) {
        self.sidebar_width = width.clamp(280., 500.);
        cx.notify();
    }
    pub fn set_sidebar_width_handler(&mut self, handler: impl Fn(f32) + 'static) {
        self.on_sidebar_width_changed = Some(Rc::new(handler));
    }
    pub fn with_channel_views(
        mut self,
        files_view: Entity<TeamChannelFiles>,
        tabs_view: Entity<TeamChannelTabs>,
    ) -> Self {
        self.files_view = Some(files_view);
        self.tabs_view = Some(tabs_view);
        self
    }
    pub fn channel_files_view(&self) -> Option<Entity<TeamChannelFiles>> {
        self.files_view.clone()
    }
    pub(crate) fn modal_stack_ids(&self, cx: &gpui::App) -> Vec<crate::ui::shared::ModalId> {
        use crate::ui::shared::ModalId;

        let mut active = Vec::with_capacity(3);
        if self.selected_tab == ChannelTab::Files
            && self
                .files_view
                .as_ref()
                .is_some_and(|view| view.read(cx).modal_dialog_open())
        {
            active.push(ModalId::TeamChannelFilesDialog);
        }
        if self.selected_tab == ChannelTab::Apps
            && self
                .tabs_view
                .as_ref()
                .is_some_and(|view| view.read(cx).modal_dialog_open())
        {
            active.push(ModalId::TeamChannelTabsDialog);
        }
        match self.overlay {
            Some("post-menu" | "team-options" | "channel-options") | None => {}
            Some(_) => active.push(ModalId::TeamsOverlay),
        }
        active
    }
    pub(crate) fn dismiss_modal_overlay(&mut self, cx: &mut Context<Self>) {
        self.overlay = None;
        self.post_edit_focus_pending = false;
        cx.notify();
    }
    pub(crate) fn dismiss_modal(&mut self, id: crate::ui::shared::ModalId, cx: &mut Context<Self>) {
        match id {
            crate::ui::shared::ModalId::TeamsOverlay => self.dismiss_modal_overlay(cx),
            crate::ui::shared::ModalId::TeamChannelFilesDialog => {
                if let Some(view) = self.files_view.as_ref() {
                    view.update(cx, |view, cx| view.dismiss_modal_dialog(cx));
                }
                cx.notify();
            }
            crate::ui::shared::ModalId::TeamChannelTabsDialog => {
                if let Some(view) = self.tabs_view.as_ref() {
                    view.update(cx, |view, cx| view.dismiss_modal_dialog(cx));
                }
                cx.notify();
            }
            _ => {}
        }
    }
    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale, cx: &mut Context<Self>) {
        self.theme = theme;
        self.locale = locale;
        if let Some(files_view) = self.files_view.as_ref() {
            files_view.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale);
                cx.notify();
            });
        }
        if let Some(tabs_view) = self.tabs_view.as_ref() {
            tabs_view.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale);
                cx.notify();
            });
        }
    }
    pub fn set_theme(&mut self, theme: Theme, locale: Locale, cx: &mut Context<Self>) {
        self.set_theme_locale(theme, locale, cx);
    }
    pub fn set_teams(&mut self, teams: Vec<TeamViewModel>) {
        let previous_channel = self
            .team()
            .zip(self.channel())
            .map(|(team, channel)| (team.id.clone(), channel.id.clone()));
        self.remember_active_draft();
        let selected_id = self.team().map(|team| team.id.clone());
        let selected_channel_id = self.channel().map(|channel| channel.id.clone());
        self.teams = teams;
        self.selected_team =
            selected_id.and_then(|id| self.teams.iter().position(|team| team.id == id));
        if self.selected_team.is_none() && !self.teams.is_empty() {
            self.selected_team = Some(0);
        }
        self.selected_channel = self.selected_team.and_then(|index| {
            selected_channel_id
                .as_ref()
                .and_then(|channel_id| {
                    self.teams[index]
                        .channels
                        .iter()
                        .position(|channel| &channel.id == channel_id)
                })
                .or_else(|| (!self.teams[index].channels.is_empty()).then_some(0))
        });
        let next_channel = self
            .team()
            .zip(self.channel())
            .map(|(team, channel)| (team.id.clone(), channel.id.clone()));
        if previous_channel != next_channel {
            self.posts.clear();
            self.inline_reply_post_id = None;
            self.inline_reply_draft.clear();
        }
        if let Some((team_id, channel_id)) = next_channel {
            self.restore_channel_draft(&team_id, &channel_id);
        }
    }

    pub fn search_index(&self) -> (Vec<String>, Vec<(String, String)>) {
        let teams = self.teams.iter().map(|team| team.name.clone()).collect();
        let channels = self
            .teams
            .iter()
            .flat_map(|team| {
                team.channels
                    .iter()
                    .map(|channel| (team.name.clone(), channel.name.clone()))
            })
            .collect();
        (teams, channels)
    }
    pub fn set_posts(&mut self, posts: Vec<TeamPost>) {
        self.posts = posts;
    }
    pub fn set_channel_post_threads(&mut self, threads: Vec<ChannelPostThread>) {
        self.posts = threads
            .into_iter()
            .map(|thread| {
                let team_name = self
                    .teams
                    .iter()
                    .find(|team| team.id == thread.post.team_id)
                    .map(|team| team.name.clone())
                    .unwrap_or_default();
                let channel_name = self
                    .teams
                    .iter()
                    .flat_map(|team| team.channels.iter())
                    .find(|channel| channel.id == thread.post.channel_id)
                    .map(|channel| channel.name.clone())
                    .unwrap_or_default();
                let reactions = reaction_summary(&thread.post.reactions);
                let reply_count = thread.reply_count.max(thread.replies.len());
                let author = thread.post.sender_name;
                let author_initials = initials(&author);
                let mut post = TeamPost::new(
                    thread.post.id,
                    team_name,
                    channel_name,
                    author,
                    author_initials,
                    tint_for_id(
                        self.theme,
                        thread.post.sender_id.as_deref().unwrap_or_default(),
                    ),
                    channel_time_label(&thread.post.created_at),
                    thread.post.body,
                    reactions,
                    format!(
                        "{} ({reply_count})",
                        tr(self.locale, "channel-conversation.replies", "Respostas")
                    ),
                );
                post.team_id = thread.post.team_id;
                post.channel_id = thread.post.channel_id;
                post.subject = thread.post.subject.unwrap_or_default();
                post.important = thread.post.is_important;
                post.thread = thread
                    .replies
                    .into_iter()
                    .map(|reply| TeamPostReply {
                        reply_id: reply.id,
                        author: reply.sender_name.clone(),
                        initials: initials(&reply.sender_name),
                        time: channel_time_label(&reply.created_at),
                        body: reply.body,
                        reaction: reaction_summary(&reply.reactions),
                    })
                    .collect();
                post
            })
            .collect();
    }
    pub fn set_channel_busy(&mut self, busy: bool) {
        self.channel_busy = busy;
    }
    pub fn set_channel_issue(&mut self, issue: Option<String>) {
        if issue.as_ref().is_some_and(|issue| !issue.is_empty()) {
            self.channel_issue = issue.clone();
            self.notice = issue;
        } else {
            self.channel_issue = None;
        }
    }
    pub fn complete_channel_action(
        &mut self,
        request_id: &str,
        success: bool,
        issue: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some((pending_id, kind)) = self.pending_channel_action.as_ref() else {
            return;
        };
        if pending_id != request_id {
            return;
        }
        let kind = *kind;
        self.pending_channel_action = None;
        if success {
            match kind {
                ChannelActionKind::Publish => {
                    self.draft.clear();
                    self.draft_subject.clear();
                }
                ChannelActionKind::Reply => {
                    self.inline_reply_draft.clear();
                    self.inline_reply_post_id = None;
                }
            }
            self.notice = issue;
            if kind == ChannelActionKind::Publish {
                self.remember_active_draft();
            }
        } else {
            self.notice = issue;
        }
        cx.notify();
    }
    pub fn set_files(&mut self, files: Vec<TeamFileViewModel>) {
        self.files = files;
    }
    pub fn set_tabs(&mut self, tabs: Vec<TeamTabViewModel>) {
        self.tabs = tabs;
    }
    pub fn set_channels(&mut self, team_id: &str, channels: Vec<ChannelViewModel>) {
        let selected_id = self.team().map(|team| team.id.clone());
        let selected_channel_id = self.channel().map(|channel| channel.id.clone());
        if let Some(team) = self.teams.iter_mut().find(|team| team.id == team_id) {
            team.channels = channels;
        }
        if selected_id.as_deref() == Some(team_id) {
            self.selected_channel = self.team().and_then(|team| {
                selected_channel_id
                    .as_ref()
                    .and_then(|channel_id| {
                        team.channels
                            .iter()
                            .position(|channel| &channel.id == channel_id)
                    })
                    .or_else(|| (!team.channels.is_empty()).then_some(0))
            });
        }
    }
    pub fn set_selected_team(&mut self, team_id: Option<&str>) {
        self.selected_team =
            team_id.and_then(|id| self.teams.iter().position(|team| team.id == id));
        self.selected_channel = self
            .selected_team
            .and_then(|index| (!self.teams[index].channels.is_empty()).then_some(0));
    }
    pub fn set_selected_channel(&mut self, channel_name: Option<&str>) {
        self.selected_channel = self.selected_team.and_then(|team_index| {
            channel_name.and_then(|name| {
                self.teams[team_index]
                    .channels
                    .iter()
                    .position(|channel| channel.name == name)
            })
        });
    }
    pub fn set_selected_team_channel_ids(
        &mut self,
        team_id: Option<&str>,
        channel_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.pending_channel_action.is_some() {
            return;
        }
        let previous_channel = self
            .team()
            .zip(self.channel())
            .map(|(team, channel)| (team.id.clone(), channel.id.clone()));
        self.remember_active_draft();
        self.selected_team =
            team_id.and_then(|id| self.teams.iter().position(|team| team.id == id));
        self.selected_channel = self.selected_team.and_then(|team_index| {
            channel_id.and_then(|id| {
                self.teams[team_index]
                    .channels
                    .iter()
                    .position(|channel| channel.id == id)
            })
        });
        let next_channel = self
            .team()
            .zip(self.channel())
            .map(|(team, channel)| (team.id.clone(), channel.id.clone()));
        if previous_channel != next_channel {
            self.posts.clear();
            self.inline_reply_post_id = None;
            self.inline_reply_draft.clear();
            self.channel_busy = true;
            self.channel_issue = None;
        }
        if let Some((team_id, channel_id)) = next_channel {
            self.restore_channel_draft(&team_id, &channel_id);
        }
        self.sync_channel_views(cx);
        cx.notify();
    }
    pub fn selected_team_id(&self) -> Option<&str> {
        self.team().map(|team| team.id.as_str())
    }
    pub fn selected_team_name(&self) -> Option<&str> {
        self.team().map(|team| team.name.as_str())
    }
    pub fn selected_channel_name(&self) -> Option<&str> {
        self.channel().map(|channel| channel.name.as_str())
    }
    pub fn selected_channel_id(&self) -> Option<&str> {
        self.channel().map(|channel| channel.id.as_str())
    }
    pub fn selected_team_archived(&self) -> bool {
        self.team().is_some_and(|team| team.archived)
    }
    pub fn selected_team_permissions(&self) -> Option<TeamPermissionSettings> {
        self.team().map(|team| team.permissions)
    }
    pub fn set_selected_team_permissions(
        &mut self,
        permissions: TeamPermissionSettings,
        cx: &mut Context<Self>,
    ) {
        if let Some(team) = self
            .selected_team
            .and_then(|index| self.teams.get_mut(index))
        {
            team.permissions = permissions;
            cx.notify();
        }
    }
    pub fn set_team_permissions(
        &mut self,
        team_name: &str,
        permissions: TeamPermissionSettings,
        cx: &mut Context<Self>,
    ) {
        if let Some(team) = self.teams.iter_mut().find(|team| team.name == team_name) {
            team.permissions = permissions;
            cx.notify();
        }
    }
    pub fn selected_team_can_create_channels(&self) -> bool {
        self.team()
            .is_some_and(|team| !team.archived && team.permissions.allow_create_update_channels)
    }
    pub fn selected_team_can_create_private_channels(&self) -> bool {
        self.team()
            .is_some_and(|team| !team.archived && team.permissions.allow_create_private_channels)
    }
    pub fn selected_team_can_delete_channels(&self) -> bool {
        self.team()
            .is_some_and(|team| !team.archived && team.permissions.allow_delete_channels)
    }
    pub fn selected_channel_archived(&self) -> bool {
        self.channel().is_some_and(|channel| channel.archived)
    }
    pub fn selected_channel_membership_type(&self) -> Option<&str> {
        self.channel()
            .map(|channel| channel.membership_type.as_str())
    }
    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }
    pub fn set_issue(&mut self, issue: Option<String>) {
        self.issue = issue;
    }
    fn emit(&self, action: TeamAction) {
        if let Some(handler) = &self.on_action {
            handler(action);
        }
    }

    fn emit_sidebar_width_changed(&self) {
        if let Some(handler) = &self.on_sidebar_width_changed {
            handler(self.sidebar_width);
        }
    }
    fn open_overlay(&mut self, mode: &'static str) {
        self.channel_type_open = false;
        self.overlay = Some(mode);
        self.post_edit_focus_pending = mode == "edit-post";
        self.overlay_fields = match mode {
            "create-team" => [String::new(), String::new(), "Geral".into()],
            "create-channel" => [String::new(), String::new(), "standard".into()],
            "edit-team" => [
                self.team()
                    .map_or_else(String::new, |team| team.name.clone()),
                self.team()
                    .map_or_else(String::new, |team| team.description.clone()),
                String::new(),
            ],
            "rename-channel" => [
                self.channel()
                    .map_or_else(String::new, |channel| channel.name.clone()),
                self.channel()
                    .map_or_else(String::new, |channel| channel.description.clone()),
                String::new(),
            ],
            "edit-post" => [
                self.posts
                    .iter()
                    .find(|post| post.post_id == self.active_post_id)
                    .map_or_else(String::new, |post| post.body.clone()),
                String::new(),
                String::new(),
            ],
            "post-thread" => [String::new(), String::new(), String::new()],
            _ => std::array::from_fn(|_| String::new()),
        };
        self.overlay_field_index = 0;
    }
    fn overlay_field_limit(mode: &str, index: usize) -> Option<usize> {
        match (mode, index) {
            ("create-team", 0) | ("edit-team", 0) => Some(60),
            ("create-team", 1) | ("edit-team", 1) => Some(120),
            ("create-team", 2) => Some(50),
            ("create-channel", 0) | ("rename-channel", 0) => Some(50),
            ("create-channel", 1) | ("rename-channel", 1) => Some(120),
            ("edit-post", 0) | ("post-thread", 0) => None,
            _ => Some(0),
        }
    }
    fn cycle_channel_type(&mut self, direction: isize) {
        let choices = ["standard", "private", "shared"];
        let current = choices
            .iter()
            .position(|choice| *choice == self.overlay_fields[2])
            .unwrap_or(0);
        let next = (current as isize + direction).rem_euclid(choices.len() as isize) as usize;
        if choices[next] == "private" && !self.selected_team_can_create_private_channels() {
            self.overlay_fields[2] = "standard".into();
            self.notice = Some(
                tr(
                    self.locale,
                    "team-sidebar.privateChannelNotAllowed",
                    "A equipe não permite criar canais privados.",
                )
                .to_string(),
            );
        } else {
            self.overlay_fields[2] = choices[next].into();
            self.notice = None;
        }
    }
    fn edit_overlay_field(&mut self, index: usize, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            if self.channel_type_open {
                self.channel_type_open = false;
            } else {
                self.overlay = None;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if (event.keystroke.key == "enter" || event.keystroke.key == "return")
            && self.overlay == Some("create-channel")
            && index == 2
            && self.channel_type_open
        {
            self.channel_type_open = false;
            cx.notify();
            return;
        }
        if self.overlay == Some("create-channel") && index == 2 {
            if !self.selected_team_can_create_channels() {
                return;
            }
            match event.keystroke.key.as_str() {
                "left" | "up" => self.cycle_channel_type(-1),
                "right" | "down" => self.cycle_channel_type(1),
                "enter" | "return" => {
                    self.commit_overlay(cx);
                    return;
                }
                _ => {}
            }
            cx.notify();
            return;
        }
        if event.keystroke.key == "enter" || event.keystroke.key == "return" {
            if self.overlay == Some("edit-post") {
                if let Some(field) = self.overlay_fields.get_mut(index) {
                    field.push('\n');
                }
                cx.notify();
            } else {
                self.commit_overlay(cx);
            }
            return;
        }
        if let Some(field) = self.overlay_fields.get_mut(index) {
            if event.keystroke.key == "backspace" {
                field.pop();
            } else if let Some(character) = &event.keystroke.key_char {
                let limit = Self::overlay_field_limit(self.overlay.unwrap_or_default(), index);
                if limit.is_none_or(|limit| field.chars().count() < limit) {
                    field.push_str(character);
                }
            }
            self.overlay_field_index = index;
            cx.notify();
        }
    }
    fn commit_overlay(&mut self, cx: &mut Context<Self>) {
        let mode = self.overlay.unwrap_or_default();
        let values = self.overlay_fields.clone();
        match mode {
            "edit-post" => {
                if !self
                    .team()
                    .is_some_and(|team| !team.archived && team.permissions.allow_user_edit_messages)
                {
                    return;
                }
                let body = values[0].as_str();
                if body.trim().is_empty() {
                    self.overlay = None;
                    return;
                }
                if let Some(post) = self.posts.iter_mut().find(|post| {
                    post.post_id == self.active_post_id && post.author == "Neverson Bento"
                }) {
                    post.body = body.to_owned();
                    self.notice = Some(
                        tr(
                            self.locale,
                            "channel-conversation.editSuccessLocal",
                            "Publicação atualizada localmente.",
                        )
                        .to_string(),
                    );
                }
            }
            "delete-post" => {
                if !self.team().is_some_and(|team| {
                    !team.archived && team.permissions.allow_user_delete_messages
                }) {
                    return;
                }
                let old_len = self.posts.len();
                self.posts
                    .retain(|post| post.post_id != self.active_post_id);
                if self.posts.len() != old_len {
                    self.notice = Some(
                        tr(
                            self.locale,
                            "channel-conversation.deleteSuccessLocal",
                            "Publicação e respostas removidas desta demonstração local.",
                        )
                        .to_string(),
                    );
                }
                self.active_post_id.clear();
            }
            "post-thread" => {
                let body = values[0].trim();
                if body.is_empty() || self.channel_busy || self.pending_channel_action.is_some() {
                    return;
                }
                let Some(post) = self
                    .posts
                    .iter()
                    .find(|post| post.post_id == self.active_post_id)
                else {
                    return;
                };
                let request_id = uuid::Uuid::new_v4().to_string();
                let team_id = post.team_id.clone();
                let channel_id = post.channel_id.clone();
                let channel_name = post.channel_name.clone();
                let post_id = post.post_id.clone();
                self.pending_channel_action = Some((request_id.clone(), ChannelActionKind::Reply));
                self.emit(TeamAction::ReplyToPost {
                    team_id,
                    channel_id,
                    channel_name,
                    post_id,
                    body: body.to_owned(),
                    request_id,
                });
            }
            "create-team" => {
                let name = values[0].trim();
                if name.is_empty() {
                    self.overlay = None;
                    return;
                }
                if self.teams.iter().any(|team| team.name == name) {
                    self.notice = Some(
                        tr(
                            self.locale,
                            "team-sidebar.duplicateTeam",
                            "Já existe uma equipe com esse nome.",
                        )
                        .to_string(),
                    );
                    self.overlay = None;
                    cx.notify();
                    return;
                }
                let name = name.to_owned();
                let description = values[1].trim().to_owned();
                let channel = if values[2].trim().is_empty() {
                    tr(self.locale, "team-sidebar.generalChannel", "Geral").to_string()
                } else {
                    values[2].trim().to_owned()
                };
                let channel_id = format!("local:channel:{}", uuid::Uuid::new_v4());
                self.teams.push(TeamViewModel {
                    id: name.clone(),
                    name: name.clone(),
                    description: description.clone(),
                    archived: false,
                    permissions: TeamPermissionSettings::default(),
                    channels: vec![ChannelViewModel {
                        id: channel_id,
                        name: channel.clone(),
                        description: tr(
                            self.locale,
                            "team-sidebar.defaultChannelDescription",
                            "Canal da equipe",
                        )
                        .to_string(),
                        membership_type: "standard".into(),
                        ..Default::default()
                    }],
                });
                self.selected_team = Some(self.teams.len() - 1);
                self.selected_channel = Some(0);
                self.emit(TeamAction::CreateTeam {
                    name,
                    description,
                    first_channel: channel,
                });
            }
            "create-channel" => {
                let Some(team_index) = self.selected_team else {
                    return;
                };
                if !self.selected_team_can_create_channels() {
                    return;
                }
                let name = values[0].trim();
                let name = name.chars().take(50).collect::<String>();
                if name.trim().is_empty() {
                    self.overlay = None;
                    return;
                }
                if self.teams[team_index]
                    .channels
                    .iter()
                    .any(|channel| channel.name == name.trim())
                {
                    self.notice = Some(
                        tr(
                            self.locale,
                            "team-sidebar.duplicateChannel",
                            "Já existe um canal com esse nome nesta equipe.",
                        )
                        .to_string(),
                    );
                    self.overlay = None;
                    cx.notify();
                    return;
                }
                let name = name.trim().to_owned();
                let description = values[1].trim().chars().take(120).collect::<String>();
                let channel_id = format!("local:channel:{}", uuid::Uuid::new_v4());
                let membership_type =
                    if ["standard", "private", "shared"].contains(&values[2].as_str()) {
                        values[2].clone()
                    } else {
                        "standard".into()
                    };
                if membership_type == "private" && !self.selected_team_can_create_private_channels()
                {
                    self.overlay_fields[2] = "standard".into();
                    self.notice = Some(
                        tr(
                            self.locale,
                            "team-sidebar.privateChannelNotAllowed",
                            "A equipe não permite criar canais privados.",
                        )
                        .to_string(),
                    );
                    return;
                }
                self.teams[team_index].channels.push(ChannelViewModel {
                    id: channel_id,
                    name: name.clone(),
                    description: description.clone(),
                    membership_type: membership_type.clone(),
                    ..Default::default()
                });
                self.selected_channel = Some(self.teams[team_index].channels.len() - 1);
                self.emit(TeamAction::CreateChannel {
                    name,
                    description,
                    membership_type,
                });
            }
            "edit-team" => {
                let Some(team_index) = self.selected_team else {
                    return;
                };
                let old_name = self.teams[team_index].name.clone();
                let name = values[0].trim().chars().take(60).collect::<String>();
                if name.is_empty() {
                    self.overlay = None;
                    return;
                }
                if name != old_name && self.teams.iter().any(|team| team.name == name) {
                    self.notice = Some(
                        tr(
                            self.locale,
                            "team-sidebar.duplicateTeam",
                            "Já existe uma equipe com esse nome.",
                        )
                        .to_string(),
                    );
                    self.overlay = None;
                    cx.notify();
                    return;
                }
                let name = name.trim().to_owned();
                let description = values[1].trim().chars().take(120).collect::<String>();
                self.teams[team_index].name = name.clone();
                self.teams[team_index].id = name.clone();
                self.teams[team_index].description = description.clone();
                for post in &mut self.posts {
                    if post.team_name == old_name {
                        post.team_name = name.clone();
                    }
                }
                for file in &mut self.files {
                    if file.team_name == old_name {
                        file.team_name = name.clone();
                    }
                }
                for tab in &mut self.tabs {
                    if tab.team_name == old_name {
                        tab.team_name = name.clone();
                    }
                }
                if let Some(files_view) = self.files_view.as_ref() {
                    files_view.update(cx, |view, cx| {
                        for file in &mut view.files {
                            if file.team_name == old_name {
                                file.team_name = name.clone();
                            }
                        }
                        cx.notify();
                    });
                }
                if let Some(tabs_view) = self.tabs_view.as_ref() {
                    tabs_view.update(cx, |view, cx| {
                        for tab in &mut view.tabs {
                            if tab.team_name == old_name {
                                tab.team_name = name.clone();
                            }
                        }
                        cx.notify();
                    });
                }
                self.emit(TeamAction::UpdateTeam { name, description });
            }
            "rename-channel" => {
                let (Some(team_index), Some(channel_index)) =
                    (self.selected_team, self.selected_channel)
                else {
                    return;
                };
                if !self.selected_team_can_create_channels() {
                    return;
                }
                let old_name = self.teams[team_index].channels[channel_index].name.clone();
                let name = values[0].trim().chars().take(50).collect::<String>();
                if name.is_empty() {
                    self.overlay = None;
                    return;
                }
                if name != old_name
                    && self.teams[team_index]
                        .channels
                        .iter()
                        .any(|channel| channel.name == name)
                {
                    self.notice = Some(
                        tr(
                            self.locale,
                            "team-sidebar.duplicateChannel",
                            "Já existe um canal com esse nome nesta equipe.",
                        )
                        .to_string(),
                    );
                    self.overlay = None;
                    cx.notify();
                    return;
                }
                let name = name.trim().to_owned();
                let team_name = self.teams[team_index].name.clone();
                let description = values[1].trim().chars().take(120).collect::<String>();
                self.teams[team_index].channels[channel_index].name = name.clone();
                self.teams[team_index].channels[channel_index].description = description.clone();
                for post in &mut self.posts {
                    if post.team_name == team_name && post.channel_name == old_name {
                        post.channel_name = name.clone();
                    }
                }
                for file in &mut self.files {
                    if file.team_name == team_name && file.channel_name == old_name {
                        file.channel_name = name.clone();
                    }
                }
                for tab in &mut self.tabs {
                    if tab.team_name == team_name && tab.channel_name == old_name {
                        tab.channel_name = name.clone();
                    }
                }
                if let Some(files_view) = self.files_view.as_ref() {
                    files_view.update(cx, |view, cx| {
                        for file in &mut view.files {
                            if file.team_name == team_name && file.channel_name == old_name {
                                file.channel_name = name.clone();
                            }
                        }
                        cx.notify();
                    });
                }
                if let Some(tabs_view) = self.tabs_view.as_ref() {
                    tabs_view.update(cx, |view, cx| {
                        for tab in &mut view.tabs {
                            if tab.team_name == team_name && tab.channel_name == old_name {
                                tab.channel_name = name.clone();
                            }
                        }
                        cx.notify();
                    });
                }
                self.emit(TeamAction::RenameChannel { name, description });
            }
            "archive-channel" => {
                if let (Some(team), Some(channel)) = (self.selected_team, self.selected_channel) {
                    let team_id = self.teams[team].id.clone();
                    let channel_name = self.teams[team].channels[channel].name.clone();
                    let was_archived = self.teams[team].channels[channel].archived;
                    self.teams[team].channels[channel].archived = !was_archived;
                    self.emit(TeamAction::ArchiveChannel {
                        team_id,
                        channel_name,
                        archived: !was_archived,
                    });
                    if !was_archived {
                        self.selected_channel = self.teams[team]
                            .channels
                            .iter()
                            .position(|candidate| !candidate.archived);
                    }
                }
            }
            "delete-channel" => {
                if !self.selected_team_can_delete_channels() {
                    return;
                }
                if let (Some(team), Some(channel)) = (self.selected_team, self.selected_channel) {
                    let team_id = self.teams[team].id.clone();
                    let channel_name = self.teams[team].channels[channel].name.clone();
                    self.teams[team].channels.remove(channel);
                    self.selected_channel = (!self.teams[team].channels.is_empty()).then_some(0);
                    self.emit(TeamAction::DeleteChannel {
                        team_id,
                        channel_name,
                    });
                }
            }
            "archive-team" => {
                if let Some(team) = self.selected_team {
                    let team_id = self.teams[team].id.clone();
                    self.teams[team].archived = !self.teams[team].archived;
                    self.emit(TeamAction::ArchiveTeam {
                        team_id,
                        archived: self.teams[team].archived,
                    });
                }
            }
            _ => {}
        }
        if mode == "post-thread" {
            self.overlay_fields[0].clear();
        } else {
            self.overlay = None;
        }
        self.sync_channel_views(cx);
        cx.notify();
    }
    fn sync_channel_views(&mut self, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.teams.sync_channel_views");
        let team_id = self.team().map(|team| team.id.clone()).unwrap_or_default();
        let team = self
            .team()
            .map(|team| team.name.clone())
            .unwrap_or_default();
        let channel_id = self
            .channel()
            .map(|channel| channel.id.clone())
            .unwrap_or_default();
        let channel = self
            .channel()
            .map(|channel| channel.name.clone())
            .unwrap_or_default();
        let theme = self.theme;
        let locale = self.locale;
        if let Some(files_view) = self.files_view.as_ref() {
            files_view.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale);
                view.set_context(
                    team_id.clone(),
                    channel_id.clone(),
                    team.clone(),
                    channel.clone(),
                    cx,
                );
            });
        }
        if let Some(tabs_view) = self.tabs_view.as_ref() {
            tabs_view.update(cx, |view, cx| {
                view.set_theme_locale(theme, locale);
                view.set_context(team, channel, cx);
            });
        }
    }
    fn team(&self) -> Option<&TeamViewModel> {
        self.selected_team.and_then(|index| self.teams.get(index))
    }
    fn channel(&self) -> Option<&ChannelViewModel> {
        self.selected_team.and_then(|team_index| {
            self.selected_channel
                .and_then(|channel_index| self.teams.get(team_index)?.channels.get(channel_index))
        })
    }
    fn publish(&mut self, cx: &mut Context<Self>) {
        let body = self.draft.trim().to_owned();
        if body.is_empty()
            || self.channel_busy
            || self.pending_channel_action.is_some()
            || self.team().is_some_and(|team| team.archived)
            || self.channel().is_some_and(|channel| channel.archived)
        {
            return;
        }
        let (Some(team), Some(channel)) = (self.team(), self.channel()) else {
            return;
        };
        let team_id = team.id.clone();
        let channel_id = channel.id.clone();
        let channel_name = channel.name.clone();
        let subject = self.draft_subject.trim().to_owned();
        let request_id = uuid::Uuid::new_v4().to_string();
        self.pending_channel_action = Some((request_id.clone(), ChannelActionKind::Publish));
        self.emit(TeamAction::PublishPost {
            team_id,
            channel_id,
            channel_name,
            subject,
            body,
            request_id,
        });
        cx.notify();
    }
    fn remember_active_draft(&mut self) {
        let Some((team_id, channel_id)) = self
            .team()
            .zip(self.channel())
            .map(|(team, channel)| (team.id.clone(), channel.id.clone()))
        else {
            return;
        };
        self.channel_drafts.insert(
            (team_id, channel_id),
            (self.draft.clone(), self.draft_subject.clone()),
        );
    }
    fn restore_channel_draft(&mut self, team_id: &str, channel_id: &str) {
        let (draft, subject) = self
            .channel_drafts
            .get(&(team_id.to_owned(), channel_id.to_owned()))
            .cloned()
            .unwrap_or_default();
        self.draft = draft;
        self.draft_subject = subject;
    }
    fn toggle_inline_reply(&mut self, post_id: String, cx: &mut Context<Self>) {
        if self.inline_reply_post_id.as_deref() == Some(post_id.as_str()) {
            self.inline_reply_post_id = None;
            self.inline_reply_draft.clear();
        } else {
            self.inline_reply_post_id = Some(post_id);
            self.inline_reply_draft.clear();
        }
        cx.notify();
    }
    fn submit_inline_reply(&mut self, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.teams.submit_inline_reply");
        let body = self.inline_reply_draft.trim().to_owned();
        if body.is_empty()
            || self.channel_busy
            || self.pending_channel_action.is_some()
            || self.team().is_some_and(|team| team.archived)
            || self.channel().is_some_and(|channel| channel.archived)
        {
            return;
        }
        let Some(post_id) = self.inline_reply_post_id.as_deref() else {
            return;
        };
        let Some(post) = self.posts.iter().find(|post| post.post_id == post_id) else {
            return;
        };
        let team_id = post.team_id.clone();
        let channel_id = post.channel_id.clone();
        let channel_name = post.channel_name.clone();
        let post_id = post.post_id.clone();
        let request_id = uuid::Uuid::new_v4().to_string();
        self.pending_channel_action = Some((request_id.clone(), ChannelActionKind::Reply));
        self.emit(TeamAction::ReplyToPost {
            team_id,
            channel_id,
            channel_name,
            post_id,
            body,
            request_id,
        });
        cx.notify();
    }
    fn open_post_overlay(&mut self, mode: &'static str, post_id: String, cx: &mut Context<Self>) {
        self.active_post_id = post_id;
        self.overlay = Some(mode);
        if mode == "edit-post" || mode == "post-thread" {
            self.open_overlay(mode);
        } else {
            self.overlay_fields = std::array::from_fn(|_| String::new());
        }
        cx.notify();
    }
    fn active_post(&self) -> Option<&TeamPost> {
        self.posts
            .iter()
            .find(|post| post.post_id == self.active_post_id)
    }
    fn update_post_reply_reaction(
        &mut self,
        reply_index: usize,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _profile = crate::dev_profiling::profile_scope("ui.teams.update_post_reply_reaction");
        if let Some(reply) = self
            .posts
            .iter_mut()
            .find(|post| post.post_id == self.active_post_id)
            .and_then(|post| post.thread.get_mut(reply_index))
        {
            reply.reaction = if reply.reaction.is_empty() {
                "👍 1".into()
            } else {
                String::new()
            };
        }
        cx.notify();
    }
}

fn initials(display_name: &str) -> String {
    display_name
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

fn tint_for_id(theme: crate::ui::theme::Theme, id: &str) -> u32 {
    let hash = id.bytes().fold(2_166_136_261_u32, |hash, byte| {
        hash.rotate_left(5) ^ u32::from(byte)
    });
    theme.avatar_palette_color(hash as usize)
}

fn reaction_summary(reactions: &[crate::domain::message::MessageReaction]) -> String {
    reactions
        .iter()
        .filter(|reaction| reaction.count > 0)
        .map(|reaction| format!("{} {}", reaction.reaction_type, reaction.count))
        .collect::<Vec<_>>()
        .join("  ")
}

fn channel_time_label(value: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%H:%M · %d/%m/%Y")
                .to_string()
        })
        .unwrap_or_else(|_| value.to_owned())
}

impl Render for TeamsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.teams");
        if self.overlay_focus.is_none() {
            self.overlay_focus = Some(cx.focus_handle());
        }
        let t = self.theme;
        let l = self.locale;
        let bottom_right_corner =
            crate::ui::windowing::client_window_corner_mask(window).bottom_right;
        let corner_radius = px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS);
        let Some(team_model) = self.team().cloned() else {
            let message = if self.loading {
                tr(l, "team-sidebar.loading", "Carregando equipes…")
            } else if let Some(issue) = &self.issue {
                issue.clone().into()
            } else {
                tr(l, "team-sidebar.empty", "Nenhuma equipe disponível")
            };
            return div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .bg(rgb(t.background))
                .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
                .text_size(px(12.))
                .text_color(rgb(t.muted))
                .child(message)
                .into_any_element();
        };
        let Some(channel_model) = self.channel().cloned() else {
            let message = if self.loading {
                tr(l, "team-sidebar.loadingChannels", "Carregando canais…")
            } else {
                tr(
                    l,
                    "team-sidebar.noChannels",
                    "Esta equipe ainda não tem canais.",
                )
            };
            return div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .bg(rgb(t.background))
                .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
                .text_size(px(12.))
                .text_color(rgb(t.muted))
                .child(message)
                .into_any_element();
        };
        let team = team_model.name.clone();
        let channel = channel_model.name.clone();
        if let Some(mode) = self
            .overlay
            .filter(|mode| matches!(*mode, "team-options" | "channel-options"))
        {
            let menu_bounds = team_options_popup_bounds(mode);
            let view = cx.weak_entity();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, _, app| {
                if phase != DispatchPhase::Capture || menu_bounds.contains(&event.position) {
                    return;
                }
                let _ = view.update(app, |this, cx| {
                    if is_team_options_overlay(this.overlay) {
                        this.overlay = None;
                        cx.notify();
                    }
                });
                // Do not stop propagation: the outside target still receives this press.
            });

            let view = cx.weak_entity();
            window.on_key_event(move |event: &KeyDownEvent, phase, _, app| {
                if phase != DispatchPhase::Capture || event.keystroke.key != "escape" {
                    return;
                }
                let closed = view
                    .update(app, |this, cx| {
                        if is_team_options_overlay(this.overlay) {
                            this.overlay = None;
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if closed {
                    app.stop_propagation();
                }
            });
        }
        let read_only = team_model.archived || channel_model.archived;
        let selected_team = self.selected_team.expect("team selected above");
        let selected_channel = self.selected_channel.expect("channel selected above");

        let weak_self = cx.entity().downgrade();
        if self.team_search_input.is_none() {
            let weak = weak_self.clone();
            self.team_search_input = Some(cx.new(|field_cx| {
                team_text_field::TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "team-sidebar.search",
                    "Buscar equipes",
                    self.team_search.clone(),
                    None,
                    29.,
                    t.color("chatSearchBackground"),
                    t.line,
                    true,
                    move |text, app| {
                        if let Some(view) = weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.team_search = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("teams-navigation-search")
                .with_prefix_icon("SearchRegular", "muted", 16.)
            }));
        }
        if self.composer_input.is_none() {
            let change_weak = weak_self.clone();
            let submit_weak = weak_self.clone();
            let initial_draft = self.draft.clone();
            self.composer_input = Some(cx.new(|field_cx| {
                team_text_field::TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "channel-conversation.write",
                    "Escrever no canal {channel}",
                    initial_draft,
                    None,
                    36.,
                    rgb(t.background),
                    t.line,
                    !read_only,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.draft = text;
                                this.remember_active_draft();
                                cx.notify();
                            });
                        }
                    },
                )
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_weak.upgrade() {
                        view.update(app, |this, cx| this.publish(cx));
                    }
                })
                .with_id("teams-post-composer")
            }));
        }
        if self.composer_subject_input.is_none() {
            let change_weak = weak_self.clone();
            self.composer_subject_input = Some(cx.new(|field_cx| {
                team_text_field::TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "channel-conversation.subject",
                    "Assunto (opcional)",
                    self.draft_subject.clone(),
                    Some(120),
                    34.,
                    rgb(t.background),
                    t.line,
                    !read_only,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.draft_subject = text;
                                this.remember_active_draft();
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("teams-post-subject")
            }));
        }
        if self.inline_reply_input.is_none() {
            let change_weak = weak_self.clone();
            let submit_weak = weak_self.clone();
            self.inline_reply_input = Some(cx.new(|field_cx| {
                team_text_field::TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "channel-conversation.replyPlaceholder",
                    "Escrever uma resposta",
                    String::new(),
                    None,
                    32.,
                    rgb(t.surface2),
                    t.line,
                    !read_only,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.inline_reply_draft = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_weak.upgrade() {
                        view.update(app, |this, cx| this.submit_inline_reply(cx));
                    }
                })
                .with_id("teams-inline-reply-input")
            }));
        }
        for index in 0..self.overlay_inputs.len() {
            if self.overlay_inputs[index].is_some() {
                continue;
            }
            let weak = weak_self.clone();
            let cancel_weak = weak_self.clone();
            let initial = self.overlay_fields[index].clone();
            self.overlay_inputs[index] = Some(cx.new(|field_cx| {
                team_text_field::TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "common.input",
                    "",
                    initial,
                    None,
                    36.,
                    rgb(t.surface2),
                    t.line,
                    true,
                    move |text, app| {
                        if let Some(view) = weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.overlay_fields[index] = text;
                                this.overlay_field_index = index;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id(SharedString::from(format!("teams-overlay-field-{index}")))
                .with_submit_handler({
                    let weak = weak_self.clone();
                    move |app| {
                        if let Some(view) = weak.upgrade() {
                            view.update(app, |this, cx| this.commit_overlay(cx));
                        }
                    }
                })
                .with_cancel_handler(move |app| {
                    if let Some(view) = cancel_weak.upgrade() {
                        view.update(app, |this, cx| {
                            this.overlay = None;
                            this.channel_type_open = false;
                            cx.notify();
                        });
                    }
                })
            }));
        }
        if self.overlay == Some("edit-post") {
            if self.post_edit_input.is_none() {
                let weak = weak_self.clone();
                let cancel_weak = weak_self.clone();
                let initial = self.overlay_fields[0].clone();
                self.post_edit_input = Some(cx.new(|area_cx| {
                    team_text_area::TeamTextArea::new(
                        area_cx,
                        t,
                        l,
                        "channel-conversation.postPlaceholder",
                        "Escreva sua publicação",
                        initial,
                        380.,
                        130.,
                        rgb(t.background),
                        t.line,
                        move |text, app| {
                            if let Some(view) = weak.upgrade() {
                                view.update(app, |this, cx| {
                                    this.overlay_fields[0] = text;
                                    this.overlay_field_index = 0;
                                    cx.notify();
                                });
                            }
                        },
                    )
                    .with_id("team-edit-post-text-area")
                    .with_cancel_handler(move |app| {
                        if let Some(view) = cancel_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.overlay = None;
                                this.post_edit_focus_pending = false;
                                cx.notify();
                            });
                        }
                    })
                }));
            }
            let input = self
                .post_edit_input
                .as_ref()
                .expect("post edit text area initialized");
            let value = self.overlay_fields[0].clone();
            input.update(cx, |area, area_cx| {
                area.set_theme_locale(t, l, area_cx);
                area.set_colors(rgb(t.background), t.line, area_cx);
                area.set_text(value, area_cx);
                area.configure_placeholder(
                    tr(
                        l,
                        "channel-conversation.postPlaceholder",
                        "Escreva sua publicação",
                    )
                    .to_string(),
                    area_cx,
                );
            });
            if self.post_edit_focus_pending {
                input.update(cx, |input, cx| input.focus(window, cx));
                self.post_edit_focus_pending = false;
            }
        }
        let search_input = self
            .team_search_input
            .as_ref()
            .expect("search input initialized");
        let search_value = self.team_search.clone();
        search_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, l, field_cx);
            field.set_colors(t.color("chatSearchBackground"), t.line, field_cx);
            field.set_text(search_value, field_cx);
        });
        let composer_input = self
            .composer_input
            .as_ref()
            .expect("composer input initialized");
        let composer_value = self.draft.clone();
        let composer_placeholder = tr(
            l,
            "channel-conversation.write",
            "Escrever no canal {channel}",
        )
        .to_string()
        .replace("{channel}", &channel);
        composer_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, l, field_cx);
            field.set_colors(rgb(t.background), t.line, field_cx);
            field.set_text(composer_value, field_cx);
            field.configure(
                !read_only && !self.channel_busy,
                None,
                Some(composer_placeholder),
                field_cx,
            );
        });
        let composer_subject = self
            .composer_subject_input
            .as_ref()
            .expect("subject field initialized");
        let subject_value = self.draft_subject.clone();
        let subject_placeholder =
            tr(l, "channel-conversation.subject", "Assunto (opcional)").to_string();
        composer_subject.update(cx, |field, field_cx| {
            field.set_theme_locale(t, l, field_cx);
            field.set_colors(rgb(t.background), t.line, field_cx);
            field.set_text(subject_value, field_cx);
            field.configure(
                !read_only && !self.channel_busy,
                Some(120),
                Some(subject_placeholder),
                field_cx,
            );
        });
        let inline_reply_input = self
            .inline_reply_input
            .as_ref()
            .expect("inline reply input initialized");
        let inline_reply_value = self.inline_reply_draft.clone();
        let inline_reply_placeholder = tr(
            l,
            "channel-conversation.replyPlaceholder",
            "Escrever uma resposta",
        )
        .to_string();
        let inline_reply_enabled =
            !read_only && !self.channel_busy && self.pending_channel_action.is_none();
        inline_reply_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, l, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(inline_reply_value, field_cx);
            field.configure(
                inline_reply_enabled,
                None,
                Some(inline_reply_placeholder),
                field_cx,
            );
        });
        let search_query = self.team_search.trim().to_lowercase();
        let channel_icon_tone = if t.variant == ThemeVariant::HighContrast {
            "brand"
        } else if t.is_dark {
            "muted"
        } else {
            "light"
        };
        let team_rows = self
            .teams
            .iter()
            .enumerate()
            .filter(|(_, team)| {
                search_query.is_empty()
                    || team.name.to_lowercase().contains(&search_query)
                    || team
                        .channels
                        .iter()
                        .any(|channel| channel.name.to_lowercase().contains(&search_query))
            })
            .map(|(index, team)| {
                let name = team.name.clone();
                let team_id = team.id.clone();
                let archived = team.archived;
                let selected = index == selected_team;
                let expanded = !self.collapsed_teams.contains(&name);
                let channels = team
                    .channels
                    .iter()
                    .enumerate()
                    .filter(|(_, channel)| {
                        search_query.is_empty()
                            || channel.name.to_lowercase().contains(&search_query)
                    })
                    .map(|(channel_index, channel)| {
                        let channel_name = channel.name.clone();
                        let channel_archived = channel.archived;
                        let membership_type = channel.membership_type.clone();
                        let pinned = channel.pinned;
                        let current = selected && channel_index == selected_channel;
                        div()
                            .id(SharedString::from(format!(
                                "team-channel-{index}-{channel_index}"
                            )))
                            .h(px(29.))
                            .px(px(7.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .bg(if current {
                                rgb(t.surface2)
                            } else {
                                t.color("transparent")
                            })
                            .hover(|style| style.bg(rgb(t.surface2)))
                            .child(fluent_icon(
                                if pinned {
                                    "PinFilled"
                                } else {
                                    "NumberSymbolRegular"
                                },
                                if pinned || t.variant == ThemeVariant::HighContrast {
                                    "brand"
                                } else {
                                    channel_icon_tone
                                },
                                12.0,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(10.))
                                    .text_color(rgb(if channel_archived {
                                        t.muted
                                    } else if current {
                                        t.text
                                    } else {
                                        t.muted
                                    }))
                                    .child(if channel_archived {
                                        tr_args(
                                            l,
                                            "team-sidebar.archivedChannelName",
                                            "{name} · arquivado",
                                            [("name", channel_name.as_str())],
                                        )
                                        .to_string()
                                    } else {
                                        channel_name.clone()
                                    }),
                            )
                            .when(membership_type != "standard", |row| {
                                row.child(fluent_icon(
                                    if membership_type == "private" {
                                        "LockClosedRegular"
                                    } else {
                                        "ShareAndroidRegular"
                                    },
                                    channel_icon_tone,
                                    11.0,
                                ))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.pending_channel_action.is_some() {
                                    return;
                                }
                                let team_id = this.teams[index].id.clone();
                                let channel_id =
                                    this.teams[index].channels[channel_index].id.clone();
                                let changing_channel = this
                                    .team()
                                    .zip(this.channel())
                                    .map(|(team, channel)| {
                                        team.id != team_id || channel.id != channel_id
                                    })
                                    .unwrap_or(true);
                                if changing_channel {
                                    this.remember_active_draft();
                                    this.restore_channel_draft(&team_id, &channel_id);
                                    this.inline_reply_post_id = None;
                                    this.inline_reply_draft.clear();
                                }
                                this.selected_team = Some(index);
                                this.selected_channel = Some(channel_index);
                                this.posts.clear();
                                this.channel_busy = true;
                                this.channel_issue = None;
                                let team_name = this.teams[index].name.clone();
                                let channel_name =
                                    this.teams[index].channels[channel_index].name.clone();
                                let request_id = uuid::Uuid::new_v4().to_string();
                                this.sync_channel_views(cx);
                                this.emit(TeamAction::OpenChannel {
                                    team_id,
                                    channel_id,
                                    team_name,
                                    channel_name,
                                    request_id,
                                });
                                cx.notify();
                            }))
                    })
                    .collect::<Vec<_>>();
                div()
                    .id(SharedString::from(format!("team-row-{index}")))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(SharedString::from(format!("team-header-{index}")))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(9.))
                            .h(px(36.))
                            .rounded(px(4.))
                            .bg(t.color("transparent"))
                            .hover(|style| style.bg(rgb(t.surface2)))
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(21.))
                                    .rounded(px(5.))
                                    .bg(rgb(t.brand))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.color_rgb("textOnAccent")))
                                    .child(name.chars().take(1).collect::<String>()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(10.))
                                    .text_color(rgb(if archived { t.muted } else { t.text }))
                                    .truncate()
                                    .child(if archived {
                                        tr_args(
                                            l,
                                            "team-sidebar.archivedTeamName",
                                            "{name} · Arquivada",
                                            [("name", name.as_str())],
                                        )
                                        .to_string()
                                    } else {
                                        name.clone()
                                    }),
                            )
                            .child(fluent_icon(
                                if expanded {
                                    "ChevronDownRegular"
                                } else {
                                    "ChevronRightRegular"
                                },
                                channel_icon_tone,
                                13.0,
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_team = Some(index);
                                this.selected_channel = this.teams[index]
                                    .channels
                                    .iter()
                                    .position(|channel| channel.name == "Geral");
                                if !this.collapsed_teams.remove(&name) {
                                    this.collapsed_teams.insert(name.clone());
                                }
                                this.sync_channel_views(cx);
                                this.emit(TeamAction::OpenTeam(team_id.clone()));
                                cx.notify();
                            })),
                    )
                    .when(expanded, |row| {
                        row.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .pl(px(36.))
                                .pb(px(5.))
                                .children(channels),
                        )
                    })
            })
            .collect::<Vec<_>>();
        let nav = div()
            .flex()
            .flex_col()
            .relative()
            .w(px(self.sidebar_width))
            .h_full()
            .bg(t.color("chatList"))
            .border_r_1()
            .border_color(rgb(t.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(16.))
                    .h(px(55.))
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tr(l, "team-sidebar.title", "Equipes")),
                    )
                    .child(team_button(
                        t,
                        "+",
                        tr(l, "team-sidebar.createTeam", "Criar equipe"),
                        cx.listener(|this, _, _, cx| {
                            this.open_overlay("create-team");
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .mx(px(13.))
                    .mb(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div().flex_1().child(
                            self.team_search_input
                                .as_ref()
                                .expect("team search input initialized")
                                .clone()
                                .into_any_element(),
                        ),
                    )
                    .child(
                        div()
                            .size(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .text_color(rgb(t.muted))
                            .child(fluent_icon("FilterRegular", "muted", 15.)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .id("team-navigation-list")
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(37.))
                            .pl(px(15.))
                            .pr(px(9.))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(11.))
                                    .text_color(rgb(t.muted))
                                    .child(tr(l, "team-sidebar.teams", "Seus times")),
                            )
                            .child(team_button(
                                t,
                                "+",
                                tr(l, "team-sidebar.createTeam", "Criar uma equipe"),
                                cx.listener(|this, _, _, cx| {
                                    this.open_overlay("create-team");
                                    cx.notify();
                                }),
                            )),
                    )
                    .children(team_rows),
            )
            .child(
                div()
                    .id("teams-sidebar-resize")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(4.))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::sidebar_resize_down))
                    .on_mouse_move(cx.listener(Self::sidebar_resize_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::sidebar_resize_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::sidebar_resize_up)),
            );
        let header = div()
            .flex()
            .items_center()
            .h(px(70.))
            .px(px(24.))
            .gap(px(12.))
            .border_b_1()
            .border_color(rgb(t.line))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(team.to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(t.muted))
                            .child(team_model.description.clone()),
                    ),
            )
            .child(team_button(
                t,
                "⋯",
                tr(l, "team-sidebar.teamSettings", "Configurações da equipe"),
                cx.listener(|this, _, _, cx| {
                    this.overlay = Some("team-options");
                    cx.notify();
                }),
            ))
            .child(team_button(
                t,
                "＋",
                tr(l, "team-sidebar.createTeam", "Criar equipe"),
                cx.listener(|this, _, _, cx| {
                    this.open_overlay("create-team");
                    cx.notify();
                }),
            ));
        let heading = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(channel.to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(t.muted))
                            .child(format!(
                                "{} · {}{}",
                                team,
                                channel_model.description,
                                if team_model.archived {
                                    tr(l, "team-sidebar.teamArchivedLabel", " · Equipe arquivada")
                                } else if channel_model.archived {
                                    tr(l, "team-sidebar.channelArchivedLabel", " · Canal arquivado")
                                } else {
                                    "".into()
                                }
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(5.))
                    .child(team_button(
                        t,
                        "+",
                        tr(l, "channel-conversation.write", "Iniciar uma publicação"),
                        cx.listener(|this, _, window, cx| {
                            if let Some(input) = &this.composer_input {
                                input.update(cx, |field, cx| {
                                    window.focus(&field.focus_handle(), cx)
                                });
                            }
                            cx.notify();
                        }),
                    ))
                    .child(team_button(
                        t,
                        "⋯",
                        tr(l, "channel-conversation.content", "Opções do canal"),
                        cx.listener(|this, _, _, cx| {
                            this.overlay = Some("channel-options");
                            cx.notify();
                        }),
                    )),
            );
        let channel_tabs = [ChannelTab::Messages, ChannelTab::Files, ChannelTab::Apps]
            .into_iter()
            .map(|tab| {
                let label = match tab {
                    ChannelTab::Messages => tr(l, "channel-conversation.messages", "Publicações"),
                    ChannelTab::Files => tr(l, "channel-conversation.files", "Arquivos"),
                    ChannelTab::Apps => tr(l, "channel-conversation.apps", "Guias"),
                };
                div()
                    .id(SharedString::from(format!("team-tab-{:?}", tab)))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(5.))
                    .bg(rgb(if self.selected_tab == tab {
                        t.surface2
                    } else {
                        t.background
                    }))
                    .text_color(rgb(if self.selected_tab == tab {
                        t.text
                    } else {
                        t.muted
                    }))
                    .text_size(px(10.))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_tab = tab;
                        cx.notify();
                    }))
            });
        let can_send = !read_only
            && !self.channel_busy
            && self.pending_channel_action.is_none()
            && !self.draft.trim().is_empty();
        let composer = div()
            .flex_col()
            .gap(px(7.))
            .p(px(10.))
            .rounded(px(8.))
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.line))
            .child(
                self.composer_subject_input
                    .as_ref()
                    .expect("subject field initialized")
                    .clone()
                    .into_any_element(),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(
                        div()
                            .size(px(32.))
                            .rounded_full()
                            .bg(rgb(t.color_rgb("teamAvatarAccent")))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .text_color(rgb(t.color_rgb("textOnAccent")))
                            .child("ST"),
                    )
                    .child(
                        div().flex_1().child(
                            self.composer_input
                                .as_ref()
                                .expect("team composer input initialized")
                                .clone()
                                .into_any_element(),
                        ),
                    )
                    .child(team_button_enabled(
                        t,
                        "➤",
                        tr(l, "channel-conversation.send", "Enviar mensagem"),
                        can_send,
                        cx.listener(|this, _, _, cx| this.publish(cx)),
                    )),
            );
        let visible_posts = self
            .posts
            .iter()
            .filter(|post| post.team_name == team && post.channel_name == channel)
            .collect::<Vec<_>>();
        let posts = div()
            .id("team-post-list")
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(10.))
            .overflow_y_scroll()
            .children(visible_posts.iter().map(|post| {
                let id = post.post_id.clone();
                let inline_reply = (self.inline_reply_post_id.as_deref() == Some(id.as_str()))
                    .then(|| {
                        self.inline_reply_input
                            .as_ref()
                            .expect("inline reply input initialized")
                            .clone()
                    });
                let reply_enabled =
                    !read_only && !self.channel_busy && self.pending_channel_action.is_none();
                team_channel_conversation::post_card(
                    t,
                    l,
                    post,
                    read_only,
                    inline_reply,
                    reply_enabled,
                    cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            if let Some(post) =
                                this.posts.iter_mut().find(|post| post.post_id == id)
                            {
                                post.reactions = if post.reactions.is_empty() {
                                    "👍 1".into()
                                } else {
                                    String::new()
                                };
                            }
                            this.emit(TeamAction::React {
                                post_id: id.clone(),
                            });
                            cx.notify();
                        }
                    }),
                    cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| this.open_post_overlay("post-menu", id.clone(), cx)
                    }),
                    cx.listener({
                        let thread_id = id.clone();
                        move |this, _, _, cx| {
                            this.toggle_inline_reply(thread_id.clone(), cx);
                        }
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.submit_inline_reply(cx);
                    }),
                    cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            this.emit(TeamAction::SharePost {
                                post_id: id.clone(),
                            });
                            cx.notify();
                        }
                    }),
                )
            }))
            .when(self.posts.is_empty(), |list| {
                list.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .text_color(rgb(t.muted))
                        .child(tr(
                            l,
                            "channel-conversation.empty",
                            "Este canal ainda não tem mensagens.",
                        )),
                )
            });
        let content = match self.selected_tab {
            ChannelTab::Messages => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .gap(px(10.))
                .child(composer)
                .child(posts)
                .into_any_element(),
            ChannelTab::Files => self
                .files_view
                .as_ref()
                .map(|view| view.clone().into_any_element())
                .unwrap_or_else(|| {
                    team_channel_files::render_preview(t, l, &self.files_path, &self.files)
                        .into_any_element()
                }),
            ChannelTab::Apps => self
                .tabs_view
                .as_ref()
                .map(|view| view.clone().into_any_element())
                .unwrap_or_else(|| {
                    team_channel_tabs::render_preview(t, l, &self.tabs).into_any_element()
                }),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(t.background))
            .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
            .text_color(rgb(t.text))
            .child(header)
            .child(
                div().flex().flex_1().min_h(px(0.)).child(nav).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .p(px(22.))
                        .gap(px(12.))
                        .child(heading)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .children(channel_tabs)
                                .child(div().flex_1())
                                .child(div().text_size(px(9.)).text_color(rgb(t.muted)).child(tr(
                                    l,
                                    "chat-screen.recentMessages",
                                    "Mensagens recentes",
                                ))),
                        )
                        .child(content)
                        .when(self.notice.is_some(), |el| {
                            el.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.muted))
                                    .child(self.notice.clone().unwrap_or_default()),
                            )
                        }),
                ),
            )
            .when(self.overlay.is_some(), |el| {
                let mode = self.overlay.unwrap_or_default();
                let active_post = self.active_post().cloned();
                if mode == "post-menu" {
                    let can_edit = active_post.as_ref().is_some_and(|post| {
                        post.author == "Neverson Bento"
                            && !team_model.archived
                            && team_model.permissions.allow_user_edit_messages
                    });
                    let can_delete = active_post.as_ref().is_some_and(|post| {
                        post.author == "Neverson Bento"
                            && !team_model.archived
                            && team_model.permissions.allow_user_delete_messages
                    });
                    let options = div()
                        .flex()
                        .flex_col()
                        .w(px(300.))
                        .p(px(8.))
                        .gap(px(4.))
                        .rounded(px(crate::ui::shared::MODAL_RADIUS))
                        .bg(crate::ui::shared::modal_surface_color(t))
                        .border_1()
                        .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                        .shadow(crate::ui::shared::modal_shadow(t))
                        .child(team_menu_item_enabled(
                            t,
                            tr(l, "channel-conversation.edit", "Editar publicação"),
                            can_edit,
                            cx.listener(|this, _, _, cx| {
                                this.open_overlay("edit-post");
                                cx.notify();
                            }),
                        ))
                        .child(team_menu_item(
                            t,
                            tr(
                                l,
                                "message-actions.important",
                                "Marcar como importante",
                            ),
                            cx.listener(|this, _, _, cx| {
                                if let Some(post) = this
                                    .posts
                                    .iter_mut()
                                    .find(|post| post.post_id == this.active_post_id)
                                {
                                    post.important = !post.important;
                                }
                                this.overlay = None;
                                cx.notify();
                            }),
                        ))
                        .child(team_menu_item(
                            t,
                            tr(l, "chat-context.copyLink", "Copiar link"),
                            cx.listener(|this, _, _, cx| {
                                this.emit(TeamAction::SharePost {
                                    post_id: this.active_post_id.clone(),
                                });
                                this.overlay = None;
                                cx.notify();
                            }),
                        ))
                        .child(team_menu_item_enabled(
                            t,
                            tr(l, "channel-conversation.delete", "Excluir publicação"),
                            can_delete,
                            cx.listener(|this, _, _, cx| {
                                this.open_overlay("delete-post");
                                cx.notify();
                            }),
                        ));
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
                            .child(options),
                    )
                } else if mode == "post-thread" {
                    let post_title = active_post
                        .as_ref()
                        .map(|post| format!("{} · {}", post.author, post.time))
                        .unwrap_or_else(|| {
                            tr(
                                l,
                                "channel-conversation.postUnavailable",
                                "Publicação indisponível",
                            )
                            .to_string()
                        });
                    let post_body = active_post
                        .as_ref()
                        .map(|post| post.body.clone())
                        .unwrap_or_default();
                    let replies = active_post.map(|post| post.thread).unwrap_or_default();
                    let reply_text = self.overlay_fields[0].clone();
                    let reply_placeholder = tr(
                        l,
                        "channel-conversation.replyPlaceholder",
                        "Responder nesta conversa",
                    )
                    .to_string();
                    let reply_field = self.overlay_inputs[0]
                        .as_ref()
                        .expect("team reply input initialized");
                    reply_field.update(cx, |field, field_cx| {
                        field.set_theme_locale(t, l, field_cx);
                        field.set_colors(rgb(t.surface2), t.line, field_cx);
                        field.set_text(reply_text, field_cx);
                        field.configure(true, None, Some(reply_placeholder), field_cx);
                    });
                    let reply_input = div()
                        .id("team-post-reply-input")
                        .flex_1()
                        .min_w(px(0.))
                        .child(reply_field.clone().into_any_element());
                    let thread_panel = div()
                        .flex()
                        .flex_col()
                        .w(px(480.))
                        .h(px(390.))
                        .p(px(18.))
                        .gap(px(9.))
                        .rounded(px(crate::ui::shared::MODAL_RADIUS))
                        .bg(crate::ui::shared::modal_surface_color(t))
                        .border_1()
                        .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                        .shadow(crate::ui::shared::modal_shadow(t))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(
                                    l,
                                    "channel-conversation.replies",
                                    "Respostas da publicação",
                                )),
                        )
                        .child(div().text_size(px(10.)).font_weight(gpui::FontWeight::MEDIUM).child(post_title))
                        .child(div().text_size(px(10.)).text_color(rgb(t.muted)).child(post_body))
                        .child(div().h(px(1.)).w_full().bg(rgb(t.line)))
                        .child(
                            div()
                                .id("team-post-thread-replies")
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h(px(0.))
                                .gap(px(8.))
                                .overflow_y_scroll()
                                .children(replies.into_iter().enumerate().map(|(index, reply)| {
                                    let reaction = if reply.reaction.is_empty() {
                                        "♡".to_owned()
                                    } else {
                                        reply.reaction.clone()
                                    };
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .pb(px(7.))
                                        .border_b_1()
                                        .border_color(rgb(t.line))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(7.))
                                                .child(div().flex_1().text_size(px(9.)).font_weight(gpui::FontWeight::SEMIBOLD).child(reply.author))
                                                .child(div().text_size(px(8.)).text_color(rgb(t.muted)).child(reply.time))
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("team-post-reply-reaction-{index}")))
                                                        .px(px(6.))
                                                        .py(px(3.))
                                                        .rounded(px(10.))
                                                        .text_size(px(8.))
                                                        .hover(|style| style.bg(rgb(t.surface2)))
                                                        .cursor_pointer()
                                                        .child(reaction)
                                                        .on_click(cx.listener(move |this, event, window, cx| {
                                                            this.update_post_reply_reaction(index, event, window, cx)
                                                        })),
                                                ),
                                        )
                                        .child(div().text_size(px(10.)).child(reply.body))
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .child(reply_input)
                                .child(team_button(
                                    t,
                                    "➤",
                                    tr(l, "common.send", "Enviar"),
                                    cx.listener(|this, _, _, cx| this.commit_overlay(cx)),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .pt(px(2.))
                                .child(
                                    div()
                                        .id("team-post-thread-close")
                                        .px(px(12.))
                                        .py(px(6.))
                                        .rounded(px(5.))
                                        .bg(rgb(t.surface2))
                                        .text_size(px(9.))
                                        .cursor_pointer()
                                        .child(tr(l, "common.close", "Fechar"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.overlay = None;
                                            cx.notify();
                                        })),
                                ),
                        );
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
                            .child(thread_panel),
                    )
                } else if mode == "channel-options" || mode == "team-options" {
                    let options = div()
                        .flex()
                        .flex_col()
                        .when(mode == "team-options", |menu| {
                            menu.child(team_options_menu_item(
                                t,
                                tr(l, "team-members.teamMembers", "Membros da equipe"),
                                cx.listener(|this, _, _, cx| {
                                    this.emit(TeamAction::OpenMembers);
                                    this.overlay = None;
                                    cx.notify();
                                }),
                            ))
                            .child(team_options_menu_item(
                                t,
                                tr(l, "team-tags.title", "Gerenciar tags"),
                                cx.listener(|this, _, _, cx| {
                                    this.emit(TeamAction::OpenTags);
                                    this.overlay = None;
                                    cx.notify();
                                }),
                            ))
                            .child(team_options_menu_item(
                                t,
                                tr(l, "team-settings.title", "Configurações da equipe"),
                                cx.listener(|this, _, _, cx| {
                                    this.emit(TeamAction::OpenSettings);
                                    this.overlay = None;
                                    cx.notify();
                                }),
                            ))
                            .child(team_options_menu_item(
                                t,
                                tr(l, "team-sidebar.rename", "Renomear equipe"),
                                cx.listener(|this, _, _, cx| {
                                    this.open_overlay("edit-team");
                                    cx.notify();
                                }),
                            ))
                            .child(team_options_menu_item_enabled(
                                t,
                                tr(l, "team-sidebar.newChannel", "Criar canal"),
                                self.selected_team_can_create_channels(),
                                cx.listener(|this, _, _, cx| {
                                    this.open_overlay("create-channel");
                                    cx.notify();
                                }),
                            ))
                            .child(team_options_menu_item(
                                t,
                                if team_model.archived {
                                    tr(l, "team-sidebar.restoreTeam", "Restaurar equipe")
                                } else {
                                    tr(l, "team-sidebar.archiveTeam", "Arquivar equipe")
                                },
                                cx.listener(|this, _, _, cx| {
                                    if let Some(team) = this.selected_team {
                                        let team_id = this.teams[team].id.clone();
                                        this.teams[team].archived = !this.teams[team].archived;
                                        this.emit(TeamAction::ArchiveTeam {
                                            team_id,
                                            archived: this.teams[team].archived,
                                        });
                                        this.notice = Some(tr(
                                            this.locale,
                                            "demo.localListUpdated",
                                            "Estado da equipe atualizado localmente.",
                                        ).to_string());
                                    }
                                    this.overlay = None;
                                    cx.notify();
                                }),
                            ))
                        })
                        .when(mode == "channel-options", |menu| {
                            menu.child(team_options_menu_item(
                                t,
                                if channel_model.pinned {
                                    tr(l, "team-sidebar.unpin", "Desafixar")
                                } else {
                                    tr(l, "team-sidebar.pin", "Fixar")
                                },
                                cx.listener(move |this, _, _, cx| {
                                    if let (Some(team), Some(channel)) =
                                        (this.selected_team, this.selected_channel)
                                    {
                                        this.teams[team].channels[channel].pinned =
                                            !this.teams[team].channels[channel].pinned;
                                    }
                                    this.overlay = None;
                                    cx.notify();
                                }),
                            ))
                            .child(team_options_menu_item_enabled(
                                t,
                                tr(l, "team-sidebar.rename", "Renomear canal"),
                                self.selected_team_can_create_channels(),
                                cx.listener(|this, _, _, cx| {
                                    this.open_overlay("rename-channel");
                                    cx.notify();
                                }),
                            ))
                            .child(team_options_menu_item(
                                t,
                                tr(l, "team-members.channelMembers", "Membros do canal"),
                                cx.listener(|this, _, _, cx| {
                                    this.emit(TeamAction::OpenChannelMembers);
                                    this.overlay = None;
                                    cx.notify();
                                }),
                            ))
                            .child(team_options_menu_item(
                                t,
                                if channel_model.archived {
                                    tr(l, "team-sidebar.restore", "Restaurar")
                                } else {
                                    tr(l, "team-sidebar.archive", "Arquivar")
                                },
                                cx.listener(|this, _, _, cx| {
                                    this.open_overlay("archive-channel");
                                    cx.notify();
                                }),
                            ))
                            .child(team_options_menu_item_enabled(
                                t,
                                tr(l, "team-sidebar.delete", "Excluir"),
                                self.selected_team_can_delete_channels(),
                                cx.listener(|this, _, _, cx| {
                                    this.open_overlay("delete-channel");
                                    cx.notify();
                                }),
                            ))
                        });
                    // Basic defines a 12% modeless dimmer, but Popup.dim follows
                    // modal (false by default), so open() creates no dimmer.
                    let rail_width = if window.bounds().size.width < px(900.) {
                        56.
                    } else {
                        66.
                    };
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(team_options_popup(t, options, px(-rail_width), px(-45.))),
                    )
                } else {
                    let title = match mode {
                        "create-team" => tr(l, "team-sidebar.createTeam", "Criar uma equipe"),
                        "create-channel" => tr(l, "team-sidebar.newChannel", "Adicionar canal"),
                        "edit-team" => tr(l, "team-sidebar.rename", "Editar equipe"),
                        "rename-channel" => tr(l, "team-sidebar.rename", "Editar canal"),
                        "archive-channel" => if channel_model.archived {
                            tr(
                                l,
                                "team-sidebar.restoreConfirm",
                                "Restaurar canal para permitir novas mensagens?",
                            )
                        } else {
                            tr(
                                l,
                                "team-sidebar.archiveConfirm",
                                "Confirmar alteração do canal",
                            )
                        },
                        "delete-channel" => tr(
                            l,
                            "team-sidebar.deleteConfirm",
                            "Confirmar exclusão do canal",
                        ),
                        "archive-team" => tr(
                            l,
                            "team-sidebar.archiveTeam",
                            "Arquivar ou restaurar equipe",
                        ),
                        "edit-post" => tr(l, "channel-conversation.edit", "Editar publicação"),
                        "delete-post" => tr(
                            l,
                            "channel-conversation.deleteConfirmTitle",
                            "Excluir publicação?",
                        ),
                        _ => tr(l, "team-settings.title", "Configurações da equipe"),
                    };
                    let labels: Vec<String> = match mode {
                        "create-team" => vec![
                            tr(l, "team-sidebar.teamName", "Nome da equipe").to_string(),
                            tr(l, "team-sidebar.description", "Descrição").to_string(),
                            tr(l, "team-sidebar.channelName", "Primeiro canal").to_string(),
                        ],
                        "create-channel" => vec![
                            tr(l, "team-sidebar.channelName", "Nome do canal").to_string(),
                            tr(
                                l,
                                "team-sidebar.channelDescription",
                                "Descrição (opcional)",
                            )
                            .to_string(),
                            tr(l, "team-sidebar.channelType", "Tipo do canal").to_string(),
                        ],
                        "edit-team" => vec![
                            tr(l, "team-sidebar.teamName", "Nome da equipe").to_string(),
                            tr(l, "team-sidebar.description", "Descrição").to_string(),
                        ],
                        "rename-channel" => vec![
                            tr(l, "team-sidebar.channelName", "Nome do canal").to_string(),
                            tr(l, "team-sidebar.description", "Descrição").to_string(),
                        ],
                        "edit-post" => vec![
                            tr(
                                l,
                                "channel-conversation.postPlaceholder",
                                "Escreva sua publicação",
                            )
                            .to_string(),
                        ],
                        _ => Vec::new(),
                    };
                    let channels_allowed = self.selected_team_can_create_channels();
                    for (index, label) in labels.iter().enumerate() {
                        let value = self.overlay_fields[index].clone();
                        let placeholder = match (mode, index) {
                            ("create-team", 1) => tr(
                                l,
                                "team-sidebar.teamDescriptionPlaceholder",
                                "O que esta equipe está fazendo?",
                            )
                            .to_string(),
                            ("create-team", 2) => String::new(),
                            _ => label.clone(),
                        };
                        if let Some(input) = self.overlay_inputs[index].as_ref() {
                            let enabled = true;
                            let max_chars = Self::overlay_field_limit(mode, index);
                            input.update(cx, |field, field_cx| {
                field.set_theme_locale(t, l, field_cx);
                field.set_colors(rgb(t.surface2), t.line, field_cx);
                                field.set_text(value, field_cx);
                                field.configure(
                                    enabled,
                                    max_chars,
                                    Some(placeholder),
                                    field_cx,
                                );
                            });
                        }
                    }
                    let fields = labels.iter().enumerate().map(|(index, label)| {
                        let value = self.overlay_fields.get(index).cloned().unwrap_or_default();
                        let focus = self
                            .overlay_focus
                            .clone()
                            .expect("overlay focus initialized");
                        if mode == "create-channel" && index == 2 {
                            let selected_type = channel_type_label(l, &value);
                            let option_rows = [
                                (
                                    "standard",
                                    "team-sidebar.standardDescription",
                                    "Padrão · todos podem acessar",
                                ),
                                (
                                    "private",
                                    "team-sidebar.privateDescription",
                                    "Privado · acesso restrito",
                                ),
                                (
                                    "shared",
                                    "team-sidebar.sharedDescription",
                                    "Compartilhado · colaboração entre equipes",
                                ),
                            ]
                            .into_iter()
                            .map(|(kind, key, fallback)| {
                                let enabled = channels_allowed;
                                let selected = value == kind;
                                div()
                                    .id(SharedString::from(format!(
                                        "team-channel-type-option-{kind}"
                                    )))
                                    .w_full()
                                    .px(px(10.))
                                    .py(px(7.))
                                    .rounded(px(4.))
                                    .text_size(px(9.))
                                    .text_color(rgb(if enabled { t.text } else { t.muted2 }))
                                    .when(selected, |option| {
                                        option.bg(rgb(t.surface2))
                                    })
                                    .when(enabled, |option| {
                                        option.cursor_pointer().hover(|style| {
                                            style.bg(rgb(t.surface2))
                                        })
                                    })
                                    .child(tr(l, key, fallback))
                                    .when(enabled, |option| {
                                        option.on_click(cx.listener(move |this, _, _, cx| {
                                            if kind == "private"
                                                && !this.selected_team_can_create_private_channels()
                                            {
                                                this.overlay_fields[2] = "standard".into();
                                                this.notice = Some(tr(
                                                    this.locale,
                                                    "team-sidebar.privateChannelNotAllowed",
                                                    "A equipe não permite criar canais privados.",
                                                ).to_string());
                                            } else {
                                                this.overlay_fields[2] = kind.into();
                                                this.notice = None;
                                            }
                                            this.channel_type_open = false;
                                            cx.notify();
                                        }))
                                    })
                            });
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .id("team-dialog-field-2")
                                        .track_focus(&focus)
                                        .h(px(36.))
                                        .px(px(9.))
                                        .rounded(px(5.))
                                        .bg(rgb(t.surface2))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_size(px(10.))
                                        .text_color(rgb(if channels_allowed {
                                            t.text
                                        } else {
                                            t.muted2
                                        }))
                                        .child(selected_type)
                                        .child("⌄")
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(move |this, _, window, cx| {
                                                this.overlay_field_index = index;
                                                if let Some(focus) = &this.overlay_focus {
                                                    window.focus(focus, cx);
                                                }
                                            }),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.selected_team_can_create_channels() {
                                                this.channel_type_open = !this.channel_type_open;
                                            }
                                            cx.notify();
                                        }))
                                        .on_key_down(cx.listener(move |this, event, _, cx| {
                                            this.edit_overlay_field(index, event, cx)
                                        })),
                                )
                                .when(self.channel_type_open, |selector| {
                                    selector.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .p(px(3.))
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(rgb(t.line))
                                            .bg(rgb(t.surface))
                                            .children(option_rows),
                                    )
                                })
                                .into_any_element()
                        } else {
                            let input = if mode == "edit-post" {
                                self.post_edit_input
                                    .as_ref()
                                    .expect("post edit text area initialized")
                                    .clone()
                                    .into_any_element()
                            } else {
                                self.overlay_inputs[index]
                                    .as_ref()
                                    .expect("team dialog text input initialized")
                                    .clone()
                                    .into_any_element()
                            };
                            if mode == "create-team" {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgb(t.muted))
                                            .child(label.clone()),
                                    )
                                    .child(input)
                                    .into_any_element()
                            } else {
                                input
                            }
                        }
                    });
                    let cancel = div()
                        .id(SharedString::from("team-dialog-cancel"))
                        .px(px(12.))
                        .py(px(7.))
                        .rounded(px(5.))
                        .bg(rgb(t.surface2))
                        .text_size(px(10.))
                        .cursor_pointer()
                        .child(tr(l, "chat-members.cancel", "Cancelar"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overlay = None;
                            cx.notify();
                        }));
                    let save = div()
                        .id(SharedString::from("team-dialog-save"))
                        .px(px(12.))
                        .py(px(7.))
                        .rounded(px(5.))
                        .bg(rgb(t.brand))
                        .text_color(rgb(t.color_rgb("textOnAccent")))
                        .text_size(px(10.))
                        .cursor_pointer()
                        .child(if mode == "delete-channel" || mode == "delete-post" {
                            tr(l, "common.yes", "Sim")
                        } else if mode == "archive-channel" || mode == "archive-team" {
                            tr(l, "common.yes", "Sim")
                        } else {
                            tr(l, "common.save", "Salvar")
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.commit_overlay(cx)));
                    let panel_width = match mode {
                        "create-team" => 380.,
                        "create-channel" | "edit-team" | "rename-channel" => 370.,
                        "edit-post" => 420.,
                        _ => 380.,
                    };
                    let panel = div()
                        .flex()
                        .flex_col()
                        .w(px(panel_width))
                        .p(px(18.))
                        .gap(px(10.))
                        .rounded(px(crate::ui::shared::MODAL_RADIUS))
                        .bg(crate::ui::shared::modal_surface_color(t))
                        .border_1()
                        .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                        .shadow(crate::ui::shared::modal_shadow(t))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from("team-dialog-close"))
                                        .text_size(px(17.))
                                        .text_color(rgb(t.muted))
                                        .cursor_pointer()
                                        .child("×")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.overlay = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(mode == "create-channel", |panel| {
                            panel.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.muted))
                                    .child(
                                        tr(l, "team-sidebar.createChannelAria", "Criar canal em {name}")
                                            .to_string()
                                            .replace("{name}", &team),
                                    ),
                            )
                        })
                        .children(fields)
                        .when(mode == "archive-channel", |panel| {
                            panel.child(div().text_size(px(10.)).text_color(rgb(t.muted)).child(
                                if channel_model.archived {
                                    tr(l, "team-sidebar.restoreChannelQuestion", "Restaurar o canal para permitir novas mensagens?")
                                } else {
                                    tr(l, "team-sidebar.archiveChannelQuestion", "Arquivar o canal? As mensagens continuam disponíveis.")
                                },
                            ))
                        })
                        .when(mode == "delete-channel", |panel| {
                            panel.child(div().text_size(px(10.)).text_color(rgb(t.muted)).child(
                                tr(l, "team-sidebar.deleteChannelQuestion", "Excluir “{name}” da equipe?")
                                    .to_string()
                                    .replace("{name}", &channel),
                            ))
                        })
                        .when(mode == "archive-team", |panel| {
                            panel.child(div().text_size(px(10.)).text_color(rgb(t.muted)).child(
                                tr(l, "team-sidebar.archiveTeamQuestion", "Arquivar ou restaurar a equipe selecionada?"),
                            ))
                        })
                        .when(mode == "delete-post", |panel| {
                            panel.child(div().text_size(px(10.)).text_color(rgb(t.muted)).child(
                                tr(
                                    l,
                                    "channel-conversation.deleteLocalDescription",
                                    "A publicação e suas respostas serão removidas desta demonstração local.",
                                ),
                            ))
                        })
                        .when(self.notice.is_some(), |el| {
                            el.child(
                                div()
                                    .text_size(px(9.))
                                    .text_color(rgb(t.danger))
                                    .child(self.notice.clone().unwrap_or_default()),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .pt(px(4.))
                                .child(cancel)
                                .child(save),
                        );
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
                            .child(panel),
                    )
                }
            })
            .into_any_element()
    }
}

fn channel_type_label(locale: Locale, kind: &str) -> SharedString {
    match kind {
        "private" => tr(
            locale,
            "team-sidebar.privateDescription",
            "Privado · acesso restrito",
        ),
        "shared" => tr(
            locale,
            "team-sidebar.sharedDescription",
            "Compartilhado · colaboração entre equipes",
        ),
        _ => tr(
            locale,
            "team-sidebar.standardDescription",
            "Padrão · todos podem acessar",
        ),
    }
}

fn team_button_enabled(
    theme: Theme,
    icon: &'static str,
    label: gpui::SharedString,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let button = div()
        .px(px(9.))
        .py(px(6.))
        .rounded(px(5.))
        .bg(rgb(if enabled {
            theme.surface2
        } else {
            theme.surface
        }))
        .text_color(rgb(if enabled { theme.text } else { theme.muted2 }))
        .text_size(px(10.))
        .id(SharedString::from(format!("team-button-{icon}-{label}")))
        .child(icon);
    if enabled {
        button.cursor_pointer().on_click(on_click)
    } else {
        button
    }
}

fn team_button(
    theme: Theme,
    icon: &'static str,
    label: gpui::SharedString,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .px(px(9.))
        .py(px(6.))
        .rounded(px(5.))
        .bg(rgb(theme.surface2))
        .text_color(rgb(theme.text))
        .text_size(px(10.))
        .cursor_pointer()
        .id(SharedString::from(format!("team-button-{icon}-{label}")))
        .child(icon)
        .on_click(on_click)
}

fn team_options_popup(
    theme: Theme,
    menu: impl IntoElement,
    left: Pixels,
    top: Pixels,
) -> impl IntoElement {
    // Qt 6.12 Basic runtime probe measured the root-level Menu background at
    // (0, 0), 200×240, with its content mapped to ApplicationWindow.contentItem
    // (0, 0). TeamsView begins after the shell rail and 45px top bar, so offset
    // this local GPUI layer back to that same app-window origin.
    div()
        .absolute()
        .top(top)
        .left(left)
        .w(px(200.))
        .flex()
        .flex_col()
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.line))
        .shadow(crate::ui::shared::floating_surface_shadow())
        .child(menu)
}

fn is_team_options_overlay(mode: Option<&'static str>) -> bool {
    matches!(mode, Some("team-options" | "channel-options"))
}

fn team_options_popup_bounds(mode: &str) -> Bounds<Pixels> {
    let item_count = if mode == "team-options" { 6. } else { 5. };
    Bounds::new(point(px(0.), px(0.)), size(px(200.), px(item_count * 40.)))
}

fn team_options_menu_item(
    theme: Theme,
    label: gpui::SharedString,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    team_options_menu_item_enabled(theme, label, true, on_click)
}

fn team_options_menu_item_enabled(
    theme: Theme,
    label: gpui::SharedString,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let hover_group = SharedString::from(format!("team-options-menu-item-{label}"));
    let item = div()
        .id(label.clone())
        .relative()
        .flex()
        .items_center()
        .w_full()
        .h(px(40.))
        .px(px(6.))
        .text_color(rgb(if enabled { theme.text } else { theme.muted2 }))
        .when(enabled, |style| {
            style.group(hover_group.clone()).cursor_pointer()
        })
        .when(enabled, |style| {
            style.child(
                div()
                    .absolute()
                    .top(px(1.))
                    .right(px(1.))
                    .bottom(px(1.))
                    .left(px(1.))
                    .group_hover(hover_group, |style| style.bg(rgb(theme.surface2))),
            )
        })
        .child(label);
    if enabled {
        item.on_click(on_click)
    } else {
        item
    }
}

fn team_menu_item(
    theme: Theme,
    label: gpui::SharedString,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(label.clone())
        .w_full()
        .px(px(11.))
        .py(px(9.))
        .rounded(px(5.))
        .text_size(px(10.))
        .text_color(rgb(theme.text))
        .hover(|style| style.bg(rgb(theme.surface2)))
        .cursor_pointer()
        .child(label)
        .on_click(on_click)
}

fn team_menu_item_enabled(
    theme: Theme,
    label: gpui::SharedString,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let item = div()
        .id(label.clone())
        .w_full()
        .px(px(11.))
        .py(px(9.))
        .rounded(px(5.))
        .text_size(px(10.))
        .text_color(rgb(if enabled { theme.text } else { theme.muted2 }))
        .when(enabled, |style| {
            style.hover(|style| style.bg(rgb(theme.surface2)))
        })
        .when(enabled, |style| style.cursor_pointer())
        .child(label);
    if enabled {
        item.on_click(on_click)
    } else {
        item
    }
}
