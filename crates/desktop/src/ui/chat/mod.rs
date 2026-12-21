//! Chat, call, profile and conversation views migrated from Qt. Each source
//! QML component has a correspondingly named GPUI module in this directory.
mod calls_sidebar;
mod chat_context_menu;
mod chat_conversation_window;
mod chat_list;
mod chat_list_item;
mod chat_members_dialog;
mod chat_profile_hover_card;
mod chat_section_action;
mod chat_section_manager_dialog;
mod circular_avatar_effect;
mod fluent_glyph;
mod history_prefetch;
mod local_message_history;
mod lru_image_cache;
mod message_attachment_preview_dialog;
mod message_composer;
mod message_content_view;
mod message_delivery_status;
mod message_image_tile;
mod message_link_preview;
mod message_reactions;
mod message_timeline;
mod presence_badge;
mod reaction_emoji_catalog;
mod section_unread;
pub(crate) mod sidebar_label;
mod sidebar_scrollbar;
mod user_profile_dialog;

pub use calls_sidebar::CallsSidebar;
pub use chat_context_menu::{ChatContextMenu, ChatMenuAction};
pub use chat_conversation_window::{
    ChatConversationWindow, ChatConversationWindowIntent, DetachedChatApp, DetachedSharedFile,
};
pub use chat_list::ChatList;
pub use chat_list_item::ChatListItem;
pub(in crate::ui) use chat_list_item::render_conversation_avatar_sized;
pub(super) use chat_list_item::{
    avatar_image_source, clear_avatar_images, drain_evicted_avatar_images,
    prime_startup_avatar_images,
};
pub use chat_members_dialog::ChatMembersDialog;
pub(crate) use chat_profile_hover_card::profile_schedule_labels;
pub use chat_profile_hover_card::{ChatProfileHoverCard, ChatProfileHoverCardIntent, HoverProfile};
pub use chat_section_action::ChatSectionAction;
pub use chat_section_manager_dialog::ChatSectionManagerDialog;
pub use circular_avatar_effect::CircularAvatarEffect;
pub use fluent_glyph::FluentGlyph;
pub use message_attachment_preview_dialog::{
    MessageAttachmentPreviewDialog, MessageAttachmentPreviewDialogIntent,
};
pub use message_composer::MessageComposer;
pub use message_content_view::MessageContentView;
pub use message_content_view::{MessageAttachmentPreviewRequest, ProtectedMessageImageRequest};
pub use message_delivery_status::MessageDeliveryStatus;
pub use message_image_tile::MessageImageTile;
pub use message_link_preview::MessageLinkPreview;
pub(super) use presence_badge::badge as avatar_presence_badge;
pub(super) use presence_badge::normalized_state as normalize_presence_state;
pub use presence_badge::{PresenceBadge, PresenceBadgeVariant};
pub use user_profile_dialog::{UserProfileDialog, UserProfileDialogIntent};

use crate::domain::message::{
    ConversationMessageSearchFilters, ConversationMessageSearchPage,
    ConversationMessageSearchResult, MessageReaction, ReactionPerson,
};
use crate::domain::user::DirectoryPerson;
use crate::ui::shared::StyledToolTip;
use crate::ui::teams::{TeamTextArea, TeamTextField};
use crate::ui::{
    i18n::{Locale, localize_backend_text, tr, tr_args},
    theme::{Theme, chat_layout},
};
use chrono::{DateTime, Local, TimeZone};
use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, Bounds, Context, DragMoveEvent, Entity,
    ExternalPaths, FocusHandle, Focusable, FontWeight, ImageSource, KeyDownEvent, MouseButton,
    ObjectFit, Pixels, Point, Render, ScrollEvent, ScrollHandle, SharedString, SpringAnimation,
    SpringConfig, TextRun, Window, anchored, deferred, div, ease_out_quint, img, point, prelude::*,
    px, rgb, size,
};
use section_unread::{SectionUnreadIndex, section_unread_badge_visible};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use unicode_normalization::UnicodeNormalization;

const CALLS_PANEL_TRANSITION_DURATION: Duration = Duration::from_millis(360);
const CHAT_LIST_SECTION_TRANSITION_DURATION: Duration = Duration::from_millis(300);
const CHAT_CONTEXT_SUBMENU_TRANSITION_DURATION: Duration = Duration::from_millis(240);

fn loading_skeleton_block(theme: Theme, width: f32, height: f32, radius: f32) -> AnyElement {
    div()
        .w(px(width))
        .h(px(height))
        .rounded(px(radius))
        .bg(rgb(theme.color_rgb("surface3")))
        .into_any_element()
}

fn chat_list_loading_rows(theme: Theme, sidebar_width: f32) -> Vec<AnyElement> {
    let rows: [(f32, f32); 5] = [
        (112., 164.),
        (138., 126.),
        (96., 174.),
        (128., 142.),
        (120., 106.),
    ];
    let max_text_width = (sidebar_width - 104.).max(64.);
    let mut items = Vec::with_capacity(rows.len() + 1);
    items.push(
        div()
            .flex()
            .items_center()
            .h(px(31.))
            .pl(px(15.))
            .child(loading_skeleton_block(theme, 76., 7., 4.))
            .into_any_element(),
    );
    items.extend(rows.into_iter().map(|(title_width, preview_width)| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .h(px(chat_list_item::CHAT_LIST_ROW_HEIGHT))
            .pl(px(5.))
            .pr(px(10.))
            .child(
                div()
                    .size(px(34.))
                    .rounded_full()
                    .bg(rgb(theme.color_rgb("surface2"))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(6.))
                    .child(loading_skeleton_block(
                        theme,
                        title_width.min(max_text_width),
                        9.,
                        4.,
                    ))
                    .child(loading_skeleton_block(
                        theme,
                        preview_width.min(max_text_width),
                        7.,
                        4.,
                    )),
            )
            .child(loading_skeleton_block(theme, 28., 7., 4.))
            .into_any_element()
    }));
    items
}

fn message_loading_bubble(
    theme: Theme,
    width: f32,
    max_width: f32,
    line_widths: &[f32],
) -> AnyElement {
    let width = width.min(max_width).max(120.);
    let max_line_width = (width - 24.).max(64.);
    let lines = line_widths
        .iter()
        .map(|line_width| loading_skeleton_block(theme, line_width.min(max_line_width), 8., 4.))
        .collect::<Vec<_>>();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .w(px(width))
        .p(px(12.))
        .rounded(px(10.))
        .bg(rgb(theme.color_rgb("surface2")))
        .children(lines)
        .into_any_element()
}

fn local_cache_loading_state(theme: Theme, locale: Locale) -> AnyElement {
    let label = tr(
        locale,
        "chat-list.localCacheLoading",
        "Loading local chats…",
    );
    div()
        .flex()
        .items_center()
        .text_size(px(12.))
        .text_color(rgb(theme.color_rgb("chatItemSecondaryText")))
        .child(label)
        .into_any_element()
}

fn conversation_loading_skeleton(
    theme: Theme,
    locale: Locale,
    pane_width: f32,
    scale_factor: f32,
    round_bottom_right: bool,
) -> AnyElement {
    let message_area_width = (pane_width - 48.).max(180.);
    let incoming_bubble_width = (message_area_width - 36.).max(120.);
    let header_divider_height = chat_layout::physical_hairline(scale_factor);
    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .relative()
        .gap(px(12.))
        .h(px(chat_layout::HEADER_HEIGHT))
        .pl(px(12.))
        .pr(px(16.))
        .child(
            div()
                .size(px(chat_layout::AVATAR_SIZE))
                .rounded_full()
                .bg(rgb(theme.color_rgb("surface2"))),
        )
        .child(loading_skeleton_block(theme, 142., 13., 5.))
        .child(div().flex_1().min_w(px(0.)))
        .child(loading_skeleton_block(theme, 34., 9., 4.))
        .child(loading_skeleton_block(theme, 54., 9., 4.))
        .child(loading_skeleton_block(theme, 36., 9., 4.))
        .child(div().flex_1().min_w(px(8.)))
        .child(loading_skeleton_block(theme, 28., 28., 6.))
        .child(loading_skeleton_block(theme, 28., 28., 6.))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(header_divider_height))
                .bg(rgb(theme.chat_surface_recessed_divider())),
        );

    div()
        .flex()
        .flex_col()
        .flex_1()
        .h_full()
        .bg(rgb(theme.color_rgb("surface1")))
        .when(round_bottom_right, |root| {
            root.rounded_br(px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS))
        })
        .child(header)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .px(px(24.))
                .pt(px(18.))
                .child(local_cache_loading_state(theme, locale))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(20.))
                        .pt(px(24.))
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .size(px(28.))
                                        .rounded_full()
                                        .bg(rgb(theme.color_rgb("surface2"))),
                                )
                                .child(message_loading_bubble(
                                    theme,
                                    242.,
                                    incoming_bubble_width,
                                    &[142., 196.],
                                )),
                        )
                        .child(div().flex().justify_end().child(message_loading_bubble(
                            theme,
                            280.,
                            message_area_width,
                            &[218., 176.],
                        )))
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .size(px(28.))
                                        .rounded_full()
                                        .bg(rgb(theme.color_rgb("surface2"))),
                                )
                                .child(message_loading_bubble(
                                    theme,
                                    326.,
                                    incoming_bubble_width,
                                    &[204., 276., 154.],
                                )),
                        ),
                ),
        )
        .child(
            div()
                .flex_none()
                .mx(px(18.))
                .mb(px(chat_layout::COMPOSER_BOTTOM_MARGIN))
                .h(px(44.))
                .rounded(px(chat_layout::COMPOSER_RADIUS))
                .bg(rgb(theme.color_rgb("surface2"))),
        )
        .into_any_element()
}

const CHAT_SECTION_PAGE_SIZE: usize = 15;

/// Chat list projection. It mirrors the roles consumed by ChatList.qml.
#[derive(Clone, Debug, Default)]
pub struct ConversationViewModel {
    pub chat_id: String,
    pub title: String,
    pub preview: String,
    pub typing_names: String,
    pub profile_id: String,
    pub initials: String,
    pub tint: u32,
    pub time: String,
    pub last_read_at: String,
    pub unread: String,
    pub unread_known: bool,
    pub mention: bool,
    pub effective_activity_at: String,
    pub catalog_order: Option<i64>,
    pub group: bool,
    pub muted: bool,
    pub meeting: bool,
    pub active_meeting: bool,
    pub provider_hidden: bool,
    pub presence: String,
    pub draft: bool,
    pub section_id: String,
    pub has_custom_avatar: bool,
    pub avatar_photo_metadata_known: bool,
    pub is_team_channel: bool,
    pub team_id: String,
    pub channel_id: String,
    pub team_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct ChatListChannelViewModel {
    pub team_id: String,
    pub team_name: String,
    pub channel_id: String,
    pub channel_name: String,
    pub team_hidden: bool,
}

#[derive(Clone, Debug)]
struct ProjectedConversationRow {
    model: Arc<ConversationViewModel>,
    section_id: SharedString,
}

impl ProjectedConversationRow {
    fn new(model: Arc<ConversationViewModel>, section_id: SharedString) -> Self {
        Self { model, section_id }
    }

    fn model_mut(&mut self) -> &mut ConversationViewModel {
        Arc::make_mut(&mut self.model)
    }
}

impl std::ops::Deref for ProjectedConversationRow {
    type Target = ConversationViewModel;

    fn deref(&self) -> &Self::Target {
        &self.model
    }
}

fn render_section_unread_badge(theme: Theme, count: usize) -> gpui::Div {
    let label = count.to_string();
    let is_capsule = label.chars().count() > 1;
    let badge = div()
        .flex_none()
        .h(px(16.))
        .min_w(px(16.))
        .rounded(px(8.))
        .bg(rgb(theme.color_rgb("sectionUnreadBadgeBackground")))
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .text_size(px(10.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.color_rgb("sectionUnreadBadgeForeground")));

    if is_capsule {
        badge.px(px(4.)).child(label)
    } else {
        badge.w(px(16.)).child(label)
    }
}

// Keep this zero-height spring mounted while collapsed so it can animate from
// its previous height when the section opens again.
fn animated_chat_section_content(
    section_id: &str,
    target_height: f32,
    children: Vec<AnyElement>,
) -> AnyElement {
    div()
        .id(SharedString::from(format!(
            "chat-section-content-{section_id}"
        )))
        .w_full()
        .flex()
        .flex_col()
        .flex_none()
        .h(px(target_height))
        .overflow_hidden()
        .children(children)
        .with_spring(
            SharedString::from(format!("chat-section-content-height-{section_id}")),
            SpringAnimation::new(SpringConfig::new(500., 44., 1.))
                .to(target_height)
                .with_epsilon(0.75),
            |content, height| content.h(px(height.max(0.))),
        )
        .into_any_element()
}

/// Cached photo and roster data for the avatar of one conversation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatAvatarData {
    pub members: Vec<ChatAvatarMember>,
    pub profile_photo: Option<Arc<str>>,
    pub custom_avatar: Option<Arc<str>>,
    pub presence: String,
    pub last_seen_at: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatAvatarMember {
    pub user_id: String,
    pub display_name: String,
    pub photo: Option<Arc<str>>,
    pub presence: String,
}

#[derive(Clone, Debug, Default)]
pub struct ChatSectionViewModel {
    pub section_id: String,
    pub title: String,
    pub kind: String,
    pub expanded: bool,
    pub chat_ids: Vec<String>,
}

#[derive(Clone)]
struct ChatWebsiteTab {
    app_name: String,
    app_type: String,
}
#[derive(Clone, Debug, Default)]
pub struct ChatMemberViewModel {
    pub user_id: String,
    pub display_name: String,
    pub role: String,
    pub initials: String,
    pub tint: u32,
}
/// A message projection that contains presentation-ready content from the app core.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatMessage {
    pub id: String,
    pub created_at: String,
    pub sender_id: String,
    pub author: String,
    pub initials: String,
    pub tint: u32,
    pub time: String,
    pub date: String,
    pub body: String,
    pub content_json: String,
    pub mine: bool,
    pub important: bool,
    pub urgent: bool,
    pub reaction: Option<String>,
    pub reactions: Vec<MessageReaction>,
    pub has_attachment: bool,
    pub delivery_state: String,
    pub read_receipt_state: String,
    pub edited: bool,
}

impl ChatMessage {
    fn is_membership_change_event(&self) -> bool {
        serde_json::from_str::<crate::domain::message_content::MessageContent>(&self.content_json)
            .is_ok_and(|content| content.is_membership_change_event())
    }

    pub(super) fn has_application_sender(&self) -> bool {
        let sender_id = self.sender_id.trim();
        sender_id
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"))
            || sender_id
                .get(..4)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bot:"))
    }

    pub(super) fn estimated_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.id.capacity()
            + self.created_at.capacity()
            + self.sender_id.capacity()
            + self.author.capacity()
            + self.initials.capacity()
            + self.time.capacity()
            + self.date.capacity()
            + self.body.capacity()
            + self.content_json.capacity()
            + self.reaction.as_ref().map_or(0, String::capacity)
            + self
                .reactions
                .iter()
                .map(reaction_estimated_bytes)
                .sum::<usize>()
            + self.delivery_state.capacity()
            + self.read_receipt_state.capacity()
    }

    fn sidebar_preview(&self) -> String {
        if self.delivery_state == "deleted" {
            return if self.body.trim().is_empty() {
                crate::domain::message::DELETED_MESSAGE_LABEL.to_owned()
            } else {
                self.body.clone()
            };
        }

        let content = serde_json::from_str::<crate::domain::message_content::MessageContent>(
            &self.content_json,
        )
        .unwrap_or_default();
        let body = content.sidebar_preview_body(&self.body);
        if body.is_empty() {
            return String::new();
        }
        if self.mine {
            format!("⟪i18n:chat-preview.you⟫: {body}")
        } else {
            body
        }
    }
}

#[derive(Clone, Debug)]
struct MessageTranslationState {
    content_json: String,
    show_translation: bool,
}

fn reaction_estimated_bytes(reaction: &MessageReaction) -> usize {
    std::mem::size_of::<MessageReaction>()
        + reaction.reaction_type.capacity()
        + reaction
            .custom_content_id
            .as_ref()
            .map_or(0, String::capacity)
        + reaction.display_name.as_ref().map_or(0, String::capacity)
        + reaction
            .people
            .iter()
            .map(|person| {
                std::mem::size_of::<ReactionPerson>()
                    + person.id.capacity()
                    + person.display_name.as_ref().map_or(0, String::capacity)
                    + person.reacted_at.as_ref().map_or(0, String::capacity)
            })
            .sum::<usize>()
}

#[derive(Clone, Debug)]
struct PendingReactionMutation {
    desired_mine: bool,
    confirmed: Option<MessageReaction>,
    revision: u64,
    in_flight_revision: Option<u64>,
}

fn reaction_group_key(reaction_type: &str) -> String {
    crate::domain::message::reaction_unicode(reaction_type)
        .chars()
        .filter(|character| !matches!(*character as u32, 0x1F3FB..=0x1F3FF))
        .collect()
}

const TEAMS_EMOTICON_CDN: &str = "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons";

fn render_reaction_emoji(
    glyph: &str,
    size: f32,
    cache: &Entity<lru_image_cache::BoundedLruImageCache>,
) -> gpui::AnyElement {
    div()
        .size(px(size))
        .flex_shrink_0()
        .text_size(px(size))
        .line_height(px(size))
        .child(reaction_emoji_content(glyph, cache))
        .into_any_element()
}

fn reaction_emoji_content(
    glyph: &str,
    cache: &Entity<lru_image_cache::BoundedLruImageCache>,
) -> AnyElement {
    let fallback = glyph.to_owned();
    let loading = fallback.clone();
    let Some(asset) = reaction_emoji_catalog::asset(glyph) else {
        return div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(24.))
            .line_height(px(28.))
            .child(glyph.to_owned())
            .into_any_element();
    };
    let source = ImageSource::from(format!(
        "{TEAMS_EMOTICON_CDN}/{}/default/100_f.png",
        asset.id
    ));
    img(source)
        .size_full()
        .object_fit(ObjectFit::Contain)
        .image_cache(cache)
        .with_fallback(move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(24.))
                .line_height(px(28.))
                .child(fallback.clone())
                .into_any_element()
        })
        .with_loading(move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(24.))
                .line_height(px(28.))
                .child(loading.clone())
                .into_any_element()
        })
        .into_any_element()
}

fn merge_reactions_in_order(
    current: &[MessageReaction],
    incoming: &[MessageReaction],
    pending_types: &HashSet<String>,
) -> Vec<MessageReaction> {
    let mut incoming_by_type = incoming
        .iter()
        .cloned()
        .map(|reaction| (reaction.reaction_type.clone(), reaction))
        .collect::<HashMap<_, _>>();
    let mut result = Vec::with_capacity(current.len().max(incoming.len()));
    for old in current {
        if pending_types.contains(&old.reaction_type) {
            result.push(old.clone());
        } else if let Some(remote) = incoming_by_type.remove(&old.reaction_type) {
            result.push(remote);
        }
    }
    for remote in incoming {
        if !pending_types.contains(&remote.reaction_type)
            && let Some(remote) = incoming_by_type.remove(&remote.reaction_type)
        {
            result.push(remote);
        }
    }
    result
}

fn apply_own_reaction_intent(
    reactions: &[MessageReaction],
    reaction_type: &str,
    mine: bool,
    user_id: &str,
    display_name: &str,
    locale: Locale,
) -> Vec<MessageReaction> {
    let Some(index) = reactions
        .iter()
        .position(|reaction| reaction.reaction_type == reaction_type)
    else {
        if !mine {
            return reactions.to_vec();
        }
        let user_id = if user_id.trim().is_empty() {
            "current-user"
        } else {
            user_id
        };
        let display_name = if display_name.trim().is_empty() {
            tr(locale, "chat-preview.you", "You").to_string()
        } else {
            display_name.to_owned()
        };
        let mut result = reactions.to_vec();
        result.push(MessageReaction {
            reaction_type: reaction_type.to_owned(),
            count: 1,
            is_mine: true,
            custom_content_id: None,
            display_name: None,
            people: vec![ReactionPerson {
                id: user_id.to_owned(),
                display_name: Some(display_name.to_owned()),
                reacted_at: Some(chrono::Utc::now().to_rfc3339()),
            }],
        });
        return result;
    };

    let mut result = reactions.to_vec();
    let reaction = &mut result[index];
    let user_id = if user_id.trim().is_empty() {
        "current-user"
    } else {
        user_id
    };
    if reaction.is_mine == mine {
        return result;
    }
    let person_exists = reaction
        .people
        .iter()
        .any(|person| crate::domain::message::same_user(&person.id, user_id));
    if mine {
        if !person_exists {
            reaction.people.push(ReactionPerson {
                id: user_id.to_owned(),
                display_name: Some(if display_name.trim().is_empty() {
                    tr(locale, "chat-preview.you", "You").to_string()
                } else {
                    display_name.to_owned()
                }),
                reacted_at: Some(chrono::Utc::now().to_rfc3339()),
            });
        }
        reaction.count = reaction.count.saturating_add(1);
        reaction.is_mine = true;
    } else {
        if person_exists {
            reaction
                .people
                .retain(|person| !crate::domain::message::same_user(&person.id, user_id));
        }
        reaction.count = reaction.count.saturating_sub(1);
        reaction.is_mine = false;
        if reaction.count == 0 {
            result.remove(index);
        }
    }
    result
}

#[cfg(test)]
mod chat_message_preview_tests {
    use super::*;
    use crate::domain::message_content::MessageBlock;

    #[test]
    fn selected_chat_preview_uses_normalized_reply_text_over_flat_body() {
        let content = crate::domain::message_content::MessageContent {
            blocks: vec![
                MessageBlock::Quote {
                    message_id: "quoted-fixture".into(),
                    sender_name: Some("Fixture Sender".into()),
                    time: None,
                    preview: "quoted fixture text".into(),
                    media: Vec::new(),
                },
                MessageBlock::Text {
                    text: "  reply fixture text  ".into(),
                },
            ],
            ..Default::default()
        };
        let message = ChatMessage {
            body: "quoted fixture text".into(),
            content_json: serde_json::to_string(&content).unwrap(),
            mine: true,
            ..Default::default()
        };

        assert_eq!(
            message.sidebar_preview(),
            "⟪i18n:chat-preview.you⟫: reply fixture text"
        );
    }

    #[test]
    fn application_sender_ids_are_marked_for_rich_message_surface() {
        assert!(
            ChatMessage {
                sender_id: "28:application-id".into(),
                ..Default::default()
            }
            .has_application_sender()
        );
        assert!(
            ChatMessage {
                sender_id: "bot:application-id".into(),
                ..Default::default()
            }
            .has_application_sender()
        );
        assert!(
            !ChatMessage {
                sender_id: "8:orgid:human-id".into(),
                ..Default::default()
            }
            .has_application_sender()
        );
    }
}

#[cfg(test)]
mod chat_section_projection_tests {
    use super::{
        ChatSectionViewModel, ConversationViewModel, project_section_rows, self_chat_title,
    };

    #[test]
    fn each_chat_is_projected_into_its_assigned_section_only() {
        let source = vec![
            ConversationViewModel {
                chat_id: "self".into(),
                ..Default::default()
            },
            ConversationViewModel {
                chat_id: "favorite".into(),
                ..Default::default()
            },
            ConversationViewModel {
                chat_id: "custom".into(),
                ..Default::default()
            },
            ConversationViewModel {
                chat_id: "default".into(),
                ..Default::default()
            },
        ];
        let sections = vec![
            ChatSectionViewModel {
                section_id: "favorites".into(),
                kind: "favorites".into(),
                chat_ids: vec!["self".into(), "favorite".into()],
                ..Default::default()
            },
            ChatSectionViewModel {
                section_id: "conversations".into(),
                kind: "conversations".into(),
                ..Default::default()
            },
            ChatSectionViewModel {
                section_id: "dont".into(),
                kind: "custom".into(),
                chat_ids: vec!["custom".into()],
                ..Default::default()
            },
        ];

        let source = source
            .into_iter()
            .map(std::sync::Arc::new)
            .collect::<Vec<_>>();
        let rows = project_section_rows(&source, None, &sections, "");

        let placements = rows
            .iter()
            .map(|row| (row.chat_id.as_str(), row.section_id.as_ref()))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(rows.len(), source.len());
        assert_eq!(placements.len(), source.len());
        assert_eq!(placements.get("self"), Some(&"favorites"));
        assert_eq!(placements.get("favorite"), Some(&"favorites"));
        assert_eq!(placements.get("custom"), Some(&"dont"));
        assert_eq!(placements.get("default"), Some(&"conversations"));
    }

    #[test]
    fn signed_in_self_chat_is_not_a_default_conversation_but_explicit_favorite_is_kept() {
        let self_chat_id = "19:alice_alice@unq.gbl.spaces";
        let profile_based_self_chat_id = "19:opaque-self-chat@thread.v2";
        let source = vec![
            ConversationViewModel {
                chat_id: "48:notes".into(),
                ..Default::default()
            },
            ConversationViewModel {
                chat_id: self_chat_id.into(),
                ..Default::default()
            },
            ConversationViewModel {
                chat_id: profile_based_self_chat_id.into(),
                profile_id: "8:orgid:alice".into(),
                ..Default::default()
            },
            ConversationViewModel {
                chat_id: "19:alice_bob@unq.gbl.spaces".into(),
                ..Default::default()
            },
        ];
        let sections = vec![
            ChatSectionViewModel {
                section_id: "favorites".into(),
                kind: "favorites".into(),
                chat_ids: vec!["48:notes".into(), profile_based_self_chat_id.into()],
                ..Default::default()
            },
            ChatSectionViewModel {
                section_id: "conversations".into(),
                kind: "conversations".into(),
                ..Default::default()
            },
            ChatSectionViewModel {
                section_id: "dont".into(),
                kind: "custom".into(),
                chat_ids: vec![profile_based_self_chat_id.into()],
                ..Default::default()
            },
        ];

        let source = source
            .into_iter()
            .map(std::sync::Arc::new)
            .collect::<Vec<_>>();
        let rows = project_section_rows(&source, None, &sections, "alice");
        let placements = rows
            .iter()
            .map(|row| (row.chat_id.as_str(), row.section_id.as_ref()))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(placements.get("48:notes"), Some(&"favorites"));
        assert!(!placements.contains_key(self_chat_id));
        assert_eq!(
            rows.iter()
                .filter(|row| row.chat_id == profile_based_self_chat_id)
                .count(),
            1
        );
        assert_eq!(
            placements.get(profile_based_self_chat_id),
            Some(&"favorites")
        );
        assert_eq!(
            placements.get("19:alice_bob@unq.gbl.spaces"),
            Some(&"conversations")
        );

        let mut favorite_sections = sections;
        favorite_sections[0].chat_ids.push(self_chat_id.into());
        let rows = project_section_rows(&source, None, &favorite_sections, "alice");
        assert!(
            rows.iter()
                .any(|row| row.chat_id == self_chat_id && row.section_id.as_ref() == "favorites")
        );
        assert_eq!(
            rows.iter()
                .filter(|row| row.chat_id == self_chat_id)
                .count(),
            1
        );
    }

    #[test]
    fn synthetic_self_chat_stays_in_favorites_even_if_stale_custom_membership_exists() {
        let source = vec![std::sync::Arc::new(ConversationViewModel {
            chat_id: "48:notes".into(),
            ..Default::default()
        })];
        let sections = vec![
            ChatSectionViewModel {
                section_id: "dont".into(),
                kind: "custom".into(),
                chat_ids: vec!["48:notes".into()],
                ..Default::default()
            },
            ChatSectionViewModel {
                section_id: "favorites".into(),
                kind: "favorites".into(),
                chat_ids: vec!["48:notes".into()],
                ..Default::default()
            },
            ChatSectionViewModel {
                section_id: "conversations".into(),
                kind: "conversations".into(),
                chat_ids: vec!["48:notes".into()],
                ..Default::default()
            },
        ];

        let rows = project_section_rows(&source, None, &sections, "");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].chat_id, "48:notes");
        assert_eq!(rows[0].section_id.as_ref(), "favorites");
    }

    #[test]
    fn synthetic_self_chat_marks_the_logged_in_user_in_its_title() {
        let (title, initials) =
            self_chat_title(" Neversón Bento da Silva ", crate::ui::i18n::Locale::PtBr);

        assert_eq!(title, "Neversón Bento da Silva (Você)");
        assert_eq!(initials, "NB");
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMention {
    pub start: usize,
    pub length: usize,
    pub user_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessageQuote {
    pub message_id: String,
    pub sender_name: String,
    pub time: String,
    pub preview: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatAttachment {
    pub name: String,
    pub path: String,
    pub kind: ChatAttachmentKind,
}

#[derive(Clone, Debug)]
struct ComposerAttachmentUpload {
    chat_id: String,
    client_message_id: String,
    body: String,
    quote: Option<ChatMessageQuote>,
    important: bool,
    attachments: Vec<ChatAttachment>,
    progress: Option<(usize, u64, u64)>,
    failed: bool,
    cancel_requested: bool,
    cancel_remove_index: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatAttachmentKind {
    Image,
    #[default]
    File,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredComposerDraft {
    body: String,
    #[serde(default)]
    mentions: Vec<ChatMention>,
    #[serde(default)]
    quote: Option<ChatMessageQuote>,
    #[serde(
        default,
        alias = "attachment",
        deserialize_with = "deserialize_draft_attachments"
    )]
    attachments: Vec<ChatAttachment>,
    #[serde(default)]
    important: bool,
}

impl StoredComposerDraft {
    fn is_empty(&self) -> bool {
        self.body.is_empty()
            && self.mentions.is_empty()
            && self.quote.is_none()
            && self.attachments.is_empty()
            && !self.important
    }
}

fn deserialize_draft_attachments<'de, D>(deserializer: D) -> Result<Vec<ChatAttachment>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::Null => Ok(Vec::new()),
        serde_json::Value::Array(items) => items
            .into_iter()
            .map(serde_json::from_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(serde::de::Error::custom),
        value @ serde_json::Value::Object(_) => serde_json::from_value(value)
            .map(|attachment| vec![attachment])
            .map_err(serde::de::Error::custom),
        _ => Err(serde::de::Error::custom("invalid composer attachments")),
    }
}

#[derive(Clone, Debug)]
struct SavedMessage {
    chat_title: String,
    author: String,
    time: String,
    body: String,
    message_key: Option<String>,
}

fn project_section_rows(
    source: &[Arc<ConversationViewModel>],
    self_chat_override: Option<&Arc<ConversationViewModel>>,
    sections: &[ChatSectionViewModel],
    current_user_id: &str,
) -> Vec<ProjectedConversationRow> {
    let mut explicit_membership = HashSet::new();
    for section in sections {
        if section.kind != "conversations" {
            for chat_id in &section.chat_ids {
                explicit_membership.insert(chat_id.as_str());
            }
        }
    }
    let mut assigned = HashSet::new();
    let mut projected = Vec::with_capacity(source.len());
    if sections.is_empty() {
        let mut ordered = source.iter().collect::<Vec<_>>();
        ordered.sort_by(|left, right| compare_conversation_activity(left, right));
        let default_section = SharedString::from("conversations");
        for chat in ordered {
            if chat.chat_id == "48:notes" || is_logged_in_self_direct_chat(chat, current_user_id) {
                continue;
            }
            projected.push(ProjectedConversationRow::new(
                Arc::clone(chat),
                default_section.clone(),
            ));
        }
    } else {
        let mut by_id = source
            .iter()
            .map(|chat| (chat.chat_id.as_str(), chat))
            .collect::<HashMap<_, _>>();
        if let Some(self_chat) = self_chat_override {
            by_id.insert("48:notes", self_chat);
        }
        for section in sections {
            let section_id = SharedString::from(section.section_id.clone());
            if section.kind == "conversations" {
                let section_chat_ids = section
                    .chat_ids
                    .iter()
                    .map(String::as_str)
                    .collect::<HashSet<_>>();
                let mut remaining = source
                    .iter()
                    .filter(|chat| {
                        let id = chat.chat_id.as_str();
                        !assigned.contains(id)
                            && !explicit_membership.contains(id)
                            && !section_chat_ids.contains(id)
                            && !is_logged_in_self_direct_chat(chat, current_user_id)
                    })
                    .collect::<Vec<_>>();
                remaining.sort_by(|left, right| compare_conversation_activity(left, right));
                for chat in remaining {
                    let id = chat.chat_id.as_str();
                    if assigned.contains(id)
                        || explicit_membership.contains(id)
                        || section_chat_ids.contains(id)
                    {
                        continue;
                    }
                    assigned.insert(id);
                    let model = if id == "48:notes" {
                        self_chat_override.unwrap_or(chat)
                    } else {
                        chat
                    };
                    projected.push(ProjectedConversationRow::new(
                        Arc::clone(model),
                        section_id.clone(),
                    ));
                }
                continue;
            }
            for chat_id in &section.chat_ids {
                if chat_id == "48:notes" && section.kind != "favorites" {
                    continue;
                }
                if assigned.contains(chat_id.as_str()) {
                    continue;
                }
                let Some(&chat) = by_id.get(chat_id.as_str()) else {
                    continue;
                };
                if section.kind != "favorites"
                    && is_logged_in_self_direct_chat(chat, current_user_id)
                {
                    continue;
                }
                assigned.insert(chat_id.as_str());
                projected.push(ProjectedConversationRow::new(
                    Arc::clone(chat),
                    section_id.clone(),
                ));
            }
        }
    }

    projected
}

fn is_logged_in_self_direct_chat(chat: &ConversationViewModel, current_user_id: &str) -> bool {
    let current_user_id = normalize_chat_user_id(current_user_id);
    if !chat.group
        && !current_user_id.is_empty()
        && normalize_chat_user_id(&chat.profile_id) == current_user_id
    {
        return true;
    }
    let Some(pair) = chat
        .chat_id
        .to_ascii_lowercase()
        .strip_prefix("19:")
        .and_then(|id| id.strip_suffix("@unq.gbl.spaces").map(str::to_owned))
    else {
        return false;
    };
    let Some((left, right)) = pair.split_once('_') else {
        return false;
    };
    !current_user_id.is_empty()
        && normalize_chat_user_id(left) == current_user_id
        && normalize_chat_user_id(right) == current_user_id
}

fn self_chat_title(display_name: &str, locale: Locale) -> (String, String) {
    let display_name = if display_name.trim().is_empty() {
        "Conta"
    } else {
        display_name.trim()
    };
    (
        format!(
            "{display_name} ({})",
            tr(locale, "chat-preview.you", "Você")
        ),
        section_projection_initials(display_name),
    )
}

#[derive(Clone, Debug)]
struct MentionItem {
    author: String,
    chat_title: String,
    kind: String,
    time: String,
    body: String,
    read: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MentionQuery {
    start: usize,
    end: usize,
    chat_id: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ComposerPickerTab {
    #[default]
    All,
    Emoji,
    Gif,
    Sticker,
}

#[derive(Clone, Debug)]
enum ComposerMediaSearchState<T> {
    Idle,
    Loading { query: String },
    Loaded { query: String, items: Vec<T> },
    Empty { query: String },
    Error { query: String, issue: String },
}

#[derive(Clone)]
struct ComposerMediaTileModel {
    provider_id: Option<String>,
    sticker_id: Option<String>,
    title: String,
    media_url: String,
    preview_url: String,
    dimensions: Option<crate::domain::rich_media::MediaDimensions>,
}

#[derive(Clone)]
struct OrganizationCustomEmojiTileModel {
    emoji: crate::domain::rich_media::OrganizationCustomEmoji,
    image: Arc<gpui::Image>,
}

impl From<crate::domain::rich_media::AnimatedGif> for ComposerMediaTileModel {
    fn from(media: crate::domain::rich_media::AnimatedGif) -> Self {
        Self {
            provider_id: media.provider_id,
            sticker_id: None,
            title: media.title,
            media_url: media.media_url,
            preview_url: media.preview_url,
            dimensions: media.dimensions,
        }
    }
}

impl From<crate::domain::rich_media::Sticker> for ComposerMediaTileModel {
    fn from(media: crate::domain::rich_media::Sticker) -> Self {
        Self {
            provider_id: media.provider_id,
            sticker_id: None,
            title: media.title,
            media_url: media.media_url,
            preview_url: media.preview_url,
            dimensions: media.dimensions,
        }
    }
}

impl From<&'static crate::domain::sticker_catalog::StickerCatalogEntry> for ComposerMediaTileModel {
    fn from(sticker: &'static crate::domain::sticker_catalog::StickerCatalogEntry) -> Self {
        let url = sticker.url();
        Self {
            provider_id: Some(sticker.id.to_owned()),
            sticker_id: Some(sticker.id.to_owned()),
            title: sticker.name.to_owned(),
            media_url: url.clone(),
            preview_url: url,
            dimensions: Some(crate::domain::rich_media::MediaDimensions {
                width: 250,
                height: 250,
            }),
        }
    }
}

impl<T> Default for ComposerMediaSearchState<T> {
    fn default() -> Self {
        Self::Idle
    }
}

/// Typed chat intents for the application layer. The shell connects these to
/// existing use cases; this view does not perform I/O itself.
#[derive(Clone, Debug)]
struct CardTaskOverlay {
    chat_id: String,
    message_id: String,
    card_index: usize,
    title: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    content: crate::domain::card_interaction::CardTaskContent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerCodeSnippet {
    pub language: String,
    pub code: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChatAction {
    OpenNewChat,
    OpenChat {
        chat_id: String,
        title: String,
    },
    SearchMessages {
        chat_id: String,
        query: String,
        offset: usize,
        filters: ConversationMessageSearchFilters,
        revision: u64,
    },
    CancelMessageSearch,
    OpenMessageResult {
        chat_id: String,
        message_id: String,
    },
    StartCall {
        chat_id: String,
        video: bool,
    },
    LoadPinnedMessages {
        chat_id: String,
    },
    OpenCalendar,
    ScheduleMeeting,
    ChatListWidthChanged(f32),
    JoinMeeting {
        title: String,
    },
    JoinMeetingInput {
        value: String,
        passcode: String,
    },
    LoadCallHistory,
    CallBack {
        peer_id: String,
    },
    JoinLiveMeeting {
        thread_id: String,
        title: String,
        join_url: String,
    },
    OpenMembers {
        chat_id: String,
    },
    RequestChatAvatarMembers {
        chat_id: String,
    },
    RequestMessageSenderProfiles {
        chat_id: String,
        members: Vec<(String, String)>,
    },
    OpenDetachedChat {
        chat_id: String,
        title: String,
    },
    OpenWorkflows {
        chat_id: String,
    },
    CopyChatLink {
        chat_id: String,
    },
    LoadUnreadStates {
        chat_ids: Vec<String>,
    },
    WarmProjectedChatlist {
        chat_ids: Vec<String>,
    },
    SendMessage {
        chat_id: String,
        client_message_id: String,
        body: String,
        custom_emojis: Vec<crate::domain::rich_media::OrganizationCustomEmoji>,
        mentions: Vec<ChatMention>,
        important: bool,
        attachments: Vec<ChatAttachment>,
        quote: Option<ChatMessageQuote>,
        format_markdown: bool,
        snippets: Vec<ComposerCodeSnippet>,
    },
    AttachClipboardImage {
        bytes: Vec<u8>,
        extension: String,
    },
    CancelMessageUpload {
        client_message_id: String,
    },
    SaveComposerDraft {
        chat_id: String,
        payload_json: Option<String>,
    },
    LoadComposerDraft {
        chat_id: String,
        selection_generation: u64,
        draft_revision: u64,
    },
    LoadComposerDrafts,
    ScheduleMessage {
        chat_id: String,
        body: String,
        send_at_ms: i64,
        display_name: String,
        draft_revision: u64,
    },
    SearchComposerMedia {
        query: String,
        language: String,
        kind: crate::domain::rich_media::RichMediaKind,
        revision: u64,
    },
    LoadOrganizationCustomEmojis {
        revision: u64,
    },
    CancelComposerMediaSearch {
        kind: Option<crate::domain::rich_media::RichMediaKind>,
    },
    ChangeMessage {
        chat_id: String,
        message_id: String,
        body: Option<String>,
    },
    DiscardUncertainMessage {
        chat_id: String,
        message_id: String,
    },
    TranslateMessage {
        chat_id: String,
        message_id: String,
        target_language: String,
    },
    AskChatAssistant {
        chat_id: String,
        prompt: String,
    },
    AttachFile {
        kind: ChatAttachmentKind,
    },
    AddReaction {
        chat_id: String,
        message_id: String,
        reaction: String,
        remove: bool,
        revision: u64,
    },
    InvokeAdaptiveCard {
        chat_id: String,
        message_id: String,
        card_index: usize,
        action: serde_json::Value,
        inputs: serde_json::Value,
        trigger: crate::domain::card_interaction::CardInvokeTrigger,
    },
    DismissAdaptiveCardTask {
        chat_id: String,
        message_id: String,
        card_index: usize,
    },
    SearchAdaptiveCardChoices {
        chat_id: String,
        message_id: String,
        card_index: usize,
        input_id: String,
        query: String,
    },
    RememberReaction {
        reaction: String,
    },
    RememberSticker {
        sticker_id: String,
    },
    MarkRead {
        chat_id: String,
    },
    MarkUnread {
        chat_id: String,
    },
    MuteChat {
        chat_id: String,
        muted: bool,
    },
    SetChatHistoryOffline {
        chat_id: String,
        keep_offline: bool,
    },
    MoveToSection {
        chat_id: String,
        section_id: Option<String>,
    },
    SetSectionExpanded {
        section_id: String,
        expanded: bool,
    },
    SetChatListSectionVisibility {
        section: crate::ui::navigation::ChatListSectionSetting,
        visible: bool,
    },
    MoveSection {
        section_id: String,
        target_id: String,
    },
    RenameSection {
        section_id: String,
        name: String,
    },
    DeleteSection {
        section_id: String,
    },
    CreateSection {
        title: String,
    },
    RemoveHistory {
        chat_id: String,
    },
    HideChat {
        chat_id: String,
    },
    RestoreHiddenChat {
        chat_id: String,
    },
    LeaveGroupChat {
        chat_id: String,
    },
    OpenTeamChannel {
        team_id: String,
        channel_id: String,
    },
    SetTeamHidden {
        team_id: String,
        hidden: bool,
    },
    SearchNewChatPeople {
        query: String,
        revision: u64,
    },
    StartChatConversation {
        recipients: Vec<String>,
        topic: Option<String>,
        open_in_window: bool,
    },
    LoadMore,
    LoadOlderMessages {
        chat_id: String,
        before_created_at: String,
        before_message_id: String,
    },
    LoadNewerMessages {
        chat_id: String,
        after_created_at: String,
        after_message_id: String,
    },
    SearchConversation {
        query: String,
    },
    OpenProfile {
        user_id: String,
        display_name: String,
    },
    SendQuickMessage {
        conversation_id: String,
        message: String,
    },
    EmailProfile {
        email: String,
    },
    CopyProfileEmail {
        email: String,
    },
    DismissProfileHover {
        chat_id: String,
    },
    LoadProfileHoverDetails {
        user_id: String,
    },
    OpenExternalUrl {
        url: String,
    },
    OpenSharedFile {
        name: String,
    },
    OpenAttachmentPreview {
        request: MessageAttachmentPreviewRequest,
    },
    LoadMessageImage {
        request: ProtectedMessageImageRequest,
        retry: bool,
    },
    OpenConversationTab {
        tab: String,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChatFilter {
    Chats,
    Meetings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChatlistHeaderMenuKind {
    More,
    Create,
    View,
}

#[derive(Clone)]
struct ChatlistHeaderMenuState {
    kind: ChatlistHeaderMenuKind,
    position: gpui::Point<Pixels>,
    anchor: gpui::Anchor,
    trigger_focus: FocusHandle,
}
type ActionHandler = Rc<dyn Fn(ChatAction)>;

fn card_input_state_key(
    chat_id: &str,
    message_id: &str,
    card_index: usize,
    input_id: &str,
) -> String {
    format!("{chat_id}\u{1f}{message_id}\u{1f}{card_index}:{input_id}")
}

fn card_choice_query_state_key(
    chat_id: &str,
    message_id: &str,
    card_index: usize,
    input_id: &str,
) -> String {
    format!("{chat_id}\u{1f}{message_id}\u{1f}{card_index}:query:{input_id}")
}

fn card_action_state_key(chat_id: &str, message_id: &str, card_index: usize) -> String {
    format!("{chat_id}\u{1f}{message_id}\u{1f}{card_index}")
}

fn card_local_state_key(
    chat_id: &str,
    message_id: &str,
    card_index: usize,
    local_key: &str,
) -> String {
    format!("{chat_id}\u{1f}{message_id}\u{1f}{card_index}:{local_key}")
}

fn user_guid(user_id: &str) -> &str {
    user_id.rsplit(':').next().unwrap_or(user_id)
}

fn message_projection_key(message: &ChatMessage) -> String {
    if !message.id.is_empty() {
        message.id.clone()
    } else {
        format!(
            "local:{}:{}:{}:{}",
            message.author, message.time, message.body, message.content_json
        )
    }
}

pub(super) fn translation_state_key(chat_id: &str, message_id: &str) -> String {
    format!("{chat_id}\u{001f}{message_id}")
}

fn translation_language_code(locale: &str) -> String {
    let normalized = locale.trim().replace('_', "-").to_ascii_lowercase();
    let mut parts = normalized.split('-');
    let language = parts.next().unwrap_or_default();
    let rest = parts.collect::<Vec<_>>();
    if language == "zh" {
        return if rest
            .iter()
            .any(|part| matches!(*part, "hant" | "hk" | "tw"))
        {
            "zh-cht".to_owned()
        } else {
            "zh-chs".to_owned()
        };
    }
    match rest.first() {
        Some(script) if script.len() == 4 => format!("{language}-{script}"),
        _ => language.to_owned(),
    }
}

impl ChatView {
    fn request_missing_message_sender_profiles(&mut self, chat: &ConversationViewModel) {
        let mut requested = Vec::new();
        let (top_index, _) = self.message_scroll_handle.logical_scroll_top();
        let viewport_height = self
            .message_scroll_handle
            .list
            .viewport_bounds()
            .size
            .height;
        let nearby_rows = ((viewport_height / px(20.)) as usize).max(32);
        let first = top_index
            .min(self.messages.len())
            .saturating_sub(nearby_rows);
        for message in self.messages[first..]
            .iter()
            .take(nearby_rows * 2)
            .filter(|message| !message.mine)
        {
            let user_id = normalize_message_sender(&message.sender_id);
            if user_id.is_empty()
                || (uuid::Uuid::parse_str(&user_id).is_err() && !user_id.starts_with("28:"))
            {
                continue;
            }
            let profile = self.message_avatar_profiles.get(&user_id);
            let photo_missing = profile
                .and_then(|profile| profile.photo.as_deref())
                .is_none();
            let presence_missing = profile.is_none_or(|profile| profile.presence.is_empty());
            if (photo_missing || presence_missing)
                && self
                    .requested_message_sender_profiles
                    .insert(user_id.clone())
            {
                requested.push((message.sender_id.clone(), message.author.clone()));
            }
        }
        for members in requested.chunks(64) {
            self.emit(ChatAction::RequestMessageSenderProfiles {
                chat_id: chat.chat_id.clone(),
                members: members.to_vec(),
            });
        }
    }

    fn message_sender_photo_source(&self, user_id: &str) -> Option<gpui::ImageSource> {
        self.avatar_data
            .get(self.selected_chat_id())
            .and_then(|avatar| {
                avatar.members.iter().find_map(|member| {
                    (normalize_message_sender(&member.user_id) == user_id)
                        .then_some(member.photo.as_deref())
                        .flatten()
                        .and_then(chat_profile_hover_card::chat_photo_source)
                })
            })
            .or_else(|| {
                self.message_avatar_profiles
                    .get(user_id)?
                    .photo
                    .as_deref()
                    .and_then(chat_profile_hover_card::chat_photo_source)
            })
    }
}

fn normalize_message_sender(sender: &str) -> String {
    let normalized = sender.trim().to_lowercase();
    normalized
        .strip_prefix("8:orgid:")
        .unwrap_or(&normalized)
        .to_owned()
}

fn profile_user_key(user_id: &str) -> String {
    let user_id = user_id.trim();
    user_id
        .get(.."8:orgid:".len())
        .filter(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
        .map(|_| &user_id["8:orgid:".len()..])
        .unwrap_or(user_id)
        .to_ascii_lowercase()
}

const MESSAGE_MENTION_PROFILE_CARD_ID: &str = "__message_mention_profile__";

fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

fn apply_presence_delta(
    avatar_data: &mut HashMap<String, ChatAvatarData>,
    chat_id: &str,
    presence: &str,
) -> bool {
    let _profile = crate::dev_profiling::profile_scope("ui.chat.apply_presence_delta");
    let current = avatar_data
        .get(chat_id)
        .map_or("", |data| data.presence.as_str());
    if current == presence {
        return false;
    }
    if presence.is_empty() {
        if let Some(data) = avatar_data.get_mut(chat_id) {
            data.presence.clear();
            if data.members.is_empty()
                && data.profile_photo.is_none()
                && data.custom_avatar.is_none()
            {
                avatar_data.remove(chat_id);
            }
        }
    } else if let Some(data) = avatar_data.get_mut(chat_id) {
        presence.clone_into(&mut data.presence);
    } else {
        avatar_data.insert(
            chat_id.to_owned(),
            ChatAvatarData {
                presence: presence.to_owned(),
                ..ChatAvatarData::default()
            },
        );
    }
    true
}

pub(in crate::ui) fn patch_avatar_presence_map<'a>(
    avatar_data: &mut HashMap<String, ChatAvatarData>,
    catalog: &[Arc<ConversationViewModel>],
    sections: &[ChatSectionViewModel],
    account_id: &str,
    lookup_presence: impl Fn(&str) -> &'a str,
) -> usize {
    let mut changed = 0usize;
    let mut saw_self_chat = false;
    for chat in catalog {
        if chat.chat_id == "48:notes" {
            saw_self_chat = true;
            continue;
        }
        if chat.group || chat.profile_id.is_empty() {
            continue;
        }
        let raw_presence = lookup_presence(&chat.profile_id);
        let presence = if raw_presence == "unknown" {
            ""
        } else {
            raw_presence
        };
        if apply_presence_delta(avatar_data, &chat.chat_id, presence) {
            changed += 1;
        }
    }
    let has_self_chat = saw_self_chat
        || sections
            .iter()
            .any(|section| section.chat_ids.iter().any(|chat_id| chat_id == "48:notes"));
    if has_self_chat {
        let presence = if account_id.is_empty() {
            ""
        } else {
            lookup_presence(account_id)
        };
        if apply_presence_delta(avatar_data, "48:notes", presence) {
            changed += 1;
        }
    }
    changed
}

fn cubic_bezier_easing(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 {
    move |x| {
        let x = x.clamp(0.0, 1.0);
        let mut t = x;
        for _ in 0..8 {
            let inverse = 1.0 - t;
            let sample = 3.0 * inverse * inverse * t * x1 + 3.0 * inverse * t * t * x2 + t * t * t;
            let slope = 3.0 * inverse * inverse * x1
                + 6.0 * inverse * t * (x2 - x1)
                + 3.0 * t * t * (1.0 - x2);
            if slope.abs() < 0.0001 {
                break;
            }
            t = (t - (sample - x) / slope).clamp(0.0, 1.0);
        }
        let inverse = 1.0 - t;
        3.0 * inverse * inverse * t * y1 + 3.0 * inverse * t * t * y2 + t * t * t
    }
}

fn compare_message_timeline(left: &ChatMessage, right: &ChatMessage) -> std::cmp::Ordering {
    let left_time = DateTime::parse_from_rfc3339(&left.created_at).ok();
    let right_time = DateTime::parse_from_rfc3339(&right.created_at).ok();
    match (left_time, right_time) {
        (Some(left_time), Some(right_time)) => left_time
            .cmp(&right_time)
            .then_with(|| left.id.cmp(&right.id)),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => left.id.cmp(&right.id),
    }
}

fn compare_conversation_activity(
    left: &ConversationViewModel,
    right: &ConversationViewModel,
) -> std::cmp::Ordering {
    let left_at = DateTime::parse_from_rfc3339(&left.effective_activity_at).ok();
    let right_at = DateTime::parse_from_rfc3339(&right.effective_activity_at).ok();
    match (left_at, right_at) {
        (Some(left_at), Some(right_at)) => right_at
            .cmp(&left_at)
            .then_with(|| compare_catalog_order(left, right)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => compare_catalog_order(left, right),
    }
    .then_with(|| left.chat_id.cmp(&right.chat_id))
}

fn chat_list_row_key(chat: &ProjectedConversationRow) -> String {
    format!("{}::{}", chat.section_id.as_ref(), chat.chat_id)
}

fn compare_catalog_order(
    left: &ConversationViewModel,
    right: &ConversationViewModel,
) -> std::cmp::Ordering {
    left.catalog_order
        .unwrap_or(i64::MAX)
        .cmp(&right.catalog_order.unwrap_or(i64::MAX))
}

fn utf16_offset_to_byte(text: &str, target: usize) -> usize {
    let mut units = 0;
    for (byte_offset, character) in text.char_indices() {
        if units >= target {
            return byte_offset;
        }
        let next_units = units + character.len_utf16();
        if next_units > target {
            return byte_offset;
        }
        units = next_units;
    }
    text.len()
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn move_mention_ranges(
    old_text: &str,
    next_text: &str,
    mentions: &[ChatMention],
) -> Vec<ChatMention> {
    let old_chars = old_text.chars().collect::<Vec<_>>();
    let next_chars = next_text.chars().collect::<Vec<_>>();
    let mut prefix_chars = 0;
    while prefix_chars < old_chars.len()
        && prefix_chars < next_chars.len()
        && old_chars[prefix_chars] == next_chars[prefix_chars]
    {
        prefix_chars += 1;
    }
    let mut suffix_chars = 0;
    while suffix_chars < old_chars.len().saturating_sub(prefix_chars)
        && suffix_chars < next_chars.len().saturating_sub(prefix_chars)
        && old_chars[old_chars.len() - suffix_chars - 1]
            == next_chars[next_chars.len() - suffix_chars - 1]
    {
        suffix_chars += 1;
    }
    let prefix_units = old_chars[..prefix_chars]
        .iter()
        .map(|character| character.len_utf16())
        .sum::<usize>();
    let old_end_units = old_chars[..old_chars.len().saturating_sub(suffix_chars)]
        .iter()
        .map(|character| character.len_utf16())
        .sum::<usize>();
    let delta = utf16_len(next_text) as isize - utf16_len(old_text) as isize;
    let mut moved = mentions
        .iter()
        .filter_map(|mention| {
            let end = mention.start.saturating_add(mention.length);
            if old_end_units <= mention.start {
                let mut mention = mention.clone();
                mention.start = mention.start.saturating_add_signed(delta);
                Some(mention)
            } else if prefix_units >= end {
                Some(mention.clone())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    moved.sort_by_key(|mention| mention.start);
    moved
}

fn mention_query_at_cursor(
    text: &str,
    selection: Range<usize>,
    chat_id: &str,
) -> Option<(MentionQuery, String)> {
    if chat_id.is_empty() || !selection.is_empty() {
        return None;
    }
    let caret = selection.end.min(text.len());
    if !text.is_char_boundary(caret) {
        return None;
    }
    let before_caret = &text[..caret];
    let (at_byte, _) = before_caret
        .char_indices()
        .rev()
        .find(|(_, ch)| *ch == '@')?;
    let before_at = before_caret[..at_byte].chars().next_back();
    if before_at.is_some_and(|ch| !ch.is_whitespace() && !matches!(ch, '(' | '[' | '{')) {
        return None;
    }
    let query = &before_caret[at_byte + '@'.len_utf8()..];
    if query.contains('@') || query.chars().any(char::is_whitespace) {
        return None;
    }
    Some((
        MentionQuery {
            start: at_byte,
            end: caret,
            chat_id: chat_id.to_owned(),
        },
        query.to_owned(),
    ))
}

fn optimistic_content_json(
    body: &str,
    mentions: &[ChatMention],
    attachments: &[ChatAttachment],
    quote: Option<&ChatMessageQuote>,
    format_markdown: bool,
    snippets: &[ComposerCodeSnippet],
) -> String {
    let mut blocks = Vec::<serde_json::Value>::new();
    if let Some(quote) = quote {
        blocks.push(serde_json::json!({
            "kind": "quote",
            "messageId": quote.message_id,
            "senderName": quote.sender_name,
            "time": quote.time,
            "preview": quote.preview,
            "media": [],
        }));
    }
    if !body.is_empty() {
        let mut ranges = mentions.to_vec();
        ranges.sort_by_key(|mention| mention.start);
        let mut cursor = 0;
        for mention in ranges {
            let start = utf16_offset_to_byte(body, mention.start).max(cursor);
            let end = utf16_offset_to_byte(body, mention.start.saturating_add(mention.length))
                .max(start)
                .min(body.len());
            if start > cursor {
                append_composed_content_blocks(&mut blocks, &body[cursor..start], format_markdown);
            }
            if end > start {
                blocks.push(serde_json::json!({
                    "kind": "mention",
                    "text": &body[start..end],
                    "userId": mention.user_id,
                }));
            }
            cursor = cursor.max(end);
        }
        if cursor < body.len() {
            append_composed_content_blocks(&mut blocks, &body[cursor..], format_markdown);
        }
        if blocks.is_empty() {
            append_composed_content_blocks(&mut blocks, body, format_markdown);
        }
    }
    for snippet in snippets {
        let (language, code) = crate::domain::message_content::normalize_automatic_code_block(
            &snippet.language,
            &snippet.code,
        );
        blocks.push(serde_json::json!({
            "kind": "code",
            "language": language,
            "code": code,
        }));
    }
    let mut file_attachments = Vec::<serde_json::Value>::new();
    for attachment in attachments {
        if attachment.kind == ChatAttachmentKind::Image {
            blocks.push(serde_json::json!({
                "kind": "image",
                "source": { "kind": "local", "url": attachment.path },
                "url": attachment.path,
                "alt": attachment.name,
                "width": 0,
                "height": 0,
            }));
        } else {
            file_attachments.push(serde_json::json!({
                "name": attachment.name,
                "contentType": "application/octet-stream",
                "path": attachment.path,
            }));
        }
    }
    serde_json::json!({ "blocks": blocks, "attachments": file_attachments, "mentions": [] })
        .to_string()
}

fn append_composed_content_blocks(
    target: &mut Vec<serde_json::Value>,
    text: &str,
    format_markdown: bool,
) {
    let blocks = if format_markdown {
        crate::domain::message_content::compose_markdown_blocks(text)
    } else {
        crate::domain::message_content::compose_plain_blocks(text)
    };
    target.extend(
        blocks
            .into_iter()
            .filter_map(|block| serde_json::to_value(block).ok()),
    );
}

fn composer_emoji_aliases(glyph: &str) -> &'static str {
    match glyph {
        "😀" => "grinning face smile happy feliz felicidade grinsen lächeln",
        "🙂" => "slightly smiling face smile happy feliz lächeln",
        "😃" | "😄" | "😁" => "smile happy feliz felicidade grinsen lächeln",
        "😂" | "🤣" => "laugh laughing risada rir joy lachen freude",
        "😉" => "wink zwinkern zwinker",
        "😍" => "heart eyes herzaugen",
        "❤️" | "❤" => "heart coração coracao amor herz liebe",
        "👍" => "thumbsup thumbs up daumenhoch",
        "👎" => "thumbsdown thumbs down daumenrunter",
        "😢" | "😭" => "cry sad triste weinen traurig",
        "😠" | "😡" => "angry mad wütend wuetend",
        "🤔" => "thinking nachdenklich denken",
        "😮" | "😲" => "surprised open mouth überrascht ueberrascht",
        "🎉" | "🥳" => "party tada comemoração comemoracao parabéns parabens feiern partyhut",
        "🙏" => "pray please thanks obrigado agradecimento beten bitte",
        "🔥" => "fire feuer",
        "🚀" => "rocket rakete",
        "✅" => "check white check mark haken",
        _ => "",
    }
}

fn normalize_emoji_search(value: &str) -> String {
    value
        .nfkd()
        .filter(|character| {
            !matches!(
                *character as u32,
                0x0300..=0x036f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff
            )
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn emoji_label(glyph: &str) -> String {
    let base = glyph
        .chars()
        .filter(|character| {
            !matches!(*character as u32, 0x1f3fb..=0x1f3ff) && *character != '\u{fe0f}'
        })
        .collect::<String>();
    crate::ui::chat::reaction_emoji_catalog::categories()
        .iter()
        .flat_map(|category| category.items.iter())
        .find(|entry| entry.glyph == glyph || entry.glyph == base)
        .map(|entry| entry.label.clone())
        .or_else(|| {
            emojis::get(glyph)
                .or_else(|| emojis::get(&base))
                .and_then(|emoji| emoji.shortcode())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "Emoji".to_owned())
}

fn is_near_message_list_bottom(handle: &message_timeline::MessageTimeline) -> bool {
    let offset = handle.offset();
    let max_offset = handle.max_offset();
    max_offset.y + offset.y <= px(72.)
}

const MAX_MESSAGE_WINDOW_ROWS: usize = 500;

fn trim_messages_from_start(
    messages: &mut Vec<ChatMessage>,
    pinned_keys: &HashMap<String, HashSet<String>>,
    chat_id: &str,
) -> bool {
    let pinned = pinned_keys.get(chat_id);
    let mut removed = false;
    while messages.len() > MAX_MESSAGE_WINDOW_ROWS {
        let Some(index) = messages.iter().position(|message| {
            !pinned.is_some_and(|keys| keys.contains(&message_projection_key(message)))
        }) else {
            break;
        };
        messages.remove(index);
        removed = true;
    }
    removed
}

fn trim_messages_from_end(
    messages: &mut Vec<ChatMessage>,
    pinned_keys: &HashMap<String, HashSet<String>>,
    chat_id: &str,
) -> bool {
    let pinned = pinned_keys.get(chat_id);
    let mut removed = false;
    while messages.len() > MAX_MESSAGE_WINDOW_ROWS {
        let Some(index) = messages.iter().rposition(|message| {
            !pinned.is_some_and(|keys| keys.contains(&message_projection_key(message)))
        }) else {
            break;
        };
        messages.remove(index);
        removed = true;
    }
    removed
}

fn initials_for_name(value: &str) -> String {
    let words = value.split_whitespace().collect::<Vec<_>>();
    let initials = if words.len() > 1 {
        format!(
            "{}{}",
            words
                .first()
                .and_then(|word| word.chars().next())
                .unwrap_or('?'),
            words
                .last()
                .and_then(|word| word.chars().next())
                .unwrap_or('?')
        )
    } else {
        words
            .first()
            .map(|word| word.chars().take(2).collect::<String>())
            .unwrap_or_else(|| "?".into())
    };
    initials.to_uppercase()
}

fn normalize_chat_user_id(value: &str) -> String {
    let normalized = value.trim().to_ascii_lowercase();
    normalized
        .strip_prefix("8:orgid:")
        .unwrap_or(&normalized)
        .to_owned()
}

fn section_projection_initials(value: &str) -> String {
    let initials = value
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect::<String>();
    if initials.is_empty() {
        "?".into()
    } else {
        initials
    }
}

pub(crate) fn resolve_chat_asset_path(source: &str) -> String {
    source.to_owned()
}

/// Main chat page. It starts empty and is populated with account-scoped
/// projections from the Rust application layer through the setters below.
pub struct ChatView {
    theme: Theme,
    locale: Locale,
    action_handler: Option<ActionHandler>,
    authenticated: bool,
    conversation_catalog: Vec<Arc<ConversationViewModel>>,
    conversations: Vec<ProjectedConversationRow>,
    chatlist_warmup_enqueued: HashSet<String>,
    section_unread_index: SectionUnreadIndex,
    current_user_id: String,
    current_user_display_name: String,
    avatar_data: HashMap<String, ChatAvatarData>,
    message_avatar_profiles: HashMap<String, ChatAvatarMember>,
    sidebar_image_cache: Option<Entity<lru_image_cache::BoundedLruImageCache>>,
    message_image_cache: Option<Entity<lru_image_cache::BoundedLruImageCache>>,
    reaction_emoji_image_cache: Option<Entity<lru_image_cache::BoundedLruImageCache>>,
    /// Decoded message-author photos keyed by their projected source string.
    requested_avatar_rosters: HashSet<String>,
    requested_message_sender_profiles: HashSet<String>,
    profile_cards: HashMap<String, Entity<ChatProfileHoverCard>>,
    profile_hover_details: HashMap<String, (serde_json::Value, u64)>,
    profile_hover_requests: HashSet<String>,
    profile_mention_hover_user: Option<(String, String)>,
    profile_hover_generation: u64,
    profile_hover_avatar_chat_id: Option<String>,
    profile_hover_mention_anchor: Option<(String, Point<Pixels>)>,
    profile_hover_card_chat_id: Option<String>,
    profile_card_open_chat_id: Option<String>,
    profile_card_visible_chat_id: Option<String>,
    profile_card_closing_chat_id: Option<String>,
    profile_card_animation_generation: u64,
    profile_card_reveal_generation: u64,
    profile_card_details_revealed: bool,
    sections: Vec<ChatSectionViewModel>,
    messages: Vec<ChatMessage>,
    card_input_values: HashMap<String, String>,
    card_input_fields: HashMap<String, Entity<TeamTextField>>,
    card_action_busy: HashSet<String>,
    card_action_notes: HashMap<String, String>,
    card_local_state: HashMap<String, bool>,
    card_refresh_requested: HashSet<String>,
    card_choice_query_values: HashMap<String, String>,
    card_choice_results: HashMap<String, Vec<crate::domain::card_interaction::CardChoice>>,
    card_task_overlay: Option<CardTaskOverlay>,
    translated_messages: HashMap<String, MessageTranslationState>,
    translations_loading: HashSet<String>,
    assistant_panel_open: bool,
    assistant_prompt: String,
    assistant_prompt_input: Option<Entity<TeamTextField>>,
    assistant_answer: String,
    assistant_issue: Option<String>,
    assistant_busy: bool,
    message_media_json: String,
    message_media: Arc<serde_json::Value>,
    members: Vec<ChatMemberViewModel>,
    projection_chat_id: Option<String>,
    read_overrides: HashMap<String, String>,
    hidden_chat_ids: HashSet<String>,
    backend_hidden_chat_ids: Arc<HashSet<String>>,
    cleared_history_ids: HashSet<String>,
    reaction_overrides: HashMap<(String, String), Option<String>>,
    pending_reaction_mutations: HashMap<(String, String, String), PendingReactionMutation>,
    reaction_picker_message_index: Option<usize>,
    reaction_picker_query: String,
    reaction_picker_category: String,
    reaction_picker_search: Option<Entity<TeamTextField>>,
    reaction_picker_recent: Vec<String>,
    recent_sticker_ids: Vec<String>,
    reaction_picker_anchor: Option<Bounds<Pixels>>,
    reaction_picker_anchor_message_index: Option<usize>,
    reaction_picker_anchor_from_chip: Option<bool>,
    reaction_picker_from_chip: bool,
    reaction_picker_message_id: Option<String>,
    section_expanded_overrides: HashMap<String, bool>,
    hovered_section_id: Option<String>,
    section_transitions: HashMap<String, (bool, u64)>,
    section_transition_generation: u64,
    local_message_history: local_message_history::LocalMessageHistory,
    local_message_overrides: HashMap<String, HashMap<String, Option<ChatMessage>>>,
    requested_pinned_chats: HashSet<String>,
    pinned_message_keys: HashMap<String, HashSet<String>>,
    pinned_message_previews: HashMap<String, (String, String, String, String)>,
    pending_send_contexts: HashMap<String, (String, ChatMessage)>,
    message_snapshot_chat_id: Option<String>,
    initial_message_scroll_generation: u64,
    saved_messages: Vec<SavedMessage>,
    mention_items: Vec<MentionItem>,
    pending_mention_chat_title: Option<String>,
    shared_files: Vec<(String, String, String)>,
    selected_chat_id: Option<String>,
    selected_chat_title_override: Option<String>,
    selected_tab: String,
    chat_website_tabs: Vec<ChatWebsiteTab>,
    add_chat_site_open: bool,
    site_name: String,
    site_url: String,
    pending_remove_site: Option<String>,
    conversation_issue: String,
    site_name_input: Option<Entity<TeamTextField>>,
    site_url_input: Option<Entity<TeamTextField>>,
    new_chat_open: bool,
    new_chat_open_in_window: bool,
    new_chat_name: String,
    new_chat_input: Option<Entity<TeamTextField>>,
    new_chat_query: String,
    new_chat_search_input: Option<Entity<TeamTextField>>,
    new_chat_search_results: Vec<DirectoryPerson>,
    new_chat_selected_people: Vec<DirectoryPerson>,
    new_chat_search_revision: u64,
    new_chat_search_busy: bool,
    new_chat_busy: bool,
    new_chat_issue: Option<String>,
    new_chat_focus_pending: bool,
    channel_list: Vec<ChatListChannelViewModel>,
    selected_team_channel_chat_id: Option<String>,
    hidden_team_ids: HashSet<String>,
    show_muted_chats: bool,
    show_meeting_chats: bool,
    chat_section_row_limits: HashMap<String, usize>,
    rename_chat_open: bool,
    rename_chat_name: String,
    rename_chat_input: Option<Entity<TeamTextField>>,
    rename_chat_focus_pending: bool,
    filter: ChatFilter,
    unread_only: bool,
    filter_text: String,
    chatlist_filter_visible: bool,
    chatlist_filter_input: Option<Entity<TeamTextField>>,
    chatlist_filter_focus_pending: bool,
    chatlist_search_focus: Option<FocusHandle>,
    chatlist_search_focus_pending: bool,
    chatlist_header_menu: Option<ChatlistHeaderMenuState>,
    chatlist_more_focus: Option<FocusHandle>,
    chatlist_create_focus: Option<FocusHandle>,
    chatlist_menu_focus: Option<FocusHandle>,
    chatlist_menu_focus_pending: bool,
    chatlist_menu_item_focus_handles: HashMap<String, FocusHandle>,
    draft: String,
    composer_draft_cache: HashMap<String, StoredComposerDraft>,
    composer_draft_save_generation: u64,
    composer_draft_selection_generation: u64,
    composer_draft_revision: u64,
    composer_drafts_loaded: bool,
    outgoing_mentions: Vec<ChatMention>,
    quoted_reply: Option<ChatMessageQuote>,
    mention_query: Option<MentionQuery>,
    mention_candidates: Vec<ChatMemberViewModel>,
    active_mention_index: usize,
    pending_mention_choice: Option<(MentionQuery, ChatMemberViewModel)>,
    pending_composer_selection: Option<Range<usize>>,
    pending_message_anchor: Option<(String, f32)>,
    pending_quote: Option<(String, String, String)>,
    pending_center_message: Option<String>,
    showing_message_context: bool,
    attachments: Vec<ChatAttachment>,
    composer_attachment_upload: Option<ComposerAttachmentUpload>,
    file_drop_hovered: bool,
    file_drop_count: usize,
    file_drop_animation_generation: u64,
    important_draft: bool,
    attachment_menu_open: bool,
    schedule_send_busy: bool,
    composer_emoji_open: bool,
    composer_picker_tab: ComposerPickerTab,
    composer_picker_query: String,
    composer_media_search: Option<Entity<TeamTextField>>,
    composer_gif_results: ComposerMediaSearchState<crate::domain::rich_media::AnimatedGif>,
    composer_sticker_results: ComposerMediaSearchState<crate::domain::rich_media::Sticker>,
    composer_organization_emojis: ComposerMediaSearchState<OrganizationCustomEmojiTileModel>,
    composer_gif_search_revision: u64,
    composer_sticker_search_revision: u64,
    composer_organization_emoji_revision: u64,
    composer_emoji_category: String,
    composer_picker_anchor: Option<Bounds<Pixels>>,
    composer_hovered_gif: Option<String>,
    composer_sticker_category: Option<String>,
    composer_sticker_visible_count: usize,
    formatting_open: bool,
    call_menu_open: bool,
    call_menu_anchor: Option<Bounds<Pixels>>,
    calls_open: bool,
    calls_panel_visible: bool,
    calls_panel_closing: bool,
    calls_panel_open_on_mouse_down: bool,
    calls_panel_generation: u64,
    calls_active_tab: String,
    calls_active_filter: String,
    calls_history_json: String,
    calls_history_busy: bool,
    calls_history_issue: String,
    calls_agenda_json: String,
    calls_meeting_input: String,
    calls_meeting_passcode: String,
    calls_meeting_input_field: Option<Entity<TeamTextField>>,
    calls_meeting_passcode_field: Option<Entity<TeamTextField>>,
    section_manager_open: bool,
    section_manager_target_id: Option<String>,
    section_manager_new_name: String,
    section_manager_rename_id: Option<String>,
    section_manager_rename_name: String,
    section_manager_delete_id: Option<String>,
    section_manager_saving: bool,
    section_manager_issue: Option<String>,
    section_drag: Option<(String, f32, f32)>,
    section_drag_moved: bool,
    section_drag_suppress_click_for: Option<String>,
    section_drop_target: Option<String>,
    section_header_positions: HashMap<String, f32>,
    section_header_move_offsets: HashMap<String, (f32, u64)>,
    section_header_move_generation: u64,
    context_menu_open: bool,
    context_menu_from_header: bool,
    context_menu_chat_id: Option<String>,
    context_menu_position: gpui::Point<Pixels>,
    context_menu_anchor: Anchor,
    context_menu_focus_pending: bool,
    context_menu_item_focus_handles: HashMap<String, FocusHandle>,
    context_menu_trigger_focus: Option<(String, FocusHandle)>,
    context_menu_move_submenu_open: bool,
    context_menu_move_submenu_transition: Option<(bool, u64)>,
    context_menu_move_submenu_generation: u64,
    context_menu_move_anchor: Option<Bounds<Pixels>>,
    context_menu_move_focus_pending: bool,
    context_menu_move_focus_handles: HashMap<String, FocusHandle>,
    chat_row_press_generation: u64,
    chat_row_pressed_chat_id: Option<String>,
    chat_row_long_press_suppress_click: Option<String>,
    chat_row_drag: Option<(String, f32, f32)>,
    chat_row_drag_moved: bool,
    chat_row_drag_suppress_click_for: Option<String>,
    chat_drop_target: Option<String>,
    chat_list_width: f32,
    chat_list_resize_start: Option<(f32, f32)>,
    chat_list_scroll_handle: ScrollHandle,
    chat_list_end_check_generation: u64,
    chat_list_scrollbar: sidebar_scrollbar::SidebarScrollbar,
    chat_row_positions: HashMap<String, f32>,
    chat_row_move_offsets: HashMap<String, (f32, u64)>,
    chat_row_move_generation: u64,
    loading_more_chats: bool,
    chat_list_count_at_last_load_request: usize,
    startup_list_first_render_logged: bool,
    message_actions_open: bool,
    message_action_key: Option<String>,
    pinned_messages_open: bool,
    saved_messages_open: bool,
    mentions_open: bool,
    forward_message: Option<ChatMessage>,
    forward_target_chat_id: Option<String>,
    edit_message_key: Option<String>,
    edit_message_draft: String,
    delete_message_key: Option<String>,
    edit_message_focus: Option<FocusHandle>,
    remove_history_confirm_open: bool,
    remove_history_chat_id: Option<String>,
    leave_chat_confirm_open: bool,
    leave_chat_confirm_id: Option<String>,
    undo_hidden_chat_id: Option<String>,
    unread_until_switch_chat_id: Option<String>,
    /// Read horizon captured before opening clears unread state. Scoped to this view.
    read_boundary_chat_id: Option<String>,
    message_hovered_index: Option<usize>,
    message_hover_dismiss_task: Option<gpui::Task<()>>,
    message_reaction_hover_regions: [Option<usize>; 2],
    reaction_hovered_emoji: Option<String>,
    conversation_search_open: bool,
    conversation_search_generation: u64,
    conversation_search_revision: u64,
    conversation_search_offset: usize,
    conversation_search_page: Option<ConversationMessageSearchPage>,
    conversation_search_busy: bool,
    conversation_search_failed: bool,
    conversation_search_text: String,
    conversation_search_sender: String,
    conversation_search_attachments: bool,
    conversation_search_mentions: bool,
    conversation_search_after: String,
    conversation_search_before: String,
    search_date_open: bool,
    search_date_after_input: Option<Entity<TeamTextField>>,
    search_date_before_input: Option<Entity<TeamTextField>>,
    conversation_search_focus: Option<FocusHandle>,
    conversation_sender_focus: Option<FocusHandle>,
    move_section_open: bool,
    move_section_target_id: Option<String>,
    move_section_new_section_open: bool,
    move_section_new_name: String,
    members_open: bool,
    member_add_query: String,
    member_add_input: Option<Entity<TeamTextField>>,
    composer_input: Option<Entity<TeamTextArea>>,
    composer_format_markdown: bool,
    composer_snippets: Vec<ComposerCodeSnippet>,
    snippet_editor_open: bool,
    snippet_language: String,
    snippet_language_menu_open: bool,
    snippet_code_input: Option<Entity<TeamTextArea>>,
    snippet_code_draft: String,
    snippet_editing_index: Option<usize>,
    message_scroll_handle: message_timeline::MessageTimeline,
    has_more_older_messages: bool,
    has_more_newer_messages: bool,
    loading_older_messages: bool,
    history_prefetch: history_prefetch::HistoryPrefetch,
    loading_newer_messages: bool,
    // After an upward gesture, keep paging while the viewport is still within
    // the prefetch zone. This lets empty cursor-bridge pages advance without
    // asking the user for another scroll event.
    continue_older_history_while_near_top: bool,
    loading: bool,
    issue: Option<String>,
    notice: Option<String>,
    has_more: bool,
    show_previews: bool,
    emoji_skin_tone: crate::domain::appearance_settings::EmojiSkinTone,
    live_meetings: HashMap<String, crate::application::live_meeting_monitor::LiveMeetingInfo>,
    typing_by_conversation: Arc<crate::application::typing_manager::TypingStateSnapshot>,
}
impl ChatView {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            action_handler: None,
            authenticated: false,
            conversation_catalog: Vec::new(),
            conversations: Vec::new(),
            chatlist_warmup_enqueued: HashSet::new(),
            section_unread_index: SectionUnreadIndex::default(),
            current_user_id: String::new(),
            current_user_display_name: String::new(),
            avatar_data: HashMap::new(),
            message_avatar_profiles: HashMap::new(),
            sidebar_image_cache: None,
            message_image_cache: None,
            reaction_emoji_image_cache: None,
            requested_avatar_rosters: HashSet::new(),
            requested_message_sender_profiles: HashSet::new(),
            profile_cards: HashMap::new(),
            profile_hover_details: HashMap::new(),
            profile_hover_requests: HashSet::new(),
            profile_mention_hover_user: None,
            profile_hover_generation: 0,
            profile_hover_avatar_chat_id: None,
            profile_hover_mention_anchor: None,
            profile_hover_card_chat_id: None,
            profile_card_open_chat_id: None,
            profile_card_visible_chat_id: None,
            profile_card_closing_chat_id: None,
            profile_card_animation_generation: 0,
            profile_card_reveal_generation: 0,
            profile_card_details_revealed: false,
            sections: Vec::new(),
            messages: Vec::new(),
            card_input_values: HashMap::new(),
            card_input_fields: HashMap::new(),
            card_action_busy: HashSet::new(),
            card_action_notes: HashMap::new(),
            card_local_state: HashMap::new(),
            card_refresh_requested: HashSet::new(),
            card_choice_query_values: HashMap::new(),
            card_choice_results: HashMap::new(),
            card_task_overlay: None,
            translated_messages: HashMap::new(),
            translations_loading: HashSet::new(),
            assistant_panel_open: false,
            assistant_prompt: String::new(),
            assistant_prompt_input: None,
            assistant_answer: String::new(),
            assistant_issue: None,
            assistant_busy: false,
            message_media_json: "{}".into(),
            message_media: Arc::new(serde_json::Value::Null),
            members: Vec::new(),
            projection_chat_id: None,
            read_overrides: HashMap::new(),
            hidden_chat_ids: HashSet::new(),
            backend_hidden_chat_ids: Arc::default(),
            cleared_history_ids: HashSet::new(),
            reaction_overrides: HashMap::new(),
            pending_reaction_mutations: HashMap::new(),
            reaction_picker_message_index: None,
            reaction_picker_query: String::new(),
            reaction_picker_category: String::from("recent"),
            reaction_picker_search: None,
            reaction_picker_recent: Vec::new(),
            recent_sticker_ids: Vec::new(),
            reaction_picker_anchor: None,
            reaction_picker_anchor_message_index: None,
            reaction_picker_anchor_from_chip: None,
            reaction_picker_from_chip: false,
            reaction_picker_message_id: None,
            section_expanded_overrides: HashMap::new(),
            hovered_section_id: None,
            section_transitions: HashMap::new(),
            section_transition_generation: 0,
            local_message_history: local_message_history::LocalMessageHistory::default(),
            local_message_overrides: HashMap::new(),
            requested_pinned_chats: HashSet::new(),
            pinned_message_keys: HashMap::new(),
            pinned_message_previews: HashMap::new(),
            pending_send_contexts: HashMap::new(),
            message_snapshot_chat_id: None,
            initial_message_scroll_generation: 0,
            saved_messages: Vec::new(),
            mention_items: Vec::new(),
            pending_mention_chat_title: None,
            shared_files: Vec::new(),
            selected_chat_id: None,
            selected_chat_title_override: None,
            selected_tab: "chat".into(),
            chat_website_tabs: Vec::new(),
            add_chat_site_open: false,
            site_name: String::new(),
            site_url: String::new(),
            pending_remove_site: None,
            conversation_issue: String::new(),
            site_name_input: None,
            site_url_input: None,
            new_chat_open: false,
            new_chat_open_in_window: false,
            new_chat_name: String::new(),
            new_chat_input: None,
            new_chat_query: String::new(),
            new_chat_search_input: None,
            new_chat_search_results: Vec::new(),
            new_chat_selected_people: Vec::new(),
            new_chat_search_revision: 0,
            new_chat_search_busy: false,
            new_chat_busy: false,
            new_chat_issue: None,
            new_chat_focus_pending: false,
            channel_list: Vec::new(),
            selected_team_channel_chat_id: None,
            hidden_team_ids: HashSet::new(),
            show_muted_chats: true,
            show_meeting_chats: true,
            chat_section_row_limits: HashMap::new(),
            rename_chat_open: false,
            rename_chat_name: String::new(),
            rename_chat_input: None,
            rename_chat_focus_pending: false,
            filter: ChatFilter::Chats,
            unread_only: false,
            filter_text: String::new(),
            chatlist_filter_visible: false,
            chatlist_filter_input: None,
            chatlist_filter_focus_pending: false,
            chatlist_search_focus: None,
            chatlist_search_focus_pending: false,
            chatlist_header_menu: None,
            chatlist_more_focus: None,
            chatlist_create_focus: None,
            chatlist_menu_focus: None,
            chatlist_menu_focus_pending: false,
            chatlist_menu_item_focus_handles: HashMap::new(),
            draft: String::new(),
            composer_draft_cache: HashMap::new(),
            composer_draft_save_generation: 0,
            composer_draft_selection_generation: 0,
            composer_draft_revision: 0,
            composer_drafts_loaded: false,
            outgoing_mentions: Vec::new(),
            quoted_reply: None,
            mention_query: None,
            mention_candidates: Vec::new(),
            active_mention_index: 0,
            pending_mention_choice: None,
            pending_composer_selection: None,
            pending_message_anchor: None,
            pending_quote: None,
            pending_center_message: None,
            showing_message_context: false,
            attachments: Vec::new(),
            composer_attachment_upload: None,
            file_drop_hovered: false,
            file_drop_count: 0,
            file_drop_animation_generation: 0,
            important_draft: false,
            attachment_menu_open: false,
            schedule_send_busy: false,
            composer_emoji_open: false,
            composer_picker_tab: ComposerPickerTab::All,
            composer_picker_query: String::new(),
            composer_media_search: None,
            composer_gif_results: ComposerMediaSearchState::Idle,
            composer_sticker_results: ComposerMediaSearchState::Idle,
            composer_organization_emojis: ComposerMediaSearchState::Idle,
            composer_gif_search_revision: 0,
            composer_sticker_search_revision: 0,
            composer_organization_emoji_revision: 0,
            composer_emoji_category: "smileys".into(),
            composer_picker_anchor: None,
            composer_hovered_gif: None,
            composer_sticker_category: None,
            composer_sticker_visible_count: 24,
            formatting_open: false,
            call_menu_open: false,
            call_menu_anchor: None,
            calls_open: false,
            calls_panel_visible: false,
            calls_panel_closing: false,
            calls_panel_open_on_mouse_down: false,
            calls_panel_generation: 0,
            calls_active_tab: "calls".into(),
            calls_active_filter: "all".into(),
            calls_history_json: "[]".into(),
            calls_history_busy: false,
            calls_history_issue: String::new(),
            calls_agenda_json: "[]".into(),
            calls_meeting_input: String::new(),
            calls_meeting_passcode: String::new(),
            calls_meeting_input_field: None,
            calls_meeting_passcode_field: None,
            section_manager_open: false,
            section_manager_target_id: None,
            section_manager_new_name: String::new(),
            section_manager_rename_id: None,
            section_manager_rename_name: String::new(),
            section_manager_delete_id: None,
            section_manager_saving: false,
            section_manager_issue: None,
            section_drag: None,
            section_drag_moved: false,
            section_drag_suppress_click_for: None,
            section_drop_target: None,
            section_header_positions: HashMap::new(),
            section_header_move_offsets: HashMap::new(),
            section_header_move_generation: 0,
            context_menu_open: false,
            context_menu_from_header: false,
            context_menu_chat_id: None,
            context_menu_position: point(px(8.), px(56.)),
            context_menu_anchor: Anchor::TopLeft,
            context_menu_focus_pending: false,
            context_menu_item_focus_handles: HashMap::new(),
            context_menu_trigger_focus: None,
            context_menu_move_submenu_open: false,
            context_menu_move_submenu_transition: None,
            context_menu_move_submenu_generation: 0,
            context_menu_move_anchor: None,
            context_menu_move_focus_pending: false,
            context_menu_move_focus_handles: HashMap::new(),
            chat_row_press_generation: 0,
            chat_row_pressed_chat_id: None,
            chat_row_long_press_suppress_click: None,
            chat_row_drag: None,
            chat_row_drag_moved: false,
            chat_row_drag_suppress_click_for: None,
            chat_drop_target: None,
            chat_list_width: 353.,
            chat_list_resize_start: None,
            chat_list_scroll_handle: ScrollHandle::new(),
            chat_list_end_check_generation: 0,
            chat_list_scrollbar: sidebar_scrollbar::SidebarScrollbar::default(),
            chat_row_positions: HashMap::new(),
            chat_row_move_offsets: HashMap::new(),
            chat_row_move_generation: 0,
            loading_more_chats: false,
            chat_list_count_at_last_load_request: 0,
            startup_list_first_render_logged: false,
            message_actions_open: false,
            message_action_key: None,
            pinned_messages_open: false,
            saved_messages_open: false,
            mentions_open: false,
            forward_message: None,
            forward_target_chat_id: None,
            edit_message_key: None,
            edit_message_draft: String::new(),
            delete_message_key: None,
            edit_message_focus: None,
            remove_history_confirm_open: false,
            remove_history_chat_id: None,
            leave_chat_confirm_open: false,
            leave_chat_confirm_id: None,
            undo_hidden_chat_id: None,
            unread_until_switch_chat_id: None,
            read_boundary_chat_id: None,
            message_hovered_index: None,
            message_hover_dismiss_task: None,
            message_reaction_hover_regions: [None; 2],
            reaction_hovered_emoji: None,
            conversation_search_open: false,
            conversation_search_generation: 0,
            conversation_search_revision: 0,
            conversation_search_offset: 0,
            conversation_search_page: None,
            conversation_search_busy: false,
            conversation_search_failed: false,
            conversation_search_text: String::new(),
            conversation_search_sender: String::new(),
            conversation_search_attachments: false,
            conversation_search_mentions: false,
            conversation_search_after: String::new(),
            conversation_search_before: String::new(),
            search_date_open: false,
            search_date_after_input: None,
            search_date_before_input: None,
            conversation_search_focus: None,
            conversation_sender_focus: None,
            move_section_open: false,
            move_section_target_id: None,
            move_section_new_section_open: false,
            move_section_new_name: String::new(),
            members_open: false,
            member_add_query: String::new(),
            member_add_input: None,
            composer_input: None,
            composer_format_markdown: true,
            composer_snippets: Vec::new(),
            snippet_editor_open: false,
            snippet_language: "json".to_owned(),
            snippet_language_menu_open: false,
            snippet_code_input: None,
            snippet_code_draft: String::new(),
            snippet_editing_index: None,
            message_scroll_handle: message_timeline::MessageTimeline::new(),
            has_more_older_messages: false,
            has_more_newer_messages: false,
            loading_older_messages: false,
            history_prefetch: Default::default(),
            loading_newer_messages: false,
            continue_older_history_while_near_top: false,
            loading: false,
            issue: None,
            notice: None,
            has_more: false,
            show_previews: true,
            emoji_skin_tone: crate::domain::appearance_settings::EmojiSkinTone::Default,
            live_meetings: HashMap::new(),
            typing_by_conversation: Arc::new(HashMap::new()),
        }
    }
    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        on_action: impl Fn(ChatAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale);
        view.action_handler = Some(Rc::new(on_action));
        view
    }
    pub fn set_action_handler(&mut self, on_action: impl Fn(ChatAction) + 'static) {
        self.action_handler = Some(Rc::new(on_action));
    }
    pub fn set_live_meetings(
        &mut self,
        meetings: Vec<crate::application::live_meeting_monitor::LiveMeetingInfo>,
        cx: &mut Context<Self>,
    ) {
        let next: HashMap<String, crate::application::live_meeting_monitor::LiveMeetingInfo> =
            meetings
                .into_iter()
                .map(|m| (m.thread_id.clone(), m))
                .collect();
        if self.live_meetings != next {
            self.live_meetings = next;
            cx.notify();
        }
    }
    pub fn set_typing_state(
        &mut self,
        next: Arc<crate::application::typing_manager::TypingStateSnapshot>,
        cx: &mut Context<Self>,
    ) -> bool {
        if Arc::ptr_eq(&self.typing_by_conversation, &next) || *self.typing_by_conversation == *next
        {
            return false;
        }
        self.typing_by_conversation = next;
        cx.notify();
        true
    }

    /// Resolves and formats the current typing indicator label for a conversation
    /// from the centralized ephemeral state, using only local in-memory caches
    /// (zero network or database queries).
    pub(crate) fn typing_preview_for(
        &self,
        chat_id: &str,
        is_group: bool,
        fallback_direct_title: &str,
    ) -> String {
        self.format_typing_preview(chat_id, is_group, fallback_direct_title, false)
    }

    fn typing_preview_for_chat_list(
        &self,
        chat_id: &str,
        is_group: bool,
        fallback_direct_title: &str,
    ) -> String {
        self.format_typing_preview(chat_id, is_group, fallback_direct_title, true)
    }

    fn format_typing_preview(
        &self,
        chat_id: &str,
        is_group: bool,
        fallback_direct_title: &str,
        chat_list: bool,
    ) -> String {
        let Some(participants) = self.typing_by_conversation.get(chat_id) else {
            return String::new();
        };
        if participants.is_empty() {
            return String::new();
        }
        let resolved: Vec<String> = participants
            .iter()
            .map(|participant| {
                self.resolve_typing_participant_name(
                    chat_id,
                    is_group,
                    fallback_direct_title,
                    participant,
                )
            })
            .collect();
        let refs: Vec<&str> = resolved.iter().map(String::as_str).collect();
        if chat_list {
            chat_list_item::format_chat_list_typing_text(self.locale, is_group, &refs)
        } else {
            chat_list_item::format_typing_indicator_text(self.locale, is_group, &refs)
        }
    }

    /// Convenience lookup used by detached windows sharing the same centralized state.
    pub(crate) fn typing_preview_for_chat_id(&self, chat_id: &str) -> String {
        if let Some(chat) = self
            .conversation_catalog
            .iter()
            .find(|row| row.chat_id == chat_id)
        {
            self.typing_preview_for(chat_id, chat.group, &chat.title)
        } else {
            self.typing_preview_for(chat_id, true, "")
        }
    }

    fn resolve_typing_participant_name(
        &self,
        chat_id: &str,
        is_group: bool,
        fallback_direct_title: &str,
        participant: &crate::application::typing_manager::TypingParticipantSnapshot,
    ) -> String {
        let direct_name = participant.display_name.trim();
        if !direct_name.is_empty() {
            return direct_name.to_owned();
        }
        if !is_group {
            let direct_title = fallback_direct_title.trim();
            if !direct_title.is_empty() {
                return direct_title.to_owned();
            }
        }
        if let Some(avatar_data) = self.avatar_data.get(chat_id)
            && let Some(member) = avatar_data.members.iter().find(|member| {
                crate::application::typing_manager::normalize_participant_id(&member.user_id)
                    == participant.participant_id
            })
        {
            let name = member.display_name.trim();
            if !name.is_empty() {
                return name.to_owned();
            }
        }
        if self.selected_chat_id.as_deref() == Some(chat_id)
            && let Some(member) = self.members.iter().find(|member| {
                crate::application::typing_manager::normalize_participant_id(&member.user_id)
                    == participant.participant_id
            })
        {
            let name = member.display_name.trim();
            if !name.is_empty() {
                return name.to_owned();
            }
        }
        if let Some(row) = self.conversation_catalog.iter().find(|row| {
            !row.group
                && !row.profile_id.is_empty()
                && crate::application::typing_manager::normalize_participant_id(&row.profile_id)
                    == participant.participant_id
        }) {
            let name = row.title.trim();
            if !name.is_empty() {
                return name.to_owned();
            }
        }
        String::new()
    }

    pub(super) fn ensure_sidebar_image_cache(
        &mut self,
        cx: &mut gpui::App,
    ) -> Entity<lru_image_cache::BoundedLruImageCache> {
        self.sidebar_image_cache
            .get_or_insert_with(|| lru_image_cache::BoundedLruImageCache::new_sidebar(200, cx))
            .clone()
    }

    pub(super) fn ensure_message_image_cache(
        &mut self,
        cx: &mut gpui::App,
    ) -> Entity<lru_image_cache::BoundedLruImageCache> {
        self.message_image_cache
            .get_or_insert_with(|| lru_image_cache::BoundedLruImageCache::new(48, cx))
            .clone()
    }

    fn ensure_reaction_emoji_image_cache(
        &mut self,
        cx: &mut gpui::App,
    ) -> Entity<lru_image_cache::BoundedLruImageCache> {
        self.reaction_emoji_image_cache
            .get_or_insert_with(|| lru_image_cache::BoundedLruImageCache::new(48, cx))
            .clone()
    }

    pub fn set_authenticated(&mut self, authenticated: bool) {
        if self.authenticated != authenticated {
            self.chatlist_warmup_enqueued.clear();
            self.chat_section_row_limits.clear();
            self.local_message_history.clear();
            self.local_message_overrides.clear();
            self.pending_send_contexts.clear();
            self.reaction_overrides.clear();
            self.requested_pinned_chats.clear();
            self.pinned_message_keys.clear();
            self.pinned_message_previews.clear();
            self.hidden_chat_ids.clear();
            self.cleared_history_ids.clear();
            self.messages.clear();
            self.typing_by_conversation = Arc::new(HashMap::new());
            self.sidebar_image_cache = None;
            self.message_image_cache = None;
            self.message_snapshot_chat_id = None;
            self.loading_older_messages = false;
            self.loading_newer_messages = false;
            self.continue_older_history_while_near_top = false;
            self.read_boundary_chat_id = None;
            self.message_scroll_handle
                .set_read_marker(None, &self.messages);
            self.showing_message_context = false;
            self.conversation_search_open = false;
            self.clear_conversation_search_page();
            self.message_scroll_handle.sync(&self.messages);
            if !authenticated {
                self.composer_organization_emoji_revision =
                    self.composer_organization_emoji_revision.wrapping_add(1);
                self.composer_organization_emojis = ComposerMediaSearchState::Idle;
            }
        }
        self.authenticated = authenticated;
        if authenticated {
            self.enqueue_projected_chatlist_warmup();
        }
    }
    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale, cx: &mut Context<Self>) {
        self.theme = theme;
        self.locale = locale;
        if let Some(field) = self.calls_meeting_input_field.clone() {
            field.update(cx, |field, cx| {
                field.set_theme_locale(theme, locale, cx);
                field.set_colors(rgb(theme.surface), theme.line, cx);
            });
        }
        if let Some(field) = self.calls_meeting_passcode_field.clone() {
            field.update(cx, |field, cx| {
                field.set_theme_locale(theme, locale, cx);
                field.set_colors(rgb(theme.surface), theme.line, cx);
            });
        }
    }
    pub fn set_emoji_skin_tone(&mut self, tone: crate::domain::appearance_settings::EmojiSkinTone) {
        self.emoji_skin_tone = tone;
    }
    pub fn with_emoji_skin_tone(
        mut self,
        tone: crate::domain::appearance_settings::EmojiSkinTone,
    ) -> Self {
        self.emoji_skin_tone = tone;
        self
    }
    pub fn set_calls_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if open {
            self.open_calls_panel(cx);
        } else {
            self.close_calls_panel(cx);
        }
    }

    fn ensure_calls_meeting_inputs(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (Entity<TeamTextField>, Entity<TeamTextField>) {
        if self.calls_meeting_input_field.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let weak = cx.entity().downgrade();
            self.calls_meeting_input_field = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "calls.meetingInputPlaceholder",
                    "Link de reunião ou ID",
                    String::new(),
                    Some(4096),
                    34.,
                    rgb(theme.surface),
                    theme.line,
                    true,
                    move |value, app| {
                        if let Some(view) = weak.upgrade() {
                            let _ = view.update(app, |view, cx| {
                                view.calls_meeting_input = value;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("calls-meeting-link-or-id")
                .with_font_size(11.5)
                .with_corner_radius(6.)
            }));
        }
        if self.calls_meeting_passcode_field.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let weak = cx.entity().downgrade();
            self.calls_meeting_passcode_field = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "calls.meetingPasscodePlaceholder",
                    "Código de acesso (opcional)",
                    String::new(),
                    Some(128),
                    34.,
                    rgb(theme.surface),
                    theme.line,
                    true,
                    move |value, app| {
                        if let Some(view) = weak.upgrade() {
                            let _ = view.update(app, |view, cx| {
                                view.calls_meeting_passcode = value;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("calls-meeting-passcode")
                .with_font_size(11.5)
                .with_corner_radius(6.)
            }));
        }
        (
            self.calls_meeting_input_field
                .as_ref()
                .expect("meeting join input initialized")
                .clone(),
            self.calls_meeting_passcode_field
                .as_ref()
                .expect("meeting passcode input initialized")
                .clone(),
        )
    }

    pub fn set_call_history_state(
        &mut self,
        entries_json: String,
        busy: bool,
        issue: String,
        cx: &mut Context<Self>,
    ) {
        self.calls_history_json = entries_json;
        self.calls_history_busy = busy;
        self.calls_history_issue = issue;
        cx.notify();
    }

    pub fn set_calls_agenda_json(&mut self, events_json: String, cx: &mut Context<Self>) {
        self.calls_agenda_json = events_json;
        cx.notify();
    }
    pub fn toggle_calls(&mut self, cx: &mut Context<Self>) {
        if self.calls_open {
            self.close_calls_panel(cx);
        } else {
            self.open_calls_panel(cx);
        }
    }
    pub fn calls_open(&self) -> bool {
        self.calls_open
    }

    fn open_calls_panel(&mut self, cx: &mut Context<Self>) {
        self.calls_panel_generation = self.calls_panel_generation.wrapping_add(1);
        self.calls_open = true;
        self.calls_panel_visible = true;
        self.calls_panel_closing = false;
        self.emit(ChatAction::LoadCallHistory);
        cx.notify();
    }

    fn close_calls_panel(&mut self, cx: &mut Context<Self>) {
        self.calls_open = false;
        if !self.calls_panel_visible || self.calls_panel_closing {
            cx.notify();
            return;
        }
        self.calls_panel_closing = true;
        self.calls_panel_generation = self.calls_panel_generation.wrapping_add(1);
        let generation = self.calls_panel_generation;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.calls_panel_generation == generation && !this.calls_open {
                        this.calls_panel_visible = false;
                        this.calls_panel_closing = false;
                        cx.notify();
                    }
                });
            },
        )
        .detach();
        cx.notify();
    }
    /// Current preferred width of the chat list, in logical pixels.
    pub fn chat_list_width(&self) -> f32 {
        self.chat_list_width
    }
    /// Apply the persisted chat-list width from the shell.
    pub fn set_chat_list_width(&mut self, width: f32, cx: &mut Context<Self>) {
        self.chat_list_width = width.clamp(280., 500.);
        cx.notify();
    }
    /// Open the conversation-search drawer and focus its query control.
    /// The shell calls this for Ctrl/Meta+F from any main page.
    pub fn open_conversation_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.conversation_search_open {
            self.conversation_search_generation =
                self.conversation_search_generation.wrapping_add(1);
        }
        self.conversation_search_open = true;
        self.request_conversation_search_page(0);
        let focus = self
            .conversation_search_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        focus.focus(window, cx);
        cx.notify();
    }
    /// Close the shell-owned conversation-search drawer.
    pub fn close_conversation_search(&mut self, cx: &mut Context<Self>) {
        if self.conversation_search_open {
            self.conversation_search_open = false;
            self.clear_conversation_search_page();
            self.emit(ChatAction::CancelMessageSearch);
            cx.notify();
        }
    }

    fn clear_conversation_search_page(&mut self) {
        self.conversation_search_revision = self.conversation_search_revision.wrapping_add(1);
        self.conversation_search_offset = 0;
        self.conversation_search_page = None;
        self.conversation_search_busy = false;
        self.conversation_search_failed = false;
    }

    fn request_conversation_search_page(&mut self, offset: usize) {
        self.clear_conversation_search_page();
        let query = self.conversation_search_text.trim();
        let chat_id = self.selected_chat_id();
        if !self.conversation_search_open
            || chat_id.is_empty()
            || !(2..=256).contains(&query.chars().count())
        {
            self.emit(ChatAction::CancelMessageSearch);
            return;
        }
        if !self.authenticated || chat_id.starts_with("local:") {
            let query = query.to_lowercase();
            let sender = self.conversation_search_sender.trim().to_lowercase();
            let after = self.conversation_search_after.as_str();
            let before = self.conversation_search_before.as_str();
            let limit = crate::application::message_engine::CONVERSATION_SEARCH_PAGE_SIZE;
            let mut items: Vec<_> = self
                .active_message_window(chat_id)
                .iter()
                .rev()
                .filter(|message| {
                    let author = message.author.to_lowercase();
                    (message.body.to_lowercase().contains(&query) || author.contains(&query))
                        && (sender.is_empty() || author.contains(&sender))
                        && (!self.conversation_search_attachments || message.has_attachment)
                        && (!self.conversation_search_mentions
                            || message.content_json.to_lowercase().contains("mention"))
                        && (after.is_empty() || message.date.as_str() >= after)
                        && (before.is_empty() || message.date.as_str() <= before)
                })
                .skip(offset)
                .take(limit + 1)
                .map(|message| ConversationMessageSearchResult {
                    message_id: message.id.clone(),
                    chat_id: chat_id.to_owned(),
                    summary: message.body.chars().take(500).collect(),
                    sender_name: message.author.clone(),
                    created_at: message.created_at.clone(),
                    is_mine: message.mine,
                })
                .collect();
            let next_offset = (items.len() > limit).then_some(offset.saturating_add(limit));
            items.truncate(limit);
            self.conversation_search_offset = offset;
            self.conversation_search_page = Some(ConversationMessageSearchPage {
                items,
                next_offset,
                has_more_history: false,
            });
            return;
        }
        let action = ChatAction::SearchMessages {
            chat_id: chat_id.to_owned(),
            query: query.to_owned(),
            offset,
            filters: ConversationMessageSearchFilters {
                sender: Some(self.conversation_search_sender.clone()),
                after: Some(self.conversation_search_after.clone()),
                before: Some(self.conversation_search_before.clone()),
                attachments_only: self.conversation_search_attachments,
                mentions_only: self.conversation_search_mentions,
            },
            revision: self.conversation_search_revision,
        };
        self.conversation_search_offset = offset;
        self.conversation_search_busy = true;
        self.emit(action);
    }

    pub(crate) fn accepts_conversation_search(&self, chat_id: &str, revision: u64) -> bool {
        self.conversation_search_open
            && self.selected_chat_id() == chat_id
            && self.conversation_search_revision == revision
    }

    pub(crate) fn set_conversation_search_page(
        &mut self,
        chat_id: &str,
        revision: u64,
        page: Result<ConversationMessageSearchPage, ()>,
        cx: &mut Context<Self>,
    ) {
        if self.accepts_conversation_search(chat_id, revision) {
            self.conversation_search_busy = false;
            self.conversation_search_failed = page.is_err();
            self.conversation_search_page = page.ok();
            cx.notify();
        }
    }

    fn open_conversation_search_result(&mut self, message_id: String, cx: &mut Context<Self>) {
        let chat_id = self.selected_chat_id().to_owned();
        self.close_conversation_search(cx);
        self.selected_tab = "chat".into();
        if !self.authenticated || chat_id.starts_with("local:") {
            self.jump_to_visible_message(&message_id, cx);
        } else {
            self.emit(ChatAction::OpenMessageResult {
                chat_id,
                message_id,
            });
        }
    }
    /// Render the existing search panel in the app shell, even when ChatView is not the page.
    pub fn render_conversation_search_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.conversation_search_open {
            return None;
        }
        if self.conversation_search_focus.is_none() {
            self.conversation_search_focus = Some(cx.focus_handle());
        }
        if self.conversation_sender_focus.is_none() {
            self.conversation_sender_focus = Some(cx.focus_handle());
        }
        Some(self.render_conversation_search(cx).into_any_element())
    }
    pub(crate) fn set_catalog_projection(
        &mut self,
        conversations: Option<Vec<Arc<ConversationViewModel>>>,
        sections: Option<Vec<ChatSectionViewModel>>,
        hidden_chat_ids: Arc<HashSet<String>>,
    ) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.set_catalog_projection");
        self.backend_hidden_chat_ids = hidden_chat_ids;
        if !self.composer_drafts_loaded {
            self.composer_drafts_loaded = true;
            self.emit(ChatAction::LoadComposerDrafts);
        }
        if let Some(mut catalog) = conversations {
            let mut local_chats = self
                .conversation_catalog
                .iter()
                .filter(|conversation| conversation.chat_id.starts_with("local:"))
                .peekable();
            if local_chats.peek().is_some() {
                let mut known_local_ids = catalog
                    .iter()
                    .filter(|conversation| conversation.chat_id.starts_with("local:"))
                    .map(|conversation| conversation.chat_id.clone())
                    .collect::<HashSet<_>>();
                catalog.extend(
                    local_chats
                        .filter(|chat| known_local_ids.insert(chat.chat_id.clone()))
                        .cloned(),
                );
            }
            self.conversation_catalog = catalog;
        }
        if let Some(sections) = sections {
            self.apply_sections(sections);
        }
        self.reproject_conversations();
        if self.read_boundary_chat_id.is_none() {
            let chat_id = self.selected_chat_id().to_owned();
            self.capture_read_boundary(&chat_id);
        }
    }

    pub(crate) fn set_chat_muted_optimistically(
        &mut self,
        chat_id: &str,
        muted: bool,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for conversation in &mut self.conversation_catalog {
            if conversation.chat_id == chat_id && conversation.muted != muted {
                Arc::make_mut(conversation).muted = muted;
                changed = true;
            }
        }
        if changed {
            self.reproject_conversations();
            cx.notify();
        }
    }

    pub fn set_team_channel_rows(
        &mut self,
        channels: Vec<ChatListChannelViewModel>,
        cx: &mut Context<Self>,
    ) {
        self.channel_list = channels;
        self.reproject_conversations();
        cx.notify();
    }

    pub fn set_selected_team_channel_ids(
        &mut self,
        team_id: Option<&str>,
        channel_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let selected = team_id
            .zip(channel_id)
            .map(|(team_id, channel_id)| format!("team-channel:{team_id}:{channel_id}"));
        if self.selected_team_channel_chat_id == selected {
            return;
        }
        self.selected_team_channel_chat_id = selected;
        cx.notify();
    }

    pub fn set_hidden_team_ids(
        &mut self,
        hidden_team_ids: HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        if self.hidden_team_ids == hidden_team_ids {
            return;
        }
        self.hidden_team_ids = hidden_team_ids;
        self.reproject_conversations();
        cx.notify();
    }

    pub fn set_chat_list_section_visibility(
        &mut self,
        show_muted_chats: bool,
        show_meeting_chats: bool,
        cx: &mut Context<Self>,
    ) {
        if self.show_muted_chats == show_muted_chats
            && self.show_meeting_chats == show_meeting_chats
        {
            return;
        }
        self.show_muted_chats = show_muted_chats;
        self.show_meeting_chats = show_meeting_chats;
        self.chat_section_row_limits.remove("system:muted-chats");
        self.chat_section_row_limits.remove("system:meeting-chats");
        self.reproject_conversations();
        cx.notify();
    }

    fn toggle_team_visibility(&mut self, team_id: String, cx: &mut Context<Self>) {
        let hidden = if self.hidden_team_ids.remove(&team_id) {
            false
        } else {
            self.hidden_team_ids.insert(team_id.clone());
            true
        };
        self.reproject_conversations();
        self.emit(ChatAction::SetTeamHidden { team_id, hidden });
        cx.notify();
    }
    /// Append the backend's next chat catalog page without replacing rows
    /// already projected into the list.
    pub fn append_conversations(
        &mut self,
        conversations: Vec<Arc<ConversationViewModel>>,
        cx: &mut Context<Self>,
    ) {
        let mut existing = self
            .conversation_catalog
            .iter()
            .map(|conversation| conversation.chat_id.clone())
            .collect::<HashSet<_>>();
        for conversation in conversations {
            if existing.insert(conversation.chat_id.clone()) {
                self.conversation_catalog.push(conversation);
            }
        }
        self.reproject_conversations();
        cx.notify();
    }
    fn update_new_chat_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.new_chat_query = query.trim().to_owned();
        self.new_chat_search_revision = self.new_chat_search_revision.wrapping_add(1);
        self.new_chat_issue = None;
        if self.new_chat_query.chars().count() < 2 {
            self.new_chat_search_busy = false;
            self.new_chat_search_results.clear();
        } else {
            self.new_chat_search_busy = true;
            self.emit(ChatAction::SearchNewChatPeople {
                query: self.new_chat_query.clone(),
                revision: self.new_chat_search_revision,
            });
        }
        cx.notify();
    }

    pub fn open_new_chat(&mut self, cx: &mut Context<Self>) {
        self.open_new_chat_with_window(false, cx);
    }

    pub fn open_new_chat_in_window(&mut self, cx: &mut Context<Self>) {
        self.open_new_chat_with_window(true, cx);
    }

    fn open_new_chat_with_window(&mut self, open_in_window: bool, cx: &mut Context<Self>) {
        self.new_chat_open = true;
        self.new_chat_open_in_window = open_in_window;
        self.new_chat_query.clear();
        self.new_chat_name.clear();
        self.new_chat_search_results.clear();
        self.new_chat_selected_people.clear();
        self.new_chat_issue = None;
        self.new_chat_search_busy = false;
        self.new_chat_search_revision = self.new_chat_search_revision.wrapping_add(1);
        self.new_chat_focus_pending = true;
        cx.notify();
    }

    pub fn set_new_chat_people_result(
        &mut self,
        query: &str,
        revision: u64,
        result: Result<Vec<DirectoryPerson>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.new_chat_query != query.trim()
            || self.new_chat_search_revision != revision
            || !self.new_chat_open
        {
            return;
        }
        self.new_chat_search_busy = false;
        match result {
            Ok(people) => {
                self.new_chat_search_results = people
                    .into_iter()
                    .filter(|person| {
                        !self
                            .new_chat_selected_people
                            .iter()
                            .any(|selected| selected.id.eq_ignore_ascii_case(&person.id))
                    })
                    .collect();
                self.new_chat_issue = None;
            }
            Err(issue) => {
                self.new_chat_search_results.clear();
                self.new_chat_issue = Some(issue);
            }
        }
        cx.notify();
    }

    fn toggle_new_chat_person(&mut self, person: DirectoryPerson, cx: &mut Context<Self>) {
        if self.new_chat_open_in_window
            && !self
                .new_chat_selected_people
                .iter()
                .any(|selected| selected.id.eq_ignore_ascii_case(&person.id))
        {
            self.new_chat_selected_people.clear();
        }
        if let Some(index) = self
            .new_chat_selected_people
            .iter()
            .position(|selected| selected.id.eq_ignore_ascii_case(&person.id))
        {
            self.new_chat_selected_people.remove(index);
        } else {
            self.new_chat_selected_people.push(person);
        }
        self.new_chat_search_results.clear();
        self.new_chat_query.clear();
        self.new_chat_search_revision = self.new_chat_search_revision.wrapping_add(1);
        if let Some(input) = self.new_chat_search_input.clone() {
            input.update(cx, |field, field_cx| {
                field.set_text(String::new(), field_cx)
            });
        }
        self.new_chat_issue = None;
        cx.notify();
    }

    fn submit_new_chat(&mut self, cx: &mut Context<Self>) {
        if self.new_chat_busy || self.new_chat_selected_people.is_empty() {
            return;
        }
        let topic = if self.new_chat_selected_people.len() > 1 {
            let topic = self.new_chat_name.trim().to_owned();
            if topic.is_empty() {
                self.new_chat_issue = Some(
                    tr(
                        self.locale,
                        "chat-list.groupNameRequired",
                        "Dê um nome ao chat em grupo.",
                    )
                    .to_string(),
                );
                cx.notify();
                return;
            }
            Some(topic)
        } else {
            None
        };
        let direct = self.new_chat_selected_people.len() == 1;
        let recipients = self
            .new_chat_selected_people
            .iter()
            .filter_map(|person| {
                if direct {
                    Some(person.id.clone())
                } else {
                    person
                        .mail
                        .as_deref()
                        .or(person.user_principal_name.as_deref())
                        .filter(|value| !value.trim().is_empty())
                        .map(str::to_owned)
                }
            })
            .collect::<Vec<_>>();
        if recipients.len() != self.new_chat_selected_people.len() {
            self.new_chat_issue = Some(
                tr(
                    self.locale,
                    "chat-list.groupRecipientAddressMissing",
                    "Não foi possível obter o endereço de todos os participantes.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        self.new_chat_busy = true;
        self.new_chat_issue = None;
        self.new_chat_open = false;
        let open_in_window = self.new_chat_open_in_window;
        self.emit(ChatAction::StartChatConversation {
            recipients,
            topic,
            open_in_window,
        });
        self.new_chat_open_in_window = false;
        self.new_chat_name.clear();
        self.new_chat_query.clear();
        self.new_chat_selected_people.clear();
        self.new_chat_search_results.clear();
        self.new_chat_busy = false;
        cx.notify();
    }
    fn apply_local_chat_rename(&mut self, cx: &mut Context<Self>) {
        let title = self.rename_chat_name.trim().to_owned();
        self.rename_chat_open = false;
        self.rename_chat_name.clear();
        if title.is_empty() {
            cx.notify();
            return;
        }
        let Some(chat_id) = self.selected_chat_id.clone() else {
            cx.notify();
            return;
        };
        let Some(chat) = self
            .conversation_catalog
            .iter_mut()
            .find(|chat| chat.chat_id == chat_id && chat.group)
        else {
            cx.notify();
            return;
        };
        let chat = Arc::make_mut(chat);
        chat.title = title;
        chat.initials = section_projection_initials(&chat.title);
        self.reproject_conversations();
        self.notice = Some(
            tr(
                self.locale,
                "chat-list.renameLocalNotice",
                "Nome do grupo atualizado localmente.",
            )
            .to_string(),
        );
        cx.notify();
    }
    pub fn replace_chat_avatar_data(
        &mut self,
        data: HashMap<String, ChatAvatarData>,
        account_changed: bool,
        cx: &mut Context<Self>,
    ) {
        if account_changed {
            self.requested_avatar_rosters.clear();
            self.requested_message_sender_profiles.clear();
            self.message_avatar_profiles.clear();
            self.profile_cards.clear();
            self.profile_hover_details.clear();
            self.profile_hover_requests.clear();
            self.profile_mention_hover_user = None;
            self.profile_hover_generation = self.profile_hover_generation.wrapping_add(1);
            self.profile_hover_avatar_chat_id = None;
            self.profile_hover_mention_anchor = None;
            self.profile_hover_card_chat_id = None;
            self.profile_card_open_chat_id = None;
            self.profile_card_visible_chat_id = None;
            self.profile_card_closing_chat_id = None;
        } else {
            for (chat_id, card) in &self.profile_cards {
                let photo = data
                    .get(chat_id)
                    .and_then(|avatar| avatar.profile_photo.clone());
                card.update(cx, |card, cx| card.set_photo(photo, cx));
            }
        }
        self.avatar_data = data;
        cx.notify();
    }

    pub(crate) fn replace_message_avatar_profiles(
        &mut self,
        profiles: HashMap<String, ChatAvatarMember>,
    ) {
        self.message_avatar_profiles = profiles;
    }

    pub(crate) fn patch_avatar_presence<'a>(
        &mut self,
        account_id: &str,
        lookup_presence: impl Fn(&str) -> &'a str,
        lookup_last_seen: impl Fn(&str) -> Option<u64>,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut changed = patch_avatar_presence_map(
            &mut self.avatar_data,
            &self.conversation_catalog,
            &self.sections,
            account_id,
            lookup_presence,
        );
        for chat in &self.conversation_catalog {
            if chat.group || chat.profile_id.is_empty() || chat.chat_id == "48:notes" {
                continue;
            }
            let last_seen_at = lookup_last_seen(&chat.profile_id);
            if let Some(data) = self.avatar_data.get_mut(&chat.chat_id) {
                if data.last_seen_at != last_seen_at {
                    data.last_seen_at = last_seen_at;
                    changed += 1;
                }
            } else if let Some(last_seen_at) = last_seen_at {
                self.avatar_data.insert(
                    chat.chat_id.clone(),
                    ChatAvatarData {
                        last_seen_at: Some(last_seen_at),
                        ..ChatAvatarData::default()
                    },
                );
                changed += 1;
            }
        }
        if changed > 0 {
            cx.notify();
        }
        changed
    }

    pub(crate) fn set_profile_hover_details(
        &mut self,
        details: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let user_id = details
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let user_id = profile_user_key(user_id);
        if user_id.is_empty() {
            return;
        }
        self.profile_hover_requests.remove(&user_id);
        if details.get("issue").is_some() {
            // A failed profile or schedule request must not occupy the
            // successful-details cache; reopening the card can retry it.
            cx.notify();
            return;
        }
        let now = unix_now_ms();
        if self.profile_hover_details.len() >= 64
            && !self.profile_hover_details.contains_key(&user_id)
            && let Some(oldest) = self
                .profile_hover_details
                .iter()
                .min_by_key(|(_, (_, loaded_at))| *loaded_at)
                .map(|(key, _)| key.clone())
        {
            self.profile_hover_details.remove(&oldest);
        }
        self.profile_hover_details
            .insert(user_id.clone(), (details, now));
        if let Some(chat) = self
            .conversation_catalog
            .iter()
            .find(|chat| profile_user_key(&chat.profile_id) == user_id)
            .map(|chat| chat.as_ref().clone())
            && let Some(card) = self.profile_cards.get(&chat.chat_id).cloned()
        {
            let profile = self.profile_hover_for_chat(&chat, &chat.title);
            card.update(cx, |card, cx| card.set_profile(profile, cx));
        }
        if let Some((mention_user_id, fallback_name)) = self.profile_mention_hover_user.clone()
            && mention_user_id == user_id
            && let Some(card) = self
                .profile_cards
                .get(MESSAGE_MENTION_PROFILE_CARD_ID)
                .cloned()
        {
            let profile = self.profile_hover_for_mention_user(&mention_user_id, &fallback_name);
            card.update(cx, |card, cx| card.set_profile(profile, cx));
        }
        cx.notify();
    }

    fn request_profile_hover_details_for_chat(&mut self, chat_id: &str) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.request_profile_hover_details");
        if !self.authenticated {
            return;
        }
        let Some(user_id) = self
            .conversation_catalog
            .iter()
            .find(|chat| chat.chat_id == chat_id && !chat.group && !chat.meeting)
            .map(|chat| profile_user_key(&chat.profile_id))
        else {
            return;
        };
        self.request_profile_hover_details_for_user(&user_id);
    }

    fn request_profile_hover_details_for_user(&mut self, user_id: &str) {
        let user_id = profile_user_key(user_id);
        if !self.authenticated || user_id.is_empty() {
            return;
        }
        if self.profile_hover_requests.contains(&user_id)
            || self
                .profile_hover_details
                .get(&user_id)
                .is_some_and(|(_, loaded_at)| unix_now_ms().saturating_sub(*loaded_at) < 5 * 60_000)
        {
            return;
        }
        self.profile_hover_requests.insert(user_id.clone());
        self.emit(ChatAction::LoadProfileHoverDetails { user_id });
    }

    pub fn set_current_user_profile(
        &mut self,
        user_id: impl Into<String>,
        display_name: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.current_user_id = user_id.into();
        self.current_user_display_name = display_name.into();
        self.reproject_conversations();
        cx.notify();
    }
    fn apply_sections(&mut self, sections: Vec<ChatSectionViewModel>) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.apply_sections");
        let mut visible_sections = Vec::with_capacity(sections.len());
        for mut section in sections {
            match section.kind.as_str() {
                "mutedChats" => {
                    self.section_expanded_overrides
                        .insert("system:muted-chats".into(), section.expanded);
                    continue;
                }
                "meetingChats" => {
                    self.section_expanded_overrides
                        .insert("system:meeting-chats".into(), section.expanded);
                    continue;
                }
                _ => {}
            }
            if section.kind != "favorites" && section.kind != "conversations" {
                section.kind = "custom".into();
            }
            if let Some(expanded) = self.section_expanded_overrides.get(&section.section_id) {
                section.expanded = *expanded;
            }
            visible_sections.push(section);
        }
        self.sections = visible_sections;
        if !self
            .sections
            .iter()
            .any(|section| section.kind == "favorites")
        {
            self.sections.insert(
                0,
                ChatSectionViewModel {
                    section_id: "local:favorites".into(),
                    title: tr(self.locale, "chat-sections.favorites", "Favoritos").to_string(),
                    kind: "favorites".into(),
                    expanded: true,
                    chat_ids: Vec::new(),
                },
            );
        }
        if !self
            .sections
            .iter()
            .any(|section| section.kind == "conversations")
        {
            self.sections.push(ChatSectionViewModel {
                section_id: "local:conversations".into(),
                title: tr(self.locale, "chat-sections.conversations", "Conversas").to_string(),
                kind: "conversations".into(),
                expanded: true,
                chat_ids: Vec::new(),
            });
        }
    }
    pub fn set_section_manager_state(&mut self, saving: bool, issue: Option<String>) {
        self.section_manager_saving = saving;
        self.section_manager_issue = issue;
    }

    fn card_interaction_projection(
        &mut self,
        chat_id: &str,
        message: &ChatMessage,
        cx: &mut Context<Self>,
    ) -> (
        HashMap<String, String>,
        HashMap<String, Entity<TeamTextField>>,
        HashSet<String>,
        HashMap<String, String>,
    ) {
        self.start_automatic_card_refreshes(chat_id, message);
        let (values, fields) = self.card_input_fields_projection(
            chat_id,
            &message.id,
            &message.content_json,
            None,
            cx,
        );
        let mut busy = HashSet::new();
        let mut notes = HashMap::new();
        let prefix = format!("{chat_id}\u{1f}{}\u{1f}", message.id);
        for key in self
            .card_action_busy
            .iter()
            .filter(|key| key.starts_with(&prefix))
        {
            if let Some(card_index) = key.strip_prefix(&prefix) {
                busy.insert(card_index.to_owned());
            }
        }
        for (key, note) in self
            .card_action_notes
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
        {
            if let Some(card_index) = key.strip_prefix(&prefix) {
                notes.insert(card_index.to_owned(), note.clone());
            }
        }
        (values, fields, busy, notes)
    }

    fn start_automatic_card_refreshes(&mut self, chat_id: &str, message: &ChatMessage) {
        if !self.authenticated
            || chat_id.starts_with("local:")
            || !message.has_application_sender()
            || self.card_refresh_requested.len() >= 4096
        {
            return;
        }
        let Ok(content) = serde_json::from_str::<serde_json::Value>(&message.content_json) else {
            return;
        };
        let mut card_index = 0usize;
        let refreshes = content
            .get("blocks")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter(|block| block.get("kind").and_then(serde_json::Value::as_str) == Some("card"))
            .filter_map(|block| {
                let index = card_index;
                card_index += 1;
                let document = block.get("document")?;
                let refresh = document.get("refresh")?;
                let action = refresh.get("action")?;
                (action.get("type").and_then(serde_json::Value::as_str) == Some("Action.Execute"))
                    .then(|| (index, refresh.clone(), action.clone()))
            })
            .collect::<Vec<_>>();
        for (card_index, refresh, action) in refreshes {
            let eligible = if let Some(user_ids) =
                refresh.get("userIds").and_then(serde_json::Value::as_array)
            {
                let current = user_guid(&self.current_user_id);
                user_ids
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .any(|user| user_guid(user).eq_ignore_ascii_case(current))
            } else {
                let member_count = if chat_id == self.selected_chat_id() && !self.members.is_empty()
                {
                    Some(self.members.len())
                } else if self
                    .conversation_catalog
                    .iter()
                    .find(|conversation| conversation.chat_id == chat_id)
                    .is_some_and(|conversation| {
                        !conversation.group && !conversation.is_team_channel
                    })
                {
                    Some(2)
                } else {
                    None
                };
                member_count.is_some_and(|count| count <= 60)
            };
            if !eligible {
                continue;
            }
            let refresh_fingerprint = serde_json::to_string(&action).unwrap_or_default();
            let request_key = format!("{}\u{1f}{}\u{1f}{card_index}", chat_id, message.id,);
            let refresh_key = format!("{request_key}\u{1f}{refresh_fingerprint}");
            if !self.card_refresh_requested.insert(refresh_key) {
                continue;
            }
            let busy_key = card_action_state_key(chat_id, &message.id, card_index);
            self.card_action_busy.insert(busy_key.clone());
            self.card_action_notes.remove(&busy_key);
            self.emit(ChatAction::InvokeAdaptiveCard {
                chat_id: chat_id.to_owned(),
                message_id: message.id.clone(),
                card_index,
                action,
                inputs: serde_json::json!({}),
                trigger: crate::domain::card_interaction::CardInvokeTrigger::Automatic,
            });
        }
    }

    fn card_local_state_projection(
        &self,
        chat_id: &str,
        message_id: &str,
        source_card_index: Option<usize>,
        rendered_card_index: usize,
    ) -> HashMap<String, bool> {
        let prefix = format!("{chat_id}\u{1f}{message_id}\u{1f}");
        self.card_local_state
            .iter()
            .filter_map(|(key, value)| {
                let tail = key.strip_prefix(&prefix)?;
                let (card_index, local_key) = tail.split_once(':')?;
                if source_card_index.is_some_and(|index| card_index != index.to_string()) {
                    return None;
                }
                let card_index = card_index.parse::<usize>().ok()?;
                Some((
                    format!("{rendered_card_index}:{local_key}"),
                    (*value, card_index),
                ))
            })
            .map(|(key, (value, source_index))| {
                let rendered_index = source_card_index
                    .map(|_| rendered_card_index)
                    .unwrap_or(source_index);
                let local_key = key
                    .split_once(':')
                    .map(|(_, local)| local)
                    .unwrap_or_default();
                (format!("{rendered_index}:{local_key}"), value)
            })
            .collect()
    }

    fn card_choice_results_projection(
        &self,
        chat_id: &str,
        message_id: &str,
        source_card_index: Option<usize>,
        rendered_card_index: usize,
    ) -> HashMap<String, Vec<crate::domain::card_interaction::CardChoice>> {
        let prefix = format!("{chat_id}\u{1f}{message_id}\u{1f}");
        self.card_choice_results
            .iter()
            .filter_map(|(key, choices)| {
                let tail = key.strip_prefix(&prefix)?;
                let (card_index, input_id) = tail.split_once(':')?;
                let card_index = card_index.parse::<usize>().ok()?;
                if source_card_index.is_some_and(|index| index != card_index) {
                    return None;
                }
                let target_index = source_card_index.map_or(card_index, |_| rendered_card_index);
                Some((format!("{target_index}:{input_id}"), choices.clone()))
            })
            .collect()
    }

    fn card_choice_queries_projection(
        &self,
        chat_id: &str,
        message_id: &str,
        source_card_index: Option<usize>,
        rendered_card_index: usize,
    ) -> HashMap<String, String> {
        let prefix = format!("{chat_id}\u{1f}{message_id}\u{1f}");
        self.card_choice_query_values
            .iter()
            .filter_map(|(key, query)| {
                let tail = key.strip_prefix(&prefix)?;
                let (card_index, rest) = tail.split_once(":query:")?;
                let card_index = card_index.parse::<usize>().ok()?;
                if source_card_index.is_some_and(|index| index != card_index) {
                    return None;
                }
                let target_index = source_card_index.map_or(card_index, |_| rendered_card_index);
                Some((format!("{target_index}:{rest}"), query.clone()))
            })
            .collect()
    }

    pub(super) fn card_choice_query_is_current(
        &self,
        chat_id: &str,
        message_id: &str,
        card_index: usize,
        input_id: &str,
        query: &str,
    ) -> bool {
        self.card_choice_query_values
            .get(&card_choice_query_state_key(
                chat_id, message_id, card_index, input_id,
            ))
            .is_some_and(|current| current == query)
    }

    pub(super) fn finish_adaptive_card_choice_search(
        &mut self,
        chat_id: String,
        message_id: String,
        card_index: usize,
        input_id: String,
        query: String,
        result: Result<Vec<crate::domain::card_interaction::CardChoice>, crate::errors::AppError>,
        cx: &mut Context<Self>,
    ) {
        if !self.card_choice_query_is_current(&chat_id, &message_id, card_index, &input_id, &query)
        {
            return;
        }
        let result_key = card_input_state_key(&chat_id, &message_id, card_index, &input_id);
        match result {
            Ok(choices) => {
                self.card_choice_results.insert(result_key, choices);
            }
            Err(error) => {
                self.card_choice_results.remove(&result_key);
                self.card_action_notes.insert(
                    card_action_state_key(&chat_id, &message_id, card_index),
                    error.ui_issue_json(),
                );
            }
        }
        cx.notify();
    }

    fn apply_adaptive_card_local_action(
        &mut self,
        chat_id: &str,
        message_id: &str,
        card_index: usize,
        action: &serde_json::Value,
    ) {
        match action.get("type").and_then(serde_json::Value::as_str) {
            Some("Action.ShowCard") => {
                let Some(action_index) = action
                    .get("__superiorActionIndex")
                    .and_then(serde_json::Value::as_u64)
                else {
                    return;
                };
                let local_key = format!("show:{action_index}");
                let key = card_local_state_key(chat_id, message_id, card_index, &local_key);
                let expanded = self.card_local_state.get(&key).copied().unwrap_or(false);
                self.card_local_state.insert(key, !expanded);
            }
            Some("Action.ToggleVisibility") => {
                if let Some(targets) = action
                    .get("__superiorTargetVisibility")
                    .and_then(serde_json::Value::as_object)
                {
                    for (element_id, visible) in targets {
                        let Some(visible) = visible.as_bool() else {
                            continue;
                        };
                        let key = card_local_state_key(
                            chat_id,
                            message_id,
                            card_index,
                            &format!("visibility:{element_id}"),
                        );
                        self.card_local_state.insert(key, visible);
                    }
                }
            }
            _ => {}
        }
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn notification_sender_photo_source(
        &self,
        chat_id: &str,
        sender_id: &str,
    ) -> Option<gpui::ImageSource> {
        self.notification_sender_photo_data(chat_id, sender_id)
            .and_then(|photo| chat_profile_hover_card::chat_photo_source(&photo))
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn notification_sender_photo_data(
        &self,
        chat_id: &str,
        sender_id: &str,
    ) -> Option<String> {
        let sender_id = normalize_message_sender(sender_id);
        if sender_id.is_empty() {
            return None;
        }
        self.avatar_data
            .get(chat_id)
            .and_then(|avatar| {
                avatar.members.iter().find_map(|member| {
                    (normalize_message_sender(&member.user_id) == sender_id)
                        .then_some(member.photo.as_deref())
                        .flatten()
                        .map(str::to_owned)
                })
            })
            .or_else(|| {
                self.message_avatar_profiles
                    .get(&sender_id)?
                    .photo
                    .as_deref()
                    .map(str::to_owned)
            })
    }

    fn card_input_fields_projection(
        &mut self,
        chat_id: &str,
        message_id: &str,
        content_json: &str,
        state_card_index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> (
        HashMap<String, String>,
        HashMap<String, Entity<TeamTextField>>,
    ) {
        let descriptors = message_content_view::card_input_descriptors(content_json);
        let theme = self.theme;
        let locale = self.locale;
        let weak_view = cx.entity().downgrade();
        let mut values = HashMap::new();
        let mut fields = HashMap::new();
        for (render_card_index, input) in descriptors {
            let Some(input_id) = input.get("id").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let kind = input
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let local_key = format!("{render_card_index}:{input_id}");
            let state_index = state_card_index.unwrap_or(render_card_index);
            let state_key = card_input_state_key(chat_id, message_id, state_index, input_id);
            let initial = input
                .get("value")
                .and_then(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| value.as_number().map(ToString::to_string))
                        .or_else(|| value.as_bool().map(|value| value.to_string()))
                })
                .unwrap_or_default();
            let current = self
                .card_input_values
                .entry(state_key.clone())
                .or_insert(initial)
                .clone();
            values.insert(local_key.clone(), current.clone());
            let remote_search_choice = kind == "Input.ChoiceSet"
                && input
                    .get("choices.data")
                    .and_then(|data| data.get("type"))
                    .and_then(serde_json::Value::as_str)
                    == Some("Data.Query");
            let searchable_choice = kind == "Input.ChoiceSet"
                && (input.get("style").and_then(serde_json::Value::as_str) == Some("filtered")
                    || remote_search_choice);
            let is_text_field = matches!(
                kind,
                "Input.Text" | "Input.Number" | "Input.Date" | "Input.Time"
            );
            if !is_text_field && !searchable_choice {
                continue;
            }
            let placeholder = input
                .get("placeholder")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            let max_chars = input
                .get("maxLength")
                .and_then(serde_json::Value::as_u64)
                .and_then(|length| usize::try_from(length).ok())
                .filter(|length| *length > 0 && *length <= 8192);
            let query_key = card_choice_query_state_key(chat_id, message_id, state_index, input_id);
            let field_state_key = if searchable_choice {
                format!("{state_key}:query")
            } else {
                state_key.clone()
            };
            let field_local_key = if searchable_choice {
                format!("{render_card_index}:query:{input_id}")
            } else {
                local_key
            };
            let field_value = if searchable_choice {
                self.card_choice_query_values
                    .entry(query_key.clone())
                    .or_default()
                    .clone()
            } else {
                current
            };
            let field = if let Some(field) = self.card_input_fields.get(&field_state_key) {
                field.clone()
            } else {
                let update_key = if searchable_choice {
                    query_key.clone()
                } else {
                    state_key.clone()
                };
                let input_weak_view = weak_view.clone();
                let field_id = input_id.to_owned();
                let input_field_id_for_update = input_id.to_owned();
                let input_chat_id = chat_id.to_owned();
                let input_message_id = message_id.to_owned();
                let input_state_index = state_index;
                let remote_search_choice = remote_search_choice;
                let input_theme = theme;
                let input_locale = locale;
                let initial_field_value = field_value.clone();
                let field = cx.new(|field_cx| {
                    TeamTextField::new(
                        field_cx,
                        input_theme,
                        input_locale,
                        "message-content.cardInputPlaceholder",
                        "Digite sua resposta",
                        initial_field_value,
                        if searchable_choice {
                            Some(256)
                        } else {
                            max_chars
                        },
                        36.,
                        rgb(input_theme.surface2),
                        input_theme.line,
                        true,
                        move |text, app| {
                            if let Some(view) = input_weak_view.upgrade() {
                                view.update(app, |this, cx| {
                                    if searchable_choice {
                                        this.card_choice_query_values
                                            .insert(update_key.clone(), text.clone());
                                        if remote_search_choice {
                                            this.card_choice_results.remove(&card_input_state_key(
                                                &input_chat_id,
                                                &input_message_id,
                                                input_state_index,
                                                &input_field_id_for_update,
                                            ));
                                            this.card_action_notes.remove(&card_action_state_key(
                                                &input_chat_id,
                                                &input_message_id,
                                                input_state_index,
                                            ));
                                        }
                                        if remote_search_choice && text.trim().len() >= 2 {
                                            this.emit(ChatAction::SearchAdaptiveCardChoices {
                                                chat_id: input_chat_id.clone(),
                                                message_id: input_message_id.clone(),
                                                card_index: input_state_index,
                                                input_id: input_field_id_for_update.clone(),
                                                query: text,
                                            });
                                        }
                                    } else {
                                        this.card_input_values.insert(update_key.clone(), text);
                                    }
                                    cx.notify();
                                });
                            }
                        },
                    )
                    .with_id(format!("adaptive-card-input-{field_id}"))
                });
                field.update(cx, |field, cx| {
                    field.configure(
                        true,
                        if searchable_choice {
                            Some(256)
                        } else {
                            max_chars
                        },
                        placeholder,
                        cx,
                    );
                });
                self.card_input_fields
                    .insert(field_state_key.clone(), field.clone());
                field
            };
            fields.insert(field_local_key, field);
        }
        (values, fields)
    }

    pub(super) fn finish_adaptive_card_action(
        &mut self,
        chat_id: String,
        message_id: String,
        card_index: usize,
        result: Result<crate::domain::card_interaction::CardActionOutcome, crate::errors::AppError>,
        cx: &mut Context<Self>,
    ) {
        let key = card_action_state_key(&chat_id, &message_id, card_index);
        self.card_action_busy.remove(&key);
        let task_active = self.card_task_overlay.as_ref().is_some_and(|task| {
            task.chat_id == chat_id
                && task.message_id == message_id
                && task.card_index == card_index
        });
        match result {
            Err(error) => {
                self.card_action_notes.insert(key, error.ui_issue_json());
            }
            Ok(crate::domain::card_interaction::CardActionOutcome::Sent) => {
                self.card_action_notes.remove(&key);
                if task_active {
                    self.close_adaptive_card_task_overlay();
                }
            }
            Ok(crate::domain::card_interaction::CardActionOutcome::Message(text)) => {
                if task_active {
                    self.card_action_notes.insert(key, text);
                    self.close_adaptive_card_task_overlay();
                } else {
                    self.card_action_notes.insert(key, text);
                }
            }
            Ok(crate::domain::card_interaction::CardActionOutcome::ReplaceCard(card)) => {
                if task_active {
                    if let Some(task) = self.card_task_overlay.as_mut() {
                        task.content = crate::domain::card_interaction::CardTaskContent::Card(card);
                    }
                    self.card_action_notes.remove(&key);
                    cx.notify();
                    return;
                }
                let message_matches_selected_chat = self.selected_chat_id() == chat_id;
                if message_matches_selected_chat
                    && let Some(message) = self
                        .messages
                        .iter_mut()
                        .find(|message| message.id == message_id)
                    && let Ok(mut content) =
                        serde_json::from_str::<serde_json::Value>(&message.content_json)
                {
                    let mut current = 0usize;
                    if let Some(blocks) = content
                        .get_mut("blocks")
                        .and_then(serde_json::Value::as_array_mut)
                    {
                        for block in blocks.iter_mut().filter(|block| {
                            block.get("kind").and_then(serde_json::Value::as_str) == Some("card")
                        }) {
                            if current == card_index {
                                block["document"] = card.clone();
                                break;
                            }
                            current += 1;
                        }
                    }
                    let mut current = 0usize;
                    if let Some(attachments) = content
                        .get_mut("attachments")
                        .and_then(serde_json::Value::as_array_mut)
                    {
                        for attachment in attachments.iter_mut().filter(|attachment| {
                            crate::domain::message_content::is_teams_card_attachment(attachment)
                        }) {
                            if current == card_index {
                                attachment["content"] = card.clone();
                                break;
                            }
                            current += 1;
                        }
                    }
                    if let Ok(serialized) = serde_json::to_string(&content) {
                        message.content_json = serialized;
                    }
                }
                self.card_action_notes.insert(
                    key,
                    tr(
                        self.locale,
                        "message-content.cardUpdated",
                        "Cartão atualizado",
                    )
                    .to_string(),
                );
                self.message_scroll_handle.sync(&self.messages);
            }
            Ok(crate::domain::card_interaction::CardActionOutcome::OpenDialog(dialog)) => {
                self.card_task_overlay = Some(CardTaskOverlay {
                    chat_id,
                    message_id,
                    card_index,
                    title: dialog.title,
                    width: dialog.width,
                    height: dialog.height,
                    content: dialog.content,
                });
            }
        }
        cx.notify();
    }

    fn close_adaptive_card_task_overlay(&mut self) {
        if let Some(task) = self.card_task_overlay.take() {
            self.emit(ChatAction::DismissAdaptiveCardTask {
                chat_id: task.chat_id,
                message_id: task.message_id,
                card_index: task.card_index,
            });
        }
    }

    fn render_card_task_overlay(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let task = self.card_task_overlay.clone()?;
        let theme = self.theme;
        let locale = self.locale;
        let title = task
            .title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| {
                tr(locale, "message-content.cardTask", "Tarefa do aplicativo").to_string()
            });
        let close = cx.listener(|this, _, _, cx| {
            this.close_adaptive_card_task_overlay();
            cx.notify();
        });
        let content = match &task.content {
            crate::domain::card_interaction::CardTaskContent::Url { url, fallback_url } => {
                let safe_url = url.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                locale,
                                "message-content.cardTaskWeb",
                                "Esta tarefa será aberta em uma página segura.",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(theme.text))
                            .child(url.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .when_some(fallback_url.clone(), |row, fallback| {
                                row.child(dialog_button(
                                    "adaptive-card-task-fallback",
                                    tr(
                                        locale,
                                        "message-content.cardTaskFallback",
                                        "Usar endereço alternativo",
                                    ),
                                    theme,
                                    cx.listener(move |this, _, _, cx| {
                                        this.emit(ChatAction::OpenExternalUrl {
                                            url: fallback.clone(),
                                        });
                                        cx.notify();
                                    }),
                                ))
                            })
                            .child(dialog_button(
                                "adaptive-card-task-open",
                                tr(locale, "message-content.cardTaskOpen", "Abrir tarefa"),
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    this.emit(ChatAction::OpenExternalUrl {
                                        url: safe_url.clone(),
                                    });
                                    cx.notify();
                                }),
                            )),
                    )
                    .into_any_element()
            }
            crate::domain::card_interaction::CardTaskContent::Card(document) => {
                let local_state = self.card_local_state_projection(
                    &task.chat_id,
                    &task.message_id,
                    Some(task.card_index),
                    0,
                );
                let display_blocks = adaptive_card_display_blocks(document, 0, &local_state);
                let content_json = serde_json::json!({
                    "blocks": [{
                        "kind": "card",
                        "title": document.get("title").and_then(serde_json::Value::as_str).unwrap_or_default(),
                        "document": document,
                        "blocks": display_blocks,
                    }]
                })
                .to_string();
                let (input_values, input_fields) = self.card_input_fields_projection(
                    &task.chat_id,
                    &task.message_id,
                    &content_json,
                    Some(task.card_index),
                    cx,
                );
                let mut busy = HashSet::new();
                let state_key =
                    card_action_state_key(&task.chat_id, &task.message_id, task.card_index);
                if self.card_action_busy.contains(&state_key) {
                    busy.insert("0".to_owned());
                }
                let mut notes = HashMap::new();
                if let Some(note) = self.card_action_notes.get(&state_key) {
                    notes.insert("0".to_owned(), note.clone());
                }
                let body = MessageContentView {
                    theme,
                    locale,
                    body: String::new(),
                    message_id: task.message_id.clone(),
                    current_user_id: self.current_user_id.clone(),
                    selection_width: 1.,
                    content_json,
                    outgoing: false,
                    attachment_names: Vec::new(),
                    quote: None,
                    edited: false,
                    format_bold_markdown: false,
                    card_input_values: input_values,
                    card_input_fields: input_fields,
                    card_busy: busy,
                    card_action_notes: notes,
                    card_local_state: local_state,
                    card_choice_results: self.card_choice_results_projection(
                        &task.chat_id,
                        &task.message_id,
                        Some(task.card_index),
                        0,
                    ),
                    card_choice_queries: self.card_choice_queries_projection(
                        &task.chat_id,
                        &task.message_id,
                        Some(task.card_index),
                        0,
                    ),
                };
                let chat_id = task.chat_id.clone();
                let message_id = task.message_id.clone();
                let source_card_index = task.card_index;
                let input_chat_id = chat_id.clone();
                let input_message_id = message_id.clone();
                let action_chat_id = chat_id.clone();
                let action_message_id = message_id.clone();
                let inner = body.render_with_card_interactions_in_cache(
                    cx,
                    &task.chat_id,
                    &self.message_media,
                    self.message_image_cache.clone(),
                    body.card_input_values.clone(),
                    body.card_input_fields.clone(),
                    body.card_busy.clone(),
                    body.card_action_notes.clone(),
                    body.card_local_state.clone(),
                    None,
                    |this, url, _| this.emit(ChatAction::OpenExternalUrl { url }),
                    |this, user_id, display_name, _| {
                        this.emit(ChatAction::OpenProfile {
                            user_id,
                            display_name,
                        })
                    },
                    |_, _, _| {},
                    |_, _, _| {},
                    |this, request, _| this.emit(ChatAction::OpenAttachmentPreview { request }),
                    |this, request, _| {
                        this.emit(ChatAction::LoadMessageImage {
                            request,
                            retry: true,
                        })
                    },
                    move |this, local_key, value, cx| {
                        if let Some((_, input_id)) = local_key.split_once(':') {
                            this.card_input_values.insert(
                                card_input_state_key(
                                    &input_chat_id,
                                    &input_message_id,
                                    source_card_index,
                                    input_id,
                                ),
                                value,
                            );
                            cx.notify();
                        }
                    },
                    move |this, _, action, inputs, cx| {
                        let kind = action
                            .get("type")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default();
                        if matches!(kind, "Action.ShowCard" | "Action.ToggleVisibility") {
                            this.apply_adaptive_card_local_action(
                                &action_chat_id,
                                &action_message_id,
                                source_card_index,
                                &action,
                            );
                            cx.notify();
                            return;
                        }
                        let state_key = card_action_state_key(
                            &action_chat_id,
                            &action_message_id,
                            source_card_index,
                        );
                        if !this.card_action_busy.insert(state_key.clone()) {
                            return;
                        }
                        this.card_action_notes.remove(&state_key);
                        this.emit(ChatAction::InvokeAdaptiveCard {
                            chat_id: action_chat_id.clone(),
                            message_id: action_message_id.clone(),
                            card_index: source_card_index,
                            action,
                            inputs,
                            trigger: crate::domain::card_interaction::CardInvokeTrigger::Manual,
                        });
                        cx.notify();
                    },
                    |_, _, _, _, _, _| {},
                );
                inner
            }
        };
        let max_width = (window.bounds().size.width / px(1.) - 64.).clamp(360., 960.);
        let max_height = (window.bounds().size.height / px(1.) - 64.).clamp(240., 780.);
        let width = task
            .width
            .map(|width| width as f32)
            .unwrap_or(520.)
            .clamp(360., max_width);
        let height = task
            .height
            .map(|height| height as f32)
            .unwrap_or(max_height)
            .clamp(220., max_height);
        Some(
            div()
                .id("adaptive-card-task-overlay")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(crate::ui::shared::modal_backdrop_color(self.theme))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w(px(width))
                        .max_w(px(max_width))
                        .h(px(height))
                        .max_h(px(max_height))
                        .gap(px(12.))
                        .p(px(16.))
                        .rounded(px(crate::ui::shared::MODAL_RADIUS))
                        .border_1()
                        .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                        .bg(crate::ui::shared::modal_surface_color(theme))
                        .shadow(crate::ui::shared::modal_shadow(theme))
                        .child(overlay_title(
                            "adaptive-card-task-title",
                            title,
                            theme,
                            close,
                        ))
                        .child(
                            div()
                                .id("adaptive-card-task-content")
                                .flex_1()
                                .min_h(px(0.))
                                .overflow_y_scroll()
                                .child(content),
                        ),
                )
                .into_any_element(),
        )
    }

    pub fn set_messages(&mut self, messages: Vec<ChatMessage>) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.set_messages");
        let selected = self.selected_chat_id().to_owned();
        self.capture_read_boundary(&selected);
        let chat_id = self
            .projection_chat_id
            .as_deref()
            .unwrap_or_else(|| self.selected_chat_id())
            .to_owned();
        if chat_id.is_empty() {
            self.messages = messages;
            return;
        }
        if self.hidden_chat_ids.contains(&chat_id) {
            self.messages.clear();
            self.projection_chat_id = self.selected_chat_id.clone();
            return;
        }
        if self.cleared_history_ids.contains(&chat_id) {
            self.local_message_history.remove(&chat_id);
            if chat_id == self.selected_chat_id() {
                self.messages.clear();
            }
            return;
        }
        let messages = messages
            .into_iter()
            .map(|mut message| {
                let key = (chat_id.clone(), message_projection_key(&message));
                if let Some(reaction) = self.reaction_overrides.get(&key) {
                    message.reaction = reaction.clone();
                }
                if self.message_snapshot_chat_id.as_deref() == Some(chat_id.as_str())
                    && let Some(current) = self
                        .messages
                        .iter()
                        .find(|current| current.id == message.id)
                {
                    let pending_types = self
                        .pending_reaction_mutations
                        .keys()
                        .filter(|(pending_chat, pending_message, _)| {
                            pending_chat == &chat_id && pending_message == &message.id
                        })
                        .map(|(_, _, reaction_type)| reaction_type.clone())
                        .collect::<HashSet<_>>();
                    if !pending_types.is_empty() {
                        message.reactions = merge_reactions_in_order(
                            &current.reactions,
                            &message.reactions,
                            &pending_types,
                        );
                    }
                }
                message
            })
            .collect::<Vec<_>>();
        let messages = self.apply_local_message_overrides(&chat_id, messages, true);
        self.remember_local_messages(&chat_id, &messages);
        if chat_id == self.selected_chat_id() {
            self.messages = messages;
            self.message_scroll_handle.sync(&self.messages);
            self.message_snapshot_chat_id = Some(chat_id);
        }
    }

    pub fn set_recent_reactions(&mut self, reactions: Vec<String>, cx: &mut Context<Self>) {
        let mut unique = Vec::new();
        for reaction in reactions {
            let reaction = reaction.trim();
            if !reaction.is_empty() && !unique.iter().any(|item| item == reaction) {
                unique.push(reaction.to_owned());
            }
            if unique.len() == 48 {
                break;
            }
        }
        self.reaction_picker_recent = unique;
        cx.notify();
    }

    pub(crate) fn set_recent_sticker_ids(
        &mut self,
        sticker_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let mut unique = Vec::new();
        for sticker_id in sticker_ids {
            if crate::domain::sticker_catalog::find(&sticker_id).is_some()
                && !unique.iter().any(|item| item == &sticker_id)
            {
                unique.push(sticker_id);
            }
            if unique.len() == 24 {
                break;
            }
        }
        self.recent_sticker_ids = unique;
        cx.notify();
    }

    pub fn apply_message_reaction_result(
        &mut self,
        chat_id: &str,
        message_id: &str,
        reaction_type: &str,
        revision: u64,
        incoming_message: Option<ChatMessage>,
        issue: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.apply_message_reaction_result");
        if chat_id.is_empty() || message_id.is_empty() || reaction_type.is_empty() {
            return;
        }

        let chat_id = chat_id.to_owned();
        let message_id = message_id.to_owned();
        let reaction_type = reaction_type.to_owned();
        let key = (chat_id.clone(), message_id.clone(), reaction_type.clone());
        let success = incoming_message.is_some();
        let (desired_mine, confirmed_mine, latest_revision, next_action) = {
            let Some(mutation) = self.pending_reaction_mutations.get_mut(&key) else {
                return;
            };
            if mutation.in_flight_revision != Some(revision) {
                return;
            }
            mutation.in_flight_revision = None;
            if let Some(incoming) = &incoming_message {
                mutation.confirmed = incoming
                    .reactions
                    .iter()
                    .find(|reaction| reaction.reaction_type == reaction_type)
                    .cloned();
            }
            let desired_mine = mutation.desired_mine;
            let confirmed_mine = mutation
                .confirmed
                .as_ref()
                .is_some_and(|reaction| reaction.is_mine);
            let latest_revision = mutation.revision;
            let newer_intent_arrived = latest_revision != revision;
            let next_action = (desired_mine != confirmed_mine && (success || newer_intent_arrived))
                .then(|| {
                    mutation.in_flight_revision = Some(latest_revision);
                    (desired_mine, latest_revision)
                });
            (desired_mine, confirmed_mine, latest_revision, next_action)
        };
        if next_action.is_none() {
            self.pending_reaction_mutations.remove(&key);
        }

        let existing = if self.message_snapshot_chat_id.as_deref() == Some(chat_id.as_str()) {
            self.messages
                .iter()
                .find(|message| message.id == message_id)
                .cloned()
        } else {
            self.local_message_history
                .get(&chat_id)
                .iter()
                .find(|message| message.id == message_id)
                .cloned()
        };
        let Some(mut message) = incoming_message.or_else(|| existing.clone()) else {
            if let Some(issue) = issue {
                self.set_message_issue(Some(issue), cx);
            }
            return;
        };
        let pending_types = self
            .pending_reaction_mutations
            .keys()
            .filter(|(pending_chat, pending_message, pending_type)| {
                pending_chat == &chat_id
                    && pending_message == &message_id
                    && pending_type != &reaction_type
            })
            .map(|(_, _, pending_type)| pending_type.clone())
            .collect::<HashSet<_>>();
        if let Some(current) = existing {
            message.reactions =
                merge_reactions_in_order(&current.reactions, &message.reactions, &pending_types);
        }
        let visible_mine = if success || latest_revision != revision {
            desired_mine
        } else {
            confirmed_mine
        };
        message.reactions = apply_own_reaction_intent(
            &message.reactions,
            &reaction_type,
            visible_mine,
            &self.current_user_id,
            &self.current_user_display_name,
            self.locale,
        );
        self.remember_local_messages(&chat_id, std::slice::from_ref(&message));
        if self.message_snapshot_chat_id.as_deref() == Some(chat_id.as_str()) {
            if let Some(current) = self
                .messages
                .iter_mut()
                .find(|current| current.id == message_id)
            {
                *current = message.clone();
                if let Some(index) = self.messages.iter().position(|item| item.id == message_id) {
                    self.message_scroll_handle
                        .list
                        .remeasure_items(index..index + 1);
                }
            }
        }
        if let Some((desired_mine, revision)) = next_action {
            self.emit(ChatAction::AddReaction {
                chat_id,
                message_id,
                reaction: reaction_type,
                remove: !desired_mine,
                revision,
            });
        }
        if next_action.is_none() {
            self.set_message_issue(issue, cx);
        }
        cx.notify();
    }

    fn ensure_reaction_picker_search(&mut self, cx: &mut Context<Self>) -> Entity<TeamTextField> {
        if self.reaction_picker_search.is_none() {
            let weak_view = cx.entity().downgrade();
            let initial_query = self.reaction_picker_query.clone();
            let theme = self.theme;
            let locale = self.locale;
            self.reaction_picker_search = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "reaction.search",
                    "Pesquisar emojis, GIFs ou adesivos",
                    initial_query,
                    None,
                    32.,
                    rgb(theme.surface2),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = weak_view.upgrade() {
                            view.update(app, |this, cx| {
                                this.reaction_picker_query = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("chat-reaction-picker-search")
                .with_font_size(12.)
                .with_line_height(18.)
                .with_horizontal_padding(8.)
                .without_chrome()
            }));
        }
        self.reaction_picker_search
            .as_ref()
            .expect("reaction picker search was initialized")
            .clone()
    }

    pub fn set_message_media_json(&mut self, message_media_json: String, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.set_message_media_json");
        if self.message_media_json != message_media_json {
            let parsed = serde_json::from_str::<serde_json::Value>(&message_media_json)
                .unwrap_or(serde_json::Value::Null);
            self.message_media = Arc::new(parsed);
            self.message_media_json = message_media_json;
            cx.notify();
        }
    }
    pub(crate) fn show_message_context(
        &mut self,
        chat_id: &str,
        target_message_id: String,
        messages: Vec<ChatMessage>,
        has_more_older: bool,
        has_more_newer: bool,
        cx: &mut Context<Self>,
    ) {
        if self.selected_chat_id() != chat_id
            || self.hidden_chat_ids.contains(chat_id)
            || self.cleared_history_ids.contains(chat_id)
        {
            return;
        }
        let messages = self.apply_local_message_overrides(chat_id, messages, false);
        let Some(index) = messages
            .iter()
            .position(|message| message.id == target_message_id)
        else {
            return;
        };
        self.selected_tab = "chat".into();
        self.initial_message_scroll_generation =
            self.initial_message_scroll_generation.wrapping_add(1);
        self.pending_message_anchor = None;
        self.pending_quote = None;
        self.pending_center_message = Some(target_message_id);
        self.messages = messages;
        self.message_snapshot_chat_id = Some(chat_id.to_owned());
        self.showing_message_context = has_more_newer;
        self.has_more_older_messages = has_more_older;
        self.has_more_newer_messages = has_more_newer;
        self.loading_older_messages = false;
        self.loading_newer_messages = false;
        self.message_scroll_handle.sync(&self.messages);
        self.message_scroll_handle.scroll_to_item(index);
        self.request_protected_message_images(chat_id, &self.messages);
        cx.notify();
    }

    pub(crate) fn jump_to_visible_message(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.messages.iter().position(|message| message.id == id) {
            self.selected_tab = "chat".into();
            self.pending_message_anchor = None;
            self.pending_center_message = Some(id.to_owned());
            self.message_scroll_handle.scroll_to_item(index);
            cx.notify();
        }
    }
    /// Merge a backend timeline refresh into the currently selected chat.
    /// Existing row entities remain stable by message ID, pending local sends
    /// stay visible, and non-following readers are not pulled to the end.
    pub fn merge_backend_messages(
        &mut self,
        chat_id: &str,
        incoming: Vec<ChatMessage>,
        has_more_older: bool,
        has_more_newer: bool,
        cx: &mut Context<Self>,
    ) {
        if self.selected_chat_id.as_deref() != Some(chat_id) {
            return;
        }
        if self.hidden_chat_ids.contains(chat_id) {
            self.messages.clear();
            self.message_snapshot_chat_id = Some(chat_id.to_owned());
            cx.notify();
            return;
        }
        if self.cleared_history_ids.contains(chat_id) {
            self.local_message_history.remove(chat_id);
            self.messages.clear();
            self.message_snapshot_chat_id = Some(chat_id.to_owned());
            cx.notify();
            return;
        }

        let is_new_selection = self.message_snapshot_chat_id.as_deref() != Some(chat_id);
        let was_following_latest = !is_new_selection
            && !self.showing_message_context
            && is_near_message_list_bottom(&self.message_scroll_handle);
        let anchor = self.message_scroll_handle.logical_scroll_top();
        let anchor_key = self.messages.get(anchor.0).map(message_projection_key);
        if is_new_selection {
            self.has_more_newer_messages = false;
            self.has_more_older_messages = has_more_older;
            self.initial_message_scroll_generation =
                self.initial_message_scroll_generation.wrapping_add(1);
        }

        let incoming = self.apply_local_message_overrides(chat_id, incoming, false);
        let mut pending_rows = Vec::new();
        if is_new_selection {
            for (pending_chat_id, message) in self.pending_send_contexts.values() {
                if pending_chat_id == chat_id {
                    pending_rows.push(message.clone());
                }
            }
            self.messages.clear();
        }
        let mut indices = self
            .messages
            .iter()
            .enumerate()
            .map(|(index, message)| (message_projection_key(message), index))
            .collect::<HashMap<_, _>>();

        self.remember_local_messages(chat_id, &incoming);
        let mut inserted = 0;
        let mut updated = false;
        for mut message in incoming {
            self.apply_message_overrides_for(chat_id, &mut message);
            let key = message_projection_key(&message);
            if let Some(&index) = indices.get(&key) {
                if self.messages[index] != message {
                    self.messages[index] = message;
                    updated = true;
                }
                continue;
            }
            if !is_new_selection
                && (self.showing_message_context
                    || (!was_following_latest && self.messages.len() >= MAX_MESSAGE_WINDOW_ROWS))
            {
                self.has_more_newer_messages = true;
                continue;
            }
            indices.insert(key, self.messages.len());
            self.messages.push(message);
            inserted += 1;
        }
        for message in pending_rows {
            if let std::collections::hash_map::Entry::Vacant(entry) =
                indices.entry(message_projection_key(&message))
            {
                entry.insert(self.messages.len());
                self.messages.push(message);
                inserted += 1;
            }
        }
        let timeline_changed = is_new_selection || inserted > 0 || updated;
        if timeline_changed {
            self.messages.sort_by(compare_message_timeline);
        }
        if timeline_changed
            && (is_new_selection || was_following_latest)
            && trim_messages_from_start(&mut self.messages, &self.pinned_message_keys, chat_id)
        {
            self.has_more_older_messages = true;
        }
        if !self.showing_message_context {
            self.has_more_older_messages |= has_more_older;
        }
        self.has_more_newer_messages = if is_new_selection {
            false
        } else {
            has_more_newer || self.has_more_newer_messages
        };

        if timeline_changed
            && !self.showing_message_context
            && let Some(latest) = self.messages.last()
        {
            let latest_preview = latest.sidebar_preview();
            if (latest.mine
                || latest_preview == crate::domain::message::MEETING_ENDED_LABEL
                || latest.is_membership_change_event())
                && let Some(conversation) = self
                    .conversation_catalog
                    .iter_mut()
                    .find(|conversation| conversation.chat_id == chat_id)
            {
                let conversation = Arc::make_mut(conversation);
                conversation.preview = latest_preview;
                conversation.time = latest.time.clone();
                if !latest.created_at.is_empty() {
                    conversation.effective_activity_at = latest.created_at.clone();
                }
                self.reproject_conversations();
            }
        }
        if timeline_changed {
            self.message_scroll_handle.sync(&self.messages);
        }
        self.message_snapshot_chat_id = Some(chat_id.to_owned());
        if is_new_selection {
            self.schedule_initial_message_scroll(chat_id.to_owned(), cx);
        }
        if is_new_selection || (was_following_latest && inserted > 0) {
            self.message_scroll_handle.scroll_to_bottom();
        } else if inserted > 0 {
            if let Some(anchor_key) = anchor_key {
                self.pending_message_anchor = Some((anchor_key, anchor.1 / px(1.)));
            }
        }
        cx.notify();
    }

    fn schedule_initial_message_scroll(&mut self, chat_id: String, cx: &mut Context<Self>) {
        let generation = self.initial_message_scroll_generation;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                let _ = view.update(cx, |this, _| {
                    if this.initial_message_scroll_generation == generation
                        && this.selected_chat_id.as_deref() == Some(chat_id.as_str())
                        && this.message_snapshot_chat_id.as_deref() == Some(chat_id.as_str())
                    {
                        this.message_scroll_handle.scroll_to_bottom();
                    }
                });
            },
        )
        .detach();
    }

    pub fn set_message_pagination_state(
        &mut self,
        loading_older: bool,
        older_page_finished: bool,
        older_page_end_reached: bool,
        loading_newer: bool,
        newer_page_finished: bool,
        has_more_newer: bool,
        paging_succeeded: bool,
        cx: &mut Context<Self>,
    ) {
        // A successful empty page may leave the backend JSON unchanged.
        // Window boundaries from a search jump or an eviction otherwise
        // belong to this view and survive unrelated backend updates.
        let older_page_finished =
            self.loading_older_messages && older_page_finished && !loading_older;
        if older_page_finished {
            self.history_prefetch.complete();
            if paging_succeeded {
                self.has_more_older_messages &= !older_page_end_reached;
            } else {
                self.continue_older_history_while_near_top = false;
            }
        }
        let newer_page_finished =
            self.loading_newer_messages && newer_page_finished && !loading_newer;
        if paging_succeeded && newer_page_finished && !has_more_newer {
            self.has_more_newer_messages = false;
            self.showing_message_context = false;
        }
        self.loading_older_messages =
            loading_older || (self.loading_older_messages && !older_page_finished);
        self.loading_newer_messages =
            loading_newer || (self.loading_newer_messages && !newer_page_finished);
        if older_page_finished && paging_succeeded {
            let view = cx.entity().downgrade();
            cx.defer(move |app| {
                let _ = view.update(app, |this, cx| {
                    if this.pending_quote.is_none() && this.request_message_pages_if_needed(false) {
                        cx.notify();
                    }
                });
            });
        }
        cx.notify();
    }
    pub fn append_older_messages(
        &mut self,
        chat_id: &str,
        mut incoming: Vec<ChatMessage>,
        has_more: bool,
        cx: &mut Context<Self>,
    ) {
        if self.selected_chat_id.as_deref() != Some(chat_id) {
            self.loading_older_messages = false;
            return;
        }
        let _profile = crate::dev_profiling::profile_scope("ui.chat.prepend_history");
        let (anchor_index, anchor_offset) = self.message_scroll_handle.logical_scroll_top();
        let anchor_key = self.messages.get(anchor_index).map(message_projection_key);
        let mut existing = self
            .messages
            .iter()
            .map(message_projection_key)
            .collect::<HashSet<_>>();
        incoming.retain_mut(|message| {
            if !existing.insert(message_projection_key(message)) {
                return false;
            }
            self.apply_message_overrides_for(chat_id, message);
            true
        });
        let would_trim = self.messages.len() + incoming.len() > MAX_MESSAGE_WINDOW_ROWS;
        if !incoming.is_empty()
            && would_trim
            && self.pending_quote.is_none()
            && is_near_message_list_bottom(&self.message_scroll_handle)
        {
            // The user returned to the newer end while this page was in
            // flight. Keep their window there and leave the older rows cached.
            self.has_more_older_messages = true;
            return;
        }
        self.remember_local_messages(chat_id, &incoming);
        self.has_more_older_messages = has_more;
        if !incoming.is_empty() {
            incoming.sort_by(compare_message_timeline);
            let mut older = incoming.into_iter().peekable();
            let mut current = std::mem::take(&mut self.messages).into_iter().peekable();
            let mut merged = Vec::with_capacity(older.len() + current.len());
            while let (Some(left), Some(right)) = (older.peek(), current.peek()) {
                if compare_message_timeline(left, right).is_le() {
                    merged.push(older.next().expect("peeked older message"));
                } else {
                    merged.push(current.next().expect("peeked current message"));
                }
            }
            merged.extend(older);
            merged.extend(current);
            self.messages = merged;
            let trimmed =
                trim_messages_from_end(&mut self.messages, &self.pinned_message_keys, chat_id);
            self.has_more_newer_messages |= trimmed;
            self.showing_message_context |= trimmed;
            self.message_scroll_handle.sync(&self.messages);
            if let Some(anchor_key) = anchor_key
                && let Some(index) = self
                    .messages
                    .iter()
                    .position(|message| message_projection_key(message) == anchor_key)
            {
                self.message_scroll_handle
                    .scroll_to_item_offset(index, anchor_offset);
            }
        }
        if self.pending_quote.is_some() {
            let view = cx.entity().downgrade();
            cx.defer(move |app| {
                let _ = view.update(app, |this, cx| this.continue_quoted_message_navigation(cx));
            });
        }
        cx.notify();
    }
    pub fn append_newer_messages(
        &mut self,
        chat_id: &str,
        incoming: Vec<ChatMessage>,
        has_more: bool,
        cx: &mut Context<Self>,
    ) {
        if self.selected_chat_id.as_deref() != Some(chat_id) {
            self.loading_newer_messages = false;
            return;
        }
        let was_following_latest = is_near_message_list_bottom(&self.message_scroll_handle);
        let (anchor_index, anchor_offset) = self.message_scroll_handle.logical_scroll_top();
        let anchor_key = self.messages.get(anchor_index).map(message_projection_key);
        let mut existing = self
            .messages
            .iter()
            .enumerate()
            .map(|(idx, message)| (message_projection_key(message), idx))
            .collect::<HashMap<_, _>>();
        let mut inserted = 0;
        let mut appended_messages = Vec::new();
        for mut message in incoming {
            let key = message_projection_key(&message);
            self.apply_message_overrides_for(chat_id, &mut message);
            appended_messages.push(message.clone());
            if let Some(&idx) = existing.get(&key) {
                self.messages[idx] = message;
            } else {
                existing.insert(key, self.messages.len());
                self.messages.push(message);
                inserted += 1;
            }
        }
        self.remember_local_messages(chat_id, &appended_messages);
        self.messages.sort_by(compare_message_timeline);
        self.loading_newer_messages = false;
        self.has_more_newer_messages = has_more;
        self.showing_message_context &= has_more;
        if inserted > 0 {
            let trimmed =
                trim_messages_from_start(&mut self.messages, &self.pinned_message_keys, chat_id);
            self.has_more_older_messages |= trimmed;
        }
        self.message_scroll_handle.sync(&self.messages);
        if inserted > 0 && was_following_latest {
            self.message_scroll_handle.scroll_to_bottom();
        } else if inserted > 0
            && let Some(anchor_key) = anchor_key
        {
            self.pending_message_anchor = Some((anchor_key, anchor_offset / px(1.)));
        }
        self.request_protected_message_images(chat_id, &appended_messages);
        cx.notify();
    }
    pub fn set_message_issue(&mut self, issue: Option<String>, cx: &mut Context<Self>) {
        self.notice = issue.filter(|issue| !issue.is_empty());
        cx.notify();
    }
    pub fn reconcile_message_send_result(
        &mut self,
        client_message_id: &str,
        message: Option<ChatMessage>,
        cx: &mut Context<Self>,
    ) {
        let Some((chat_id, pending)) = self.pending_send_contexts.remove(client_message_id) else {
            return;
        };
        let upload_matches = self
            .composer_attachment_upload
            .as_ref()
            .is_some_and(|upload| upload.client_message_id == client_message_id);
        let upload_was_cancelled = upload_matches
            && message.is_none()
            && self
                .composer_attachment_upload
                .as_ref()
                .is_some_and(|upload| upload.cancel_requested);
        if upload_was_cancelled {
            let upload = self
                .composer_attachment_upload
                .take()
                .expect("matching upload state exists");
            if self.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
                self.messages
                    .retain(|message| message.id != client_message_id);
                self.attachments = upload.attachments;
                if let Some(index) = upload.cancel_remove_index
                    && index < self.attachments.len()
                {
                    self.attachments.remove(index);
                }
                if self.draft.trim().is_empty() {
                    self.draft = upload.body;
                }
                if self.quoted_reply.is_none() {
                    self.quoted_reply = upload.quote;
                }
                self.important_draft |= upload.important;
                self.message_scroll_handle.sync(&self.messages);
                self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
                self.sync_composer_text_with_undo(cx);
                self.persist_composer_draft_for(&chat_id);
            }
            self.reproject_conversations();
            cx.notify();
            return;
        }
        if upload_matches {
            if message.is_some() {
                self.composer_attachment_upload = None;
            } else {
                if let Some(upload) = self.composer_attachment_upload.as_mut() {
                    upload.failed = true;
                    upload.progress = None;
                }
                if self.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
                    self.notice = Some(
                        tr(
                            self.locale,
                            "message-composer.uploadFailed",
                            "O envio falhou. Revise o arquivo e tente novamente.",
                        )
                        .to_string(),
                    );
                }
            }
        }
        let replacement = message.unwrap_or_else(|| {
            let mut failed = pending;
            failed.delivery_state = "uncertain".into();
            failed
        });
        let confirmed = replacement.id != client_message_id;
        if confirmed {
            // A queued local snapshot must not resurrect the optimistic row.
            self.local_message_overrides
                .entry(chat_id.clone())
                .or_default()
                .insert(client_message_id.to_owned(), None);
        }
        if self.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
            if confirmed {
                self.messages.retain(|row| row.id != client_message_id);
            }
            // Realtime or a DB projection may already contain the server row.
            if let Some(existing) = self
                .messages
                .iter_mut()
                .find(|row| row.id == replacement.id)
            {
                if !confirmed {
                    *existing = replacement.clone();
                }
            } else {
                self.messages.push(replacement.clone());
            }
            self.messages.sort_by(compare_message_timeline);
            self.message_scroll_handle.sync(&self.messages);
        }
        if !matches!(replacement.delivery_state.as_str(), "failed" | "uncertain")
            && let Some(conversation) = self
                .conversation_catalog
                .iter_mut()
                .find(|conversation| conversation.chat_id == chat_id)
        {
            let conversation = Arc::make_mut(conversation);
            conversation.preview = replacement.sidebar_preview();
            conversation.time = replacement.time.clone();
        }
        self.reproject_conversations();
        cx.notify();
    }

    pub(crate) fn finish_uncertain_message_discard(
        &mut self,
        chat_id: &str,
        message_id: &str,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {
                self.local_message_overrides
                    .entry(chat_id.to_owned())
                    .or_default()
                    .insert(message_id.to_owned(), None);
                self.local_message_history
                    .remove_message(chat_id, message_id);
                if self.selected_chat_id.as_deref() == Some(chat_id) {
                    self.messages
                        .retain(|message| message.id.as_str() != message_id);
                    self.message_scroll_handle.sync(&self.messages);
                }
                self.pending_send_contexts.remove(message_id);
                self.notice = None;
                self.set_message_issue(None, cx);
            }
            Err(issue) => self.set_message_issue(Some(issue), cx),
        }
        cx.notify();
    }
    pub fn accept_detached_messages(
        &mut self,
        chat_id: &str,
        message: ChatMessage,
        cx: &mut Context<Self>,
    ) {
        if self.authenticated || self.hidden_chat_ids.contains(chat_id) {
            return;
        }
        self.cleared_history_ids.remove(chat_id);
        self.remember_local_messages(chat_id, std::slice::from_ref(&message));
        if let Some(conversation) = self
            .conversation_catalog
            .iter_mut()
            .find(|conversation| conversation.chat_id == chat_id)
        {
            let conversation = Arc::make_mut(conversation);
            conversation.preview = message.sidebar_preview();
            conversation.time = tr(self.locale, "chat-time.now", "agora").to_string();
            conversation
                .effective_activity_at
                .clone_from(&message.created_at);
            self.reproject_conversations();
        }
        if self.selected_chat_id.as_deref() == Some(chat_id) {
            self.messages.push(message);
            self.message_scroll_handle.sync(&self.messages);
        }
        cx.notify();
    }
    pub fn set_members(&mut self, members: Vec<ChatMemberViewModel>) {
        self.members = members;
    }
    pub fn set_shared_files(&mut self, files: Vec<(String, String, String)>) {
        self.shared_files = files;
    }
    pub fn set_attachment_path(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        let Some(path) = path else {
            self.set_attachment_data(None, cx);
            return;
        };
        let attachment = {
            let name = url::Url::parse(&path)
                .ok()
                .and_then(|url| url.to_file_path().ok())
                .and_then(|path| {
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| {
                    std::path::Path::new(&path)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "arquivo".into())
                });
            let extension = name
                .rsplit('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let kind = if matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp") {
                ChatAttachmentKind::Image
            } else {
                ChatAttachmentKind::File
            };
            ChatAttachment { name, path, kind }
        };
        self.set_attachment_data(Some(attachment), cx);
    }
    pub fn set_attachment_data(
        &mut self,
        attachment: Option<ChatAttachment>,
        cx: &mut Context<Self>,
    ) {
        if let Some(attachment) = attachment {
            let has_image = self
                .attachments
                .iter()
                .any(|existing| existing.kind == ChatAttachmentKind::Image);
            let incompatible_kind = (attachment.kind == ChatAttachmentKind::Image
                && !self.attachments.is_empty())
                || (attachment.kind == ChatAttachmentKind::File && has_image);
            if incompatible_kind {
                self.notice = Some(
                    tr(
                        self.locale,
                        "message-composer.mixedAttachmentKinds",
                        "Envie imagens e arquivos em mensagens separadas.",
                    )
                    .to_string(),
                );
                cx.notify();
                return;
            }
            if !self
                .attachments
                .iter()
                .any(|existing| existing.path == attachment.path)
            {
                self.attachments.push(attachment);
            }
        } else {
            self.attachments.clear();
        }
        self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
        cx.notify();
        self.schedule_composer_draft_save(cx);
    }

    fn remove_attachment(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.attachments.len() {
            self.attachments.remove(index);
            self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
            self.schedule_composer_draft_save(cx);
            cx.notify();
        }
    }

    pub(crate) fn set_attachment_upload_progress(
        &mut self,
        client_message_id: &str,
        index: usize,
        loaded: u64,
        total: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(upload) = self.composer_attachment_upload.as_mut() else {
            return;
        };
        if upload.client_message_id != client_message_id || index >= upload.attachments.len() {
            return;
        }
        upload.progress = Some((index, loaded.min(total), total.max(1)));
        cx.notify();
    }

    fn remove_composer_attachment(&mut self, index: usize, cx: &mut Context<Self>) {
        let selected_chat_id = self.selected_chat_id().to_owned();
        let cancel_id = self
            .composer_attachment_upload
            .as_mut()
            .filter(|upload| {
                !upload.failed
                    && selected_chat_id.as_str() == upload.chat_id.as_str()
                    && index < upload.attachments.len()
            })
            .map(|upload| {
                upload.cancel_requested = true;
                upload.cancel_remove_index = Some(index);
                upload.progress = None;
                upload.client_message_id.clone()
            });
        if let Some(client_message_id) = cancel_id {
            self.emit(ChatAction::CancelMessageUpload { client_message_id });
            cx.notify();
            return;
        }
        if let Some(upload) = self.composer_attachment_upload.as_mut()
            && upload.failed
            && self.selected_chat_id.as_deref() == Some(upload.chat_id.as_str())
        {
            if index < upload.attachments.len() {
                upload.attachments.remove(index);
            }
            if upload.attachments.is_empty() {
                self.composer_attachment_upload = None;
            }
            cx.notify();
            return;
        }
        self.remove_attachment(index, cx);
    }

    fn set_file_drop_hovered(&mut self, hovered: bool, file_count: usize, cx: &mut Context<Self>) {
        let file_count = if hovered { file_count.max(1) } else { 0 };
        if self.file_drop_hovered == hovered && self.file_drop_count == file_count {
            return;
        }
        if hovered && !self.file_drop_hovered {
            self.file_drop_animation_generation =
                self.file_drop_animation_generation.wrapping_add(1);
        }
        self.file_drop_hovered = hovered;
        self.file_drop_count = file_count;
        cx.notify();
    }

    fn accept_dropped_paths(&mut self, dropped: &ExternalPaths, cx: &mut Context<Self>) {
        self.set_file_drop_hovered(false, 0, cx);
        let paths = dropped.paths();
        if paths.is_empty() {
            return;
        }
        for path in paths {
            self.set_attachment_path(Some(path.to_string_lossy().into_owned()), cx);
        }
    }

    fn render_file_drop_overlay(&self) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let (heading, detail) = (
            tr(locale, "message-composer.dropTitle", "Solte para anexar"),
            tr(
                locale,
                "message-composer.dropHint",
                "Os arquivos ficarão prontos no campo de mensagem.",
            ),
        );
        div()
            .id("chat-file-drop-overlay")
            .absolute()
            .inset(px(9.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(12.))
            .border_2()
            .border_color(rgb(theme.brand))
            .bg(theme.color("brandWash"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .max_w(px(330.))
                    .px(px(24.))
                    .py(px(20.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(theme.color("surface1"))
                    .child(
                        div()
                            .size(px(46.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme.color("brandWash"))
                            .child(crate::ui::assets::fluent_icon(
                                "ArrowUploadRegular",
                                "brand",
                                22.,
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(heading),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(detail),
                    ),
            )
            .with_animation(
                (
                    "chat-file-drop-overlay",
                    self.file_drop_animation_generation,
                ),
                Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                |element, progress| element.opacity(progress),
            )
            .into_any_element()
    }
    pub fn set_outgoing_mentions(&mut self, mentions: Vec<ChatMention>, cx: &mut Context<Self>) {
        self.outgoing_mentions = mentions;
        self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
        cx.notify();
        self.schedule_composer_draft_save(cx);
    }
    pub fn set_selected_chat(&mut self, chat_id: Option<String>) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.set_selected_chat");
        if self.selected_chat_title_override.is_some()
            && chat_id
                .as_deref()
                .is_none_or(|chat_id| Some(chat_id) == self.selected_chat_id.as_deref())
        {
            return;
        }
        self.selected_chat_title_override = None;
        let previous = self.selected_chat_id.clone();
        self.projection_chat_id = chat_id.clone();
        if !chat_id
            .as_deref()
            .is_some_and(|chat_id| self.hidden_chat_ids.contains(chat_id))
        {
            self.selected_chat_id = chat_id;
        } else if self
            .selected_chat_id
            .as_deref()
            .map_or(true, |id| self.hidden_chat_ids.contains(id))
        {
            self.selected_chat_id = self
                .conversations
                .first()
                .map(|conversation| conversation.chat_id.clone());
        }
        if self.selected_chat_id != previous {
            let selected = self.selected_chat_id().to_owned();
            self.requested_pinned_chats.remove(&selected);
            self.capture_read_boundary(&selected);
            self.call_menu_open = false;
            self.call_menu_anchor = None;
            self.composer_draft_save_generation =
                self.composer_draft_save_generation.wrapping_add(1);
            if let Some(previous) = previous.as_deref() {
                self.persist_composer_draft_for(previous);
            }
            self.pending_quote = None;
            self.pending_center_message = None;
            self.pending_message_anchor = None;
            self.message_hovered_index = None;
            self.message_hover_dismiss_task = None;
            self.message_reaction_hover_regions = [None; 2];
            self.reaction_hovered_emoji = None;
            self.reaction_picker_message_index = None;
            self.reaction_picker_message_id = None;
            self.reaction_picker_anchor = None;
            self.reaction_picker_anchor_message_index = None;
            self.reaction_picker_anchor_from_chip = None;
            self.messages.clear();
            if !self.authenticated
                && let Some(chat_id) = &self.selected_chat_id
            {
                self.messages = self.local_message_history.get(chat_id).to_vec();
            }
            self.message_scroll_handle.sync(&self.messages);
            self.message_snapshot_chat_id = None;
            self.showing_message_context = false;
            self.has_more_older_messages = false;
            self.has_more_newer_messages = false;
            self.loading_older_messages = false;
            self.loading_newer_messages = false;
            self.continue_older_history_while_near_top = false;
            self.members.clear();
            self.draft.clear();
            self.quoted_reply = None;
            self.attachments.clear();
            self.outgoing_mentions.clear();
            self.important_draft = false;
            self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
            self.mention_query = None;
            self.mention_candidates.clear();
            self.pending_mention_choice = None;
            self.pending_composer_selection = Some(0..0);
            self.composer_emoji_open = false;
            self.composer_gif_search_revision = self.composer_gif_search_revision.wrapping_add(1);
            self.composer_sticker_search_revision =
                self.composer_sticker_search_revision.wrapping_add(1);
            self.composer_gif_results = ComposerMediaSearchState::Idle;
            self.composer_sticker_results = ComposerMediaSearchState::Idle;
            self.emit(ChatAction::CancelComposerMediaSearch { kind: None });
            self.attachment_menu_open = false;
            self.selected_tab = "chat".into();
            self.conversation_search_open = false;
            self.conversation_search_text.clear();
            self.clear_conversation_search_page();
            self.notice = None;
            self.restore_composer_draft_for_selected();
        }
    }
    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }
    pub(crate) fn has_visible_conversations(&self) -> bool {
        !self.conversations.is_empty()
    }
    pub fn set_issue(&mut self, issue: Option<String>) {
        self.issue = issue;
    }
    pub fn set_notice(&mut self, notice: impl Into<String>, cx: &mut Context<Self>) {
        self.notice = Some(notice.into());
        cx.notify();
    }

    pub(crate) fn apply_chat_feature_update(&mut self, update: &str, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.apply_chat_feature_update");
        let Ok(update) = serde_json::from_str::<serde_json::Value>(update) else {
            return;
        };
        let kind = update
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let chat_id = update
            .get("chatId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if chat_id != self.selected_chat_id() {
            return;
        }
        match kind {
            "pins" => {
                if let Some(preview) = update.get("preview").filter(|preview| preview.is_object()) {
                    let field = |key| {
                        preview
                            .get(key)
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_owned()
                    };
                    self.pinned_message_previews.insert(
                        chat_id.to_owned(),
                        (field("id"), field("author"), field("body"), field("date")),
                    );
                } else if update
                    .get("ids")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(Vec::is_empty)
                {
                    self.pinned_message_previews.remove(chat_id);
                }
                if let Some(ids) = update.get("ids").and_then(serde_json::Value::as_array) {
                    if self
                        .pinned_message_previews
                        .get(chat_id)
                        .is_some_and(|preview| {
                            !ids.iter().any(|id| id.as_str() == Some(preview.0.as_str()))
                        })
                    {
                        self.pinned_message_previews.remove(chat_id);
                    }
                    self.pinned_message_keys.insert(
                        chat_id.to_owned(),
                        ids.iter()
                            .filter_map(|id| id.as_str().map(str::to_owned))
                            .collect(),
                    );
                }
            }
            "translation" => {
                let message_id = update
                    .get("messageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let key = translation_state_key(chat_id, message_id);
                self.translations_loading.remove(&key);
                if let Some(content_json) = update
                    .get("contentJson")
                    .and_then(serde_json::Value::as_str)
                {
                    self.translated_messages.insert(
                        key,
                        MessageTranslationState {
                            content_json: content_json.to_owned(),
                            show_translation: true,
                        },
                    );
                } else {
                    self.notice = Some(
                        tr(
                            self.locale,
                            "message-translation.failed",
                            "Não foi possível traduzir esta mensagem.",
                        )
                        .to_string(),
                    );
                }
            }
            "assistant" => {
                self.assistant_busy = false;
                self.assistant_prompt = update
                    .get("prompt")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                self.assistant_answer = update
                    .get("answer")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                self.assistant_issue = update
                    .get("issue")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                self.assistant_panel_open = true;
            }
            _ => return,
        }
        cx.notify();
    }

    fn request_message_translation(&mut self, message_id: String, cx: &mut Context<Self>) {
        let chat_id = self.selected_chat_id().to_owned();
        if message_id.is_empty() || !self.authenticated || chat_id.starts_with("local:") {
            return;
        }
        let key = translation_state_key(&chat_id, &message_id);
        if !self.translations_loading.insert(key) {
            return;
        }
        let target_language = translation_language_code(self.locale.code());
        self.emit(ChatAction::TranslateMessage {
            chat_id,
            message_id,
            target_language,
        });
        cx.notify();
    }

    fn toggle_message_translation(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let key = translation_state_key(self.selected_chat_id(), message_id);
        if let Some(translation) = self.translated_messages.get_mut(&key) {
            translation.show_translation = !translation.show_translation;
            cx.notify();
        }
    }

    fn submit_assistant_prompt(&mut self, prompt: &str, cx: &mut Context<Self>) {
        let chat_id = self.selected_chat_id().to_owned();
        if !self.authenticated || chat_id.starts_with("local:") || self.assistant_busy {
            return;
        }
        self.assistant_panel_open = true;
        self.assistant_busy = true;
        self.assistant_issue = None;
        self.assistant_answer.clear();
        self.assistant_prompt = prompt.to_owned();
        self.emit(ChatAction::AskChatAssistant {
            chat_id,
            prompt: prompt.to_owned(),
        });
        cx.notify();
    }

    fn request_composer_assistant(&mut self, mode: &str, cx: &mut Context<Self>) {
        let draft = self.draft.trim();
        if draft.is_empty() {
            return;
        }
        let instruction = match mode {
            "proofread" => {
                "Proofread this draft in its original language. Preserve its meaning and return only the corrected message."
            }
            "adjust" => {
                "Adjust the tone of this draft to be warmer and more concise, in its original language. Preserve its meaning and return only the revised message."
            }
            _ => {
                "Rewrite this draft to improve clarity in its original language. Preserve its meaning and return only the revised message."
            }
        };
        self.submit_assistant_prompt(&format!("{instruction}\n\nDraft:\n{draft}"), cx);
    }
    pub fn set_chat_catalog_state(
        &mut self,
        has_more: bool,
        loading_more: bool,
        cx: &mut Context<Self>,
    ) {
        let page_finished = self.loading_more_chats && !loading_more;
        let page_added_rows =
            self.conversation_catalog.len() > self.chat_list_count_at_last_load_request;
        let should_check_end = has_more
            && !loading_more
            && ((!self.has_more && has_more)
                || (page_finished && (page_added_rows || self.unread_only)));
        self.has_more = has_more;
        self.loading_more_chats = loading_more;
        if !has_more {
            self.chat_list_end_check_generation =
                self.chat_list_end_check_generation.wrapping_add(1);
        } else if should_check_end {
            self.schedule_chat_list_end_check(cx);
        }
        self.resolve_pending_mention_conversation(cx);
    }
    pub fn set_show_previews(&mut self, show: bool) {
        self.show_previews = show;
    }
    pub fn selected_chat_id(&self) -> &str {
        self.selected_chat_id.as_deref().unwrap_or("")
    }
    pub(crate) fn read_overrides(&self) -> &HashMap<String, String> {
        &self.read_overrides
    }
    pub fn selected_chat_title(&self) -> &str {
        self.selected_chat_id
            .as_deref()
            .and_then(|id| self.conversations.iter().find(|c| c.chat_id == id))
            .map(|chat| chat.title.as_str())
            .or(self.selected_chat_title_override.as_deref())
            .unwrap_or("")
    }
    pub(crate) fn set_search_chat_title(&mut self, title: Option<String>) {
        // A cached search can find conversations outside the current catalog page.
        if self.selected_chat_title().is_empty() {
            self.selected_chat_title_override = title.filter(|title| !title.trim().is_empty());
        }
    }
    pub fn conversation_search_query(&self) -> &str {
        &self.conversation_search_text
    }
    pub fn active_message_window(&self, chat_id: &str) -> &[ChatMessage] {
        if self.hidden_chat_ids.contains(chat_id) || self.cleared_history_ids.contains(chat_id) {
            &[]
        } else if chat_id == self.selected_chat_id() {
            &self.messages
        } else {
            self.local_message_history.get(chat_id)
        }
    }

    pub(crate) fn message_window_memory(&self) -> (usize, usize) {
        let count = self.messages.len();
        let bytes = self.messages.iter().map(ChatMessage::estimated_bytes).sum();
        (count, bytes)
    }

    fn remember_local_messages(&mut self, chat_id: &str, incoming: &[ChatMessage]) {
        if !self.authenticated && !chat_id.is_empty() && !incoming.is_empty() {
            self.local_message_history.upsert(chat_id, incoming);
        }
    }
    fn apply_message_overrides_for(&self, chat_id: &str, message: &mut ChatMessage) {
        let key = (chat_id.to_owned(), message_projection_key(message));
        if let Some(reaction) = self.reaction_overrides.get(&key) {
            message.reaction = reaction.clone();
        }
        if let Some(Some(replacement)) = self
            .local_message_overrides
            .get(chat_id)
            .and_then(|overrides| overrides.get(&key.1))
        {
            *message = replacement.clone();
        }
    }
    fn apply_local_message_overrides(
        &self,
        chat_id: &str,
        mut messages: Vec<ChatMessage>,
        include_unmatched: bool,
    ) -> Vec<ChatMessage> {
        let Some(overrides) = self.local_message_overrides.get(chat_id) else {
            return messages;
        };
        for (key, replacement) in overrides {
            match replacement {
                Some(replacement) => {
                    if let Some(existing) = messages
                        .iter_mut()
                        .find(|message| message_projection_key(message) == *key)
                    {
                        *existing = replacement.clone();
                    } else if include_unmatched {
                        messages.push(replacement.clone());
                    }
                }
                None => messages.retain(|message| message_projection_key(message) != *key),
            }
        }
        messages
    }
    /// QML `MessageImageTile` asks the backend for each protected source when
    /// its tile is created. The shell requests sources for the selected page
    /// only, so pages appended by older/newer pagination request their own
    /// protected sources here through the existing `LoadMessageImage` intent.
    fn request_protected_message_images(&self, chat_id: &str, messages: &[ChatMessage]) {
        if !self.authenticated || chat_id.is_empty() || chat_id.starts_with("local:") {
            return;
        }
        for message in messages {
            let content = message_content_view::MessageContentView {
                theme: self.theme,
                locale: self.locale,
                body: message.body.clone(),
                message_id: message.id.clone(),
                current_user_id: self.current_user_id.clone(),
                selection_width: 1.,
                content_json: message.content_json.clone(),
                outgoing: message.mine,
                attachment_names: Vec::new(),
                quote: None,
                edited: false,
                format_bold_markdown: false,
                card_input_values: Default::default(),
                card_input_fields: Default::default(),
                card_busy: Default::default(),
                card_action_notes: Default::default(),
                card_local_state: Default::default(),
                card_choice_results: Default::default(),
                card_choice_queries: Default::default(),
            };
            for request in content.protected_image_requests(chat_id) {
                self.emit(ChatAction::LoadMessageImage {
                    request,
                    retry: false,
                });
            }
            let mut requested_hosted_ids = HashSet::new();
            for hosted_id in message
                .reactions
                .iter()
                .filter_map(|reaction| reaction.custom_content_id.as_deref())
                .filter(|hosted_id| !hosted_id.trim().is_empty())
            {
                if requested_hosted_ids.insert(hosted_id) {
                    self.emit(ChatAction::LoadMessageImage {
                        request: ProtectedMessageImageRequest {
                            chat_id: chat_id.to_owned(),
                            message_id: message.id.clone(),
                            source_kind: "hosted".to_owned(),
                            source_value: hosted_id.to_owned(),
                        },
                        retry: false,
                    });
                }
            }
        }
    }
    fn emit(&self, action: ChatAction) {
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
    }
    fn request_unknown_unread_states(&self) {
        self.request_unread_states(false);
    }
    fn refresh_unread_states(&self) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.refresh_unread_states");
        self.request_unread_states(true);
    }
    fn request_unread_states(&self, include_known: bool) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.request_unread_states");
        let chat_ids = self
            .conversation_catalog
            .iter()
            .filter(|conversation| {
                !conversation.chat_id.starts_with("local:")
                    && !conversation.provider_hidden
                    && conversation.chat_id != "48:notes"
                    && conversation.chat_id != "48:notifications"
                    && !conversation
                        .chat_id
                        .to_ascii_lowercase()
                        .ends_with("@thread.tacv2")
                    && !self.hidden_chat_ids.contains(&conversation.chat_id)
                    && !self.backend_hidden_chat_ids.contains(&conversation.chat_id)
                    && (include_known || !conversation.unread_known)
                    && !self.read_overrides.contains_key(&conversation.chat_id)
            })
            .take(200)
            .map(|conversation| conversation.chat_id.clone())
            .collect::<Vec<_>>();
        if !chat_ids.is_empty() {
            self.emit(ChatAction::LoadUnreadStates { chat_ids });
        }
    }

    fn chat_section_visible_count(&self, section_id: &str, total: usize) -> usize {
        if matches!(section_id, "system:channels" | "system:hidden-teams") {
            return total;
        }
        total.min(
            self.chat_section_row_limits
                .get(section_id)
                .copied()
                .unwrap_or(CHAT_SECTION_PAGE_SIZE),
        )
    }

    fn close_chatlist_filter(&mut self, cx: &mut Context<Self>) {
        self.chatlist_filter_visible = false;
        self.filter_text.clear();
        self.chatlist_filter_focus_pending = false;
        self.chatlist_search_focus_pending = true;
        if let Some(input) = self.chatlist_filter_input.clone() {
            input.update(cx, |field, field_cx| {
                field.set_text(String::new(), field_cx)
            });
        }
        cx.notify();
    }

    fn ensure_chatlist_filter_input(&mut self, cx: &mut Context<Self>) -> Entity<TeamTextField> {
        if self.chatlist_filter_input.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let initial_text = self.filter_text.clone();
            let change_view = cx.entity().downgrade();
            let cancel_view = change_view.clone();
            self.chatlist_filter_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "chat-list.filterByName",
                    "Filtrar por nome de pessoa ou chat",
                    initial_text,
                    None,
                    32.,
                    rgb(theme.surface2),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = change_view.upgrade() {
                            view.update(app, |this, cx| {
                                this.filter_text = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("chat-list-name-filter-input")
                .with_style(12., false)
                .with_horizontal_insets(12., 12.)
                .with_cancel_handler(move |app| {
                    if let Some(view) = cancel_view.upgrade() {
                        view.update(app, |this, cx| this.close_chatlist_filter(cx));
                    }
                })
            }));
        }
        let input = self
            .chatlist_filter_input
            .clone()
            .expect("chatlist filter input initialized");
        let text = self.filter_text.clone();
        let theme = self.theme;
        let locale = self.locale;
        let placeholder = tr(
            locale,
            "chat-list.filterByName",
            "Filtrar por nome de pessoa ou chat",
        )
        .to_string();
        input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.surface2), theme.line, field_cx);
            field.configure(true, None, Some(placeholder), field_cx);
            field.set_layout_metrics(32., 12., (12., 12.), 0., field_cx);
            if field.text != text {
                field.set_text(text, field_cx);
            }
        });
        input
    }

    fn normalize_chatlist_filter(value: &str) -> String {
        value
            .trim()
            .nfd()
            .filter(|character| !unicode_normalization::char::is_combining_mark(*character))
            .flat_map(char::to_lowercase)
            .collect()
    }

    fn visible_indices(&self) -> Vec<usize> {
        let search = Self::normalize_chatlist_filter(&self.filter_text);
        self.conversations
            .iter()
            .enumerate()
            .filter_map(|(index, chat)| {
                let is_selected = self.selected_chat_id.as_deref() == Some(chat.chat_id.as_str());
                let matches_search = search.is_empty()
                    || Self::normalize_chatlist_filter(&chat.title).contains(&search);
                let matches_filter = match self.filter {
                    ChatFilter::Chats => true,
                    ChatFilter::Meetings => chat.meeting,
                } && (!self.unread_only
                    || (!chat.unread.is_empty() && !chat.muted));
                let matches_section_visibility = self.show_meeting_chats || !chat.meeting;
                (is_selected || (matches_search && matches_filter && matches_section_visibility))
                    .then_some(index)
            })
            .collect()
    }

    /// Close an open profile hover card because another surface is taking
    /// focus (for example, the full user profile dialog).
    pub fn dismiss_profile_hover(&mut self, cx: &mut Context<Self>) {
        self.profile_hover_avatar_chat_id = None;
        self.profile_hover_mention_anchor = None;
        self.profile_mention_hover_user = None;
        self.profile_hover_card_chat_id = None;
        self.profile_hover_generation = self.profile_hover_generation.wrapping_add(1);
        self.close_profile_hover_card(cx);
    }

    pub fn dismiss_profile_hover_for(&mut self, chat_id: &str, cx: &mut Context<Self>) {
        if self.profile_card_open_chat_id.as_deref() == Some(chat_id)
            || self.profile_card_visible_chat_id.as_deref() == Some(chat_id)
        {
            self.dismiss_profile_hover(cx);
        }
    }

    pub(super) fn set_message_mention_profile_hover(
        &mut self,
        user_id: String,
        display_name: String,
        hovered: bool,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let user_key = profile_user_key(&user_id);
        if user_key.is_empty() {
            return;
        }
        let chat = self
            .conversation_catalog
            .iter()
            .find(|chat| {
                !chat.group
                    && !chat.meeting
                    && !chat.is_team_channel
                    && crate::domain::message::same_user(&chat.profile_id, &user_id)
            })
            .map(|chat| chat.as_ref().clone());
        let card_id = chat
            .as_ref()
            .map(|chat| chat.chat_id.clone())
            .unwrap_or_else(|| MESSAGE_MENTION_PROFILE_CARD_ID.to_owned());
        if hovered {
            self.profile_hover_mention_anchor = Some((card_id.clone(), position));
            self.profile_mention_hover_user = chat
                .is_none()
                .then(|| (user_key.clone(), display_name.clone()));
            self.ensure_mention_profile_hover_card(chat.as_ref(), &user_key, &display_name, cx);
            self.request_profile_hover_details_for_user(&user_key);
        }
        self.schedule_profile_hover(card_id, false, hovered, cx);
    }

    fn ensure_mention_profile_hover_card(
        &mut self,
        chat: Option<&ConversationViewModel>,
        user_id: &str,
        fallback_name: &str,
        cx: &mut Context<Self>,
    ) {
        let card_id = chat
            .map(|chat| chat.chat_id.clone())
            .unwrap_or_else(|| MESSAGE_MENTION_PROFILE_CARD_ID.to_owned());
        let hover_profile = chat.map_or_else(
            || self.profile_hover_for_mention_user(user_id, fallback_name),
            |chat| self.profile_hover_for_chat(chat, fallback_name),
        );
        if let Some(card) = self.profile_cards.get(&card_id).cloned() {
            card.update(cx, |card, cx| card.set_profile(hover_profile, cx));
            return;
        }
        let has_conversation = !hover_profile.conversation_id.is_empty();
        let card_chat_id = card_id.clone();
        let card_chat_title = chat.map(|chat| chat.title.clone()).unwrap_or_default();
        let card_action_handler = self.action_handler.clone();
        let theme = self.theme;
        let locale = self.locale;
        let card = cx.new(move |_| {
            ChatProfileHoverCard::with_action_handler(theme, locale, hover_profile, move |intent| {
                let Some(handler) = card_action_handler.as_ref() else {
                    return;
                };
                match intent {
                    ChatProfileHoverCardIntent::ConversationRequested { .. } => {
                        if has_conversation {
                            handler(ChatAction::OpenChat {
                                chat_id: card_chat_id.clone(),
                                title: card_chat_title.clone(),
                            });
                        }
                    }
                    ChatProfileHoverCardIntent::QuickMessageRequested {
                        conversation_id,
                        message,
                    } => {
                        if has_conversation {
                            handler(ChatAction::SendQuickMessage {
                                conversation_id,
                                message,
                            });
                        }
                    }
                    ChatProfileHoverCardIntent::EmailRequested { email } => {
                        handler(ChatAction::EmailProfile { email });
                    }
                    ChatProfileHoverCardIntent::CopyEmailRequested { email } => {
                        handler(ChatAction::CopyProfileEmail { email });
                    }
                    ChatProfileHoverCardIntent::ProfileDetailsRequested { profile, .. } => {
                        handler(ChatAction::OpenProfile {
                            user_id: profile.id,
                            display_name: profile.display_name,
                        });
                    }
                    ChatProfileHoverCardIntent::DismissRequested => {
                        handler(ChatAction::DismissProfileHover {
                            chat_id: card_chat_id.clone(),
                        });
                    }
                }
            })
        });
        self.profile_cards.insert(card_id, card);
    }

    fn profile_hover_for_chat(
        &self,
        chat: &ConversationViewModel,
        fallback_name: &str,
    ) -> HoverProfile {
        let avatar_data = self.avatar_data.get(&chat.chat_id);
        let message_profile = self
            .message_avatar_profiles
            .get(&profile_user_key(&chat.profile_id));
        let presence = avatar_data
            .map(|avatar| avatar.presence.as_str())
            .filter(|presence| !presence.is_empty())
            .or_else(|| {
                message_profile
                    .map(|profile| profile.presence.as_str())
                    .filter(|presence| !presence.is_empty())
            })
            .unwrap_or(&chat.presence);
        let profile_details = self
            .profile_hover_details
            .get(&profile_user_key(&chat.profile_id))
            .map(|(details, _)| details);
        let (last_seen_text, working_hours_text, local_time, local_time_label) =
            profile_schedule_labels(
                self.locale,
                presence,
                avatar_data.and_then(|avatar| avatar.last_seen_at),
                profile_details,
            );
        let org_chart = profile_details.and_then(|details| details.get("orgChart"));
        let manager = org_chart.and_then(|value| value.get("manager"));
        let direct_reports = org_chart
            .and_then(|value| value.get("directReports"))
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|person| {
                let name = person.get("displayName")?.as_str()?.trim();
                (!name.is_empty()).then(|| {
                    (
                        name.to_owned(),
                        person
                            .get("jobTitle")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    )
                })
            })
            .collect::<Vec<_>>();
        let avatar_presence = presence.to_owned();
        HoverProfile {
            id: chat.profile_id.clone(),
            conversation_id: chat.chat_id.clone(),
            chat_title: chat.title.clone(),
            display_name: profile_details
                .and_then(|details| details.get("displayName"))
                .and_then(serde_json::Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| {
                    if fallback_name.trim().is_empty() {
                        &chat.title
                    } else {
                        fallback_name
                    }
                })
                .to_owned(),
            initials: if chat.initials.is_empty() {
                section_projection_initials(fallback_name)
            } else {
                chat.initials.clone()
            },
            tint: chat.tint,
            photo: avatar_data
                .and_then(|avatar| avatar.profile_photo.clone())
                .or_else(|| message_profile.and_then(|profile| profile.photo.clone())),
            presence: avatar_presence.clone(),
            presence_text: if avatar_presence.is_empty() {
                tr(
                    self.locale,
                    "profile-hover.presenceUnavailable",
                    "Presença indisponível",
                )
                .to_string()
            } else {
                tr(
                    self.locale,
                    &format!("presence.status.{avatar_presence}"),
                    &avatar_presence,
                )
                .to_string()
            },
            last_seen_text,
            working_hours_text,
            department: profile_details
                .and_then(|details| details.get("department"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            job_title: profile_details
                .and_then(|details| details.get("jobTitle"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            email: profile_details
                .and_then(|details| {
                    details
                        .get("mail")
                        .or_else(|| details.get("userPrincipalName"))
                })
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            local_time,
            local_time_label,
            status_message: profile_details
                .and_then(|details| details.get("statusMessage"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            out_of_office_message: profile_details
                .and_then(|details| details.get("outOfOfficeMessage"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            out_of_office: profile_details
                .and_then(|details| details.get("outOfOffice"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            work_location: profile_details
                .and_then(|details| details.get("workLocation"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            manager_name: manager
                .and_then(|person| person.get("displayName"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            manager_title: manager
                .and_then(|person| person.get("jobTitle"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            direct_reports,
            ..HoverProfile::default()
        }
    }

    pub(crate) fn modal_stack_ids(&self) -> Vec<crate::ui::shared::ModalId> {
        use crate::ui::shared::ModalId;

        let mut active = Vec::with_capacity(16);
        if self.remove_history_confirm_open {
            active.push(ModalId::ChatRemoveHistory);
        }
        if self.leave_chat_confirm_open {
            active.push(ModalId::ChatLeaveConversation);
        }
        if self.move_section_open {
            active.push(ModalId::ChatMoveSection);
        }
        if self.section_manager_open {
            active.push(ModalId::ChatSectionManager);
        }
        if self.members_open {
            active.push(ModalId::ChatMembers);
        }
        if self.pinned_messages_open {
            active.push(ModalId::ChatPinnedMessages);
        }
        if self.saved_messages_open {
            active.push(ModalId::ChatSavedMessages);
        }
        if self.mentions_open {
            active.push(ModalId::ChatMentions);
        }
        if self.forward_message.is_some() {
            active.push(ModalId::ChatForwardMessage);
        }
        if self.edit_message_key.is_some() {
            active.push(ModalId::ChatEditMessage);
        }
        if self.delete_message_key.is_some() {
            active.push(ModalId::ChatDeleteMessage);
        }
        if self.card_task_overlay.is_some() {
            active.push(ModalId::ChatCardTask);
        }
        if self.new_chat_open {
            active.push(ModalId::ChatNewConversation);
        }
        if self.rename_chat_open {
            active.push(ModalId::ChatRenameConversation);
        }
        active
    }

    pub(crate) fn dismiss_modal(&mut self, id: crate::ui::shared::ModalId, cx: &mut Context<Self>) {
        use crate::ui::shared::ModalId;

        match id {
            ModalId::ChatCardTask => self.close_adaptive_card_task_overlay(),
            ModalId::ChatRemoveHistory => self.remove_history_confirm_open = false,
            ModalId::ChatLeaveConversation => self.leave_chat_confirm_open = false,
            ModalId::ChatMoveSection => {
                self.move_section_open = false;
                self.move_section_target_id = None;
            }
            ModalId::ChatSectionManager => {
                self.section_manager_open = false;
                self.section_manager_rename_id = None;
                self.section_manager_delete_id = None;
                self.section_manager_issue = None;
            }
            ModalId::ChatMembers => {
                self.members_open = false;
                self.member_add_query.clear();
                if let Some(input) = &self.member_add_input {
                    input.update(cx, |field, cx| field.set_text(String::new(), cx));
                }
            }
            ModalId::ChatPinnedMessages => self.pinned_messages_open = false,
            ModalId::ChatSavedMessages => self.saved_messages_open = false,
            ModalId::ChatMentions => self.mentions_open = false,
            ModalId::ChatForwardMessage => {
                self.forward_message = None;
                self.forward_target_chat_id = None;
            }
            ModalId::ChatEditMessage => {
                self.edit_message_key = None;
                self.edit_message_draft.clear();
            }
            ModalId::ChatDeleteMessage => self.delete_message_key = None,
            ModalId::ChatNewConversation => {
                self.new_chat_open = false;
                self.new_chat_search_revision = self.new_chat_search_revision.wrapping_add(1);
                self.new_chat_search_busy = false;
            }
            ModalId::ChatRenameConversation => {
                self.rename_chat_open = false;
                self.rename_chat_name.clear();
            }
            _ => return,
        }
        cx.notify();
    }

    pub(crate) fn cached_profile_for_user(&self, user_id: &str) -> Option<HoverProfile> {
        let user_id = profile_user_key(user_id);
        if user_id.is_empty() {
            return None;
        }
        self.conversation_catalog
            .iter()
            .find(|chat| {
                !chat.group && !chat.meeting && profile_user_key(&chat.profile_id) == user_id
            })
            .map(|chat| self.profile_hover_for_chat(chat, &chat.title))
    }

    fn profile_hover_for_mention_user(&self, user_id: &str, fallback_name: &str) -> HoverProfile {
        let user_id = profile_user_key(user_id);
        let chat = ConversationViewModel {
            chat_id: user_id.clone(),
            title: fallback_name.to_owned(),
            initials: section_projection_initials(fallback_name),
            tint: self.theme.color_rgb("chatRowUnread"),
            profile_id: user_id,
            ..ConversationViewModel::default()
        };
        let mut profile = self.profile_hover_for_chat(&chat, fallback_name);
        profile.chat_title.clear();
        profile.conversation_id.clear();
        profile
    }

    fn close_profile_hover_card(&mut self, cx: &mut Context<Self>) {
        let Some(closing_chat_id) = self.profile_card_open_chat_id.take() else {
            return;
        };
        self.profile_card_visible_chat_id = Some(closing_chat_id.clone());
        self.profile_card_closing_chat_id = Some(closing_chat_id.clone());
        self.profile_card_animation_generation = self.profile_hover_generation;
        let close_generation = self.profile_card_animation_generation;
        cx.notify();
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(130))
                    .await;
                let _ =
                    view.update(cx, |this, cx| {
                        if this.profile_card_animation_generation == close_generation
                            && this.profile_card_closing_chat_id.as_deref()
                                == Some(closing_chat_id.as_str())
                            && this.profile_card_open_chat_id.is_none()
                        {
                            this.profile_card_visible_chat_id = None;
                            this.profile_card_closing_chat_id = None;
                            if this.profile_hover_mention_anchor.as_ref().is_some_and(
                                |(anchor_chat_id, _)| anchor_chat_id == &closing_chat_id,
                            ) {
                                this.profile_hover_mention_anchor = None;
                            }
                            if closing_chat_id == MESSAGE_MENTION_PROFILE_CARD_ID {
                                this.profile_mention_hover_user = None;
                            }
                            cx.notify();
                        }
                    });
            },
        )
        .detach();
    }

    fn schedule_profile_hover(
        &mut self,
        chat_id: String,
        card_target: bool,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if chat_id.is_empty() {
            return;
        }
        if card_target {
            if hovered {
                self.profile_hover_card_chat_id = Some(chat_id.clone());
            } else if self.profile_hover_card_chat_id.as_deref() == Some(chat_id.as_str()) {
                self.profile_hover_card_chat_id = None;
            }
        } else if hovered {
            self.profile_hover_avatar_chat_id = Some(chat_id.clone());
        } else if self.profile_hover_avatar_chat_id.as_deref() == Some(chat_id.as_str()) {
            self.profile_hover_avatar_chat_id = None;
        }

        self.profile_hover_generation = self.profile_hover_generation.wrapping_add(1);
        let generation = self.profile_hover_generation;
        let should_open = !card_target && hovered;
        if card_target && hovered {
            return;
        }
        let delay = if should_open { 260 } else { 210 };
        let reduce_motion = cx.reduce_motion();
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let opened = view
                    .update(cx, |this, cx| {
                        if this.profile_hover_generation != generation {
                            return false;
                        }
                        if should_open
                            && this.profile_hover_avatar_chat_id.as_deref()
                                == Some(chat_id.as_str())
                        {
                            this.profile_card_open_chat_id = Some(chat_id.clone());
                            this.profile_card_visible_chat_id = Some(chat_id.clone());
                            this.profile_card_closing_chat_id = None;
                            this.profile_card_animation_generation = generation;
                            this.profile_card_reveal_generation = generation;
                            this.profile_card_details_revealed = reduce_motion;
                            this.request_profile_hover_details_for_chat(&chat_id);
                            if this.profile_hover_card_chat_id.as_deref() != Some(chat_id.as_str())
                            {
                                this.profile_hover_card_chat_id = None;
                            }
                            cx.notify();
                            true
                        } else if this.profile_hover_avatar_chat_id.is_none()
                            && this.profile_hover_card_chat_id.is_none()
                        {
                            this.close_profile_hover_card(cx);
                            false
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !opened || reduce_motion {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(130))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.profile_card_reveal_generation == generation
                        && this.profile_card_open_chat_id.as_deref() == Some(chat_id.as_str())
                    {
                        this.profile_card_details_revealed = true;
                        cx.notify();
                    }
                });
            },
        )
        .detach();
    }

    fn begin_chat_row_press(
        &mut self,
        chat_id: String,
        position: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.chat_row_press_generation = self.chat_row_press_generation.wrapping_add(1);
        let generation = self.chat_row_press_generation;
        self.chat_row_pressed_chat_id = Some(chat_id.clone());
        self.chat_row_long_press_suppress_click = None;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                // Qt Quick's default press-and-hold interval is 800 ms.
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.chat_row_press_generation != generation
                        || this.chat_row_pressed_chat_id.as_deref() != Some(chat_id.as_str())
                    {
                        return;
                    }
                    this.context_menu_chat_id = Some(chat_id.clone());
                    this.context_menu_trigger_focus = None;
                    this.context_menu_from_header = false;
                    this.context_menu_position = position;
                    this.context_menu_anchor = Anchor::TopLeft;
                    this.context_menu_focus_pending = true;
                    this.context_menu_move_submenu_open = false;
                    this.context_menu_move_anchor = None;
                    this.context_menu_move_focus_pending = false;
                    this.context_menu_open = true;
                    this.chat_row_long_press_suppress_click = Some(chat_id.clone());
                    cx.notify();
                });
            },
        )
        .detach();
    }

    fn finish_chat_row_press(&mut self, chat_id: &str) {
        if self.chat_row_pressed_chat_id.as_deref() == Some(chat_id) {
            self.chat_row_pressed_chat_id = None;
            self.chat_row_press_generation = self.chat_row_press_generation.wrapping_add(1);
        }
    }

    fn begin_chat_row_drag(
        &mut self,
        chat_id: String,
        pointer_y: f32,
        row_y: f32,
        is_channel: bool,
    ) {
        if is_channel || self.section_manager_saving {
            return;
        }
        self.chat_row_drag = Some((chat_id, pointer_y, row_y));
        self.chat_row_drag_moved = false;
        self.chat_row_drag_suppress_click_for = None;
        self.chat_drop_target = None;
    }

    fn update_chat_row_drag(
        &mut self,
        pointer_y: f32,
        section_positions: &[(String, f32, f32)],
        cx: &mut Context<Self>,
    ) {
        let Some((chat_id, start_pointer_y, row_y)) = self.chat_row_drag.clone() else {
            return;
        };
        let delta_y = pointer_y - start_pointer_y;
        if !self.chat_row_drag_moved && delta_y.abs() < 8.0 {
            return;
        }
        if !self.chat_row_drag_moved {
            self.finish_chat_row_press(&chat_id);
            self.chat_row_long_press_suppress_click = None;
        }
        self.chat_row_drag_moved = true;
        let content_y = row_y + 18.0 + delta_y;
        let next_target = section_positions
            .iter()
            .find(|(_, top, height)| content_y >= *top && content_y <= *top + *height)
            .map(|(section_id, _, _)| section_id.clone())
            .filter(|section_id| self.section_accepts_chat_drop(section_id));
        if next_target != self.chat_drop_target {
            self.chat_drop_target = next_target;
            cx.notify();
        }
    }

    fn finish_chat_row_drag(&mut self, cx: &mut Context<Self>) {
        let Some((chat_id, _, _)) = self.chat_row_drag.take() else {
            return;
        };
        let moved = std::mem::replace(&mut self.chat_row_drag_moved, false);
        let target_id = self.chat_drop_target.take();
        if !moved {
            return;
        }
        self.chat_row_drag_suppress_click_for = Some(chat_id.clone());
        let suppressed_chat_id = chat_id.clone();
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.chat_row_drag_suppress_click_for.as_deref()
                        == Some(suppressed_chat_id.as_str())
                    {
                        this.chat_row_drag_suppress_click_for = None;
                        cx.notify();
                    }
                });
            },
        )
        .detach();
        if let Some(target_id) = target_id.filter(|target_id| {
            self.conversations
                .iter()
                .find(|chat| chat.chat_id == chat_id)
                .is_some_and(|chat| chat.section_id.as_ref() != target_id.as_str())
                && self.section_accepts_chat_drop(target_id)
        }) {
            self.move_chat_to_section(chat_id, target_id, cx);
        }
        cx.notify();
    }

    fn section_accepts_chat_drop(&self, section_id: &str) -> bool {
        self.chat_drop_section_kind(section_id).is_some()
    }

    fn chat_drop_section_kind(&self, section_id: &str) -> Option<String> {
        if let Some(section) = self
            .sections
            .iter()
            .find(|section| section.section_id == section_id)
        {
            return matches!(
                section.kind.as_str(),
                "favorites" | "conversations" | "custom"
            )
            .then(|| section.kind.clone());
        }
        (self.sections.is_empty() && section_id == "conversations")
            .then(|| "conversations".to_owned())
    }

    fn choose_chat(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(chat) = self.conversations.get(index) {
            let chat_id = chat.chat_id.clone();
            let title = chat.title.clone();
            let remote_chat = self.authenticated && !chat_id.starts_with("local:");
            if self.selected_chat_id.as_deref() == Some(chat_id.as_str())
                && self.selected_chat_title_override.is_none()
            {
                if self.unread_until_switch_chat_id.as_deref() == Some(chat_id.as_str()) {
                    return;
                }
                if remote_chat && !chat.unread.is_empty() {
                    self.mark_opened_chat_read(&chat_id);
                    self.emit(ChatAction::OpenChat { chat_id, title });
                    cx.notify();
                }
                return;
            }
            if let Some(previous_unread) = self.unread_until_switch_chat_id.take()
                && previous_unread != chat_id
            {
                self.mark_opened_chat_read(&previous_unread);
                self.emit(ChatAction::MarkRead {
                    chat_id: previous_unread,
                });
            }
            self.capture_read_boundary(&chat_id);
            if remote_chat {
                self.mark_opened_chat_read(&chat_id);
            }
            self.composer_draft_save_generation =
                self.composer_draft_save_generation.wrapping_add(1);
            if let Some(previous) = self.selected_chat_id.clone() {
                self.persist_composer_draft_for(&previous);
            }
            self.selected_chat_id = Some(chat_id.clone());
            self.selected_chat_title_override = None;
            self.messages = if self.authenticated {
                Vec::new()
            } else {
                self.local_message_history.get(&chat_id).to_vec()
            };
            self.message_scroll_handle.sync(&self.messages);
            self.message_snapshot_chat_id = None;
            self.showing_message_context = false;
            self.draft.clear();
            self.quoted_reply = None;
            self.attachments.clear();
            self.outgoing_mentions.clear();
            self.important_draft = false;
            self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
            self.mention_query = None;
            self.mention_candidates.clear();
            self.active_mention_index = 0;
            self.pending_mention_choice = None;
            self.pending_composer_selection = Some(0..0);
            self.has_more_older_messages = false;
            self.has_more_newer_messages = false;
            self.loading_older_messages = false;
            self.loading_newer_messages = false;
            self.continue_older_history_while_near_top = false;
            self.selected_tab = "chat".into();
            self.restore_composer_draft_for_selected();
            self.conversation_search_open = false;
            self.conversation_search_text.clear();
            self.clear_conversation_search_page();
            self.notice = None;
            self.emit(ChatAction::OpenChat { chat_id, title });
            cx.notify();
        }
    }
    /// Freeze the opening horizon before local or provider read updates advance
    /// it. A known missing horizon is also frozen: never invent a boundary.
    fn capture_read_boundary(&mut self, chat_id: &str) {
        if self.read_boundary_chat_id.as_deref() == Some(chat_id) {
            return;
        }
        let conversation = self
            .conversation_catalog
            .iter()
            .find(|chat| chat.chat_id == chat_id);
        let marker = conversation.map(|chat| chat.last_read_at.clone());
        self.read_boundary_chat_id = marker.as_ref().map(|_| chat_id.to_owned());
        self.message_scroll_handle
            .set_read_marker(marker.as_deref(), &self.messages);
    }

    /// Mirror AppWindow.qml::changeConversation's immediate UI update while
    /// the existing backend select_chat call confirms the read state.
    pub(crate) fn mark_opened_chat_read(&mut self, chat_id: &str) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.mark_opened_chat_read");
        self.capture_read_boundary(chat_id);
        self.read_overrides
            .insert(chat_id.to_owned(), String::new());
        if self.unread_until_switch_chat_id.as_deref() == Some(chat_id) {
            self.unread_until_switch_chat_id = None;
        }
        let contribution = if let Some(chat) = self
            .conversations
            .iter_mut()
            .find(|chat| chat.chat_id == chat_id)
        {
            let model = chat.model_mut();
            model.unread.clear();
            model.unread_known = true;
            model.mention = false;
            Some((chat.section_id.to_string(), chat.muted))
        } else {
            None
        };
        if let Some((section_id, muted)) = contribution {
            self.section_unread_index
                .upsert(chat_id, &section_id, false, muted);
        }
    }

    pub(crate) fn reconcile_chat_read_overrides(
        &mut self,
        cancel_all: bool,
        refreshed: &HashSet<String>,
    ) {
        if cancel_all {
            self.read_overrides.clear();
        } else {
            self.read_overrides
                .retain(|chat_id, _| !refreshed.contains(chat_id));
        }
    }
    fn request_more_chats(&mut self) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.request_more_chats");
        if !self.has_more || self.loading_more_chats {
            return;
        }
        self.chat_list_count_at_last_load_request = self.conversation_catalog.len();
        self.chat_list_end_check_generation = self.chat_list_end_check_generation.wrapping_add(1);
        self.loading_more_chats = true;
        self.emit(ChatAction::LoadMore);
        if self.unread_only {
            self.request_unknown_unread_states();
        }
    }
    fn on_chat_list_scroll_wheel(
        &mut self,
        _event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chat_list_scrollbar.activate();
        self.schedule_chat_list_end_check(cx);
        cx.notify();
    }

    fn schedule_chat_list_end_check(&mut self, cx: &mut Context<Self>) {
        self.chat_list_end_check_generation = self.chat_list_end_check_generation.wrapping_add(1);
        let generation = self.chat_list_end_check_generation;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                // Let GPUI commit the scroll offset and measure the list after
                // layout. Retry while the first chat snapshot is still being applied.
                for _ in 0..100 {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    let Some(done) = view
                        .update(cx, |view, cx| {
                            if view.chat_list_end_check_generation != generation
                                || !view.has_more
                                || view.loading_more_chats
                            {
                                return true;
                            }
                            if view.chat_list_scroll_handle.bounds().size.height > px(0.) {
                                view.load_chat_list_at_end();
                                cx.notify();
                                return true;
                            }
                            false
                        })
                        .ok()
                    else {
                        return;
                    };
                    if done {
                        return;
                    }
                }
            },
        )
        .detach();
    }

    fn load_chat_list_at_end(&mut self) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.load_chat_list_at_end");
        let offset = self.chat_list_scroll_handle.offset();
        let max_offset = self.chat_list_scroll_handle.max_offset();
        if self.has_more && max_offset.y + offset.y <= px(48.) {
            self.request_more_chats();
        }
    }
    fn wrap_composer_selection(&mut self, opening: &str, closing: &str, cx: &mut Context<Self>) {
        let selected = self
            .composer_input
            .as_ref()
            .map(|input| input.read(cx).selected_range())
            .unwrap_or_else(|| self.draft.len()..self.draft.len());
        let (start, end) = if selected.is_empty() {
            (selected.start, selected.end)
        } else {
            (
                selected.start.min(self.draft.len()),
                selected.end.min(self.draft.len()),
            )
        };
        let replacement = if start < end {
            self.draft[start..end].to_owned()
        } else {
            "texto".to_owned()
        };
        let old_text = self.draft.clone();
        let wrapped = format!("{opening}{replacement}{closing}");
        self.draft.replace_range(start..end, &wrapped);
        self.composer_format_markdown = true;
        self.sync_composer_text_with_undo(cx);
        self.outgoing_mentions =
            move_mention_ranges(&old_text, &self.draft, &self.outgoing_mentions);
        self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
        self.pending_composer_selection =
            Some(start + opening.len()..start + opening.len() + replacement.len());
        self.refresh_composer_mentions(
            start + opening.len() + replacement.len()..start + opening.len() + replacement.len(),
        );
        cx.notify();
        self.schedule_composer_draft_save(cx);
    }

    fn insert_composer_text(&mut self, insertion: &str, cx: &mut Context<Self>) {
        let selection = self
            .composer_input
            .as_ref()
            .map(|input| input.read(cx).selected_range())
            .unwrap_or_else(|| self.draft.len()..self.draft.len());
        let start = selection.start.min(self.draft.len());
        let end = selection.end.min(self.draft.len()).max(start);
        if !self.draft.is_char_boundary(start) || !self.draft.is_char_boundary(end) {
            return;
        }
        let old_text = self.draft.clone();
        self.draft.replace_range(start..end, insertion);
        self.composer_format_markdown = true;
        self.sync_composer_text_with_undo(cx);
        self.outgoing_mentions =
            move_mention_ranges(&old_text, &self.draft, &self.outgoing_mentions);
        let cursor = start + insertion.len();
        self.pending_composer_selection = Some(cursor..cursor);
        self.mention_query = None;
        self.mention_candidates.clear();
        self.active_mention_index = 0;
        self.close_composer_picker(cx);
        self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
        cx.notify();
        self.schedule_composer_draft_save(cx);
    }

    fn sync_composer_text_with_undo(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = self.composer_input.clone() {
            let draft = self.draft.clone();
            input.update(cx, |field, field_cx| {
                field.set_text_with_undo(draft, field_cx);
            });
        }
    }

    fn insert_composer_link(&mut self, cx: &mut Context<Self>) {
        let selection = self
            .composer_input
            .as_ref()
            .map(|input| input.read(cx).selected_range())
            .unwrap_or_else(|| self.draft.len()..self.draft.len());
        let start = selection.start.min(self.draft.len());
        let end = selection.end.min(self.draft.len()).max(start);
        if !self.draft.is_char_boundary(start) || !self.draft.is_char_boundary(end) {
            return;
        }
        let selected = self.draft[start..end].to_owned();
        let (replacement, selection_start, selection_end) = if selected.is_empty() {
            ("[texto](https://)".to_owned(), 1, 6)
        } else {
            let replacement = format!("[{selected}](https://)");
            let selection_start = selected.len() + 3;
            let selection_end = replacement.len() - 1;
            (replacement, selection_start, selection_end)
        };
        let old_text = self.draft.clone();
        self.draft.replace_range(start..end, &replacement);
        self.sync_composer_text_with_undo(cx);
        self.outgoing_mentions =
            move_mention_ranges(&old_text, &self.draft, &self.outgoing_mentions);
        self.pending_composer_selection = Some(start + selection_start..start + selection_end);
        self.mention_query = None;
        self.mention_candidates.clear();
        self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
        cx.notify();
        self.schedule_composer_draft_save(cx);
    }

    fn on_composer_draft_changed(&mut self, text: String, cx: &mut Context<Self>) {
        self.outgoing_mentions = move_mention_ranges(&self.draft, &text, &self.outgoing_mentions);
        let mut next_text = text;
        let mut alias_replaced = false;
        let cursor = next_text.len();
        if next_text.is_char_boundary(cursor) && next_text[..cursor].ends_with(':') {
            let alias_end = cursor - 1;
            if let Some(alias_start) = next_text[..alias_end].rfind(':') {
                let alias = next_text[alias_start + 1..alias_end].to_lowercase();
                let emoji = match alias.as_str() {
                    "smile" | "slightly_smiling_face" | "lächeln" | "laecheln" => Some("🙂"),
                    "grin" | "grinning" | "grinsen" => Some("😁"),
                    "laugh" | "laughing" | "joy" | "lachen" | "freude" => Some("😂"),
                    "wink" | "zwinker" | "zwinkern" => Some("😉"),
                    "heart" | "herz" => Some("❤️"),
                    "heart_eyes" | "herzaugen" => Some("😍"),
                    "thumbsup" | "+1" | "daumenhoch" => Some("👍"),
                    "thumbsdown" | "-1" | "daumenrunter" => Some("👎"),
                    "cry" | "weinen" | "traurig" => Some("😢"),
                    "sob" | "schluchzen" => Some("😭"),
                    "angry" | "mad" | "wütend" | "wuetend" => Some("😠"),
                    "thinking" | "denk" | "nachdenklich" => Some("🤔"),
                    "surprised" | "open_mouth" | "überrascht" | "ueberrascht" => Some("😮"),
                    "party" | "tada" | "partyhut" => Some("🎉"),
                    "pray" | "please" | "beten" | "bitte" => Some("🙏"),
                    "fire" | "feuer" => Some("🔥"),
                    "rocket" | "rakete" => Some("🚀"),
                    "check" | "white_check_mark" | "haken" => Some("✅"),
                    "rofl" | "rofln" => Some("🤣"),
                    _ => None,
                };
                if let Some(emoji) = emoji {
                    let old_text = next_text.clone();
                    next_text.replace_range(alias_start..cursor, emoji);
                    self.outgoing_mentions =
                        move_mention_ranges(&old_text, &next_text, &self.outgoing_mentions);
                    let next_cursor = alias_start + emoji.len();
                    self.pending_composer_selection = Some(next_cursor..next_cursor);
                    alias_replaced = true;
                }
            }
        }
        self.draft = next_text;
        if !alias_replaced {
            self.pending_composer_selection = None;
        }
        self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
        cx.notify();
        self.schedule_composer_draft_save(cx);
    }

    fn stored_composer_draft(&self) -> StoredComposerDraft {
        StoredComposerDraft {
            body: self.draft.clone(),
            mentions: self.outgoing_mentions.clone(),
            quote: self.quoted_reply.clone(),
            attachments: self.attachments.clone(),
            important: self.important_draft,
        }
    }

    fn persist_composer_draft_for(&mut self, chat_id: &str) {
        if chat_id.is_empty() {
            return;
        }
        let draft = self.stored_composer_draft();
        let payload_json = if draft.is_empty() {
            self.composer_draft_cache.remove(chat_id);
            None
        } else {
            self.composer_draft_cache
                .insert(chat_id.to_owned(), draft.clone());
            serde_json::to_string(&draft).ok()
        };
        self.emit(ChatAction::SaveComposerDraft {
            chat_id: chat_id.to_owned(),
            payload_json,
        });
        self.reproject_conversations();
    }

    fn schedule_composer_draft_save(&mut self, cx: &mut Context<Self>) {
        if self.selected_chat_id().is_empty() {
            return;
        }
        self.composer_draft_save_generation = self.composer_draft_save_generation.wrapping_add(1);
        let generation = self.composer_draft_save_generation;
        let view = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = view.update(cx, |this, _| {
                if this.composer_draft_save_generation == generation {
                    let chat_id = this.selected_chat_id().to_owned();
                    this.persist_composer_draft_for(&chat_id);
                }
            });
        })
        .detach();
    }

    fn schedule_message_after(&mut self, delay: chrono::Duration, cx: &mut Context<Self>) {
        self.schedule_message_at(chrono::Utc::now() + delay, cx);
    }

    fn schedule_message_tomorrow_morning(&mut self, cx: &mut Context<Self>) {
        let now = Local::now();
        let Some(tomorrow) = now.date_naive().succ_opt() else {
            return;
        };
        let Some(local_time) = tomorrow.and_hms_opt(9, 0, 0) else {
            return;
        };
        let send_at = Local
            .from_local_datetime(&local_time)
            .earliest()
            .unwrap_or(now + chrono::Duration::days(1));
        self.schedule_message_at(send_at.with_timezone(&chrono::Utc), cx);
    }

    fn schedule_message_at(
        &mut self,
        send_at: chrono::DateTime<chrono::Utc>,
        cx: &mut Context<Self>,
    ) {
        let chat_id = self.selected_chat_id().to_owned();
        if self.schedule_send_busy {
            return;
        }
        if !self.authenticated || chat_id.is_empty() || chat_id.starts_with("local:") {
            self.notice = Some(
                tr(
                    self.locale,
                    "message-composer.scheduleRequiresAccount",
                    "Entre em uma conversa conectada para programar o envio.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        if self.draft.trim().is_empty() {
            return;
        }
        let draft_blocks = crate::domain::message_content::compose_markdown_blocks(&self.draft);
        let contains_image = crate::domain::message_content::MessageContent {
            blocks: draft_blocks,
            ..Default::default()
        }
        .leaf_blocks()
        .any(|block| {
            matches!(
                block,
                crate::domain::message_content::MessageBlock::Image { .. }
            )
        });
        if !self.attachments.is_empty()
            || self.quoted_reply.is_some()
            || !self.outgoing_mentions.is_empty()
            || contains_image
        {
            self.notice = Some(
                tr(
                    self.locale,
                    "message-composer.scheduleTextOnly",
                    "O envio programado aceita texto e formatação por enquanto.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        if chat_id.starts_with("team-channel:") {
            self.notice = Some(
                tr(
                    self.locale,
                    "message-composer.scheduleChatOnly",
                    "O envio programado está disponível em conversas de chat.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        self.schedule_send_busy = true;
        self.attachment_menu_open = false;
        self.emit(ChatAction::ScheduleMessage {
            chat_id,
            body: self.draft.clone(),
            send_at_ms: send_at.timestamp_millis(),
            display_name: self.current_user_display_name.clone(),
            draft_revision: self.composer_draft_revision,
        });
        cx.notify();
    }

    pub(crate) fn finish_scheduled_send(
        &mut self,
        chat_id: &str,
        draft_revision: u64,
        send_at_ms: i64,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.schedule_send_busy = false;
        match result {
            Ok(()) => {
                if self.selected_chat_id() == chat_id {
                    let time = Local
                        .timestamp_millis_opt(send_at_ms)
                        .single()
                        .map(|date_time| date_time.format("%d/%m %H:%M").to_string())
                        .unwrap_or_else(|| "--:--".to_owned());
                    self.notice = Some(format!(
                        "{} {}",
                        tr(
                            self.locale,
                            "message-composer.scheduledNotice",
                            "Mensagem programada para"
                        ),
                        time
                    ));
                }
                if self.selected_chat_id() == chat_id
                    && self.composer_draft_revision == draft_revision
                {
                    self.draft.clear();
                    self.quoted_reply = None;
                    self.attachments.clear();
                    self.outgoing_mentions.clear();
                    self.important_draft = false;
                    self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
                    self.composer_draft_save_generation =
                        self.composer_draft_save_generation.wrapping_add(1);
                    self.sync_composer_text_with_undo(cx);
                    self.pending_composer_selection = Some(0..0);
                    self.persist_composer_draft_for(chat_id);
                }
            }
            Err(issue) => self.set_message_issue(Some(issue), cx),
        }
        cx.notify();
    }

    fn restore_composer_draft_for_selected(&mut self) {
        let chat_id = self.selected_chat_id().to_owned();
        if chat_id.is_empty() {
            return;
        }
        self.composer_draft_selection_generation =
            self.composer_draft_selection_generation.wrapping_add(1);
        let selection_generation = self.composer_draft_selection_generation;
        let draft_revision = self.composer_draft_revision;
        if let Some(draft) = self.composer_draft_cache.get(&chat_id).cloned() {
            self.draft = draft.body;
            self.outgoing_mentions = draft.mentions;
            self.quoted_reply = draft.quote;
            self.attachments = draft.attachments;
            self.important_draft = draft.important;
            self.pending_composer_selection = Some(self.draft.len()..self.draft.len());
            return;
        }
        self.emit(ChatAction::LoadComposerDraft {
            chat_id,
            selection_generation,
            draft_revision,
        });
    }

    pub(crate) fn apply_persisted_composer_draft(
        &mut self,
        chat_id: &str,
        selection_generation: u64,
        draft_revision: u64,
        payload_json: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.selected_chat_id() != chat_id
            || self.composer_draft_selection_generation != selection_generation
            || self.composer_draft_revision != draft_revision
        {
            return;
        }
        let draft = payload_json
            .and_then(|json| serde_json::from_str::<StoredComposerDraft>(json).ok())
            .unwrap_or_default();
        if draft.is_empty() {
            self.composer_draft_cache.remove(chat_id);
        } else {
            self.composer_draft_cache
                .insert(chat_id.to_owned(), draft.clone());
        }
        self.draft = draft.body;
        self.outgoing_mentions = draft.mentions;
        self.quoted_reply = draft.quote;
        self.attachments = draft.attachments;
        self.important_draft = draft.important;
        self.pending_composer_selection = Some(self.draft.len()..self.draft.len());
        self.reproject_conversations();
        cx.notify();
    }

    pub(crate) fn apply_persisted_composer_drafts(
        &mut self,
        drafts: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.apply_persisted_composer_drafts");
        for (chat_id, payload_json) in drafts {
            if let Ok(draft) = serde_json::from_str::<StoredComposerDraft>(&payload_json)
                && !draft.is_empty()
            {
                self.composer_draft_cache.insert(chat_id, draft);
            }
        }
        self.composer_drafts_loaded = true;
        self.reproject_conversations();
        cx.notify();
    }

    fn refresh_composer_mentions(&mut self, selection: Range<usize>) {
        let selected_chat_id = self.selected_chat_id().to_owned();
        let Some((query, term)) =
            mention_query_at_cursor(&self.draft, selection, &selected_chat_id)
                .filter(|_| self.attachments.is_empty())
        else {
            self.mention_query = None;
            self.mention_candidates.clear();
            self.active_mention_index = 0;
            return;
        };
        if self.mention_query.as_ref() != Some(&query) {
            self.active_mention_index = 0;
        }
        self.mention_query = Some(query);
        let needle = term.to_lowercase();
        let mut seen = HashSet::new();
        self.mention_candidates = self
            .members
            .iter()
            .filter(|member| {
                let user_id = normalize_chat_user_id(&member.user_id);
                let display_name = member.display_name.trim();
                !user_id.is_empty()
                    && !display_name.is_empty()
                    && seen.insert(user_id)
                    && display_name.to_lowercase().contains(&needle)
            })
            .take(8)
            .cloned()
            .collect();
        if self.active_mention_index >= self.mention_candidates.len() {
            self.active_mention_index = 0;
        }
    }

    fn handle_composer_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.to_ascii_lowercase();
        let modifiers = event.keystroke.modifiers;
        if (modifiers.control || modifiers.platform) && key == "v" && !modifiers.alt {
            let clipboard_image = cx.read_from_clipboard().and_then(|item| {
                item.entries().iter().find_map(|entry| match entry {
                    gpui::ClipboardEntry::Image(image)
                        if matches!(
                            image.format,
                            gpui::ImageFormat::Png
                                | gpui::ImageFormat::Jpeg
                                | gpui::ImageFormat::Gif
                                | gpui::ImageFormat::Webp
                        ) =>
                    {
                        Some((image.bytes.clone(), image.format.extension().to_owned()))
                    }
                    _ => None,
                })
            });
            if let Some((bytes, extension)) = clipboard_image {
                if bytes.len() > 8 * 1024 * 1024 {
                    self.notice = Some(
                        tr(
                            self.locale,
                            "message-composer.pastedImageTooLarge",
                            "A imagem colada deve ter até 8 MB.",
                        )
                        .to_string(),
                    );
                    cx.notify();
                } else {
                    self.emit(ChatAction::AttachClipboardImage { bytes, extension });
                }
                return true;
            }
            if let Some(clipboard_text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                match crate::domain::message_content::parse_clipboard_content(&clipboard_text) {
                    crate::domain::message_content::ClipboardPasteAction::JsonCode { pretty } => {
                        self.composer_snippets.push(ComposerCodeSnippet {
                            language: "json".to_owned(),
                            code: pretty,
                        });
                        cx.notify();
                        return true;
                    }
                    crate::domain::message_content::ClipboardPasteAction::Markdown { text } => {
                        self.composer_format_markdown = true;
                        self.insert_composer_text(&text, cx);
                        return true;
                    }
                    crate::domain::message_content::ClipboardPasteAction::PlainText(_) => {}
                }
            }
        }
        if modifiers.alt && key == "r" {
            let hovered_message = self.message_hovered_index.and_then(|index| {
                self.messages
                    .get(index)
                    .filter(|message| message.delivery_state != "deleted")
                    .map(|message| (index, message.clone()))
            });
            if let Some((_, message)) = self.message_for_action().or(hovered_message) {
                self.begin_quote_reply(&message, cx);
                cx.notify();
                return true;
            }
            if let Some(clipboard_text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                match crate::domain::message_content::parse_clipboard_content(&clipboard_text) {
                    crate::domain::message_content::ClipboardPasteAction::JsonCode { pretty } => {
                        self.composer_snippets.push(ComposerCodeSnippet {
                            language: "json".to_owned(),
                            code: pretty,
                        });
                        cx.notify();
                        return true;
                    }
                    crate::domain::message_content::ClipboardPasteAction::Markdown { text } => {
                        self.composer_format_markdown = true;
                        self.insert_composer_text(&text, cx);
                        return true;
                    }
                    crate::domain::message_content::ClipboardPasteAction::PlainText(_) => {}
                }
            }
        }
        if !modifiers.alt
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.shift
            && key == "up"
            && self.draft.is_empty()
        {
            if let Some(message) = self
                .messages
                .iter()
                .rev()
                .find(|message| message.mine && message.delivery_state == "sent")
                .cloned()
            {
                self.edit_message_key = Some(message_projection_key(&message));
                self.edit_message_draft = message.body;
                cx.notify();
                return true;
            }
            if let Some(clipboard_text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                match crate::domain::message_content::parse_clipboard_content(&clipboard_text) {
                    crate::domain::message_content::ClipboardPasteAction::JsonCode { pretty } => {
                        self.composer_snippets.push(ComposerCodeSnippet {
                            language: "json".to_owned(),
                            code: pretty,
                        });
                        cx.notify();
                        return true;
                    }
                    crate::domain::message_content::ClipboardPasteAction::Markdown { text } => {
                        self.composer_format_markdown = true;
                        self.insert_composer_text(&text, cx);
                        return true;
                    }
                    crate::domain::message_content::ClipboardPasteAction::PlainText(_) => {}
                }
            }
        }
        if modifiers.control || modifiers.platform {
            let shortcut = match (key.as_str(), modifiers.shift) {
                ("b", false) => Some(("**", "**")),
                ("i", false) => Some(("_", "_")),
                ("u", false) => Some(("<u>", "</u>")),
                ("x", true) => Some(("~~", "~~")),
                ("c", true) => Some(("`", "`")),
                ("=", true) | ("+", true) => Some(("<sup>", "</sup>")),
                ("=", false) => Some(("<sub>", "</sub>")),
                _ => None,
            };
            if let Some((opening, closing)) = shortcut {
                self.wrap_composer_selection(opening, closing, cx);
                return true;
            }
            if key == "k" && !modifiers.shift {
                self.insert_composer_link(cx);
                return true;
            }
            if let Some(clipboard_text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                match crate::domain::message_content::parse_clipboard_content(&clipboard_text) {
                    crate::domain::message_content::ClipboardPasteAction::JsonCode { pretty } => {
                        self.composer_snippets.push(ComposerCodeSnippet {
                            language: "json".to_owned(),
                            code: pretty,
                        });
                        cx.notify();
                        return true;
                    }
                    crate::domain::message_content::ClipboardPasteAction::Markdown { text } => {
                        self.composer_format_markdown = true;
                        self.insert_composer_text(&text, cx);
                        return true;
                    }
                    crate::domain::message_content::ClipboardPasteAction::PlainText(_) => {}
                }
            }
        }
        let Some(query) = self.mention_query.clone() else {
            return false;
        };
        if query.chat_id != self.selected_chat_id() {
            self.mention_query = None;
            self.mention_candidates.clear();
            return false;
        }
        match event.keystroke.key.as_str() {
            "down" if !self.mention_candidates.is_empty() => {
                self.active_mention_index =
                    (self.active_mention_index + 1) % self.mention_candidates.len();
                cx.notify();
                true
            }
            "up" if !self.mention_candidates.is_empty() => {
                self.active_mention_index =
                    (self.active_mention_index + self.mention_candidates.len() - 1)
                        % self.mention_candidates.len();
                cx.notify();
                true
            }
            "escape" => {
                self.mention_query = None;
                self.mention_candidates.clear();
                self.active_mention_index = 0;
                cx.notify();
                true
            }
            "enter" | "return"
                if !event.keystroke.modifiers.shift && !self.mention_candidates.is_empty() =>
            {
                let candidate = self.mention_candidates[self.active_mention_index].clone();
                self.pending_mention_choice = Some((query, candidate));
                self.mention_query = None;
                self.mention_candidates.clear();
                self.active_mention_index = 0;
                cx.notify();
                true
            }
            _ => false,
        }
    }

    fn apply_pending_mention_choice(&mut self, cx: &mut Context<Self>) {
        let Some((query, candidate)) = self.pending_mention_choice.take() else {
            return;
        };
        if query.chat_id != self.selected_chat_id()
            || query.start > query.end
            || query.end > self.draft.len()
            || !self.draft.is_char_boundary(query.start)
            || !self.draft.is_char_boundary(query.end)
        {
            return;
        }
        let inserted = format!("@{}", candidate.display_name);
        let old_text = self.draft.clone();
        self.draft
            .replace_range(query.start..query.end, &format!("{inserted} "));
        self.outgoing_mentions =
            move_mention_ranges(&old_text, &self.draft, &self.outgoing_mentions);
        self.outgoing_mentions.push(ChatMention {
            start: utf16_len(&old_text[..query.start]),
            length: utf16_len(&inserted),
            user_id: candidate.user_id,
        });
        self.outgoing_mentions.sort_by_key(|mention| mention.start);
        self.mention_query = None;
        self.mention_candidates.clear();
        self.active_mention_index = 0;
        self.pending_composer_selection = None;
        self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
        self.schedule_composer_draft_save(cx);
    }
    fn request_message_pages_if_needed(&mut self, from_scroll: bool) -> bool {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.request_message_pages_if_needed");
        if !self.authenticated || self.selected_chat_id().is_empty() || self.selected_tab != "chat"
        {
            return false;
        }
        let viewport_height = self
            .message_scroll_handle
            .list
            .viewport_bounds()
            .size
            .height
            / px(1.);
        let distance = (-self.message_scroll_handle.offset().y / px(1.)).max(0.);
        let chat_id = self.selected_chat_id().to_owned();
        let near_top =
            self.history_prefetch
                .observe(&chat_id, distance, viewport_height, from_scroll);
        if !near_top || !self.has_more_older_messages {
            self.continue_older_history_while_near_top = false;
        } else if from_scroll {
            self.continue_older_history_while_near_top = true;
        }
        if self.continue_older_history_while_near_top
            && self.has_more_older_messages
            && !self.loading_older_messages
            && !self.loading_newer_messages
            && near_top
            && let Some(oldest) = self.messages.first()
            && !oldest.created_at.is_empty()
            && !oldest.id.is_empty()
        {
            self.history_prefetch.begin();
            self.loading_older_messages = true;
            self.emit(ChatAction::LoadOlderMessages {
                chat_id: self.selected_chat_id().to_owned(),
                before_created_at: oldest.created_at.clone(),
                before_message_id: oldest.id.clone(),
            });
            return true;
        }
        if from_scroll
            && self.has_more_newer_messages
            && !self.loading_newer_messages
            && !self.loading_older_messages
            && is_near_message_list_bottom(&self.message_scroll_handle)
            && let Some(newest) = self.messages.last()
            && !newest.created_at.is_empty()
            && !newest.id.is_empty()
        {
            self.continue_older_history_while_near_top = false;
            self.loading_newer_messages = true;
            self.emit(ChatAction::LoadNewerMessages {
                chat_id: self.selected_chat_id().to_owned(),
                after_created_at: newest.created_at.clone(),
                after_message_id: newest.id.clone(),
            });
            return true;
        }
        false
    }
    fn send_draft(&mut self, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.send_draft");
        if self
            .composer_attachment_upload
            .as_ref()
            .is_some_and(|upload| !upload.failed)
        {
            return;
        }
        if let Some(upload) = self.composer_attachment_upload.take() {
            if self.attachments.is_empty() {
                self.attachments = upload.attachments;
            }
            if self.draft.trim().is_empty() {
                self.draft = upload.body;
            }
            if self.quoted_reply.is_none() {
                self.quoted_reply = upload.quote;
            }
            self.important_draft |= upload.important;
        }
        let body = if self.outgoing_mentions.is_empty() {
            self.draft.trim().to_owned()
        } else {
            self.draft.clone()
        };
        if body.is_empty() && self.attachments.is_empty() && self.composer_snippets.is_empty() {
            return;
        }
        let custom_emojis = self.organization_custom_emojis_in_text(&body);
        if !custom_emojis.is_empty() && !self.attachments.is_empty() {
            self.notice = Some(
                tr(
                    self.locale,
                    "message-composer.customEmojiWithAttachment",
                    "Envie os emojis personalizados da organização sem anexos nesta mensagem.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        if !self.attachments.is_empty() && !self.outgoing_mentions.is_empty() {
            self.notice = Some(
                tr(
                    self.locale,
                    "message-composer.mixedAttachmentKinds",
                    "Send images and files in separate messages.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        let chat_id = self.selected_chat_id().to_owned();
        if chat_id.is_empty() {
            self.notice = Some(
                tr(
                    self.locale,
                    "message-composer.selectConversation",
                    "Selecione uma conversa antes de enviar a mensagem.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        if self.authenticated && chat_id.starts_with("local:") {
            self.notice = Some(
                tr(
                    self.locale,
                    "message-composer.selectConversation",
                    "Selecione uma conversa antes de enviar a mensagem.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        self.cleared_history_ids.remove(&chat_id);
        self.reaction_overrides
            .retain(|(override_chat, _), _| override_chat != &chat_id);
        let important = self.important_draft;
        let format_markdown = self.composer_format_markdown;
        let snippets = std::mem::take(&mut self.composer_snippets);
        let attachments = std::mem::take(&mut self.attachments);
        let mentions = std::mem::take(&mut self.outgoing_mentions);
        let client_message_id = format!("local:{}", uuid::Uuid::new_v4());
        let created_at = chrono::Utc::now().to_rfc3339();
        let local_now = Local::now();
        let time = local_now.format("%H:%M").to_string();
        let date = local_now.format("%Y-%m-%d").to_string();
        let author = if self.current_user_display_name.trim().is_empty() {
            tr(self.locale, "chat-preview.you", "Você").to_string()
        } else {
            self.current_user_display_name.clone()
        };
        let initials = section_projection_initials(&author);
        let display_body = if body.is_empty() {
            if let Some(attachment) = attachments.first() {
                if attachments.len() == 1 {
                    format!("📎 {}", attachment.name)
                } else {
                    format!("📎 {} ({})", attachment.name, attachments.len())
                }
            } else if let Some(snippet) = snippets.first() {
                format!("</> {}", snippet.language)
            } else {
                String::new()
            }
        } else {
            body.clone()
        };
        let quote = self.quoted_reply.take();
        if self.authenticated
            && !attachments.is_empty()
            && attachments
                .iter()
                .all(|attachment| attachment.kind == ChatAttachmentKind::File)
        {
            self.composer_attachment_upload = Some(ComposerAttachmentUpload {
                chat_id: chat_id.clone(),
                client_message_id: client_message_id.clone(),
                body: body.clone(),
                quote: quote.clone(),
                important,
                attachments: attachments.clone(),
                progress: None,
                failed: false,
                cancel_requested: false,
                cancel_remove_index: None,
            });
        }
        let content_json = optimistic_content_json(
            &body,
            &mentions,
            &attachments,
            quote.as_ref(),
            format_markdown,
            &snippets,
        );
        self.messages.push(ChatMessage {
            id: client_message_id.clone(),
            created_at: created_at.clone(),
            sender_id: self.current_user_id.clone(),
            author,
            initials,
            tint: Theme::dark().avatar_palette_color(0),
            time: time.clone(),
            date,
            body: display_body.clone(),
            content_json,
            mine: true,
            important,
            urgent: false,
            reaction: None,
            reactions: Vec::new(),
            has_attachment: !attachments.is_empty(),
            delivery_state: if !attachments.is_empty() {
                "uploading".into()
            } else {
                "pending".into()
            },
            read_receipt_state: String::new(),
            edited: false,
        });
        let mut optimistic = self
            .messages
            .last()
            .cloned()
            .expect("just inserted message");
        let optimistic_preview = optimistic.sidebar_preview();
        let local_send = !self.authenticated;
        if local_send {
            if let Some(message) = self
                .messages
                .iter_mut()
                .find(|message| message.id == client_message_id)
            {
                message.delivery_state = "sent".into();
            }
            optimistic.delivery_state = "sent".into();
            self.remember_local_messages(&chat_id, &[optimistic]);
        } else {
            self.pending_send_contexts
                .insert(client_message_id.clone(), (chat_id.clone(), optimistic));
        }
        if let Some(conversation) = self
            .conversation_catalog
            .iter_mut()
            .find(|conversation| conversation.chat_id == chat_id)
        {
            let conversation = Arc::make_mut(conversation);
            conversation.preview = optimistic_preview;
            conversation.time = tr(self.locale, "chat-time.now", "agora").to_string();
            conversation.effective_activity_at = created_at;
        }
        self.reproject_conversations();
        if !local_send {
            self.emit(ChatAction::SendMessage {
                chat_id: chat_id.clone(),
                body,
                custom_emojis,
                client_message_id,
                mentions,
                important,
                attachments,
                quote,
                format_markdown,
                snippets,
            });
        }
        self.draft.clear();
        self.composer_format_markdown = true;
        self.quoted_reply = None;
        self.outgoing_mentions.clear();
        self.attachments.clear();
        self.important_draft = false;
        self.composer_draft_save_generation = self.composer_draft_save_generation.wrapping_add(1);
        self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
        self.persist_composer_draft_for(&chat_id);
        self.mention_query = None;
        self.mention_candidates.clear();
        self.active_mention_index = 0;
        self.formatting_open = false;
        self.close_composer_picker(cx);
        self.attachment_menu_open = false;
        self.message_scroll_handle.sync(&self.messages);
        self.message_scroll_handle.scroll_to_bottom();
        cx.notify();
    }
    fn on_member_add_query_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "backspace" {
            self.member_add_query.pop();
        } else if event.keystroke.key == "escape" {
            self.member_add_query.clear();
            cx.stop_propagation();
        } else if let Some(character) = event.keystroke.key_char.as_ref() {
            self.member_add_query.push_str(character);
        }
        cx.notify();
    }

    fn ensure_member_add_input(&mut self, cx: &mut Context<Self>) -> Entity<TeamTextField> {
        if self.member_add_input.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let initial_query = self.member_add_query.clone();
            let change_weak = cx.entity().downgrade();
            let submit_weak = change_weak.clone();
            self.member_add_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "chat-members.searchPlaceholder",
                    "Buscar por nome ou e-mail",
                    initial_query,
                    None,
                    34.,
                    rgb(theme.surface2),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.member_add_query = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("chat-member-add-query")
                .with_font_size(10.)
                .with_line_height(18.)
                .with_horizontal_padding(10.)
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_weak.upgrade() {
                        view.update(app, |this, cx| this.add_local_member(cx));
                    }
                })
            }));
        }
        let input = self
            .member_add_input
            .clone()
            .expect("member add input initialized");
        let query = self.member_add_query.clone();
        let theme = self.theme;
        let locale = self.locale;
        let placeholder = tr(
            locale,
            "chat-members.searchPlaceholder",
            "Buscar por nome ou e-mail",
        )
        .to_string();
        input.update(cx, |field, field_cx| {
            field.theme = theme;
            field.locale = locale;
            field.configure(true, None, Some(placeholder), field_cx);
            if field.text != query {
                field.set_text(query, field_cx);
            }
        });
        input
    }

    fn ensure_composer_media_search(&mut self, cx: &mut Context<Self>) -> Entity<TeamTextField> {
        if self.composer_media_search.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let initial_query = self.composer_picker_query.clone();
            let change_weak = cx.entity().downgrade();
            let tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
                "brand"
            } else if theme.is_dark {
                "muted"
            } else {
                "light"
            };
            self.composer_media_search = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "message-composer.searchAll",
                    "Buscar emojis, GIFs e figurinhas",
                    initial_query,
                    Some(128),
                    36.,
                    rgb(theme.surface2),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.update_composer_picker_query(text, cx);
                            });
                        }
                    },
                )
                .with_id("composer-rich-media-search")
                .with_font_size(12.)
                .with_line_height(20.)
                .with_horizontal_padding(10.)
                .with_prefix_icon("SearchRegular", tone, 15.)
            }));
        }
        let input = self
            .composer_media_search
            .clone()
            .expect("rich media search initialized");
        let query = self.composer_picker_query.clone();
        let theme = self.theme;
        let locale = self.locale;
        let placeholder_key = match self.composer_picker_tab {
            ComposerPickerTab::All => "message-composer.searchAll",
            ComposerPickerTab::Emoji => "message-composer.searchEmoji",
            ComposerPickerTab::Gif => "message-composer.searchGifs",
            ComposerPickerTab::Sticker => "message-composer.searchStickers",
        };
        let search_enabled = true;
        let placeholder =
            tr(locale, placeholder_key, "Buscar emojis, GIFs e figurinhas").to_string();
        input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.surface2), theme.line, field_cx);
            field.configure(search_enabled, None, Some(placeholder), field_cx);
            if field.text != query {
                field.set_text(query, field_cx);
            }
        });
        input
    }

    fn update_composer_picker_query(&mut self, query: String, cx: &mut Context<Self>) {
        let query = query.trim().to_owned();
        if self.composer_picker_query == query {
            return;
        }
        self.composer_picker_query = query.clone();
        self.composer_sticker_visible_count = 24;
        if !query.is_empty()
            && matches!(
                self.composer_picker_tab,
                ComposerPickerTab::All | ComposerPickerTab::Emoji
            )
        {
            self.request_organization_custom_emojis(false, cx);
        }
        let eligible_for_provider = query.is_empty() || query.chars().count() >= 2;
        for kind in [
            crate::domain::rich_media::RichMediaKind::Gif,
            crate::domain::rich_media::RichMediaKind::Sticker,
        ] {
            if eligible_for_provider && self.composer_tab_uses_media(kind) {
                self.request_composer_media(kind, &query, true, cx);
            } else {
                self.cancel_composer_media_search(kind);
            }
        }
        cx.notify();
    }

    fn composer_tab_uses_media(&self, kind: crate::domain::rich_media::RichMediaKind) -> bool {
        kind == crate::domain::rich_media::RichMediaKind::Gif
            && matches!(
                self.composer_picker_tab,
                ComposerPickerTab::All | ComposerPickerTab::Gif
            )
    }

    fn media_search_revision(&self, kind: crate::domain::rich_media::RichMediaKind) -> u64 {
        match kind {
            crate::domain::rich_media::RichMediaKind::Gif => self.composer_gif_search_revision,
            crate::domain::rich_media::RichMediaKind::Sticker => {
                self.composer_sticker_search_revision
            }
        }
    }

    fn bump_media_search_revision(
        &mut self,
        kind: crate::domain::rich_media::RichMediaKind,
    ) -> u64 {
        let revision = match kind {
            crate::domain::rich_media::RichMediaKind::Gif => &mut self.composer_gif_search_revision,
            crate::domain::rich_media::RichMediaKind::Sticker => {
                &mut self.composer_sticker_search_revision
            }
        };
        *revision = revision.wrapping_add(1);
        *revision
    }

    fn media_state_query(&self, kind: crate::domain::rich_media::RichMediaKind) -> Option<&str> {
        match kind {
            crate::domain::rich_media::RichMediaKind::Gif => match &self.composer_gif_results {
                ComposerMediaSearchState::Idle => None,
                ComposerMediaSearchState::Loading { query }
                | ComposerMediaSearchState::Loaded { query, .. }
                | ComposerMediaSearchState::Empty { query }
                | ComposerMediaSearchState::Error { query, .. } => Some(query.as_str()),
            },
            crate::domain::rich_media::RichMediaKind::Sticker => {
                match &self.composer_sticker_results {
                    ComposerMediaSearchState::Idle => None,
                    ComposerMediaSearchState::Loading { query }
                    | ComposerMediaSearchState::Loaded { query, .. }
                    | ComposerMediaSearchState::Empty { query }
                    | ComposerMediaSearchState::Error { query, .. } => Some(query.as_str()),
                }
            }
        }
    }

    fn request_composer_media(
        &mut self,
        kind: crate::domain::rich_media::RichMediaKind,
        query: &str,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if kind == crate::domain::rich_media::RichMediaKind::Sticker {
            return;
        }
        if !self.composer_emoji_open || !self.composer_tab_uses_media(kind) {
            return;
        }
        let query = query.trim();
        if !query.is_empty() && query.chars().count() < 2 {
            self.cancel_composer_media_search(kind);
            return;
        }
        if !force && self.media_state_query(kind) == Some(query) {
            return;
        }
        let revision = self.bump_media_search_revision(kind);
        match kind {
            crate::domain::rich_media::RichMediaKind::Gif => {
                self.composer_gif_results = ComposerMediaSearchState::Loading {
                    query: query.to_owned(),
                };
            }
            crate::domain::rich_media::RichMediaKind::Sticker => {
                self.composer_sticker_results = ComposerMediaSearchState::Loading {
                    query: query.to_owned(),
                };
            }
        }
        self.emit(ChatAction::SearchComposerMedia {
            query: query.to_owned(),
            language: self.locale.code().to_owned(),
            kind,
            revision,
        });
        cx.notify();
    }

    fn cancel_composer_media_search(&mut self, kind: crate::domain::rich_media::RichMediaKind) {
        self.bump_media_search_revision(kind);
        match kind {
            crate::domain::rich_media::RichMediaKind::Gif => {
                self.composer_gif_results = ComposerMediaSearchState::Idle;
            }
            crate::domain::rich_media::RichMediaKind::Sticker => {
                self.composer_sticker_results = ComposerMediaSearchState::Idle;
            }
        }
        self.emit(ChatAction::CancelComposerMediaSearch { kind: Some(kind) });
    }

    fn cancel_all_composer_media_searches(&mut self) {
        self.cancel_composer_media_search(crate::domain::rich_media::RichMediaKind::Gif);
        self.cancel_composer_media_search(crate::domain::rich_media::RichMediaKind::Sticker);
    }

    fn request_organization_custom_emojis(&mut self, force: bool, cx: &mut Context<Self>) {
        if !self.authenticated {
            self.composer_organization_emojis = ComposerMediaSearchState::Error {
                query: String::new(),
                issue: crate::errors::ui_issue_json("auth_required"),
            };
            return;
        }
        if !force
            && matches!(
                &self.composer_organization_emojis,
                ComposerMediaSearchState::Loading { .. } | ComposerMediaSearchState::Loaded { .. }
            )
        {
            return;
        }
        self.composer_organization_emoji_revision =
            self.composer_organization_emoji_revision.wrapping_add(1);
        let revision = self.composer_organization_emoji_revision;
        self.composer_organization_emojis = ComposerMediaSearchState::Loading {
            query: String::new(),
        };
        self.emit(ChatAction::LoadOrganizationCustomEmojis { revision });
        cx.notify();
    }

    pub(crate) fn organization_custom_emoji_load_is_current(&self, revision: u64) -> bool {
        self.authenticated && self.composer_organization_emoji_revision == revision
    }

    pub(crate) fn set_composer_organization_custom_emojis(
        &mut self,
        revision: u64,
        result: Result<Vec<crate::domain::rich_media::OrganizationCustomEmoji>, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.organization_custom_emoji_load_is_current(revision) {
            return;
        }
        self.composer_organization_emojis = match result {
            Ok(emojis) => {
                let items = emojis
                    .into_iter()
                    .map(|emoji| {
                        let format = if emoji.content_type == "image/gif" {
                            gpui::ImageFormat::Gif
                        } else {
                            gpui::ImageFormat::Png
                        };
                        let image =
                            Arc::new(gpui::Image::from_bytes(format, emoji.content_bytes.clone()));
                        OrganizationCustomEmojiTileModel { emoji, image }
                    })
                    .collect::<Vec<_>>();
                if items.is_empty() {
                    ComposerMediaSearchState::Empty {
                        query: String::new(),
                    }
                } else {
                    ComposerMediaSearchState::Loaded {
                        query: String::new(),
                        items,
                    }
                }
            }
            Err(issue) => ComposerMediaSearchState::Error {
                query: String::new(),
                issue,
            },
        };
        cx.notify();
    }

    fn organization_custom_emojis_in_text(
        &self,
        text: &str,
    ) -> Vec<crate::domain::rich_media::OrganizationCustomEmoji> {
        let ComposerMediaSearchState::Loaded { items, .. } = &self.composer_organization_emojis
        else {
            return Vec::new();
        };
        let mut selected = Vec::new();
        let mut total_bytes = 0usize;
        for item in items {
            let token = format!(":{}:", item.emoji.display_name);
            if !text.contains(&token) {
                continue;
            }
            let size = item.emoji.content_bytes.len();
            if selected.len() >= 32 || total_bytes.saturating_add(size) > 8 * 1024 * 1024 {
                break;
            }
            total_bytes += size;
            selected.push(item.emoji.clone());
        }
        selected
    }

    fn select_composer_picker_tab(&mut self, tab: ComposerPickerTab, cx: &mut Context<Self>) {
        if self.composer_picker_tab == tab {
            return;
        }
        self.composer_picker_tab = tab;
        if tab != ComposerPickerTab::Sticker {
            self.composer_sticker_category = None;
        }
        self.composer_sticker_visible_count = 24;
        if tab == ComposerPickerTab::Emoji && self.composer_picker_query.is_empty() {
            self.composer_emoji_category = "recent".into();
        }
        if matches!(tab, ComposerPickerTab::All | ComposerPickerTab::Emoji)
            && !self.composer_picker_query.is_empty()
        {
            self.request_organization_custom_emojis(false, cx);
        }
        let query = self.composer_picker_query.clone();
        let eligible_for_provider = query.is_empty() || query.chars().count() >= 2;
        for kind in [
            crate::domain::rich_media::RichMediaKind::Gif,
            crate::domain::rich_media::RichMediaKind::Sticker,
        ] {
            if self.composer_tab_uses_media(kind) && eligible_for_provider {
                self.request_composer_media(kind, &query, false, cx);
            } else {
                self.cancel_composer_media_search(kind);
            }
        }
        self.ensure_composer_media_search(cx);
        cx.notify();
    }

    pub(crate) fn set_composer_media_search_result(
        &mut self,
        kind: crate::domain::rich_media::RichMediaKind,
        query: &str,
        revision: u64,
        result: Result<crate::domain::rich_media::RichMediaSearchResults, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.composer_media_search_is_current(kind, query, revision) {
            return;
        }
        let query = query.trim().to_owned();
        match (kind, result) {
            (
                crate::domain::rich_media::RichMediaKind::Gif,
                Ok(crate::domain::rich_media::RichMediaSearchResults::Gifs(items)),
            ) => {
                self.composer_gif_results = if items.is_empty() {
                    ComposerMediaSearchState::Empty { query }
                } else {
                    ComposerMediaSearchState::Loaded { query, items }
                };
            }
            (
                crate::domain::rich_media::RichMediaKind::Sticker,
                Ok(crate::domain::rich_media::RichMediaSearchResults::Stickers(items)),
            ) => {
                self.composer_sticker_results = if items.is_empty() {
                    ComposerMediaSearchState::Empty { query }
                } else {
                    ComposerMediaSearchState::Loaded { query, items }
                };
            }
            (kind, Err(issue)) => match kind {
                crate::domain::rich_media::RichMediaKind::Gif => {
                    self.composer_gif_results = ComposerMediaSearchState::Error { query, issue };
                }
                crate::domain::rich_media::RichMediaKind::Sticker => {
                    self.composer_sticker_results =
                        ComposerMediaSearchState::Error { query, issue };
                }
            },
            (kind, Ok(_)) => {
                let issue = tr(
                    self.locale,
                    "message-composer.mediaSearchFailed",
                    "Não foi possível interpretar os resultados de mídia.",
                )
                .to_string();
                match kind {
                    crate::domain::rich_media::RichMediaKind::Gif => {
                        self.composer_gif_results =
                            ComposerMediaSearchState::Error { query, issue };
                    }
                    crate::domain::rich_media::RichMediaKind::Sticker => {
                        self.composer_sticker_results =
                            ComposerMediaSearchState::Error { query, issue };
                    }
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn composer_media_search_is_current(
        &self,
        kind: crate::domain::rich_media::RichMediaKind,
        query: &str,
        revision: u64,
    ) -> bool {
        self.media_search_revision(kind) == revision
            && self.composer_picker_query == query.trim()
            && self.composer_emoji_open
            && self.composer_tab_uses_media(kind)
    }

    fn close_composer_picker(&mut self, cx: &mut Context<Self>) {
        if self.composer_emoji_open {
            self.composer_emoji_open = false;
            self.composer_hovered_gif = None;
            self.cancel_all_composer_media_searches();
            self.emit(ChatAction::CancelComposerMediaSearch { kind: None });
            cx.notify();
        }
    }

    fn close_composer_picker_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_composer_picker(cx);
        if let Some(input) = self.composer_input.clone() {
            let focus = input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    pub(crate) fn reset_account_rich_media(&mut self, cx: &mut Context<Self>) {
        self.close_composer_picker(cx);
        self.composer_gif_results = ComposerMediaSearchState::Idle;
        self.composer_sticker_results = ComposerMediaSearchState::Idle;
        self.composer_organization_emoji_revision =
            self.composer_organization_emoji_revision.wrapping_add(1);
        self.composer_organization_emojis = ComposerMediaSearchState::Idle;
        self.set_recent_reactions(Vec::new(), cx);
        self.set_recent_sticker_ids(Vec::new(), cx);
    }

    fn toggle_composer_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer_emoji_open {
            self.close_composer_picker(cx);
            return;
        }
        self.composer_emoji_open = true;
        self.composer_picker_tab = ComposerPickerTab::All;
        self.attachment_menu_open = false;
        self.composer_sticker_category = None;
        self.composer_sticker_visible_count = 24;
        self.request_organization_custom_emojis(false, cx);
        self.ensure_composer_media_search(cx);
        let query = self.composer_picker_query.clone();
        for kind in [
            crate::domain::rich_media::RichMediaKind::Gif,
            crate::domain::rich_media::RichMediaKind::Sticker,
        ] {
            self.request_composer_media(kind, &query, false, cx);
        }
        if let Some(search) = self.composer_media_search.clone() {
            let focus = search.read(cx).focus_handle();
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn render_composer_picker_overlay(
        &mut self,
        window: &mut Window,
        conversation_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.composer_emoji_open {
            return None;
        }
        let anchor = self.composer_picker_anchor?;
        let viewport = window.bounds();
        let available_above = (anchor.top() - viewport.top() - px(8.)).max(px(0.));
        let available_below = (viewport.bottom() - anchor.bottom() - px(8.)).max(px(0.));
        let place_above = (available_above >= px(360.) || available_above >= available_below)
            && (available_above >= px(180.) || available_below < px(180.));
        let available_height = if place_above {
            available_above
        } else {
            available_below
        };
        let height = available_height.min(px(520.));
        if height < px(180.) {
            return None;
        }
        let width = px((conversation_width - 16.)
            .clamp(180., 360.)
            .min((viewport.size.width / px(1.) - 16.).max(180.)));
        let (target, corner, offset) = if place_above {
            (Anchor::TopRight, Anchor::BottomRight, px(-8.))
        } else {
            (Anchor::BottomRight, Anchor::TopRight, px(8.))
        };
        let picker = self.render_composer_picker(width, height, cx);
        Some(
            deferred(
                anchored()
                    .attach(anchor, target)
                    .anchor(corner)
                    .offset(point(px(0.), offset))
                    .snap_to_window_with_margin(px(8.))
                    .child(picker),
            )
            .priority(150)
            .into_any_element(),
        )
    }

    fn render_composer_picker(
        &mut self,
        width: Pixels,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let search = self.ensure_composer_media_search(cx);
        let query = self.composer_picker_query.clone();
        let search_view = search.clone();
        let clear_search = (!query.is_empty()).then(|| {
            div()
                .id("composer-rich-media-search-clear")
                .size(px(26.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .text_color(rgb(self.theme.muted))
                .hover(|style| style.bg(rgb(self.theme.surface2)))
                .child(crate::ui::assets::fluent_icon(
                    "DismissRegular",
                    "muted",
                    13.,
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.update_composer_picker_query(String::new(), cx);
                    let focus = search_view.update(cx, |field, cx| {
                        field.set_text(String::new(), cx);
                        field.focus_handle()
                    });
                    focus.focus(window, cx);
                }))
        });
        let tabs = [
            (
                ComposerPickerTab::All,
                "composer-picker-tab-all",
                "message-composer.allTab",
                "Todas",
            ),
            (
                ComposerPickerTab::Emoji,
                "composer-picker-tab-emoji",
                "message-composer.emojiTab",
                "Emoji",
            ),
            (
                ComposerPickerTab::Gif,
                "composer-picker-tab-gif",
                "message-composer.gifTab",
                "GIF",
            ),
            (
                ComposerPickerTab::Sticker,
                "composer-picker-tab-stickers",
                "message-composer.stickersTab",
                "Figurinhas",
            ),
        ]
        .into_iter()
        .map(|(tab, id, key, fallback)| {
            let selected = self.composer_picker_tab == tab;
            div()
                .id(id)
                .flex_1()
                .min_w(px(0.))
                .h(px(42.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .cursor_pointer()
                .focusable()
                .tab_stop(true)
                .focus_visible(|style| {
                    style
                        .border_b_2()
                        .border_color(rgb(theme.color_rgb("focusOutline")))
                })
                .text_size(px(12.))
                .font_weight(if selected {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(if selected { theme.text } else { theme.muted }))
                .child(tr(locale, key, fallback))
                .child(
                    div()
                        .w(px(if selected { 28. } else { 0. }))
                        .h(px(2.))
                        .rounded_full()
                        .bg(rgb(theme.brand_bright)),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_composer_picker_tab(tab, cx);
                }))
        })
        .collect::<Vec<_>>();
        let body = self.render_composer_picker_content(width, cx);
        div()
            .id("composer-rich-media-picker")
            .w(width)
            .h(height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .px(px(8.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.surface))
                    .children(tabs),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(52.))
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(div().flex_1().min_w(px(0.)).child(search))
                    .children(clear_search),
            )
            .child(body)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .into_any_element()
    }

    fn render_composer_picker_content(
        &mut self,
        panel_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.composer_picker_tab {
            ComposerPickerTab::All => self.render_composer_discovery(panel_width, cx),
            ComposerPickerTab::Emoji => self.render_composer_emoji_content(panel_width, cx),
            ComposerPickerTab::Gif => self.render_composer_gif_content(panel_width, cx),
            ComposerPickerTab::Sticker => self.render_composer_sticker_content(panel_width, cx),
        }
    }

    fn render_composer_picker_section_header(
        &self,
        title_key: &'static str,
        fallback: &'static str,
        tab: ComposerPickerTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .pb(px(7.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.text))
                    .child(tr(locale, title_key, fallback)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("picker-see-all-{title_key}")))
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .px(px(3.))
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted))
                    .hover(|style| style.text_color(rgb(theme.text)))
                    .child(tr(locale, "message-composer.seeAll", "Ver todos"))
                    .child(crate::ui::assets::fluent_icon(
                        "ChevronRightRegular",
                        "muted",
                        12.,
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_composer_picker_tab(tab, cx);
                    })),
            )
            .into_any_element()
    }

    fn render_composer_emoji_tiles(
        &mut self,
        entries: Vec<(String, String)>,
        tile_size: f32,
        emoji_size: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let tiles = entries
            .into_iter()
            .map(|(glyph, label)| {
                let insertion = glyph.clone();
                let tooltip = label.clone();
                div()
                    .id(SharedString::from(format!("rich-media-emoji-{glyph}")))
                    .size(px(tile_size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|style| {
                        style
                            .border_1()
                            .border_color(rgb(theme.color_rgb("focusOutline")))
                    })
                    .text_size(px(emoji_size))
                    .hover(|style| style.bg(rgb(theme.surface2)))
                    .child(glyph)
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, tooltip.clone()))
                            .into()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.remember_reaction(&insertion);
                        this.insert_composer_text(&insertion, cx);
                    }))
            })
            .collect::<Vec<_>>();
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .children(tiles)
            .into_any_element()
    }

    fn render_composer_gif_tiles(
        &mut self,
        items: Vec<crate::domain::rich_media::AnimatedGif>,
        panel_width: Pixels,
        columns: usize,
        limit: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_composer_media_tiles(
            items.into_iter().map(Into::into).collect(),
            panel_width,
            columns,
            limit,
            "GIF",
            cx,
        )
    }

    fn render_composer_sticker_tiles(
        &mut self,
        items: Vec<&'static crate::domain::sticker_catalog::StickerCatalogEntry>,
        panel_width: Pixels,
        columns: usize,
        limit: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_composer_media_tiles(
            items.into_iter().map(Into::into).collect(),
            panel_width,
            columns,
            limit,
            "Figurinha",
            cx,
        )
    }

    fn render_composer_media_tiles(
        &mut self,
        items: Vec<ComposerMediaTileModel>,
        panel_width: Pixels,
        columns: usize,
        limit: usize,
        alt_label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let cache = self.ensure_message_image_cache(cx);
        let gap = 8.0;
        let inner_width = (panel_width / px(1.) - 24.0).max(120.);
        let columns = columns.max(1);
        let tile_width = (inner_width - gap * (columns.saturating_sub(1) as f32)) / columns as f32;
        let tiles = items
            .into_iter()
            .take(limit)
            .enumerate()
            .map(|(index, media)| {
                let title = media.title.clone();
                let insertion = format!("![{alt_label}]({})", media.media_url);
                let sticker_id = media.sticker_id.clone();
                let tile_kind = if sticker_id.is_some() {
                    "sticker"
                } else {
                    "gif"
                };
                let media_key = media
                    .provider_id
                    .clone()
                    .unwrap_or_else(|| media.media_url.clone());
                let raw_ratio = media
                    .dimensions
                    .map(|size| size.width as f32 / size.height.max(1) as f32)
                    .unwrap_or(1.6)
                    .clamp(0.7, 2.2);
                let ratio = if alt_label == "Figurinha" {
                    raw_ratio.clamp(0.8, 1.4)
                } else {
                    raw_ratio
                };
                let tile_height = (tile_width / ratio).clamp(58., 118.);
                let animate = self.composer_hovered_gif.as_deref() == Some(media_key.as_str());
                let preview = MessageImageTile {
                    theme,
                    locale: self.locale,
                    source_url: media.preview_url,
                    alt_text: title.clone(),
                    gallery: Vec::new(),
                    is_gallery: false,
                    gallery_index: index,
                }
                .render_cached_preview(
                    cache.clone(),
                    animate,
                    tile_width,
                    tile_height,
                );
                let hover_key = media_key.clone();
                div()
                    .id(SharedString::from(format!(
                        "composer-{tile_kind}-preview-{index}"
                    )))
                    .w(px(tile_width))
                    .h(px(tile_height))
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.surface2))
                    .cursor_pointer()
                    .hover(|style| style.border_color(rgb(theme.brand_bright)))
                    .child(preview)
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, title.clone())).into()
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.composer_hovered_gif = Some(hover_key.clone());
                        } else if this.composer_hovered_gif.as_deref() == Some(hover_key.as_str()) {
                            this.composer_hovered_gif = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(sticker_id) = sticker_id.as_deref() {
                            this.remember_sticker(sticker_id);
                        }
                        this.insert_composer_text(&insertion, cx);
                    }))
            })
            .collect::<Vec<_>>();
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(gap))
            .children(tiles)
            .into_any_element()
    }

    fn render_composer_emoji_content(
        &mut self,
        panel_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let query = normalize_emoji_search(&self.composer_picker_query);
        let selected_category = self.composer_emoji_category.clone();
        let recents = self.reaction_picker_recent.clone();
        let organization_emojis = self.composer_organization_emojis.clone();
        let categories = crate::ui::chat::reaction_emoji_catalog::categories();
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        if query.is_empty() && selected_category == "recent" {
            for glyph in recents {
                if !seen.insert(glyph.clone()) {
                    continue;
                }
                let label = categories
                    .iter()
                    .flat_map(|category| category.items.iter())
                    .find(|entry| entry.glyph == glyph)
                    .map(|entry| entry.label.clone())
                    .or_else(|| {
                        emojis::get(&glyph)
                            .and_then(|emoji| emoji.shortcode())
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| "Emoji".to_owned());
                entries.push((glyph, label));
            }
        } else if selected_category != "organization" {
            for category in categories {
                if query.is_empty() && selected_category != category.id {
                    continue;
                }
                for entry in &category.items {
                    if !seen.insert(entry.glyph.clone()) {
                        continue;
                    }
                    let shortcode = emojis::get(&entry.glyph)
                        .map(|emoji| emoji.shortcodes().collect::<Vec<_>>().join(" "))
                        .unwrap_or_default();
                    let haystack = normalize_emoji_search(&format!(
                        "{} {} {} {}",
                        entry.label,
                        entry.glyph,
                        shortcode,
                        composer_emoji_aliases(&entry.glyph)
                    ));
                    if query.is_empty() || haystack.contains(&query) {
                        let glyph = crate::domain::appearance_settings::apply_default_skin_tone(
                            &entry.glyph,
                            self.emoji_skin_tone,
                        );
                        entries.push((glyph, entry.label.clone()));
                        if entries.len() >= 240 {
                            break;
                        }
                    }
                }
                if entries.len() >= 240 {
                    break;
                }
            }
        }
        let no_items = if selected_category == "recent" && query.is_empty() {
            tr(
                locale,
                "message-composer.recentEmojiEmpty",
                "Os emojis usados aparecerão aqui.",
            )
        } else {
            tr(
                locale,
                "message-composer.noEmoji",
                "Nenhum emoji encontrado",
            )
        };
        let tile_size = if panel_width >= px(345.) { 42. } else { 38. };
        let no_emoji_entries = entries.is_empty() && selected_category != "organization";
        let emoji_tiles = self.render_composer_emoji_tiles(entries, tile_size, 22., cx);
        let show_organization_emojis = selected_category == "organization" || !query.is_empty();
        let organization_items = match &organization_emojis {
            ComposerMediaSearchState::Loaded { items, .. } => items
                .iter()
                .filter(|item| {
                    query.is_empty()
                        || normalize_emoji_search(&item.emoji.display_name).contains(&query)
                })
                .take(48)
                .cloned()
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let organization_content = if !show_organization_emojis {
            None
        } else {
            let status = match &organization_emojis {
                ComposerMediaSearchState::Idle | ComposerMediaSearchState::Loading { .. } => {
                    Some(tr(
                        locale,
                        "message-composer.organizationEmojisLoading",
                        "Carregando emojis da organização…",
                    ))
                }
                ComposerMediaSearchState::Empty { .. } => Some(tr(
                    locale,
                    "message-composer.organizationEmojisEmpty",
                    "A organização ainda não tem emojis personalizados disponíveis.",
                )),
                ComposerMediaSearchState::Error { issue, .. } => {
                    Some(SharedString::from(localize_backend_text(locale, issue)))
                }
                ComposerMediaSearchState::Loaded { .. } if organization_items.is_empty() => {
                    Some(tr(
                        locale,
                        "message-composer.organizationEmojiNoMatch",
                        "Nenhum emoji da organização corresponde à pesquisa.",
                    ))
                }
                ComposerMediaSearchState::Loaded { .. } => None,
            };
            let items = organization_items.iter().enumerate().map(|(index, item)| {
                let emoji = item.emoji.clone();
                let tooltip = emoji.display_name.clone();
                let insertion = format!(":{}:", emoji.display_name);
                div()
                    .id(SharedString::from(format!(
                        "composer-organization-emoji-{}-{index}",
                        emoji.id
                    )))
                    .size(px(tile_size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme.surface2)))
                    .focusable()
                    .tab_stop(true)
                    .child(
                        img(item.image.clone())
                            .size(px(24.))
                            .object_fit(ObjectFit::Contain),
                    )
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, tooltip.clone()))
                            .into()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.insert_composer_text(&insertion, cx);
                    }))
            });
            let content = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .w_full()
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.text))
                        .child(tr(
                            locale,
                            "message-composer.organizationEmojiTitle",
                            "Emojis da organização",
                        )),
                )
                .children(status.into_iter().map(|status| {
                    div()
                        .w_full()
                        .text_size(px(11.))
                        .text_color(rgb(theme.muted))
                        .child(status)
                }))
                .children(items)
                .when(
                    matches!(organization_emojis, ComposerMediaSearchState::Error { .. }),
                    |content| {
                        content.child(
                            div()
                                .id("composer-organization-emoji-retry")
                                .self_start()
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(5.))
                                .border_1()
                                .border_color(rgb(theme.line))
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(theme.surface2)))
                                .text_size(px(11.))
                                .text_color(rgb(theme.text))
                                .child(tr(locale, "calls.retry", "Tentar novamente"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.request_organization_custom_emojis(true, cx);
                                })),
                        )
                    },
                );
            Some(content.into_any_element())
        };
        let category_bar = crate::ui::chat::reaction_emoji_catalog::CATEGORY_ICONS
            .iter()
            .map(|(id, icon)| {
                let selected = selected_category == *id;
                let category_id = (*id).to_owned();
                let key = format!("reaction.categories.{id}");
                let label = tr(locale, &key, id);
                div()
                    .id(SharedString::from(format!("composer-emoji-category-{id}")))
                    .size(px(27.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .text_color(rgb(if selected {
                        theme.brand_bright
                    } else {
                        theme.muted
                    }))
                    .when(selected, |style| {
                        style.bg(rgb(theme.color_rgb("brandWash")))
                    })
                    .hover(|style| style.bg(rgb(theme.surface2)))
                    .child(crate::ui::assets::fluent_icon(
                        icon,
                        if selected { "brand" } else { "muted" },
                        15.,
                    ))
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, label.clone())).into()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.composer_emoji_category = category_id.clone();
                        if category_id == "organization" {
                            this.request_organization_custom_emojis(false, cx);
                        }
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        div()
            .id("composer-emoji-content")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .child(
                div()
                    .id("composer-emoji-results")
                    .flex_1()
                    .min_h(px(0.))
                    .px(px(12.))
                    .pt(px(5.))
                    .overflow_y_scroll()
                    .when(no_emoji_entries, |content| {
                        content.child(
                            div()
                                .w_full()
                                .py(px(16.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(no_items),
                        )
                    })
                    .child(emoji_tiles)
                    .children(organization_content),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(42.))
                    .mx(px(12.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .children(category_bar),
            )
            .into_any_element()
    }

    fn render_composer_gif_state(
        &mut self,
        panel_width: Pixels,
        columns: usize,
        limit: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let query = self.composer_picker_query.clone();
        match self.composer_gif_results.clone() {
            ComposerMediaSearchState::Loaded { items, .. } => {
                self.render_composer_gif_tiles(items, panel_width, columns, limit, cx)
            }
            ComposerMediaSearchState::Idle if !query.is_empty() => div()
                .w_full()
                .py(px(12.))
                .text_size(px(11.))
                .text_color(rgb(theme.muted))
                .child(tr(
                    locale,
                    "message-composer.mediaQueryPrompt",
                    "Digite pelo menos 2 caracteres para pesquisar.",
                ))
                .into_any_element(),
            ComposerMediaSearchState::Loading { .. } | ComposerMediaSearchState::Idle => div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .children((0..columns.min(3)).map(|index| {
                    div()
                        .id(SharedString::from(format!("composer-gif-skeleton-{index}")))
                        .w(px(88.))
                        .h(px(60.))
                        .rounded(px(6.))
                        .bg(rgb(theme.color_rgb("surface3")))
                }))
                .into_any_element(),
            ComposerMediaSearchState::Empty { query, .. } => div()
                .w_full()
                .py(px(12.))
                .text_size(px(11.))
                .text_color(rgb(theme.muted))
                .child(if query.is_empty() {
                    tr(
                        locale,
                        "message-composer.gifNoTrending",
                        "O Teams não retornou GIFs em alta.",
                    )
                } else {
                    tr(
                        locale,
                        "message-composer.gifNoResults",
                        "Nenhum GIF encontrado.",
                    )
                })
                .into_any_element(),
            ComposerMediaSearchState::Error { issue, .. } => {
                let message = localize_backend_text(locale, &issue);
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(6.))
                    .py(px(10.))
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted))
                    .child(message)
                    .child(
                        div()
                            .id("composer-gif-retry")
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme.surface2)))
                            .text_color(rgb(theme.text))
                            .child(tr(locale, "calls.retry", "Tentar novamente"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request_composer_media(
                                    crate::domain::rich_media::RichMediaKind::Gif,
                                    &query,
                                    true,
                                    cx,
                                );
                            })),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_composer_sticker_state(
        &mut self,
        panel_width: Pixels,
        columns: usize,
        limit: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.composer_picker_query.trim().to_lowercase();
        let selected_category = self.composer_sticker_category.clone();
        let entries = if !query.is_empty() {
            crate::domain::sticker_catalog::search(&query)
                .into_iter()
                .filter(|entry| {
                    selected_category
                        .as_deref()
                        .is_none_or(|category| entry.category.eq_ignore_ascii_case(category))
                })
                .take(limit)
                .collect::<Vec<_>>()
        } else if let Some(category) = selected_category.as_deref() {
            crate::domain::sticker_catalog::in_category(category)
                .into_iter()
                .take(limit)
                .collect::<Vec<_>>()
        } else if !self.recent_sticker_ids.is_empty() {
            self.recent_sticker_ids
                .iter()
                .filter_map(|sticker_id| crate::domain::sticker_catalog::find(sticker_id))
                .take(limit)
                .collect::<Vec<_>>()
        } else {
            crate::domain::sticker_catalog::popular()
                .into_iter()
                .take(limit)
                .collect::<Vec<_>>()
        };
        if entries.is_empty() {
            return div()
                .w_full()
                .py(px(12.))
                .text_size(px(11.))
                .text_color(rgb(self.theme.muted))
                .child(tr(
                    self.locale,
                    "message-composer.stickerNoResults",
                    "Nenhuma figurinha encontrada.",
                ))
                .into_any_element();
        }
        self.render_composer_sticker_tiles(entries, panel_width, columns, limit, cx)
    }

    fn render_composer_sticker_categories(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let categories = crate::domain::sticker_catalog::categories();
        let cards = categories
            .into_iter()
            .map(|category| {
                let label = crate::domain::sticker_catalog::category_label(category);
                let count = crate::domain::sticker_catalog::in_category(category).len();
                div()
                    .id(SharedString::from(format!("sticker-category-{category}")))
                    .w_full()
                    .h(px(42.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .bg(rgb(theme.surface2))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme.surface)))
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(rgb(theme.text))
                            .text_ellipsis()
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(count.to_string()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.composer_sticker_category = Some(category.to_owned());
                        this.composer_sticker_visible_count = 24;
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        div()
            .w_full()
            .grid()
            .grid_cols(2)
            .gap(px(6.))
            .children(cards)
            .into_any_element()
    }

    fn render_composer_discovery(
        &mut self,
        panel_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let query = self.composer_picker_query.clone();
        let is_searching = !query.is_empty();
        let emoji_items = if is_searching {
            self.composer_emoji_search_entries(&query, 12)
        } else {
            self.reaction_picker_recent
                .iter()
                .take(6)
                .map(|glyph| (glyph.clone(), emoji_label(glyph)))
                .collect::<Vec<_>>()
        };
        let has_emoji_items = !emoji_items.is_empty();
        let emoji_header = self.render_composer_picker_section_header(
            if is_searching {
                "message-composer.emojiTab"
            } else {
                "message-composer.recentEmojis"
            },
            if is_searching {
                "Emoji"
            } else {
                "Emojis recentes"
            },
            ComposerPickerTab::Emoji,
            cx,
        );
        let emoji_preview = if has_emoji_items {
            self.render_composer_emoji_tiles(emoji_items, 38., 21., cx)
        } else {
            div()
                .w_full()
                .text_size(px(11.))
                .text_color(rgb(theme.muted))
                .child(tr(
                    locale,
                    if is_searching {
                        "message-composer.noEmoji"
                    } else {
                        "message-composer.recentEmojiEmpty"
                    },
                    if is_searching {
                        "Nenhum emoji encontrado."
                    } else {
                        "Os emojis usados aparecerão aqui."
                    },
                ))
                .into_any_element()
        };
        let gif_header = self.render_composer_picker_section_header(
            "message-composer.gifTrending",
            "GIFs em alta",
            ComposerPickerTab::Gif,
            cx,
        );
        let gifs = self.render_composer_gif_state(panel_width, 3, 3, cx);
        let sticker_header = self.render_composer_picker_section_header(
            "message-composer.stickers",
            "Figurinhas",
            ComposerPickerTab::Sticker,
            cx,
        );
        let stickers = self.render_composer_sticker_state(panel_width, 4, 4, cx);
        div()
            .id("composer-rich-media-discovery")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .gap(px(12.))
            .px(px(12.))
            .pt(px(3.))
            .pb(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(emoji_header)
                    .child(emoji_preview),
            )
            .child(div().flex().flex_col().child(gif_header).child(gifs))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(sticker_header)
                    .child(stickers),
            )
            .into_any_element()
    }

    fn composer_emoji_search_entries(&self, query: &str, limit: usize) -> Vec<(String, String)> {
        let query = normalize_emoji_search(query);
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        for category in crate::ui::chat::reaction_emoji_catalog::categories() {
            for entry in &category.items {
                if !seen.insert(entry.glyph.clone()) {
                    continue;
                }
                let shortcodes = emojis::get(&entry.glyph)
                    .map(|emoji| emoji.shortcodes().collect::<Vec<_>>().join(" "))
                    .unwrap_or_default();
                let haystack = normalize_emoji_search(&format!(
                    "{} {} {} {}",
                    entry.label,
                    entry.glyph,
                    shortcodes,
                    composer_emoji_aliases(&entry.glyph)
                ));
                if haystack.contains(&query) {
                    entries.push((
                        crate::domain::appearance_settings::apply_default_skin_tone(
                            &entry.glyph,
                            self.emoji_skin_tone,
                        ),
                        entry.label.clone(),
                    ));
                    if entries.len() >= limit {
                        return entries;
                    }
                }
            }
        }
        entries
    }

    fn render_composer_gif_content(
        &mut self,
        panel_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = if self.composer_picker_query.is_empty() {
            tr(self.locale, "message-composer.gifTrending", "GIFs em alta")
        } else {
            tr(self.locale, "message-composer.gifResults", "Resultados")
        };
        let content = self.render_composer_gif_state(panel_width, 2, 12, cx);
        div()
            .id("composer-gif-content")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .px(px(12.))
            .pt(px(7.))
            .pb(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .pb(px(6.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(self.theme.text))
                    .child(title),
            )
            .child(content)
            .child(
                div()
                    .pt(px(10.))
                    .text_size(px(10.))
                    .text_color(rgb(self.theme.muted))
                    .child(tr(
                        self.locale,
                        "message-composer.mediaViaTeams",
                        "Mídia descoberta pela extensão do Teams",
                    )),
            )
            .into_any_element()
    }

    fn render_composer_sticker_content(
        &mut self,
        panel_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let query = self.composer_picker_query.trim().to_owned();
        let selected_category = self.composer_sticker_category.clone();
        let recent_is_visible =
            query.is_empty() && selected_category.is_none() && !self.recent_sticker_ids.is_empty();
        let title: SharedString = if let Some(category) = selected_category.as_deref() {
            crate::domain::sticker_catalog::category_label(category).into()
        } else if recent_is_visible {
            tr(locale, "message-composer.recentStickers", "Recentes")
        } else if query.is_empty() {
            tr(
                locale,
                "message-composer.stickerTrending",
                "Figurinhas populares",
            )
        } else {
            tr(
                locale,
                "message-composer.stickerResults",
                "Resultados de figurinhas",
            )
        };
        let visible_count = if query.is_empty() && selected_category.is_none() {
            if recent_is_visible { 24 } else { 6 }
        } else {
            self.composer_sticker_visible_count
        };
        let total_count = if let Some(category) = selected_category.as_deref() {
            let entries = crate::domain::sticker_catalog::in_category(category);
            if query.is_empty() {
                entries.len()
            } else {
                entries
                    .iter()
                    .filter(|entry| {
                        format!("{} {}", entry.name, entry.id)
                            .to_lowercase()
                            .contains(&query.to_lowercase())
                    })
                    .count()
            }
        } else if query.is_empty() {
            if recent_is_visible {
                self.recent_sticker_ids.len()
            } else {
                crate::domain::sticker_catalog::popular().len()
            }
        } else {
            crate::domain::sticker_catalog::search(&query).len()
        };
        let content = self.render_composer_sticker_state(panel_width, 3, visible_count, cx);
        let load_more = (visible_count < total_count).then(|| {
            div()
                .id("composer-sticker-load-more")
                .self_center()
                .mt(px(10.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(theme.line))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme.surface2)))
                .text_size(px(11.))
                .text_color(rgb(theme.text))
                .child(tr(
                    locale,
                    "message-composer.loadMoreStickers",
                    "Carregar mais",
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.composer_sticker_visible_count =
                        this.composer_sticker_visible_count.saturating_add(24);
                    cx.notify();
                }))
        });
        let category_navigation = selected_category.as_deref().map(|category| {
            div()
                .w_full()
                .pb(px(7.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .id("composer-sticker-all-categories")
                        .px(px(7.))
                        .py(px(4.))
                        .rounded(px(5.))
                        .bg(rgb(theme.surface2))
                        .cursor_pointer()
                        .text_size(px(10.))
                        .text_color(rgb(theme.text))
                        .child(tr(
                            locale,
                            "message-composer.stickerCategories",
                            "Categorias",
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.composer_sticker_category = None;
                            this.composer_sticker_visible_count = 24;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(theme.muted))
                        .child(crate::domain::sticker_catalog::category_label(category)),
                )
        });
        let categories = (query.is_empty() && selected_category.is_none()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .pt(px(14.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.text))
                        .child(tr(
                            locale,
                            "message-composer.stickerCategories",
                            "Categorias de figurinhas",
                        )),
                )
                .child(self.render_composer_sticker_categories(cx))
        });
        div()
            .id("composer-sticker-content")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .px(px(12.))
            .pt(px(7.))
            .pb(px(12.))
            .overflow_y_scroll()
            .when_some(category_navigation, |element, navigation| {
                element.child(navigation)
            })
            .child(
                div()
                    .pb(px(7.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.text))
                    .child(title),
            )
            .child(content)
            .children(load_more)
            .when_some(categories, |element, categories| element.child(categories))
            .child(
                div()
                    .pt(px(10.))
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child(tr(
                        locale,
                        "message-composer.stickerCatalogSource",
                        "Figurinhas carregadas do CDN do Teams.",
                    )),
            )
            .into_any_element()
    }

    fn add_local_member(&mut self, cx: &mut Context<Self>) {
        let display_name = self.member_add_query.trim().to_owned();
        if display_name.is_empty() {
            return;
        }
        let id = format!("local-chat-member-{}", self.members.len());
        self.members.push(ChatMemberViewModel {
            user_id: id,
            display_name: display_name.clone(),
            role: tr(self.locale, "chat-members.participant", "Participante").to_string(),
            initials: initials_for_name(&display_name),
            tint: self.theme.brand,
        });
        self.member_add_query.clear();
        if let Some(input) = self.member_add_input.clone() {
            input.update(cx, |field, cx| field.set_text(String::new(), cx));
        }
        cx.notify();
    }

    fn on_conversation_search_key_down(
        &mut self,
        event: &KeyDownEvent,
        sender_field: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            self.close_conversation_search(cx);
            return;
        }
        if event.keystroke.key == "enter" {
            if let Some(result) = self
                .conversation_search_page
                .as_ref()
                .and_then(|page| page.items.first())
            {
                self.open_conversation_search_result(result.message_id.clone(), cx);
            }
            return;
        }
        let input = if sender_field {
            &mut self.conversation_search_sender
        } else {
            &mut self.conversation_search_text
        };
        if event.keystroke.key == "backspace" {
            if input.pop().is_none() {
                return;
            }
        } else if let Some(ch) = &event.keystroke.key_char {
            let room = 256_usize.saturating_sub(input.chars().count());
            input.extend(ch.chars().filter(|ch| !ch.is_control()).take(room));
        } else {
            return;
        }
        self.request_conversation_search_page(0);
        cx.notify();
    }

    fn navigate_to_quoted_message(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let message_id = message_id.trim();
        if message_id.is_empty() {
            return;
        }
        self.selected_tab = "chat".into();
        self.pending_quote = Some((
            self.selected_chat_id().to_owned(),
            message_id.to_owned(),
            String::new(),
        ));
        self.continue_quoted_message_navigation(cx);
    }

    fn continue_quoted_message_navigation(&mut self, cx: &mut Context<Self>) {
        let Some((chat_id, message_id, cursor)) = self.pending_quote.take() else {
            return;
        };
        if chat_id != self.selected_chat_id() {
            return;
        }
        if let Some(index) = self
            .messages
            .iter()
            .position(|message| message.id == message_id)
        {
            self.pending_message_anchor = None;
            self.pending_center_message = Some(message_id);
            self.message_scroll_handle.scroll_to_item(index);
            self.notice = None;
        } else if self.loading_older_messages {
            self.pending_quote = Some((chat_id, message_id, cursor));
        } else if self.authenticated
            && !chat_id.is_empty()
            && self.has_more_older_messages
            && let Some(oldest) = self.messages.first()
            && !oldest.created_at.is_empty()
            && !oldest.id.is_empty()
            && cursor != oldest.id
        {
            self.loading_older_messages = true;
            self.pending_quote = Some((chat_id.clone(), message_id, oldest.id.clone()));
            self.emit(ChatAction::LoadOlderMessages {
                chat_id,
                before_created_at: oldest.created_at.clone(),
                before_message_id: oldest.id.clone(),
            });
        } else {
            self.notice = Some(
                tr(
                    self.locale,
                    "chat-message.quotedUnavailable",
                    "A mensagem citada não está disponível nesta conversa.",
                )
                .to_string(),
            );
        }
        cx.notify();
    }

    fn toggle_message_reaction(
        &mut self,
        message_index: usize,
        message_id: &str,
        reaction: &str,
        remove: bool,
        cx: &mut Context<Self>,
    ) {
        let chat_id = self.selected_chat_id().to_owned();
        if chat_id.is_empty() {
            return;
        }
        if chat_id.starts_with("local:") {
            let updated_message = {
                let Some(message) = self
                    .messages
                    .get_mut(message_index)
                    .filter(|message| message.id == message_id)
                else {
                    return;
                };
                message.reaction = Some(if remove {
                    String::new()
                } else {
                    format!("{reaction} 1")
                });
                message.clone()
            };
            let key = (chat_id.clone(), message_projection_key(&updated_message));
            self.reaction_overrides
                .insert(key, updated_message.reaction.clone());
            self.remember_local_messages(&chat_id, &[updated_message]);
            self.message_scroll_handle
                .list
                .remeasure_items(message_index..message_index + 1);
            cx.notify();
            return;
        }

        let message_id = message_id.to_owned();
        let reaction_type = reaction.to_owned();
        let desired_mine = {
            let Some(message) = self.messages.get_mut(message_index) else {
                return;
            };
            if message.id != message_id {
                return;
            }
            let confirmed = message
                .reactions
                .iter()
                .find(|item| item.reaction_type == reaction_type)
                .cloned();
            let mutation_key = (chat_id.clone(), message_id.clone(), reaction_type.clone());
            let desired_mine = !remove;
            let mutation = self
                .pending_reaction_mutations
                .entry(mutation_key)
                .or_insert(PendingReactionMutation {
                    desired_mine: !desired_mine,
                    confirmed,
                    revision: 0,
                    in_flight_revision: None,
                });
            if mutation.desired_mine == desired_mine {
                return;
            }
            mutation.desired_mine = desired_mine;
            mutation.revision = mutation.revision.wrapping_add(1).max(1);
            message.reactions = apply_own_reaction_intent(
                &message.reactions,
                &reaction_type,
                desired_mine,
                &self.current_user_id,
                &self.current_user_display_name,
                self.locale,
            );
            desired_mine
        };
        let updated_message = self.messages[message_index].clone();
        self.remember_local_messages(&chat_id, &[updated_message]);
        self.message_scroll_handle
            .list
            .remeasure_items(message_index..message_index + 1);
        let mutation_key = (chat_id.clone(), message_id.clone(), reaction_type.clone());
        let dispatch = {
            let mutation = self
                .pending_reaction_mutations
                .get_mut(&mutation_key)
                .expect("reaction mutation was initialized above");
            if mutation.in_flight_revision.is_none() {
                mutation.in_flight_revision = Some(mutation.revision);
                Some(mutation.revision)
            } else {
                None
            }
        };
        if let Some(revision) = dispatch {
            self.emit(ChatAction::AddReaction {
                chat_id,
                message_id,
                reaction: reaction_type,
                remove: !desired_mine,
                revision,
            });
        }
        cx.notify();
    }

    fn remember_reaction(&mut self, reaction: &str) {
        self.reaction_picker_recent.retain(|item| item != reaction);
        self.reaction_picker_recent.insert(0, reaction.to_owned());
        self.reaction_picker_recent.truncate(48);
        self.emit(ChatAction::RememberReaction {
            reaction: reaction.to_owned(),
        });
    }

    fn remember_sticker(&mut self, sticker_id: &str) {
        if crate::domain::sticker_catalog::find(sticker_id).is_none() {
            return;
        }
        self.recent_sticker_ids.retain(|item| item != sticker_id);
        self.recent_sticker_ids.insert(0, sticker_id.to_owned());
        self.recent_sticker_ids.truncate(24);
        self.emit(ChatAction::RememberSticker {
            sticker_id: sticker_id.to_owned(),
        });
    }

    fn open_message_actions(&mut self, message_index: usize, cx: &mut Context<Self>) {
        let Some(message) = self
            .messages
            .get(message_index)
            .filter(|message| message.delivery_state != "deleted")
        else {
            return;
        };
        self.message_action_key = Some(message_projection_key(message));
        self.close_reaction_picker(cx);
        self.message_actions_open = true;
        cx.notify();
    }

    fn message_for_action(&self) -> Option<(usize, ChatMessage)> {
        let key = self.message_action_key.as_deref()?;
        self.messages
            .iter()
            .enumerate()
            .find(|(_, message)| {
                message.delivery_state != "deleted" && message_projection_key(message) == key
            })
            .map(|(index, message)| (index, message.clone()))
    }

    fn store_local_message_change(
        &mut self,
        chat_id: &str,
        old_key: &str,
        message: Option<ChatMessage>,
    ) {
        let overrides = self
            .local_message_overrides
            .entry(chat_id.to_owned())
            .or_default();
        if let Some(message) = message {
            let new_key = message_projection_key(&message);
            if new_key != old_key {
                overrides.insert(old_key.to_owned(), None);
            }
            overrides.insert(new_key, Some(message.clone()));
            self.remember_local_messages(chat_id, &[message]);
        } else {
            overrides.insert(old_key.to_owned(), None);
            self.local_message_history.remove_message(chat_id, old_key);
        }
    }

    fn toggle_message_pin(&mut self, cx: &mut Context<Self>) {
        let Some((_, message)) = self.message_for_action() else {
            self.message_actions_open = false;
            cx.notify();
            return;
        };
        let chat_id = self.selected_chat_id().to_owned();
        let key = message_projection_key(&message);
        let pins = self.pinned_message_keys.entry(chat_id).or_default();
        if !pins.remove(&key) {
            pins.insert(key);
        }
        self.message_actions_open = false;
        cx.notify();
    }

    fn is_message_saved(&self, message: &ChatMessage) -> bool {
        let chat_title = self.selected_chat_title();
        self.saved_messages.iter().any(|saved| {
            saved.chat_title == chat_title
                && saved.author == message.author
                && saved.body == message.body
        })
    }

    fn toggle_message_saved(&mut self, cx: &mut Context<Self>) {
        let Some((_, message)) = self.message_for_action() else {
            self.message_actions_open = false;
            cx.notify();
            return;
        };
        let chat_title = self.selected_chat_title().to_owned();
        if let Some(index) = self.saved_messages.iter().position(|saved| {
            saved.chat_title == chat_title
                && saved.author == message.author
                && saved.body == message.body
        }) {
            self.saved_messages.remove(index);
            self.notice = Some(
                tr(
                    self.locale,
                    "message-dialog.removedSavedLocal",
                    "Mensagem removida das salvas nesta sessão local.",
                )
                .to_string(),
            );
        } else {
            self.saved_messages.insert(
                0,
                SavedMessage {
                    chat_title,
                    author: message.author.clone(),
                    time: message.time.clone(),
                    body: message.body.clone(),
                    message_key: Some(message_projection_key(&message)),
                },
            );
            self.notice = Some(
                tr(
                    self.locale,
                    "message-dialog.savedLocal",
                    "Mensagem salva nesta sessão local.",
                )
                .to_string(),
            );
        }
        self.message_actions_open = false;
        cx.notify();
    }

    fn toggle_message_important(&mut self, cx: &mut Context<Self>) {
        let Some((index, mut message)) = self.message_for_action() else {
            self.message_actions_open = false;
            cx.notify();
            return;
        };
        let key = message_projection_key(&message);
        message.important = !message.important;
        if let Some(current) = self.messages.get_mut(index) {
            *current = message.clone();
        }
        let chat_id = self.selected_chat_id().to_owned();
        self.store_local_message_change(&chat_id, &key, Some(message));
        self.message_actions_open = false;
        cx.notify();
    }

    pub(crate) fn focus_notification_reply(
        &mut self,
        chat_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_chat_id() == chat_id
            && let Some(input) = &self.composer_input
        {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn reply_with_quote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, message)) = self.message_for_action() {
            self.begin_quote_reply(&message, cx);
            if let Some(input) = &self.composer_input {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
        }
        self.message_actions_open = false;
        cx.notify();
    }

    fn begin_quote_reply(&mut self, message: &ChatMessage, cx: &mut Context<Self>) {
        self.quoted_reply = Some(ChatMessageQuote {
            message_id: message.id.clone(),
            sender_name: message.author.clone(),
            time: message.time.clone(),
            preview: message.body.clone(),
        });
        self.message_actions_open = false;
        self.composer_draft_revision = self.composer_draft_revision.wrapping_add(1);
        self.schedule_composer_draft_save(cx);
    }

    fn open_forward_dialog(&mut self, cx: &mut Context<Self>) {
        self.forward_message = self.message_for_action().map(|(_, message)| message);
        self.forward_target_chat_id = self
            .conversations
            .iter()
            .find(|chat| chat.chat_id != self.selected_chat_id())
            .map(|chat| chat.chat_id.clone());
        self.message_actions_open = false;
        cx.notify();
    }

    fn forward_message_to_target(&mut self, cx: &mut Context<Self>) {
        let (Some(source), Some(target_id)) = (
            self.forward_message.clone(),
            self.forward_target_chat_id.clone(),
        ) else {
            return;
        };
        let Some(target_index) = self
            .conversations
            .iter()
            .position(|conversation| conversation.chat_id == target_id)
        else {
            return;
        };
        let source_chat_title = self.selected_chat_title().to_string();
        let forwarded_number = self
            .local_message_overrides
            .get(&target_id)
            .map_or(1, |messages| messages.len() + 1);
        let now = tr(self.locale, "chat-time.now", "agora").to_string();
        let timestamp = chrono::Utc::now().to_rfc3339();
        let forwarded = ChatMessage {
            id: format!("local-forward-{target_id}-{forwarded_number}"),
            created_at: timestamp.clone(),
            sender_id: self.current_user_id.clone(),
            author: tr(self.locale, "chat-preview.you", "Você").to_string(),
            initials: "NB".into(),
            tint: Theme::dark().avatar_palette_color(3),
            time: now.clone(),
            date: Local::now().format("%Y-%m-%d").to_string(),
            body: format!(
                "{} {}:\n{}",
                tr(
                    self.locale,
                    "message-actions.forwardedFrom",
                    "Encaminhada de"
                ),
                source_chat_title,
                source.body
            ),
            content_json: source.content_json,
            mine: true,
            important: false,
            urgent: false,
            reaction: None,
            reactions: Vec::new(),
            has_attachment: source.has_attachment,
            delivery_state: "sent".into(),
            read_receipt_state: String::new(),
            edited: false,
        };
        if let Some(target) = self.conversations.get_mut(target_index) {
            let model = target.model_mut();
            model.preview = format!(
                "{}: {}",
                tr(self.locale, "chat-preview.you", "Você"),
                forwarded.body
            );
            model.time = now;
        }
        let message_key = message_projection_key(&forwarded);
        self.local_message_overrides
            .entry(target_id.clone())
            .or_default()
            .insert(message_key, Some(forwarded.clone()));
        self.remember_local_messages(&target_id, std::slice::from_ref(&forwarded));
        if target_id == self.selected_chat_id() {
            self.messages.push(forwarded);
        }
        self.notice = Some(
            tr(
                self.locale,
                "message-actions.forwardedLocal",
                "Mensagem encaminhada nesta demonstração local.",
            )
            .to_string(),
        );
        self.forward_message = None;
        self.forward_target_chat_id = None;
        cx.notify();
    }

    fn open_edit_message(&mut self, cx: &mut Context<Self>) {
        if let Some((_, message)) = self.message_for_action()
            && message.mine
        {
            self.edit_message_key = Some(message_projection_key(&message));
            self.edit_message_draft = message.body;
        }
        self.message_actions_open = false;
        cx.notify();
    }

    fn edit_message_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.edit_message_key = None;
                self.edit_message_draft.clear();
            }
            "backspace" => {
                self.edit_message_draft.pop();
            }
            "enter" | "return" if !event.keystroke.modifiers.shift => {
                self.save_edit_message(cx);
                return;
            }
            "enter" | "return" => self.edit_message_draft.push('\n'),
            _ if !event.keystroke.modifiers.control
                && !event.keystroke.modifiers.platform
                && let Some(character) = event.keystroke.key_char.as_ref() =>
            {
                self.edit_message_draft.push_str(character);
            }
            _ => return,
        }
        cx.notify();
    }

    fn save_edit_message(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.edit_message_key.take() else {
            return;
        };
        let body = self.edit_message_draft.trim().to_owned();
        if body.is_empty() {
            self.edit_message_key = Some(key);
            return;
        }
        let Some(index) = self
            .messages
            .iter()
            .position(|message| message_projection_key(message) == key)
        else {
            self.edit_message_key = None;
            return;
        };
        let chat_id = self.selected_chat_id().to_owned();
        let message_id = self.messages[index].id.clone();
        if self.authenticated && !chat_id.starts_with("local:") && !message_id.starts_with("local:")
        {
            self.emit(ChatAction::ChangeMessage {
                chat_id,
                message_id,
                body: Some(body),
            });
            self.edit_message_draft.clear();
            cx.notify();
            return;
        }
        let mut message = self.messages[index].clone();
        message.body.clone_from(&body);
        message.edited = true;
        message.content_json = serde_json::json!({
            "blocks": crate::domain::message_content::compose_markdown_blocks(&body),
            "attachments": [],
            "mentions": [],
        })
        .to_string();
        self.messages[index] = message.clone();
        self.store_local_message_change(&chat_id, &key, Some(message));
        self.edit_message_draft.clear();
        cx.notify();
    }

    fn open_delete_message(&mut self, cx: &mut Context<Self>) {
        self.delete_message_key = self
            .message_for_action()
            .filter(|(_, message)| message.mine)
            .map(|(_, message)| message_projection_key(&message));
        self.message_actions_open = false;
        cx.notify();
    }

    fn delete_message(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.delete_message_key.take() else {
            return;
        };
        let uncertain_message = self
            .messages
            .iter()
            .find(|message| message_projection_key(message) == key)
            .filter(|message| {
                message.mine
                    && matches!(message.delivery_state.as_str(), "uncertain" | "failed")
                    && message.id.starts_with("local:")
                    && !self.selected_chat_id().starts_with("local:")
            })
            .map(|message| message.id.clone());
        if let Some(message_id) = uncertain_message {
            let chat_id = self.selected_chat_id().to_owned();
            self.emit(ChatAction::DiscardUncertainMessage {
                chat_id,
                message_id,
            });
            cx.notify();
            return;
        }
        if let Some(index) = self
            .messages
            .iter()
            .position(|message| message_projection_key(message) == key)
        {
            let chat_id = self.selected_chat_id().to_owned();
            let message_id = self.messages[index].id.clone();
            if self.authenticated
                && !chat_id.starts_with("local:")
                && !message_id.starts_with("local:")
            {
                self.emit(ChatAction::ChangeMessage {
                    chat_id,
                    message_id,
                    body: None,
                });
                cx.notify();
                return;
            }
            self.messages.remove(index);
            self.store_local_message_change(&chat_id, &key, None);
            if let Some(pins) = self.pinned_message_keys.get_mut(&chat_id) {
                pins.remove(&key);
            }
        }
        cx.notify();
    }

    fn mark_selected_unread(&mut self, cx: &mut Context<Self>) {
        let chat_id = self.selected_chat_id().to_owned();
        if chat_id.is_empty() {
            return;
        }
        self.unread_until_switch_chat_id = Some(chat_id.clone());
        let contribution = if let Some(chat) = self
            .conversations
            .iter_mut()
            .find(|chat| chat.chat_id == chat_id)
        {
            chat.model_mut().unread = "1".into();
            Some((chat.section_id.to_string(), chat.muted))
        } else {
            None
        };
        if let Some((section_id, muted)) = contribution {
            self.section_unread_index
                .upsert(&chat_id, &section_id, true, muted);
        }
        self.read_overrides.insert(chat_id.clone(), "1".into());
        self.emit(ChatAction::MarkUnread { chat_id });
        self.message_actions_open = false;
        self.notice = Some(
            tr(
                self.locale,
                "message-actions.markUnread",
                "Marcada como não lida até você mudar de conversa.",
            )
            .to_string(),
        );
        cx.notify();
    }

    fn open_saved_message(&mut self, saved: SavedMessage, cx: &mut Context<Self>) {
        let Some(index) = self
            .conversations
            .iter()
            .position(|conversation| conversation.title == saved.chat_title)
        else {
            self.notice = Some(
                tr(
                    self.locale,
                    "message-dialog.messageUnavailable",
                    "Mensagem não disponível neste momento.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        self.saved_messages_open = false;
        self.choose_chat(index, cx);
        let selected_key = saved.message_key.clone();
        let selected_author = saved.author.clone();
        let selected_body = saved.body.clone();
        if let Some(target_index) = self.messages.iter().position(|message| {
            selected_key.as_deref() == Some(message_projection_key(message).as_str())
                || (message.author == selected_author && message.body == selected_body)
        }) {
            self.message_scroll_handle.scroll_to_item(target_index);
        }
        cx.notify();
    }

    fn open_mention_conversation(&mut self, title: &str, cx: &mut Context<Self>) {
        if let Some(mention) = self
            .mention_items
            .iter_mut()
            .find(|mention| mention.chat_title == title)
        {
            mention.read = true;
        }
        if let Some(index) = self
            .conversations
            .iter()
            .position(|chat| chat.title == title)
        {
            self.pending_mention_chat_title = None;
            self.mentions_open = false;
            self.choose_chat(index, cx);
        } else if self.authenticated {
            self.pending_mention_chat_title = Some(title.to_owned());
            self.resolve_pending_mention_conversation(cx);
            cx.notify();
        } else {
            self.notice = Some(
                tr(
                    self.locale,
                    "chat-screen-labels.mentionChatMissing",
                    "A conversa desta menção não está disponível.",
                )
                .to_string(),
            );
            cx.notify();
        }
    }

    fn resolve_pending_mention_conversation(&mut self, cx: &mut Context<Self>) {
        let Some(title) = self.pending_mention_chat_title.clone() else {
            return;
        };
        if let Some(index) = self
            .conversations
            .iter()
            .position(|chat| chat.title == title)
        {
            self.pending_mention_chat_title = None;
            self.mentions_open = false;
            self.choose_chat(index, cx);
        } else if self.loading_more_chats {
            return;
        } else if self.has_more {
            self.request_more_chats();
            cx.notify();
        } else {
            self.pending_mention_chat_title = None;
            self.notice = Some(
                tr(
                    self.locale,
                    "chat-screen-labels.mentionChatMissing",
                    "A conversa desta menção não está disponível.",
                )
                .to_string(),
            );
            cx.notify();
        }
    }

    fn update_context_unread(&mut self, unread: bool, cx: &mut Context<Self>) {
        let Some(chat_id) = self.context_menu_chat_id.clone() else {
            return;
        };
        let contribution = if let Some(chat) = self
            .conversations
            .iter_mut()
            .find(|chat| chat.chat_id == chat_id)
        {
            let model = chat.model_mut();
            model.unread = if unread { "1" } else { "" }.into();
            if !unread {
                model.mention = false;
            }
            Some((chat.section_id.to_string(), chat.muted))
        } else {
            None
        };
        if let Some((section_id, muted)) = contribution {
            self.section_unread_index
                .upsert(&chat_id, &section_id, unread, muted);
        }
        self.read_overrides
            .insert(chat_id.clone(), if unread { "1" } else { "" }.into());
        if self.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
            self.unread_until_switch_chat_id = unread.then(|| chat_id.clone());
        }
        self.emit(if unread {
            ChatAction::MarkUnread { chat_id }
        } else {
            ChatAction::MarkRead { chat_id }
        });
        self.notice = Some(
            tr(
                self.locale,
                if unread {
                    "chat-context.markUnread"
                } else {
                    "chat-context.markRead"
                },
                if unread {
                    "Marcar como não lida"
                } else {
                    "Marcar como lida"
                },
            )
            .to_string(),
        );
        self.context_menu_open = false;
        cx.notify();
    }

    fn toggle_context_mute(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.context_menu_chat_id.clone() else {
            return;
        };
        let muted = self
            .conversations
            .iter()
            .find(|chat| chat.chat_id == chat_id)
            .is_some_and(|chat| !chat.muted);
        self.emit(ChatAction::MuteChat { chat_id, muted });
        self.context_menu_open = false;
        cx.notify();
    }

    fn confirm_remove_history(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.remove_history_chat_id.take() else {
            self.remove_history_confirm_open = false;
            cx.notify();
            return;
        };
        self.cleared_history_ids.insert(chat_id.clone());
        self.local_message_history.remove(&chat_id);
        self.reaction_overrides
            .retain(|(override_chat, _), _| override_chat != &chat_id);
        if let Some(chat) = self
            .conversations
            .iter_mut()
            .find(|chat| chat.chat_id == chat_id)
        {
            chat.model_mut().preview.clear();
        }
        if self.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
            self.messages.clear();
        }
        self.emit(ChatAction::RemoveHistory { chat_id });
        self.notice = Some(
            tr(
                self.locale,
                "chat-context.removeHistory",
                "Remover histórico de chats",
            )
            .to_string(),
        );
        self.context_menu_chat_id = None;
        self.remove_history_confirm_open = false;
        cx.notify();
    }

    fn hide_context_chat(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.context_menu_chat_id.take() else {
            return;
        };
        self.undo_hidden_chat_id = Some(chat_id.clone());
        self.hidden_chat_ids.insert(chat_id.clone());
        let hidden_index = self
            .conversations
            .iter()
            .position(|chat| chat.chat_id == chat_id);
        let was_selected = self.selected_chat_id.as_deref() == Some(chat_id.as_str());
        if let Some(index) = hidden_index {
            self.conversations.remove(index);
        }
        for section in &mut self.sections {
            section.chat_ids.retain(|candidate| candidate != &chat_id);
        }
        self.emit(ChatAction::HideChat { chat_id });
        if was_selected {
            let next = hidden_index.and_then(|index| {
                if self.conversations.is_empty() {
                    None
                } else {
                    Some(index.min(self.conversations.len() - 1))
                }
            });
            self.selected_chat_id = next.map(|index| self.conversations[index].chat_id.clone());
            let selected = self.selected_chat_id().to_owned();
            self.capture_read_boundary(&selected);
            self.selected_tab = "chat".into();
            self.messages.clear();
            if let Some(index) = next {
                let chat = &self.conversations[index];
                self.emit(ChatAction::OpenChat {
                    chat_id: chat.chat_id.clone(),
                    title: chat.title.clone(),
                });
            }
        }
        self.notice =
            Some(tr(self.locale, "chat-list.chatHidden", "Conversa ocultada.").to_string());
        self.context_menu_open = false;
        cx.notify();
    }

    fn set_context_move_submenu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.context_menu_move_submenu_open == open {
            return;
        }
        self.context_menu_move_submenu_open = open;
        self.context_menu_move_submenu_generation =
            self.context_menu_move_submenu_generation.wrapping_add(1);
        let generation = self.context_menu_move_submenu_generation;
        if cx.reduce_motion() {
            self.context_menu_move_submenu_transition = None;
            return;
        }
        self.context_menu_move_submenu_transition = Some((open, generation));
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(CHAT_CONTEXT_SUBMENU_TRANSITION_DURATION)
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this
                        .context_menu_move_submenu_transition
                        .is_some_and(|(_, active_generation)| active_generation == generation)
                    {
                        this.context_menu_move_submenu_transition = None;
                        cx.notify();
                    }
                });
            },
        )
        .detach();
    }

    fn move_chat_to_section(
        &mut self,
        chat_id: String,
        selected_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(section_kind) = self.chat_drop_section_kind(&selected_id) else {
            return;
        };
        if chat_id == "48:notes" && section_kind != "favorites" {
            cx.notify();
            return;
        }

        let backend_section_id =
            matches!(section_kind.as_str(), "favorites" | "custom").then_some(selected_id.clone());
        for section in &mut self.sections {
            if section.kind == "conversations" {
                continue;
            }
            if section.section_id == selected_id {
                if !section.chat_ids.contains(&chat_id) {
                    section.chat_ids.push(chat_id.clone());
                }
            } else {
                section.chat_ids.retain(|id| id != &chat_id);
            }
        }
        self.reproject_conversations();
        self.emit(ChatAction::MoveToSection {
            chat_id,
            section_id: backend_section_id,
        });
        cx.notify();
    }

    fn move_context_chat_to_section(&mut self, selected_id: String, cx: &mut Context<Self>) {
        let Some(chat_id) = self.context_menu_chat_id.clone() else {
            return;
        };
        self.move_chat_to_section(chat_id, selected_id, cx);
        self.context_menu_open = false;
        self.context_menu_move_submenu_open = false;
        cx.notify();
    }

    fn undo_hide_chat(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.undo_hidden_chat_id.take() else {
            return;
        };
        self.hidden_chat_ids.remove(&chat_id);
        self.backend_hidden_chat_ids = Arc::new(
            self.backend_hidden_chat_ids
                .iter()
                .filter(|hidden_id| hidden_id.as_str() != chat_id)
                .cloned()
                .collect(),
        );
        self.emit(ChatAction::RestoreHiddenChat { chat_id });
        self.notice = Some(
            tr(
                self.locale,
                "chat-list.chatRestored",
                "Conversa restaurada.",
            )
            .to_string(),
        );
        self.reproject_conversations();
        cx.notify();
    }

    fn confirm_leave_group_chat(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.leave_chat_confirm_id.take() else {
            self.leave_chat_confirm_open = false;
            cx.notify();
            return;
        };
        let is_group = self
            .conversation_catalog
            .iter()
            .any(|chat| chat.chat_id == chat_id && chat.group && !chat.is_team_channel);
        self.leave_chat_confirm_open = false;
        if is_group {
            self.emit(ChatAction::LeaveGroupChat { chat_id });
        }
        cx.notify();
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat");
        crate::startup_trace::event(
            "chat_view_render",
            crate::startup_trace::generation(),
            "gpui",
            "",
        );
        if self.message_scroll_handle.list.item_count() != self.messages.len() {
            self.message_scroll_handle.sync(&self.messages);
        }
        if let Some((anchor_key, offset)) = self.pending_message_anchor.take()
            && let Some(index) = self
                .messages
                .iter()
                .position(|row| message_projection_key(row) == anchor_key)
        {
            self.message_scroll_handle
                .scroll_to_item_offset(index, px(offset));
        }
        if let Some(message_id) = self.pending_center_message.take() {
            let chat_id = self.selected_chat_id().to_owned();
            cx.on_next_frame(window, move |this, _, cx| {
                if this.selected_chat_id() != chat_id {
                    return;
                }
                let Some(index) = this
                    .messages
                    .iter()
                    .position(|message| message.id == message_id)
                else {
                    return;
                };
                let list = &this.message_scroll_handle.list;
                if let Some(bounds) = list.bounds_for_item(index) {
                    let viewport = list.viewport_bounds();
                    list.scroll_by(bounds.center().y - viewport.center().y);
                    cx.notify();
                }
            });
        }
        if self.conversation_search_focus.is_none() {
            self.conversation_search_focus = Some(cx.focus_handle());
        }
        if self.conversation_sender_focus.is_none() {
            self.conversation_sender_focus = Some(cx.focus_handle());
        }
        let available_width: f32 = window.bounds().size.width / px(1.);
        let bottom_right_corner =
            crate::ui::windowing::client_window_corner_mask(window).bottom_right;
        let corner_radius = px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS);
        let calls_panel_width: f32 = (if available_width > 1250. {
            330.0_f32
        } else {
            360.0_f32
        })
        .min(available_width * 0.88_f32);
        let calls_reservation = if available_width > 1250. && self.calls_panel_visible {
            calls_panel_width
        } else {
            0.
        };
        let has_visible_pinned_banner = self
            .selected_chat_id
            .as_ref()
            .and_then(|chat_id| self.pinned_message_keys.get(chat_id))
            .is_some_and(|keys| !keys.is_empty())
            && !self.messages.is_empty();
        let rail_width = crate::ui::windowing::app_rail_width(window) / px(1.);
        let panel_divider_width = chat_layout::physical_hairline(window.scale_factor());
        let conversation_width =
            (available_width - rail_width - self.chat_list_width - panel_divider_width).max(0.);
        let conversation = self
            .render_conversation(
                window,
                cx,
                conversation_width,
                calls_reservation,
                calls_panel_width,
            )
            .into_any_element();
        let sidebar = self.render_sidebar(window, cx).into_any_element();
        let profile_hover_overlay = self.render_profile_hover_overlay(window, cx);
        let mut content = div()
            .id("chat-root")
            .flex()
            .relative()
            .size_full()
            .bg(rgb(self.theme.background))
            .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
            .text_color(rgb(self.theme.text))
            .child(sidebar)
            .child(self.render_sidebar_divider(window, cx))
            .child(conversation)
            .on_mouse_move(cx.listener(Self::resize_chat_list))
            .on_mouse_move(cx.listener(Self::drag_sidebar_scrollbar))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    if this.composer_emoji_open {
                        this.close_composer_picker_and_focus(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.context_menu_open {
                        if this.context_menu_move_submenu_open {
                            this.set_context_move_submenu_open(false, cx);
                            if let Some(focus) = this.context_menu_item_focus_handles.get("move") {
                                window.focus(focus, cx);
                            }
                            cx.notify();
                            return;
                        }
                        this.context_menu_open = false;
                        if let Some((_, focus)) = &this.context_menu_trigger_focus {
                            window.focus(focus, cx);
                        }
                        this.context_menu_item_focus_handles.clear();
                        this.context_menu_move_submenu_open = false;
                        this.context_menu_move_anchor = None;
                        this.context_menu_move_focus_handles.clear();
                        cx.notify();
                        return;
                    }
                    if this.reaction_picker_message_index.is_some() {
                        this.close_reaction_picker(cx);
                    }
                    if this.calls_open {
                        this.close_calls_panel(cx);
                    }
                    if this.card_task_overlay.is_some() {
                        this.close_adaptive_card_task_overlay();
                    }
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    // The header toggle opens on click, after mouse-down. Keep
                    // the state from the start of the gesture so its opening
                    // click is not mistaken for an outside-panel dismissal.
                    this.calls_panel_open_on_mouse_down = this.calls_open;
                    if this.composer_emoji_open
                        && !this
                            .composer_picker_anchor
                            .is_some_and(|anchor| anchor.contains(&event.position))
                    {
                        this.close_composer_picker(cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseUpEvent, window, cx| {
                    let was_open =
                        std::mem::replace(&mut this.calls_panel_open_on_mouse_down, false);
                    if !was_open || !this.calls_panel_visible {
                        return;
                    }
                    let panel_left = window.bounds().size.width - px(calls_panel_width);
                    let top = px(45.
                        + chat_layout::HEADER_HEIGHT
                        + 1.
                        + if has_visible_pinned_banner { 40. } else { 0. });
                    let position = event.position;
                    if position.x < panel_left || position.y < top {
                        this.close_calls_panel(cx);
                    }
                }),
            );
        if let Some(profile_hover_overlay) = profile_hover_overlay {
            content = content.child(profile_hover_overlay);
        }
        if let Some(picker) = self.render_composer_picker_overlay(window, conversation_width, cx) {
            content = content.child(picker);
        }
        if self.context_menu_open {
            content = content.child(self.render_context_menu(window, cx));
        }
        if self.attachment_menu_open {
            content = content.child(self.render_attachment_menu(cx));
        }
        if self.remove_history_confirm_open {
            content = content.child(self.render_remove_history_confirmation(cx));
        }
        if self.leave_chat_confirm_open {
            content = content.child(self.render_leave_group_confirmation(cx));
        }
        if self.move_section_open {
            content = content.child(self.render_move_section_dialog(cx));
        }
        if self.section_manager_open {
            content = content.child(self.render_section_manager(cx));
        }
        if self.members_open {
            let group_conversation = self
                .conversations
                .iter()
                .find(|chat| chat.chat_id == self.selected_chat_id())
                .is_some_and(|chat| chat.group);
            let weak_chat = cx.entity().downgrade();
            let member_add_input = self.ensure_member_add_input(cx);
            content = content.child(chat_members_dialog::render_with_text_field(
                self.theme,
                self.locale,
                self.selected_chat_title(),
                group_conversation,
                &self.member_add_query,
                &self.members,
                member_add_input,
                cx.listener(|this, _, _, cx| {
                    this.members_open = false;
                    this.member_add_query.clear();
                    if let Some(input) = &this.member_add_input {
                        input.update(cx, |field, cx| field.set_text(String::new(), cx));
                    }
                    cx.notify();
                }),
                cx.listener(|this, event, window, cx| {
                    this.on_member_add_query_key_down(event, window, cx)
                }),
                cx.listener(|this, _, _, cx| this.add_local_member(cx)),
                move |index, _, _, app| {
                    if let Some(entity) = weak_chat.upgrade() {
                        entity.update(app, |this, cx| {
                            if index < this.members.len() {
                                this.members.remove(index);
                            }
                            cx.notify();
                        });
                    }
                },
            ));
        }
        if let Some(picker) = self.render_reaction_picker_overlay(cx) {
            content = content.child(picker);
        }
        if self.message_actions_open {
            content = content.child(self.render_message_actions_menu(cx));
        }
        if self.assistant_panel_open {
            content = content.child(self.render_chat_assistant_panel(cx));
        }
        if self.pinned_messages_open {
            content = content.child(self.render_pinned_messages_dialog(cx));
        }
        if self.saved_messages_open {
            content = content.child(self.render_saved_messages_dialog(cx));
        }
        if self.mentions_open {
            content = content.child(self.render_mentions_dialog(cx));
        }
        if self.forward_message.is_some() {
            content = content.child(self.render_forward_message_dialog(cx));
        }
        if self.edit_message_key.is_some() {
            content = content.child(self.render_edit_message_dialog(cx));
        }
        if self.delete_message_key.is_some() {
            content = content.child(self.render_delete_message_dialog(cx));
        }
        if self.snippet_editor_open {
            content = content.child(self.render_snippet_editor_dialog(cx));
        }
        if let Some(card_task) = self.render_card_task_overlay(window, cx) {
            content = content.child(card_task);
        }
        if self.new_chat_open {
            content = content.child(self.render_new_chat_dialog(window, cx));
        }
        if self.rename_chat_open {
            content = content.child(self.render_rename_chat_dialog(window, cx));
        }
        content
    }
}

fn adaptive_card_display_blocks(
    document: &serde_json::Value,
    card_index: usize,
    visibility: &HashMap<String, bool>,
) -> Vec<serde_json::Value> {
    fn collect(
        elements: &[serde_json::Value],
        depth: usize,
        remaining: &mut usize,
        card_index: usize,
        visibility: &HashMap<String, bool>,
        output: &mut Vec<serde_json::Value>,
    ) {
        if depth > 12 || *remaining == 0 {
            return;
        }
        for element in elements {
            if *remaining == 0 {
                break;
            }
            *remaining -= 1;
            let element_id = element.get("id").and_then(serde_json::Value::as_str);
            if let Some(element_id) = element_id {
                let key = format!("{card_index}:visibility:{element_id}");
                let visible = visibility.get(&key).copied().unwrap_or_else(|| {
                    element
                        .get("isVisible")
                        .and_then(serde_json::Value::as_bool)
                        != Some(false)
                });
                if !visible {
                    continue;
                }
            } else if element
                .get("isVisible")
                .and_then(serde_json::Value::as_bool)
                == Some(false)
            {
                continue;
            }
            let start = output.len();
            let kind = element
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            match kind {
                "TextBlock" => {
                    if let Some(text) = element.get("text").and_then(serde_json::Value::as_str) {
                        output.push(serde_json::json!({"kind":"text","text":text}));
                    }
                }
                "RichTextBlock" => {
                    let text = element
                        .get("inlines")
                        .and_then(serde_json::Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|inline| {
                            inline
                                .as_str()
                                .or_else(|| inline.get("text").and_then(serde_json::Value::as_str))
                        })
                        .collect::<String>();
                    if !text.is_empty() {
                        output.push(serde_json::json!({"kind":"text","text":text}));
                    }
                }
                "Image" => {
                    if let Some(url) = element.get("url").and_then(serde_json::Value::as_str) {
                        output.push(serde_json::json!({
                            "kind":"image",
                            "url":url,
                            "alt":element.get("altText").and_then(serde_json::Value::as_str).unwrap_or_default(),
                            "width":element.get("width").and_then(serde_json::Value::as_u64),
                            "height":element.get("height").and_then(serde_json::Value::as_u64)
                        }));
                    }
                }
                "Input.Text" | "Input.Number" | "Input.Date" | "Input.Time" | "Input.Toggle"
                | "Input.ChoiceSet" | "Input.Rating" => {}
                "Container" | "Column" => collect(
                    element
                        .get("items")
                        .and_then(serde_json::Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                    depth + 1,
                    remaining,
                    card_index,
                    visibility,
                    output,
                ),
                "ColumnSet" => collect(
                    element
                        .get("columns")
                        .and_then(serde_json::Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                    depth + 1,
                    remaining,
                    card_index,
                    visibility,
                    output,
                ),
                "ImageSet" => collect(
                    element
                        .get("images")
                        .and_then(serde_json::Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                    depth + 1,
                    remaining,
                    card_index,
                    visibility,
                    output,
                ),
                "FactSet" => {
                    if let Some(facts) = element.get("facts").and_then(serde_json::Value::as_array)
                    {
                        let text = facts
                            .iter()
                            .filter_map(|fact| {
                                let title =
                                    fact.get("title").and_then(serde_json::Value::as_str)?;
                                let value = fact
                                    .get("value")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or_default();
                                Some(format!("{title}: {value}"))
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !text.is_empty() {
                            output.push(serde_json::json!({"kind":"text","text":text}));
                        }
                    }
                }
                "CodeBlock" => {
                    if let Some(code) = element.get("code").and_then(serde_json::Value::as_str) {
                        output.push(serde_json::json!({"kind":"code","code":code}));
                    }
                }
                "ActionSet" => {}
                _ => {
                    if let Some(fallback) = element
                        .get("fallback")
                        .and_then(serde_json::Value::as_object)
                    {
                        collect(
                            std::slice::from_ref(&serde_json::Value::Object(fallback.clone())),
                            depth + 1,
                            remaining,
                            card_index,
                            visibility,
                            output,
                        );
                    } else if let Some(text) =
                        element.get("text").and_then(serde_json::Value::as_str)
                    {
                        output.push(serde_json::json!({"kind":"text","text":text}));
                    }
                }
            }
            if let Some(element_id) = element_id {
                for block in &mut output[start..] {
                    if let Some(object) = block.as_object_mut() {
                        object
                            .entry("sourceId".to_owned())
                            .or_insert_with(|| serde_json::Value::String(element_id.to_owned()));
                    }
                }
            }
        }
    }

    let mut output = Vec::new();
    collect(
        document
            .get("body")
            .and_then(serde_json::Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default(),
        0,
        &mut 128,
        card_index,
        visibility,
        &mut output,
    );
    output
}

fn overlay_title(
    id: &'static str,
    title: impl Into<SharedString>,
    theme: Theme,
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(14.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(
            div()
                .id(id)
                .px(px(6.))
                .text_size(px(14.))
                .text_color(rgb(theme.muted))
                .cursor_pointer()
                .child("×")
                .on_click(on_close),
        )
}

fn dialog_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    theme: Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id.into())
        .px(px(8.))
        .py(px(5.))
        .rounded(px(4.))
        .text_size(px(9.))
        .text_color(rgb(theme.brand_bright))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme.surface)))
        .child(label.into())
        .on_click(on_click)
}

fn mention_kind_label(locale: Locale, kind: &str) -> SharedString {
    match kind {
        "channel" => tr(locale, "message-dialog.channelMention", "Menção no canal"),
        "team" => tr(locale, "message-dialog.teamMention", "Menção na equipe"),
        _ => tr(locale, "message-dialog.personalMention", "Menção pessoal"),
    }
}

impl ChatView {
    fn begin_section_drag(
        &mut self,
        section_id: String,
        section_y: f32,
        pointer_y: f32,
        movable: bool,
        cx: &mut Context<Self>,
    ) {
        if !movable || self.section_manager_saving {
            return;
        }
        self.section_drag = Some((section_id.clone(), pointer_y, section_y));
        self.section_drag_moved = false;
        self.section_drag_suppress_click_for = None;
        self.section_drop_target = Some(section_id);
        cx.notify();
    }

    fn update_section_drag(
        &mut self,
        pointer_y: f32,
        section_positions: &[(String, f32, f32)],
        cx: &mut Context<Self>,
    ) {
        let Some((_, start_pointer_y, start_section_y)) = &self.section_drag else {
            return;
        };
        let delta_y = pointer_y - *start_pointer_y;
        if !self.section_drag_moved && delta_y.abs() < 8.0 {
            return;
        }
        self.section_drag_moved = true;
        let content_y = *start_section_y + 17.0 + delta_y;
        self.section_drop_target = section_positions
            .iter()
            .find(|(_, top, height)| content_y >= *top && content_y <= *top + *height)
            .map(|(section_id, _, _)| section_id.clone());
        cx.notify();
    }

    fn finish_section_drag(&mut self, cx: &mut Context<Self>) {
        let Some((section_id, _, _)) = self.section_drag.take() else {
            return;
        };
        let moved = self.section_drag_moved;
        let target_id = self.section_drop_target.take();
        self.section_drag_moved = false;
        if moved {
            self.section_drag_suppress_click_for = Some(section_id.clone());
            let suppressed_section_id = section_id.clone();
            cx.spawn(
                async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                    cx.background_executor()
                        .timer(Duration::from_millis(40))
                        .await;
                    let _ = view.update(cx, |this, cx| {
                        if this.section_drag_suppress_click_for.as_deref()
                            == Some(suppressed_section_id.as_str())
                        {
                            this.section_drag_suppress_click_for = None;
                            cx.notify();
                        }
                    });
                },
            )
            .detach();
            if let Some(target_id) = target_id.filter(|target_id| {
                target_id != &section_id
                    && self.section_is_movable(&section_id)
                    && self.section_is_movable(target_id)
            }) {
                self.emit(ChatAction::MoveSection {
                    section_id,
                    target_id,
                });
            }
        }
        self.section_drop_target = None;
        cx.notify();
    }

    fn section_is_movable(&self, section_id: &str) -> bool {
        !matches!(
            section_id,
            "favorites" | "conversations" | "local:favorites" | "local:conversations"
        ) && self
            .sections
            .iter()
            .find(|section| section.section_id == section_id)
            .is_some_and(|section| section.kind == "custom")
    }

    fn reproject_conversations(&mut self) {
        let mut self_chat_override: Option<Arc<ConversationViewModel>> = None;
        if let Some(existing) = self
            .conversation_catalog
            .iter()
            .find(|conversation| conversation.chat_id == "48:notes")
        {
            let mut updated = (**existing).clone();
            (updated.title, updated.initials) =
                self_chat_title(&self.current_user_display_name, self.locale);
            if !self.current_user_id.is_empty() {
                updated.profile_id = self.current_user_id.clone();
            }
            self_chat_override = Some(Arc::new(updated));
        } else if self
            .sections
            .iter()
            .any(|section| section.chat_ids.iter().any(|id| id == "48:notes"))
        {
            let (title, initials) = self_chat_title(&self.current_user_display_name, self.locale);
            self_chat_override = Some(Arc::new(ConversationViewModel {
                chat_id: "48:notes".into(),
                title,
                initials,
                tint: Theme::dark().avatar_palette_color(0),
                profile_id: self.current_user_id.clone(),
                unread_known: false,
                mention: false,
                catalog_order: Some(i64::MAX),
                ..ConversationViewModel::default()
            }));
        }

        let projected = project_section_rows(
            &self.conversation_catalog,
            self_chat_override.as_ref(),
            &self.sections,
            &self.current_user_id,
        );

        self.conversations = projected
            .into_iter()
            .filter(|chat| {
                !chat.provider_hidden
                    && !self.hidden_chat_ids.contains(&chat.chat_id)
                    && !self.backend_hidden_chat_ids.contains(&chat.chat_id)
            })
            .map(|mut chat| {
                if let Some(unread) = self.read_overrides.get(&chat.chat_id) {
                    let model = chat.model_mut();
                    model.unread = unread.clone();
                    model.unread_known = true;
                }
                if self.cleared_history_ids.contains(&chat.chat_id) {
                    chat.model_mut().preview.clear();
                }
                chat
            })
            .collect();

        for chat in &mut self.conversations {
            if let Some(draft) = self.composer_draft_cache.get(&chat.chat_id) {
                let mut preview = draft.body.trim().to_owned();
                if preview.is_empty() {
                    preview = draft
                        .attachments
                        .first()
                        .map(|attachment| {
                            if draft.attachments.len() == 1 {
                                format!("📎 {}", attachment.name)
                            } else {
                                format!("📎 {} ({})", attachment.name, draft.attachments.len())
                            }
                        })
                        .or_else(|| draft.quote.as_ref().map(|quote| quote.preview.clone()))
                        .unwrap_or_default();
                }
                let preview =
                    crate::domain::message_content::normalize_message_preview_text(&preview);
                chat.model_mut().preview = format!(
                    "{} {}",
                    tr(self.locale, "chat-preview.draft", "Rascunho:"),
                    preview
                );
            }
            if chat.section_id.as_ref() != "conversations" {
                continue;
            }
            if self.show_meeting_chats && chat.meeting {
                chat.section_id = SharedString::from("system:meeting-chats");
            }
        }

        let mut channels = self.channel_list.clone();
        channels.sort_by(|left, right| {
            left.team_name
                .cmp(&right.team_name)
                .then_with(|| left.channel_name.cmp(&right.channel_name))
        });
        for channel in channels {
            let hidden = self.hidden_team_ids.contains(&channel.team_id);
            let chat_id = format!("team-channel:{}:{}", channel.team_id, channel.channel_id);
            let display_name = crate::domain::message_content::normalize_message_preview_text(
                &channel.channel_name,
            );
            let model = Arc::new(ConversationViewModel {
                chat_id,
                title: display_name.clone(),
                preview: crate::domain::message_content::normalize_message_preview_text(
                    &channel.team_name,
                ),
                initials: "#".into(),
                tint: self.theme.color_rgb("sectionHeaderText"),
                group: false,
                is_team_channel: true,
                team_id: channel.team_id.clone(),
                channel_id: channel.channel_id.clone(),
                team_name: channel.team_name,
                ..ConversationViewModel::default()
            });
            let section_id = if hidden {
                "system:hidden-teams"
            } else {
                "system:channels"
            };
            self.conversations.push(ProjectedConversationRow::new(
                model,
                SharedString::from(section_id),
            ));
        }

        self.section_unread_index
            .reconcile(self.conversations.iter().map(|chat| {
                (
                    chat.chat_id.as_str(),
                    chat.section_id.as_ref(),
                    !chat.unread.is_empty(),
                    chat.muted,
                )
            }));
        self.enqueue_projected_chatlist_warmup();
    }

    fn enqueue_projected_chatlist_warmup(&mut self) {
        if !self.authenticated {
            return;
        }
        let mut rows_per_section = HashMap::<&str, usize>::new();
        let projected_ids = self
            .visible_indices()
            .into_iter()
            .map(|index| &self.conversations[index])
            .filter(|chat| {
                let id = chat.section_id.as_ref();
                let expanded = self
                    .section_expanded_overrides
                    .get(id)
                    .copied()
                    .or_else(|| {
                        self.sections
                            .iter()
                            .find(|section| section.section_id == id)
                            .map(|section| section.expanded)
                    })
                    .unwrap_or(true);
                if chat.is_team_channel || !expanded {
                    return false;
                }
                let count = rows_per_section.entry(id).or_default();
                *count += 1;
                *count <= self.chat_section_visible_count(id, *count)
                    && !chat.chat_id.starts_with("local:")
            })
            .map(|chat| chat.chat_id.clone())
            .collect::<Vec<_>>();
        let chat_ids = projected_ids
            .into_iter()
            .filter(|chat_id| self.chatlist_warmup_enqueued.insert(chat_id.clone()))
            .collect::<Vec<_>>();
        if !chat_ids.is_empty() {
            self.emit(ChatAction::WarmProjectedChatlist { chat_ids });
        }
    }

    fn resize_chat_list(
        &mut self,
        event: &gpui::MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.dragging()
            && let Some((start_x, start_width)) = self.chat_list_resize_start
        {
            let width = (start_width + event.position.x / px(1.) - start_x).clamp(280., 500.);
            if self.chat_list_width != width {
                self.chat_list_width = width;
                self.emit(ChatAction::ChatListWidthChanged(width));
                cx.notify();
            }
        }
    }

    fn render_profile_hover_overlay(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let chat_id = self.profile_card_visible_chat_id.clone()?;
        let card = self.profile_cards.get(&chat_id)?.clone();
        let mention_anchor = self
            .profile_hover_mention_anchor
            .as_ref()
            .filter(|(anchor_chat_id, _)| anchor_chat_id == &chat_id)
            .map(|(_, position)| *position);

        // Keep the Teams-style 10 px viewport inset and 8 px avatar gap. Choose
        // placement for the full card, then start at the header position so
        // expansion can animate without jumping when the card opens above.
        let viewport = window.viewport_size();
        let viewport_width = viewport.width / px(1.);
        let viewport_height = viewport.height / px(1.);
        let margin = 10_f32;
        let gap = 8_f32;
        let card_width = 340_f32.min((viewport_width - margin * 2.).max(0.));
        let full_card_height = 447_f32.min((viewport_height - margin * 2.).max(0.));
        let header_height =
            chat_profile_hover_card::PROFILE_HOVER_HEADER_HEIGHT.min(full_card_height);
        let details_revealed = self.profile_card_details_revealed;
        let card_height = if details_revealed {
            full_card_height
        } else {
            header_height
        };
        let max_left = (viewport_width - card_width - margin).max(margin);
        let full_max_top = (viewport_height - full_card_height - margin).max(margin);
        let collapsed_max_top = (viewport_height - header_height - margin).max(margin);
        let avatar_bounds = if let Some(position) = mention_anchor {
            Bounds::new(position, size(px(1.), px(18.)))
        } else {
            let row_key = self
                .conversations
                .iter()
                .find(|chat| chat.chat_id == chat_id)
                .map(chat_list_row_key)?;
            let row_top = *self.chat_row_positions.get(&row_key)?;
            let list_bounds = self.chat_list_scroll_handle.bounds();
            if list_bounds.size.height <= px(0.) {
                return None;
            }
            Bounds::new(
                point(
                    list_bounds.origin.x + px(18.),
                    list_bounds.origin.y
                        + self.chat_list_scroll_handle.offset().y
                        + px(row_top + (chat_list_item::CHAT_LIST_ROW_HEIGHT - 34.) / 2.),
                ),
                size(px(34.), px(34.)),
            )
        };
        let avatar_x = avatar_bounds.origin.x / px(1.);
        let avatar_y = avatar_bounds.origin.y / px(1.);
        let avatar_width = avatar_bounds.size.width / px(1.);
        let avatar_height = avatar_bounds.size.height / px(1.);
        let mut left = (avatar_x + (avatar_width - card_width) / 2.).clamp(margin, max_left);
        let below = avatar_y + avatar_height + gap;
        let full_above = avatar_y - full_card_height - gap;
        let (full_top, collapsed_top) = if below <= full_max_top {
            (below.max(margin), below.max(margin).min(collapsed_max_top))
        } else if full_above >= margin {
            (
                full_above.min(full_max_top),
                (avatar_y - header_height - gap).min(collapsed_max_top),
            )
        } else {
            let full_top =
                (avatar_y + (avatar_height - full_card_height) / 2.).clamp(margin, full_max_top);
            let collapsed_top =
                (avatar_y + (avatar_height - header_height) / 2.).clamp(margin, collapsed_max_top);
            let right = avatar_x + avatar_width + gap;
            let left_of_avatar = avatar_x - card_width - gap;
            if right <= max_left {
                left = right.max(margin);
            } else if left_of_avatar >= margin {
                left = left_of_avatar.min(max_left);
            }
            (full_top, collapsed_top)
        };
        let top = if details_revealed {
            full_top
        } else {
            collapsed_top
        };

        let generation = self.profile_card_animation_generation;
        let reveal_generation = self.profile_card_reveal_generation;
        card.update(cx, |card, cx| {
            card.set_size(card_width, card_height, cx);
            card.set_details_revealed(details_revealed, reveal_generation, cx);
        });

        let hover_chat_id = chat_id.clone();
        let on_profile_card_hover = cx.listener(move |this, hovered: &bool, _, cx| {
            this.schedule_profile_hover(hover_chat_id.clone(), true, *hovered, cx);
        });
        let card_container = div()
            .id(SharedString::from(format!("chat-profile-hover-{chat_id}")))
            .relative()
            .child(card)
            .on_hover(on_profile_card_hover);
        let reduce_motion = cx.reduce_motion();
        let card_container =
            if !reduce_motion && self.profile_card_closing_chat_id.as_deref() == Some(&chat_id) {
                card_container
                    .with_animation(
                        ("profile-hover-exit", generation),
                        Animation::new(Duration::from_millis(130))
                            .with_easing(|progress| progress * progress),
                        |element, progress| element.opacity(1. - progress).top(px(3. * progress)),
                    )
                    .into_any_element()
            } else {
                card_container.into_any_element()
            };
        let card_container = div().relative().child(card_container);
        let card_container = if details_revealed
            && !reduce_motion
            && (full_top - collapsed_top).abs() > f32::EPSILON
        {
            card_container
                .with_animation(
                    ("profile-hover-position-reveal", reveal_generation),
                    Animation::new(Duration::from_millis(210)).with_easing(ease_out_quint()),
                    move |element, progress| {
                        element.top(px((collapsed_top - full_top) * (1. - progress)))
                    },
                )
                .into_any_element()
        } else {
            card_container.into_any_element()
        };
        Some(
            deferred(
                anchored()
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .position(point(px(left), px(top)))
                    .anchor(Anchor::TopLeft)
                    .child(card_container),
            )
            .priority(100)
            .into_any_element(),
        )
    }

    fn render_sidebar_divider(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let resizing = self.chat_list_resize_start.is_some();
        let divider_width = chat_layout::physical_hairline(window.scale_factor());
        let hitbox = div()
            .id("chat-list-resize-divider")
            .group("chat-list-resize-divider")
            .absolute()
            .left(px(-4.))
            .top_0()
            .w(px(9.))
            .h_full()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .child(
                crate::ui::shared::elevated_divider(
                    theme,
                    crate::ui::shared::SurfaceEdge::Right,
                    crate::ui::shared::SurfaceElevation::None,
                    if resizing {
                        theme.brand_bright
                    } else {
                        theme.chat_panel_boundary()
                    },
                    px(divider_width),
                    px(5. - divider_width),
                )
                .group_hover("chat-list-resize-divider", move |style| {
                    style.bg(rgb(theme.brand_bright))
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    if event.click_count >= 2 {
                        this.chat_list_width = 353.;
                        this.chat_list_resize_start = None;
                        this.emit(ChatAction::ChatListWidthChanged(353.));
                    } else {
                        this.chat_list_resize_start =
                            Some((event.position.x / px(1.), this.chat_list_width));
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.chat_list_resize_start = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.chat_list_resize_start = None;
                    cx.notify();
                }),
            );
        div()
            .relative()
            .flex_none()
            .w(px(divider_width))
            .h_full()
            .child(hitbox)
    }

    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.sidebar");
        chat_list_item::drain_evicted_avatar_images(cx);
        crate::ui::assets::drain_evicted_tinted_images(cx);
        let theme = self.theme;
        let locale = self.locale;
        let reduce_motion = cx.reduce_motion();
        let selected_id = self.selected_chat_id.clone();
        let indices = self.visible_indices();
        let filtered_item_count = indices.len();
        let mut indices_by_section = HashMap::<&str, Vec<usize>>::new();
        for index in indices {
            let section = self.conversations[index].section_id.as_ref();
            indices_by_section.entry(section).or_default().push(index);
        }
        let list_bounds = self.chat_list_scroll_handle.bounds();
        let viewport_top = -self.chat_list_scroll_handle.offset().y / px(1.);
        let viewport_height = if list_bounds.size.height > px(0.) {
            list_bounds.size.height / px(1.)
        } else {
            window.viewport_size().height / px(1.)
        };
        // ChatList.qml caches 480 logical px around the viewport. Preserve row
        // pitch for offscreen spans without constructing their views or loading
        // their avatar rosters.
        let row_overdraw = 480.;
        let first_row_y = viewport_top - row_overdraw;
        let last_row_y = viewport_top + viewport_height + row_overdraw;
        let section_header_height = 32.0;
        let section_gap = 6.0;
        let row_gap = chat_list_item::CHAT_LIST_ROW_GAP;
        let mut items: Vec<gpui::AnyElement> = Vec::new();
        let mut viewport_visible_chat_rows = 0usize;
        let mut rendered_chat_rows = 0usize;
        let mut current_chat_row_positions = HashMap::new();
        let normalized_current_user_id = normalize_chat_user_id(&self.current_user_id);
        let mut row_layout_y = 8. + row_gap;
        items.push(div().flex_none().h(px(8.)).into_any_element());
        let mut sections = if self.sections.is_empty() {
            vec![ChatSectionViewModel {
                section_id: "conversations".into(),
                title: tr(locale, "chat-sections.conversations", "Conversas").to_string(),
                kind: "conversations".into(),
                expanded: true,
                chat_ids: Vec::new(),
            }]
        } else {
            self.sections.clone()
        };
        let muted_count = self
            .conversations
            .iter()
            .filter(|chat| chat.section_id.as_ref() == "system:muted-chats")
            .count();
        let meeting_count = self
            .conversations
            .iter()
            .filter(|chat| chat.section_id.as_ref() == "system:meeting-chats")
            .count();
        let channel_count = self
            .conversations
            .iter()
            .filter(|chat| chat.section_id.as_ref() == "system:channels")
            .count();
        let hidden_team_channel_count = self
            .conversations
            .iter()
            .filter(|chat| chat.section_id.as_ref() == "system:hidden-teams")
            .count();
        for (section_id, title, kind, count) in [
            (
                "system:muted-chats",
                tr(locale, "chat-list.mutedSection", "Silenciados").to_string(),
                "system",
                self.show_muted_chats.then_some(muted_count).unwrap_or(0),
            ),
            (
                "system:meeting-chats",
                tr(locale, "chat-list.meetingSection", "Reuniões").to_string(),
                "system",
                self.show_meeting_chats
                    .then_some(meeting_count)
                    .unwrap_or(0),
            ),
            (
                "system:channels",
                tr(locale, "chat-list.channelsSection", "Canais").to_string(),
                "system",
                channel_count,
            ),
            (
                "system:hidden-teams",
                tr(locale, "chat-list.hiddenTeamsSection", "Equipes ocultas").to_string(),
                "system",
                hidden_team_channel_count,
            ),
        ] {
            if count > 0 {
                sections.push(ChatSectionViewModel {
                    section_id: section_id.into(),
                    title,
                    kind: kind.into(),
                    expanded: self
                        .section_expanded_overrides
                        .get(section_id)
                        .copied()
                        .unwrap_or(true),
                    chat_ids: Vec::new(),
                });
            }
        }
        let mut section_positions = Vec::with_capacity(sections.len());
        let mut chat_drop_positions = Vec::with_capacity(sections.len());
        let mut section_position_y = row_layout_y;
        for (section_index, section) in sections.iter().enumerate() {
            let top_margin = if section_index == 0 {
                0.0
            } else {
                section_gap - row_gap
            };
            let header_height = section_header_height + top_margin;
            section_positions.push((
                section.section_id.clone(),
                section_position_y,
                header_height,
            ));
            let expanded = self
                .section_expanded_overrides
                .get(&section.section_id)
                .copied()
                .unwrap_or(section.expanded);
            let count = indices_by_section
                .get(section.section_id.as_str())
                .map_or(0, Vec::len);
            let displayed_count = if expanded {
                self.chat_section_visible_count(&section.section_id, count)
            } else {
                0
            };
            let mut section_height = header_height + row_gap;
            section_height +=
                displayed_count as f32 * (chat_list_item::CHAT_LIST_ROW_HEIGHT + row_gap);
            if expanded
                && (displayed_count < count
                    || self
                        .chat_section_row_limits
                        .contains_key(&section.section_id))
            {
                section_height += 28. + row_gap;
            }
            // A conversation can be dropped anywhere inside an expanded
            // section, including on its rows, rather than only on the header.
            chat_drop_positions.push((
                section.section_id.clone(),
                section_position_y,
                section_height,
            ));
            section_position_y += section_height;
        }
        let drag_section_positions = section_positions.clone();
        let drag_chat_drop_positions = chat_drop_positions.clone();
        let section_layout_transition_active = !self.section_transitions.is_empty();
        let mut current_section_positions = HashMap::new();
        for (section_index, section) in sections.iter().enumerate() {
            let section_id = section.section_id.clone();
            let manage_section_id = section.section_id.clone();
            let manage_section_can_move = section.kind == "custom";
            let header_y = row_layout_y;
            current_section_positions.insert(section_id.clone(), header_y);
            let drag_section_id = section_id.clone();
            let click_section_id = section_id.clone();
            let expanded = self
                .section_expanded_overrides
                .get(&section_id)
                .copied()
                .unwrap_or(section.expanded);
            let transition = self.section_transitions.get(&section_id).copied();
            // Keep rows mounted briefly on close so the spring can clip them out.
            let render_section_content =
                expanded || transition.is_some_and(|(target_expanded, _)| !target_expanded);
            let header_title = SharedString::from(section.title.clone());
            let unread_state = self.section_unread_index.state(&section_id);
            let unread_chat_count = unread_state.badge_count();
            let header_title_color = if unread_state.has_unread() {
                theme.color_rgb("chatSectionTitlePrimary")
            } else {
                theme.color_rgb("chatSectionTitleSecondary")
            };
            let header_title_weight = if unread_state.has_unread() {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            };
            let header_accessible_label = if unread_chat_count > 0 {
                SharedString::from(format!(
                    "{header_title}, {unread_chat_count} {}",
                    tr(
                        locale,
                        "chat-list.unreadConversations",
                        "conversas não lidas"
                    )
                ))
            } else if unread_state.has_unread() {
                SharedString::from(format!(
                    "{header_title}, {}",
                    tr(locale, "chat-list.unread", "não lidas")
                ))
            } else {
                header_title.clone()
            };
            let show_section_menu = manage_section_can_move
                && self.hovered_section_id.as_deref() == Some(section_id.as_str());
            let hover_section_id = section_id.clone();
            let section_header_top_margin = if section_index == 0 {
                0.0
            } else {
                section_gap - row_gap
            };
            let header_delegate_height = section_header_height + section_header_top_margin;
            let is_dragging = self
                .section_drag
                .as_ref()
                .is_some_and(|(dragged, _, _)| dragged == &section_id);
            let is_drop_target = (self.section_drop_target.as_deref() == Some(section_id.as_str())
                && self
                    .section_drag
                    .as_ref()
                    .is_some_and(|(dragged, _, _)| dragged != &section_id))
                || self.chat_drop_target.as_deref() == Some(section_id.as_str());
            let trailing_control = if show_section_menu {
                let menu_section_id = section_id.clone();
                let menu_label =
                    SharedString::from(tr(locale, "chat-sections.options", "Opções da seção"));
                div()
                    .w(px(28.))
                    .h(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "chat-section-options-{}",
                                section_id
                            )))
                            .role(gpui::Role::Button)
                            .aria_label(menu_label.clone())
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.color("surface3")))
                            .child(crate::ui::assets::fluent_icon(
                                "MoreHorizontalRegular",
                                if theme.is_dark { "muted" } else { "light" },
                                14.,
                            ))
                            .tooltip(move |_, cx| {
                                cx.new(|_| StyledToolTip::new(theme, menu_label.clone()))
                                    .into()
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _, _, cx| {
                                    cx.stop_propagation();
                                }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.section_manager_open = true;
                                this.section_manager_rename_id = None;
                                this.section_manager_delete_id = None;
                                this.section_manager_issue = None;
                                this.section_manager_target_id = Some(menu_section_id.clone());
                                cx.notify();
                            })),
                    )
            } else {
                div()
                    .w(px(28.))
                    .h(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .when(
                        section_unread_badge_visible(expanded, unread_chat_count),
                        |slot| slot.child(render_section_unread_badge(theme, unread_chat_count)),
                    )
            };
            let header_content = div()
                .mt(px(section_header_top_margin))
                .h(px(section_header_height))
                .flex()
                .items_center()
                .px(px(24.))
                .gap(px(6.))
                .cursor_pointer()
                .child(crate::ui::assets::fluent_icon(
                    if expanded {
                        "ChevronDownRegular"
                    } else {
                        "ChevronRightRegular"
                    },
                    if theme.is_dark { "muted" } else { "light" },
                    14.,
                ))
                .child(div().flex_1().min_w(px(0.)).h_full().child(
                    sidebar_label::label_with_weight(
                        header_title.clone(),
                        header_title_color,
                        14.,
                        0.,
                        header_title_weight,
                    ),
                ))
                .child(trailing_control);
            let header = div()
                .id(SharedString::from(format!(
                    "chat-section-header-{}",
                    section.section_id
                )))
                .role(gpui::Role::Button)
                .aria_label(header_accessible_label)
                .h(px(header_delegate_height))
                .mb(px(row_gap))
                .rounded(px(6.))
                .when(is_dragging, |element| element.opacity(0.55))
                .when(is_drop_target, |element| {
                    element.bg(theme.color("brandWash"))
                })
                .cursor_pointer()
                .child(header_content)
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        if this.hovered_section_id.as_deref() != Some(hover_section_id.as_str()) {
                            this.hovered_section_id = Some(hover_section_id.clone());
                            cx.notify();
                        }
                    } else if this.hovered_section_id.as_deref() == Some(hover_section_id.as_str())
                    {
                        this.hovered_section_id = None;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.section_drag_suppress_click_for.take().is_some() {
                        return;
                    }
                    let expanded = if let Some(section) = this
                        .sections
                        .iter_mut()
                        .find(|s| s.section_id == click_section_id)
                    {
                        section.expanded = !section.expanded;
                        this.section_expanded_overrides
                            .insert(section.section_id.clone(), section.expanded);
                        section.expanded
                    } else {
                        let next_expanded = !this
                            .section_expanded_overrides
                            .get(&click_section_id)
                            .copied()
                            .unwrap_or(true);
                        this.section_expanded_overrides
                            .insert(click_section_id.clone(), next_expanded);
                        next_expanded
                    };
                    this.section_header_move_offsets.clear();
                    this.chat_row_move_offsets.clear();
                    this.section_transition_generation =
                        this.section_transition_generation.wrapping_add(1);
                    let generation = this.section_transition_generation;
                    if cx.reduce_motion() {
                        this.section_transitions.remove(&click_section_id);
                    } else {
                        this.section_transitions
                            .insert(click_section_id.clone(), (expanded, generation));
                        let section_id = click_section_id.clone();
                        cx.spawn(
                            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                                cx.background_executor()
                                    .timer(CHAT_LIST_SECTION_TRANSITION_DURATION)
                                    .await;
                                let _ = view.update(cx, |this, cx| {
                                    if this.section_transitions.get(&section_id).is_some_and(
                                        |(_, active_generation)| *active_generation == generation,
                                    ) {
                                        this.section_transitions.remove(&section_id);
                                        cx.notify();
                                    }
                                });
                            },
                        )
                        .detach();
                    }
                    if expanded {
                        this.enqueue_projected_chatlist_warmup();
                    }
                    if this.authenticated {
                        this.emit(ChatAction::SetSectionExpanded {
                            section_id: click_section_id.clone(),
                            expanded,
                        });
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        this.begin_section_drag(
                            drag_section_id.clone(),
                            header_y,
                            event.position.y / px(1.),
                            manage_section_can_move,
                            cx,
                        );
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        if !manage_section_can_move {
                            return;
                        }
                        this.section_manager_open = true;
                        this.section_manager_rename_id = None;
                        this.section_manager_delete_id = None;
                        this.section_manager_issue = None;
                        this.section_manager_target_id = Some(manage_section_id.clone());
                        cx.notify();
                    }),
                );
            let movement = if section_layout_transition_active {
                None
            } else {
                self.section_header_positions
                    .get(&section_id)
                    .copied()
                    .filter(|previous_y| (previous_y - header_y).abs() > 0.5)
                    .map(|previous_y| {
                        self.section_header_move_generation =
                            self.section_header_move_generation.wrapping_add(1);
                        let movement = (previous_y - header_y, self.section_header_move_generation);
                        self.section_header_move_offsets
                            .insert(section_id.clone(), movement);
                        movement
                    })
                    .or_else(|| self.section_header_move_offsets.get(&section_id).copied())
            };
            let header = div()
                .id(SharedString::from(format!(
                    "chat-section-header-anchor-{}",
                    section_id
                )))
                .relative()
                .flex_none()
                .child(header);
            let header = if let Some((offset, _)) = movement {
                header.with_animation(
                    SharedString::from(format!("chat-section-move-{section_id}")),
                    Animation::new(Duration::from_millis(190)).with_easing(ease_out_quint()),
                    move |header, progress| header.top(px(offset * (1.0 - progress))),
                )
            } else {
                header.with_animation(
                    SharedString::from(format!("chat-section-add-{section_id}")),
                    Animation::new(Duration::from_millis(1)).with_easing(ease_out_quint()),
                    |header, _| header,
                )
            };
            row_layout_y += header_delegate_height + row_gap;
            let section_content_start_y = row_layout_y;
            let mut section_items = Vec::<AnyElement>::new();
            if !render_section_content {
                items.push(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .child(header.into_any_element())
                        .child(animated_chat_section_content(
                            &section_id,
                            0.,
                            section_items,
                        ))
                        .into_any_element(),
                );
                continue;
            }
            let mut content_layout_y = section_content_start_y;
            let mut skipped_height = 0.;
            let section_indices = indices_by_section
                .get(section_id.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default();
            let displayed_count =
                self.chat_section_visible_count(&section_id, section_indices.len());
            for &index in section_indices.iter().take(displayed_count) {
                let chat = &self.conversations[index];
                let row_key = chat_list_row_key(chat);
                let row_layout_top = content_layout_y;
                let row_pitch = chat_list_item::CHAT_LIST_ROW_HEIGHT + row_gap;
                content_layout_y += row_pitch;
                let row_in_viewport = row_layout_top + chat_list_item::CHAT_LIST_ROW_HEIGHT
                    >= viewport_top
                    && row_layout_top <= viewport_top + viewport_height;
                if row_in_viewport {
                    viewport_visible_chat_rows += 1;
                }
                current_chat_row_positions.insert(row_key.clone(), row_layout_top);
                if content_layout_y < first_row_y || row_layout_top > last_row_y {
                    self.chat_row_move_offsets.remove(&row_key);
                    skipped_height += row_pitch;
                    continue;
                }
                if skipped_height > 0. {
                    section_items.push(div().flex_none().h(px(skipped_height)).into_any_element());
                    skipped_height = 0.;
                }
                let selected = if chat.is_team_channel {
                    self.selected_team_channel_chat_id.as_deref() == Some(chat.chat_id.as_str())
                } else {
                    selected_id.as_deref() == Some(chat.chat_id.as_str())
                };
                let context_chat_id = chat.chat_id.clone();
                let menu_chat_id = chat.chat_id.clone();
                let no_avatar_data = ChatAvatarData::default();
                let avatar_data = self
                    .avatar_data
                    .get(&chat.chat_id)
                    .unwrap_or(&no_avatar_data);
                let profile_photo = avatar_data.profile_photo.as_deref();
                let application_identity =
                    crate::domain::message::ConversationParticipantKind::from_provider_id(
                        &chat.profile_id,
                    ) == crate::domain::message::ConversationParticipantKind::Application;
                let avatar_members = if normalized_current_user_id.is_empty() {
                    Vec::new()
                } else {
                    avatar_data
                        .members
                        .iter()
                        .filter(|member| {
                            normalize_chat_user_id(&member.user_id) != normalized_current_user_id
                        })
                        .cloned()
                        .take(4)
                        .collect::<Vec<_>>()
                };
                let avatar_roster_missing = avatar_members.is_empty()
                    || avatar_members
                        .iter()
                        .any(|member| member.photo.as_deref().is_none_or(str::is_empty));
                let custom_avatar_missing = chat.has_custom_avatar
                    && avatar_data
                        .custom_avatar
                        .as_deref()
                        .is_none_or(str::is_empty);
                let custom_avatar_metadata_unknown =
                    chat.group && !chat.avatar_photo_metadata_known;
                let profile_photo_missing = !chat.group
                    && !chat.profile_id.is_empty()
                    && profile_photo.is_none_or(|photo| photo.trim().is_empty());
                if chat.group
                    && !chat.meeting
                    && (avatar_roster_missing
                        || custom_avatar_missing
                        || custom_avatar_metadata_unknown)
                    && self.requested_avatar_rosters.insert(chat.chat_id.clone())
                {
                    self.emit(ChatAction::RequestChatAvatarMembers {
                        chat_id: chat.chat_id.clone(),
                    });
                } else if profile_photo_missing
                    && !chat.meeting
                    && self.requested_avatar_rosters.insert(chat.chat_id.clone())
                {
                    self.emit(ChatAction::RequestChatAvatarMembers {
                        chat_id: chat.chat_id.clone(),
                    });
                }
                let avatar_presence = if !avatar_data.presence.is_empty() {
                    avatar_data.presence.as_str()
                } else {
                    chat.presence.as_str()
                };
                let profile_key = profile_user_key(&chat.profile_id);
                let profile_details = self
                    .profile_hover_details
                    .get(&profile_key)
                    .map(|(details, _)| details);
                let (availability_summary, working_hours_text, local_time, local_time_label) =
                    chat_profile_hover_card::profile_schedule_labels(
                        locale,
                        avatar_presence,
                        avatar_data.last_seen_at,
                        profile_details,
                    );
                let org_chart = profile_details.and_then(|details| details.get("orgChart"));
                let manager = org_chart.and_then(|value| value.get("manager"));
                let direct_reports = org_chart
                    .and_then(|value| value.get("directReports"))
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|person| {
                        let name = person.get("displayName")?.as_str()?.trim();
                        (!name.is_empty()).then(|| {
                            (
                                name.to_owned(),
                                person
                                    .get("jobTitle")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned(),
                            )
                        })
                    })
                    .collect::<Vec<_>>();
                let hover_profile = HoverProfile {
                    id: chat.profile_id.clone(),
                    conversation_id: chat.chat_id.clone(),
                    chat_title: chat.title.clone(),
                    display_name: profile_details
                        .and_then(|details| details.get("displayName"))
                        .and_then(serde_json::Value::as_str)
                        .filter(|name| !name.trim().is_empty())
                        .unwrap_or(&chat.title)
                        .to_owned(),
                    initials: chat.initials.clone(),
                    tint: chat.tint,
                    photo: avatar_data.profile_photo.clone(),
                    presence: avatar_presence.to_owned(),
                    presence_text: if avatar_presence.is_empty() {
                        tr(
                            locale,
                            "profile-hover.presenceUnavailable",
                            "Presença indisponível",
                        )
                        .to_string()
                    } else {
                        tr(
                            locale,
                            &format!("presence.status.{avatar_presence}"),
                            avatar_presence,
                        )
                        .to_string()
                    },
                    last_seen_text: availability_summary,
                    working_hours_text,
                    department: profile_details
                        .and_then(|details| details.get("department"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    job_title: profile_details
                        .and_then(|details| details.get("jobTitle"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    email: profile_details
                        .and_then(|details| {
                            details
                                .get("mail")
                                .or_else(|| details.get("userPrincipalName"))
                        })
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    local_time,
                    local_time_label,
                    status_message: profile_details
                        .and_then(|details| details.get("statusMessage"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    out_of_office_message: profile_details
                        .and_then(|details| details.get("outOfOfficeMessage"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    out_of_office: profile_details
                        .and_then(|details| details.get("outOfOffice"))
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    work_location: profile_details
                        .and_then(|details| details.get("workLocation"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    manager_name: manager
                        .and_then(|person| person.get("displayName"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    manager_title: manager
                        .and_then(|person| person.get("jobTitle"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    direct_reports,
                    ..HoverProfile::default()
                };
                let card_chat_id = chat.chat_id.clone();
                let card_chat_title = chat.title.clone();
                let card_action_handler = self.action_handler.clone();
                let card_initial_profile = hover_profile.clone();
                let profile_card = self
                    .profile_cards
                    .entry(chat.chat_id.clone())
                    .or_insert_with(|| {
                        cx.new(move |_| {
                            ChatProfileHoverCard::with_action_handler(
                                theme,
                                locale,
                                card_initial_profile,
                                move |intent| {
                                    let Some(handler) = card_action_handler.as_ref() else {
                                        return;
                                    };
                                    match intent {
                                        ChatProfileHoverCardIntent::ConversationRequested {
                                            ..
                                        } => {
                                            handler(ChatAction::OpenChat {
                                                chat_id: card_chat_id.clone(),
                                                title: card_chat_title.clone(),
                                            });
                                        }
                                        ChatProfileHoverCardIntent::QuickMessageRequested {
                                            conversation_id,
                                            message,
                                        } => {
                                            handler(ChatAction::SendQuickMessage {
                                                conversation_id,
                                                message,
                                            });
                                        }
                                        ChatProfileHoverCardIntent::EmailRequested { email } => {
                                            handler(ChatAction::EmailProfile { email });
                                        }
                                        ChatProfileHoverCardIntent::CopyEmailRequested {
                                            email,
                                        } => {
                                            handler(ChatAction::CopyProfileEmail { email });
                                        }
                                        ChatProfileHoverCardIntent::ProfileDetailsRequested {
                                            profile,
                                            ..
                                        } => {
                                            handler(ChatAction::OpenProfile {
                                                user_id: profile.id,
                                                display_name: profile.display_name,
                                            });
                                        }
                                        ChatProfileHoverCardIntent::DismissRequested => {
                                            handler(ChatAction::DismissProfileHover {
                                                chat_id: card_chat_id.clone(),
                                            });
                                        }
                                    }
                                },
                            )
                        })
                    })
                    .clone();
                profile_card.update(cx, |card, cx| {
                    card.set_theme_locale(theme, locale);
                    if card.profile != hover_profile {
                        card.set_profile(hover_profile, cx);
                    }
                });
                let has_profile = !chat.group
                    && !chat.meeting
                    && !chat.is_team_channel
                    && !application_identity
                    && !chat.profile_id.is_empty();
                let avatar_hover_chat_id = chat.chat_id.clone();
                let on_profile_avatar_hover = cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.profile_hover_mention_anchor = None;
                        this.profile_mention_hover_user = None;
                    }
                    this.schedule_profile_hover(avatar_hover_chat_id.clone(), false, *hovered, cx);
                });
                let click_profile_user_id = chat.profile_id.clone();
                let click_profile_name = chat.title.clone();
                let on_profile_avatar_click = cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.emit(ChatAction::OpenProfile {
                        user_id: click_profile_user_id.clone(),
                        display_name: click_profile_name.clone(),
                    });
                });
                let long_press_chat_id = context_chat_id.clone();
                let release_chat_id = context_chat_id.clone();
                let hover_cancel_chat_id = context_chat_id.clone();
                let click_chat_id = context_chat_id.clone();
                let row_is_channel = chat.is_team_channel;
                let typing_preview =
                    self.typing_preview_for_chat_list(&chat.chat_id, chat.group, &chat.title);
                // A stored "call started" event can outlive the actual meeting
                // when no matching end event is present. Scheduled meeting
                // rows must use the event-driven live-state monitor instead.
                let active_meeting = if chat.meeting {
                    self.live_meetings.contains_key(&chat.chat_id)
                } else {
                    chat.active_meeting
                };
                let menu_focus = self
                    .context_menu_trigger_focus
                    .as_ref()
                    .filter(|(focused_chat_id, _)| focused_chat_id == &context_chat_id)
                    .map(|(_, handle)| handle.clone())
                    .unwrap_or_else(|| cx.focus_handle());
                let menu_focus_for_open = menu_focus.clone();
                let animate_typing = row_in_viewport && !reduce_motion;
                let _row_profile = crate::dev_profiling::profile_scope("ui.chat.sidebar_row");
                let row = chat_list_item::render_row_with_profile_hover(
                    theme,
                    locale,
                    &row_key,
                    &chat.initials,
                    chat.tint,
                    &chat.title,
                    if self.show_previews {
                        &chat.preview
                    } else {
                        ""
                    },
                    &chat.time,
                    &chat.unread,
                    chat.mention,
                    avatar_presence,
                    selected,
                    chat.group,
                    chat.is_team_channel,
                    chat.muted,
                    chat.meeting,
                    active_meeting,
                    chat.draft,
                    &typing_preview,
                    animate_typing,
                    &avatar_members,
                    profile_photo,
                    application_identity,
                    avatar_data.custom_avatar.as_deref(),
                    has_profile,
                    on_profile_avatar_hover,
                    on_profile_avatar_click,
                    cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.context_menu_chat_id = Some(menu_chat_id.clone());
                        this.context_menu_trigger_focus =
                            Some((menu_chat_id.clone(), menu_focus_for_open.clone()));
                        this.context_menu_from_header = false;
                        let position = event.position();
                        this.context_menu_position = position;
                        this.context_menu_anchor = Anchor::TopRight;
                        this.context_menu_focus_pending = true;
                        this.context_menu_move_submenu_open = false;
                        this.context_menu_move_anchor = None;
                        this.context_menu_move_focus_pending = false;
                        this.context_menu_open = true;
                        cx.notify();
                    }),
                    menu_focus,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.chat_row_drag_suppress_click_for.as_deref()
                        == Some(click_chat_id.as_str())
                    {
                        this.chat_row_drag_suppress_click_for = None;
                        return;
                    }
                    if this.chat_row_long_press_suppress_click.as_deref()
                        == Some(click_chat_id.as_str())
                    {
                        this.chat_row_long_press_suppress_click = None;
                        return;
                    }
                    this.chat_row_long_press_suppress_click = None;
                    let channel = this
                        .conversations
                        .get(index)
                        .filter(|chat| chat.is_team_channel)
                        .map(|chat| (chat.team_id.clone(), chat.channel_id.clone()));
                    if let Some((team_id, channel_id)) = channel {
                        this.emit(ChatAction::OpenTeamChannel {
                            team_id,
                            channel_id,
                        });
                    } else {
                        this.choose_chat(index, cx);
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        this.begin_chat_row_press(long_press_chat_id.clone(), event.position, cx);
                        this.begin_chat_row_drag(
                            long_press_chat_id.clone(),
                            event.position.y / px(1.),
                            row_layout_top,
                            row_is_channel,
                        );
                    }),
                )
                .on_mouse_up(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, _| {
                        this.finish_chat_row_press(&release_chat_id);
                    }),
                )
                .on_hover(cx.listener(move |this, hovered: &bool, _, _| {
                    if !*hovered {
                        this.finish_chat_row_press(&hover_cancel_chat_id);
                    }
                }))
                .on_mouse_up(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                        this.context_menu_chat_id = Some(context_chat_id.clone());
                        this.context_menu_trigger_focus = None;
                        this.context_menu_from_header = false;
                        this.context_menu_position = event.position;
                        this.context_menu_anchor = Anchor::TopLeft;
                        this.context_menu_focus_pending = true;
                        this.context_menu_move_submenu_open = false;
                        this.context_menu_move_anchor = None;
                        this.context_menu_move_focus_pending = false;
                        this.context_menu_open = true;
                        cx.notify();
                    }),
                );
                let movement = if section_layout_transition_active {
                    None
                } else {
                    self.chat_row_positions
                        .get(&row_key)
                        .copied()
                        .filter(|previous_top| (previous_top - row_layout_top).abs() > 0.5)
                        .map(|previous_top| {
                            self.chat_row_move_generation =
                                self.chat_row_move_generation.wrapping_add(1);
                            let offset = previous_top - row_layout_top;
                            let generation = self.chat_row_move_generation;
                            let movement = (offset, generation);
                            self.chat_row_move_offsets.insert(row_key.clone(), movement);
                            movement
                        })
                        .or_else(|| self.chat_row_move_offsets.get(&row_key).copied())
                };
                let mut row_key_hasher = std::collections::hash_map::DefaultHasher::new();
                row_key.hash(&mut row_key_hasher);
                let row_animation_key = row_key_hasher.finish();
                let row = div()
                    .id(SharedString::from(format!("chat-row-anchor-{row_key}")))
                    .relative()
                    .flex_none()
                    .mb(px(chat_list_item::CHAT_LIST_ROW_GAP))
                    .child(row);
                let row = if let Some((offset, generation)) = movement {
                    row.with_animation(
                        ("chat-row-move", generation),
                        Animation::new(Duration::from_millis(190)).with_easing(ease_out_quint()),
                        move |row, progress| row.top(px(offset * (1. - progress))),
                    )
                    .into_any_element()
                } else if !section_layout_transition_active
                    && !self.chat_row_positions.contains_key(&row_key)
                {
                    row.with_animation(
                        ("chat-row-add", row_animation_key),
                        Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint()),
                        |row, progress| row.opacity(progress),
                    )
                    .into_any_element()
                } else {
                    row.into_any_element()
                };
                section_items.push(row);
                rendered_chat_rows += 1;
            }
            if skipped_height > 0. {
                section_items.push(div().flex_none().h(px(skipped_height)).into_any_element());
            }
            let can_show_more = displayed_count < section_indices.len();
            let expanded_rows =
                !can_show_more && self.chat_section_row_limits.contains_key(&section_id);
            if can_show_more || expanded_rows {
                let label = tr(
                    locale,
                    if expanded_rows {
                        "chat-list.showLess"
                    } else {
                        "chat-list.seeMore"
                    },
                    if expanded_rows {
                        "Ver menos"
                    } else {
                        "Ver mais"
                    },
                );
                let section_id_for_click = section_id.clone();
                section_items.push(
                    div()
                        .id(SharedString::from(format!("{}-see-more", section_id)))
                        .w_full()
                        .h(px(28.))
                        .mb(px(row_gap))
                        .pl(px(52.))
                        .flex()
                        .items_center()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .cursor_pointer()
                        .hover(|style| style.text_color(rgb(theme.text)))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if expanded_rows {
                                this.chat_section_row_limits.remove(&section_id_for_click);
                            } else {
                                this.chat_section_row_limits.insert(
                                    section_id_for_click.clone(),
                                    displayed_count.saturating_add(CHAT_SECTION_PAGE_SIZE),
                                );
                                this.enqueue_projected_chatlist_warmup();
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                content_layout_y += 28. + row_gap;
            }
            let natural_content_height = content_layout_y - section_content_start_y;
            let target_content_height = if expanded { natural_content_height } else { 0. };
            let section_content =
                animated_chat_section_content(&section_id, target_content_height, section_items);
            items.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .child(header.into_any_element())
                    .child(section_content)
                    .into_any_element(),
            );
            row_layout_y = section_content_start_y + target_content_height;
        }
        self.section_header_positions = current_section_positions;
        self.section_header_move_offsets
            .retain(|section_id, _| self.section_header_positions.contains_key(section_id));
        self.chat_row_positions = current_chat_row_positions;
        if self.authenticated && !self.startup_list_first_render_logged {
            let expanded_sections = self
                .sections
                .iter()
                .filter(|section| section.expanded)
                .count();
            let default_section_ids = self
                .sections
                .iter()
                .filter(|section| section.kind == "conversations")
                .map(|section| section.section_id.as_str())
                .collect::<HashSet<_>>();
            let default_rows = self
                .conversations
                .iter()
                .filter(|chat| default_section_ids.contains(chat.section_id.as_ref()))
                .collect::<Vec<_>>();
            let visible_ids = indices_by_section
                .values()
                .flatten()
                .map(|index| self.conversations[*index].chat_id.as_str())
                .collect::<HashSet<_>>();
            let default_visible_count = default_rows
                .iter()
                .filter(|chat| visible_ids.contains(chat.chat_id.as_str()))
                .count();
            let default_meeting_count = default_rows.iter().filter(|chat| chat.meeting).count();
            let default_inactive_meeting_count = default_rows
                .iter()
                .filter(|chat| chat.meeting && !chat.active_meeting)
                .count();
            crate::startup_trace::sample(
                "first_render",
                crate::startup_trace::generation(),
                &crate::startup_trace::next_operation("chat-list-render"),
                &format!(
                    "logical_item_count={} filtered_item_count={} default_section_rows={} default_section_visible_rows={} default_section_meeting_rows={} default_section_inactive_meeting_rows={} viewport_visible_item_count={} rendered_with_overscan={} section_count={} expanded_section_count={} virtual_element_count={} viewport_height_px={:.1} scroll_top_px={:.1} has_more={} loading_more={}",
                    self.conversations.len(),
                    filtered_item_count,
                    default_rows.len(),
                    default_visible_count,
                    default_meeting_count,
                    default_inactive_meeting_count,
                    viewport_visible_chat_rows,
                    rendered_chat_rows,
                    self.sections.len(),
                    expanded_sections,
                    items.len(),
                    viewport_height,
                    viewport_top,
                    self.has_more,
                    self.loading_more_chats
                ),
            );
            self.startup_list_first_render_logged = true;
        }
        self.chat_row_move_offsets
            .retain(|row_key, _| self.chat_row_positions.contains_key(row_key));
        self.profile_cards.retain(|chat_id, _| {
            self.profile_card_visible_chat_id.as_ref() == Some(chat_id)
                || self.profile_card_closing_chat_id.as_ref() == Some(chat_id)
                || self
                    .conversations
                    .iter()
                    .filter(|chat| &chat.chat_id == chat_id)
                    .any(|chat| {
                        self.chat_row_positions
                            .get(&chat_list_row_key(chat))
                            .is_some_and(|top| {
                                *top <= last_row_y
                                    && *top + chat_list_item::CHAT_LIST_ROW_HEIGHT >= first_row_y
                            })
                    })
        });
        let selected_chip_color = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            theme.brand
        } else if theme.is_dark {
            0x5053B2
        } else {
            theme.brand
        };
        let unread_active = self.unread_only;
        let unread_chip = div()
            .id("chat-filter-unread")
            .role(gpui::Role::Button)
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(px(24.))
            .px(px(12.))
            .rounded_full()
            .bg(if unread_active {
                rgb(selected_chip_color)
            } else {
                theme.color("transparent")
            })
            .text_color(rgb(if unread_active {
                theme.color_rgb("textOnAccent")
            } else {
                theme.muted
            }))
            .text_size(px(12.))
            .font_weight(FontWeight::NORMAL)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if unread_active {
                        selected_chip_color
                    } else {
                        theme.line
                    })),
            )
            .child(tr(locale, "chat-list.unread", "Não lido"))
            .cursor_pointer()
            .hover(|style| style.opacity(0.92))
            .on_click(cx.listener(|this, _, _, cx| {
                this.unread_only = !this.unread_only;
                if this.unread_only {
                    this.refresh_unread_states();
                }
                if this.unread_only && this.has_more {
                    this.schedule_chat_list_end_check(cx);
                }
                cx.notify();
            }))
            .into_any_element();
        let filters = [
            (ChatFilter::Chats, tr(locale, "chat-list.chats", "Chats")),
            (
                ChatFilter::Meetings,
                tr(locale, "chat-list.meetings", "Chats de reunião"),
            ),
        ];
        let filter_buttons = std::iter::once(unread_chip)
            .chain(filters.into_iter().map(|(filter, label)| {
                let active = self.filter == filter;
                div()
                    .id(SharedString::from(format!("chat-filter-{filter:?}")))
                    .role(gpui::Role::Button)
                    .relative()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(24.))
                    .px(px(12.))
                    .rounded_full()
                    .bg(if active {
                        rgb(selected_chip_color)
                    } else {
                        theme.color("transparent")
                    })
                    .text_color(rgb(if active {
                        theme.color_rgb("textOnAccent")
                    } else {
                        theme.muted
                    }))
                    .text_size(px(12.))
                    .font_weight(FontWeight::NORMAL)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(if active {
                                selected_chip_color
                            } else {
                                theme.line
                            })),
                    )
                    .child(label)
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.92))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.filter = filter;
                        if filter == ChatFilter::Meetings && this.has_more {
                            this.schedule_chat_list_end_check(cx);
                        }
                        if this.unread_only {
                            this.request_unknown_unread_states();
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            }))
            .collect::<Vec<_>>();
        let empty_issue = self
            .conversations
            .is_empty()
            .then(|| self.issue.clone())
            .flatten();
        let list = div()
            .id("chat-list-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.chat_list_scroll_handle)
            .on_scroll(cx.listener(Self::on_chat_list_scroll_wheel))
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                    this.update_section_drag(
                        event.position.y / px(1.),
                        &drag_section_positions,
                        cx,
                    );
                    this.update_chat_row_drag(
                        event.position.y / px(1.),
                        &drag_chat_drop_positions,
                        cx,
                    );
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_section_drag(cx);
                    this.finish_chat_row_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_section_drag(cx);
                    this.finish_chat_row_drag(cx);
                }),
            )
            .children(items)
            .when(self.loading && self.conversations.is_empty(), |list| {
                list.children(chat_list_loading_rows(theme, self.chat_list_width))
            });
        let filter_input = if self.chatlist_filter_visible {
            Some(self.ensure_chatlist_filter_input(cx))
        } else {
            None
        };
        if self.chatlist_filter_focus_pending {
            self.chatlist_filter_focus_pending = false;
            if let Some(input) = filter_input.as_ref() {
                let focus = input.read(cx).focus_handle();
                window.focus(&focus, cx);
            }
        }
        let chat_title = tr(locale, "chat-list.chat", "Chat");
        let title = div()
            .id("chat-list-title")
            .role(gpui::Role::Heading)
            .aria_label(chat_title.clone())
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .child(sidebar_label::label(chat_title, theme.text, 17., -0.68));
        let icon_tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let search_focus = self
            .chatlist_search_focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        if self.chatlist_search_focus_pending {
            self.chatlist_search_focus_pending = false;
            window.focus(&search_focus, cx);
        }
        let more_focus = self
            .chatlist_more_focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let create_focus = self
            .chatlist_create_focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let more_label = tr(locale, "chat-list.moreOptions", "Mais opções da lista");
        let more_tooltip = more_label.clone();
        let more_trigger_focus = more_focus.clone();
        let more_icon = div()
            .id("chat-list-more-options")
            .role(gpui::Role::Button)
            .track_focus(&more_focus)
            .size(px(28.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|style| style.bg(theme.color("surface3")))
            .child(crate::ui::assets::fluent_icon(
                "MoreHorizontalRegular",
                icon_tone,
                16.,
            ))
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(theme, more_tooltip.clone()))
                    .into()
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, _window, cx| {
                    this.chatlist_header_menu = Some(ChatlistHeaderMenuState {
                        kind: ChatlistHeaderMenuKind::More,
                        position: event.position(),
                        anchor: Anchor::TopLeft,
                        trigger_focus: more_trigger_focus.clone(),
                    });
                    this.chatlist_menu_focus_pending = true;
                    cx.notify();
                }),
            );
        let filter_label = tr(locale, "chat-list.filter", "Filtrar chats");
        let filter_tooltip = filter_label.clone();
        let search_icon = div()
            .id("chat-list-filter")
            .role(gpui::Role::Button)
            .track_focus(&search_focus)
            .size(px(28.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rgb(if self.chatlist_filter_visible {
                theme.brand_bright
            } else {
                theme.muted
            }))
            .hover(|style| style.bg(theme.color("surface3")))
            .child(crate::ui::assets::fluent_icon(
                "SearchRegular",
                if self.chatlist_filter_visible {
                    "brand"
                } else {
                    icon_tone
                },
                16.,
            ))
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(theme, filter_tooltip.clone()))
                    .into()
            })
            .on_click(cx.listener(|this, _, _, cx| {
                if this.chatlist_filter_visible {
                    this.close_chatlist_filter(cx);
                } else {
                    this.chatlist_filter_visible = true;
                    this.chatlist_filter_focus_pending = true;
                    cx.notify();
                }
            }));
        let new_chat_label = tr(locale, "chat-list.newMessage", "Nova mensagem");
        let new_chat_tooltip = new_chat_label.clone();
        let new_chat = div()
            .id("chat-list-new-message")
            .size(px(28.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(crate::ui::assets::fluent_icon(
                "Compose20Regular",
                icon_tone,
                16.,
            ))
            .hover(|style| style.bg(theme.color("surface3")))
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(theme, new_chat_tooltip.clone()))
                    .into()
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_new_chat(cx);
            }));
        let create_menu_label = tr(locale, "chat-list.newItems", "Novos itens");
        let create_menu_tooltip = create_menu_label.clone();
        let create_trigger_focus = create_focus.clone();
        let create_menu_trigger = div()
            .id("chat-list-new-items")
            .role(gpui::Role::Button)
            .track_focus(&create_focus)
            .w(px(24.))
            .h(px(28.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|style| style.bg(theme.color("surface3")))
            .child(crate::ui::assets::fluent_icon(
                "ChevronDownRegular",
                icon_tone,
                12.,
            ))
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(theme, create_menu_tooltip.clone()))
                    .into()
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, _window, cx| {
                    this.chatlist_header_menu = Some(ChatlistHeaderMenuState {
                        kind: ChatlistHeaderMenuKind::Create,
                        position: event.position(),
                        anchor: Anchor::TopRight,
                        trigger_focus: create_trigger_focus.clone(),
                    });
                    this.chatlist_menu_focus_pending = true;
                    cx.notify();
                }),
            );
        let create_control = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(0.))
            .child(new_chat)
            .child(create_menu_trigger);
        let actions = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(more_icon)
            .child(search_icon)
            .child(create_control);
        let sidebar_divider_height = chat_layout::physical_hairline(window.scale_factor());
        let sidebar_header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(60.))
            .pl(px(24.))
            .pr(px(12.))
            .bg(theme.chat_list_surface_background())
            .gap(px(8.))
            .child(title)
            .child(actions);
        let search_input_region =
            filter_input.map(|input| {
                let focused = input.read(cx).is_focused(window);
                div()
                    .id("chat-list-name-filter-region")
                    .flex_none()
                    .h(px(40.))
                    .px(px(21.))
                    .pt(px(4.))
                    .pb(px(4.))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(32.))
                            .bg(rgb(theme.surface2))
                            .child(input)
                            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(
                                rgb(if focused {
                                    theme.brand_bright
                                } else {
                                    theme.line
                                }),
                            )),
                    )
                    .into_any_element()
            });
        let filters_row = div()
            .flex()
            .flex_none()
            .relative()
            .h(px(40.))
            .gap(px(4.))
            .pl(px(21.))
            .pr(px(9.))
            .pt(px(8.))
            .children(filter_buttons)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(sidebar_divider_height))
                    .bg(rgb(theme.chat_surface_recessed_divider())),
            );
        let sidebar_image_cache = self.ensure_sidebar_image_cache(cx);
        let sidebar = div()
            .relative()
            .flex()
            .flex_col()
            .w(px(self.chat_list_width))
            .flex_none()
            .h_full()
            .bg(theme.chat_list_surface_background())
            .image_cache(sidebar_image_cache)
            .child(sidebar_header)
            .child(
                div()
                    .flex_none()
                    .h(px(sidebar_divider_height))
                    .bg(rgb(theme.chat_surface_recessed_divider())),
            )
            .when_some(search_input_region, |sidebar, region| sidebar.child(region))
            .child(filters_row)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .child(list)
                    .children(self.render_sidebar_scrollbar(window, cx))
                    .when_some(empty_issue, |el, issue| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .px(px(20.))
                                .text_center()
                                .text_size(px(12.))
                                .text_color(rgb(theme.color_rgb("chatItemSecondaryText")))
                                .child(issue),
                        )
                    }),
            );
        sidebar.when_some(
            self.render_chatlist_header_menu(window, cx),
            |sidebar, menu| sidebar.child(menu),
        )
    }

    fn chatlist_header_menu_item(
        &mut self,
        id: &'static str,
        icon: &'static str,
        label: SharedString,
        shortcut: Option<SharedString>,
        trailing_icon: Option<&'static str>,
        enabled: bool,
        focus_index: Option<usize>,
        focus_order: Vec<FocusHandle>,
        close_after: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let focus = enabled.then(|| {
            self.chatlist_menu_item_focus_handles
                .entry(id.to_owned())
                .or_insert_with(|| cx.focus_handle().tab_stop(true))
                .clone()
        });
        let mut row = div()
            .id(id)
            .role(gpui::Role::Button)
            .w_full()
            .h(px(34.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .rounded(px(4.))
            .text_size(px(12.))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(theme.text))
            .when(enabled, |row| {
                row.cursor_pointer()
                    .hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
                    .active(|style| style.bg(rgb(theme.color_rgb("surface2"))))
            })
            .when(!enabled, |row| row.opacity(0.5))
            .child(
                div()
                    .size(px(18.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::assets::fluent_icon(icon, tone, 16.)),
            )
            .child(div().flex_1().min_w(px(0.)).truncate().child(label));
        if let Some(shortcut) = shortcut {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted))
                    .child(shortcut),
            );
        } else if let Some(trailing_icon) = trailing_icon {
            row = row.child(
                div()
                    .size(px(18.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::assets::fluent_icon(trailing_icon, tone, 14.)),
            );
        }
        if let Some(focus) = focus {
            row = row.track_focus(&focus);
        }
        if let Some(index) = focus_index {
            let navigation = focus_order;
            let action = Rc::new(action);
            let key_action = Rc::clone(&action);
            row = row.on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "arrowdown" | "down" => {
                        let next_index = (index + 1) % navigation.len().max(1);
                        if let Some(focus) = navigation.get(next_index) {
                            window.focus(focus, cx);
                            cx.stop_propagation();
                        }
                    }
                    "arrowup" | "up" => {
                        let next_index = (index + navigation.len() - 1) % navigation.len().max(1);
                        if let Some(focus) = navigation.get(next_index) {
                            window.focus(focus, cx);
                            cx.stop_propagation();
                        }
                    }
                    "escape" => {
                        if let Some(menu) = this.chatlist_header_menu.take() {
                            window.focus(&menu.trigger_focus, cx);
                        }
                        this.chatlist_menu_focus_pending = false;
                        this.chatlist_menu_item_focus_handles.clear();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "enter" | "return" | "space" if enabled => {
                        key_action(this, window, cx);
                        if close_after {
                            let trigger_focus = this
                                .chatlist_header_menu
                                .take()
                                .map(|menu| menu.trigger_focus);
                            this.chatlist_menu_focus_pending = false;
                            if let Some(focus) = trigger_focus {
                                window.focus(&focus, cx);
                            }
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }
                    _ => {}
                }
            }));
            return row
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if !enabled {
                        return;
                    }
                    action(this, window, cx);
                    if close_after {
                        let trigger_focus = this
                            .chatlist_header_menu
                            .take()
                            .map(|menu| menu.trigger_focus);
                        this.chatlist_menu_focus_pending = false;
                        if let Some(focus) = trigger_focus {
                            window.focus(&focus, cx);
                        }
                    }
                    cx.notify();
                }))
                .into_any_element();
        }
        row.on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            if !enabled {
                return;
            }
            action(this, window, cx);
            if close_after {
                let trigger_focus = this
                    .chatlist_header_menu
                    .take()
                    .map(|menu| menu.trigger_focus);
                this.chatlist_menu_focus_pending = false;
                if let Some(focus) = trigger_focus {
                    window.focus(&focus, cx);
                }
            }
            cx.notify();
        }))
        .into_any_element()
    }

    fn render_chatlist_header_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.chatlist_header_menu.clone()?;
        let theme = self.theme;
        let locale = self.locale;
        let focus = self
            .chatlist_menu_focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let focus_ids: &[&str] = match state.kind {
            ChatlistHeaderMenuKind::More => &[
                "chatlist-mark-all-read",
                "chatlist-collapse-sections",
                "chatlist-customize-view",
            ],
            ChatlistHeaderMenuKind::Create => &[
                "chatlist-new-message",
                "chatlist-new-message-window",
                "chatlist-new-section",
            ],
            ChatlistHeaderMenuKind::View => &[
                "chatlist-view-back",
                "chatlist-show-meeting-chats",
                "chatlist-show-muted-chats",
            ],
        };
        let mut focus_order = Vec::with_capacity(focus_ids.len());
        for id in focus_ids {
            focus_order.push(
                self.chatlist_menu_item_focus_handles
                    .entry((*id).to_owned())
                    .or_insert_with(|| cx.focus_handle().tab_stop(true))
                    .clone(),
            );
        }
        if self.chatlist_menu_focus_pending {
            self.chatlist_menu_focus_pending = false;
            if let Some(first) = focus_order.first() {
                window.focus(first, cx);
            }
        }
        let row_index = |id: &str| focus_ids.iter().position(|candidate| *candidate == id);
        let mut rows = Vec::<AnyElement>::new();
        match state.kind {
            ChatlistHeaderMenuKind::More => {
                let mark_all_read = self.chatlist_header_menu_item(
                    "chatlist-mark-all-read",
                    "CheckmarkRegular",
                    tr(locale, "chat-list.markAllRead", "Marcar todos como lidos"),
                    Some(if cfg!(target_os = "macos") {
                        "Shift + Esc".into()
                    } else {
                        "Shift + Esc".into()
                    }),
                    None,
                    true,
                    row_index("chatlist-mark-all-read"),
                    focus_order.clone(),
                    true,
                    cx,
                    |this, _, _| {
                        let unread_ids = this
                            .conversations
                            .iter()
                            .filter(|chat| !chat.unread.is_empty())
                            .map(|chat| chat.chat_id.clone())
                            .collect::<Vec<_>>();
                        for chat_id in unread_ids {
                            this.mark_opened_chat_read(&chat_id);
                            this.emit(ChatAction::MarkRead { chat_id });
                        }
                    },
                );
                let collapse = self.chatlist_header_menu_item(
                    "chatlist-collapse-sections",
                    "ChevronDownRegular",
                    tr(
                        locale,
                        "chat-list.collapseSections",
                        "Recolher todas as seções",
                    ),
                    Some(if cfg!(target_os = "macos") {
                        "⇧ ⌘ L".into()
                    } else {
                        "Shift + Ctrl + L".into()
                    }),
                    None,
                    true,
                    row_index("chatlist-collapse-sections"),
                    focus_order.clone(),
                    true,
                    cx,
                    |this, _, _| {
                        let mut section_ids = this
                            .sections
                            .iter()
                            .map(|section| section.section_id.clone())
                            .collect::<Vec<_>>();
                        section_ids.extend([
                            "system:muted-chats".to_owned(),
                            "system:meeting-chats".to_owned(),
                            "system:channels".to_owned(),
                            "system:hidden-teams".to_owned(),
                        ]);
                        for section_id in section_ids {
                            if let Some(section) = this
                                .sections
                                .iter_mut()
                                .find(|section| section.section_id == section_id)
                            {
                                section.expanded = false;
                            }
                            this.section_expanded_overrides
                                .insert(section_id.clone(), false);
                            if this.authenticated {
                                this.emit(ChatAction::SetSectionExpanded {
                                    section_id,
                                    expanded: false,
                                });
                            }
                        }
                        this.section_transitions.clear();
                        this.section_header_move_offsets.clear();
                        this.chat_row_move_offsets.clear();
                    },
                );
                let customize = self.chatlist_header_menu_item(
                    "chatlist-customize-view",
                    "Settings24Regular",
                    tr(
                        locale,
                        "chat-list.customizeView",
                        "Personalizar modo de exibição",
                    ),
                    None,
                    Some("ChevronRightRegular"),
                    true,
                    row_index("chatlist-customize-view"),
                    focus_order.clone(),
                    false,
                    cx,
                    |this, window, cx| {
                        if let Some(menu) = this.chatlist_header_menu.as_mut() {
                            menu.kind = ChatlistHeaderMenuKind::View;
                        }
                        this.chatlist_menu_focus_pending = true;
                        let focus = this
                            .chatlist_menu_focus
                            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
                            .clone();
                        window.focus(&focus, cx);
                    },
                );
                rows.push(mark_all_read);
                rows.push(collapse);
                rows.push(
                    div()
                        .mx(px(7.))
                        .my(px(3.))
                        .h(px(1.))
                        .bg(rgb(theme.chat_surface_recessed_divider()))
                        .into_any_element(),
                );
                rows.push(customize);
            }
            ChatlistHeaderMenuKind::Create => {
                let new_message = self.chatlist_header_menu_item(
                    "chatlist-new-message",
                    "Compose20Regular",
                    tr(locale, "chat-list.newMessage", "Nova mensagem"),
                    Some(if cfg!(target_os = "macos") {
                        "⌘ N".into()
                    } else {
                        "Ctrl+N".into()
                    }),
                    None,
                    true,
                    row_index("chatlist-new-message"),
                    focus_order.clone(),
                    true,
                    cx,
                    |this, _, cx| this.open_new_chat(cx),
                );
                let new_window = self.chatlist_header_menu_item(
                    "chatlist-new-message-window",
                    "WindowNew20Regular",
                    tr(
                        locale,
                        "chat-list.newMessageWindow",
                        "Nova mensagem na nova janela",
                    ),
                    None,
                    None,
                    true,
                    row_index("chatlist-new-message-window"),
                    focus_order.clone(),
                    true,
                    cx,
                    |this, _, cx| this.open_new_chat_in_window(cx),
                );
                let storyline = self.chatlist_header_menu_item(
                    "chatlist-new-storyline",
                    "News20Regular",
                    tr(locale, "chat-list.newStoryline", "Nova postagem de enredo"),
                    None,
                    None,
                    false,
                    None,
                    focus_order.clone(),
                    false,
                    cx,
                    |_, _, _| {},
                );
                let new_section = self.chatlist_header_menu_item(
                    "chatlist-new-section",
                    "FolderAddRegular",
                    tr(locale, "chat-sections.newSection", "Nova seção"),
                    None,
                    None,
                    true,
                    row_index("chatlist-new-section"),
                    focus_order.clone(),
                    true,
                    cx,
                    |this, _, cx| {
                        this.section_manager_open = true;
                        this.section_manager_target_id = None;
                        this.section_manager_rename_id = None;
                        this.section_manager_delete_id = None;
                        this.section_manager_new_name.clear();
                        this.section_manager_issue = None;
                        cx.notify();
                    },
                );
                rows.extend([new_message, new_window, storyline]);
                rows.push(
                    div()
                        .mx(px(7.))
                        .my(px(3.))
                        .h(px(1.))
                        .bg(rgb(theme.chat_surface_recessed_divider()))
                        .into_any_element(),
                );
                rows.push(new_section);
            }
            ChatlistHeaderMenuKind::View => {
                let back = self.chatlist_header_menu_item(
                    "chatlist-view-back",
                    "ChevronLeftRegular",
                    tr(
                        locale,
                        "chat-list.customizeView",
                        "Personalizar modo de exibição",
                    ),
                    None,
                    None,
                    true,
                    row_index("chatlist-view-back"),
                    focus_order.clone(),
                    false,
                    cx,
                    |this, window, cx| {
                        if let Some(menu) = this.chatlist_header_menu.as_mut() {
                            menu.kind = ChatlistHeaderMenuKind::More;
                        }
                        this.chatlist_menu_focus_pending = true;
                        let focus = this
                            .chatlist_menu_focus
                            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
                            .clone();
                        window.focus(&focus, cx);
                    },
                );
                let show_meetings = self.show_meeting_chats;
                let meetings = self.chatlist_header_menu_item(
                    "chatlist-show-meeting-chats",
                    "CalendarMonthRegular",
                    tr(
                        locale,
                        "chat-list.showMeetingChats",
                        "Mostrar chats de reunião",
                    ),
                    None,
                    if show_meetings {
                        Some("CheckmarkRegular")
                    } else {
                        None
                    },
                    true,
                    row_index("chatlist-show-meeting-chats"),
                    focus_order.clone(),
                    false,
                    cx,
                    |this, _, _| {
                        this.emit(ChatAction::SetChatListSectionVisibility {
                            section: crate::ui::navigation::ChatListSectionSetting::MeetingChats,
                            visible: !this.show_meeting_chats,
                        });
                    },
                );
                let show_muted = self.show_muted_chats;
                let muted = self.chatlist_header_menu_item(
                    "chatlist-show-muted-chats",
                    "Speaker2Regular",
                    tr(
                        locale,
                        "chat-list.showMutedChats",
                        "Mostrar chats silenciados",
                    ),
                    None,
                    if show_muted {
                        Some("CheckmarkRegular")
                    } else {
                        None
                    },
                    true,
                    row_index("chatlist-show-muted-chats"),
                    focus_order.clone(),
                    false,
                    cx,
                    |this, _, _| {
                        this.emit(ChatAction::SetChatListSectionVisibility {
                            section: crate::ui::navigation::ChatListSectionSetting::MutedChats,
                            visible: !this.show_muted_chats,
                        });
                    },
                );
                rows.push(back);
                rows.push(
                    div()
                        .mx(px(7.))
                        .my(px(3.))
                        .h(px(1.))
                        .bg(rgb(theme.chat_surface_recessed_divider()))
                        .into_any_element(),
                );
                rows.extend([meetings, muted]);
            }
        }
        let title = match state.kind {
            ChatlistHeaderMenuKind::More => None,
            ChatlistHeaderMenuKind::Create => None,
            ChatlistHeaderMenuKind::View => Some(tr(
                locale,
                "chat-list.customizeView",
                "Personalizar modo de exibição",
            )),
        };
        let menu = div()
            .id("chatlist-header-menu")
            .flex()
            .flex_col()
            .gap(px(2.))
            .w(px(296.))
            .p(px(4.))
            .rounded(px(7.))
            .border_1()
            .border_color(theme.color("chatMenuBorder"))
            .bg(rgb(theme.color_rgb("chatMenuBackground")))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .when_some(title, |menu, title| {
                menu.child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.))
                        .child(title),
                )
            })
            .children(rows);
        let popup = deferred(
            anchored()
                .position(state.position)
                .anchor(state.anchor)
                .offset(point(px(0.), px(4.)))
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
        .priority(200);
        Some(
            div()
                .id("chatlist-header-menu-overlay")
                .absolute()
                .inset_0()
                .track_focus(&focus)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        if let Some(menu) = this.chatlist_header_menu.take() {
                            window.focus(&menu.trigger_focus, cx);
                        }
                        this.chatlist_menu_focus_pending = false;
                        this.chatlist_menu_item_focus_handles.clear();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(menu) = this.chatlist_header_menu.take() {
                        window.focus(&menu.trigger_focus, cx);
                    }
                    this.chatlist_menu_focus_pending = false;
                    this.chatlist_menu_item_focus_handles.clear();
                    cx.notify();
                }))
                .child(popup)
                .into_any_element(),
        )
    }
    fn header_action(
        &self,
        icon: &'static str,
        label: SharedString,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        div()
            .size(px(30.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(14.))
            .text_color(rgb(self.theme.muted))
            .cursor_pointer()
            .id(label.clone())
            .child(icon)
            .on_click(on_click)
    }
    fn header_icon_action(
        &self,
        icon: &'static str,
        label: SharedString,
        tone: &'static str,
        enabled: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        let theme = self.theme;
        let tooltip = label.clone();
        div()
            .size(px(chat_layout::COMPOSER_ACTION_BUTTON_SIZE))
            .flex_none()
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .when(enabled, |element| element.cursor_pointer())
            .when(enabled, |element| {
                element.hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
            })
            .id(label)
            .child(crate::ui::assets::fluent_icon(
                icon,
                tone,
                chat_layout::COMPOSER_ACTION_ICON_SIZE,
            ))
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(theme, tooltip.clone()))
                    .into()
            })
            .on_click(move |event, window, app| {
                if enabled {
                    on_click(event, window, app);
                }
            })
    }
    fn conversation_icon_action(
        &self,
        icon: &'static str,
        label: SharedString,
        tone: &'static str,
        focus_handle: Option<FocusHandle>,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        let theme = self.theme;
        let focus_color = theme.color_rgb("focusOutline");
        let mut button = div()
            .id(label.clone())
            .size(px(32.))
            .flex_none()
            .rounded(px(6.))
            .border_2()
            .border_color(theme.color("transparent"))
            .flex()
            .items_center()
            .justify_center()
            .hover(|style| style.bg(rgb(theme.surface2)))
            .cursor_pointer();
        if let Some(focus_handle) = focus_handle {
            button = button
                .track_focus(&focus_handle)
                .tab_index(0)
                .focus_visible(|style| style.border_2().border_color(rgb(focus_color)));
        }
        button
            .child(crate::ui::assets::fluent_icon(icon, tone, 18.))
            .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(theme, label.clone())).into())
            .on_click(on_click)
    }

    fn conversation_call_menu_item(
        &self,
        id: &'static str,
        icon: &'static str,
        label: SharedString,
        tone: &'static str,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        let theme = self.theme;
        div()
            .id(id)
            .h(px(36.))
            .px(px(10.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .gap(px(10.))
            .text_size(px(13.))
            .text_color(rgb(theme.text))
            .hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
            .cursor_pointer()
            .child(crate::ui::assets::fluent_icon(icon, tone, 17.))
            .child(label)
            .on_click(on_click)
    }

    fn conversation_call_control(
        &self,
        chat_id: String,
        group_conversation: bool,
        enabled: bool,
        window_width: Pixels,
        icon_tone: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let show_group_label = group_conversation && window_width >= px(1300.);
        let meeting_label = tr(locale, "meeting.quickMeetingTitle", "Reunir Agora");
        let video_label = tr(locale, "profile-hover.video", "Iniciar chamada de vídeo");
        let audio_label = tr(locale, "profile-hover.audio", "Iniciar chamada de áudio");
        let primary_label = if group_conversation {
            meeting_label.clone()
        } else {
            audio_label.clone()
        };
        let primary_chat_id = chat_id.clone();
        let primary = div()
            .id("conversation-call-primary")
            .h(px(32.))
            .px(if show_group_label { px(9.) } else { px(0.) })
            .flex_none()
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .when(enabled, |element| element.cursor_pointer())
            .when(!enabled, |element| element.opacity(0.5))
            .when(enabled, |element| {
                element.hover(|style| style.bg(rgb(theme.surface2)))
            })
            .child(crate::ui::assets::fluent_icon(
                if group_conversation {
                    "VideoRegular"
                } else {
                    "CallRegular"
                },
                icon_tone,
                17.,
            ))
            .when(show_group_label, |element| {
                element
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(meeting_label.clone())
            })
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(theme, primary_label.clone()))
                    .into()
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if enabled {
                    this.call_menu_open = false;
                    this.emit(ChatAction::StartCall {
                        chat_id: primary_chat_id.clone(),
                        video: group_conversation,
                    });
                    cx.notify();
                }
            }));
        let dropdown = div()
            .id("conversation-call-menu-toggle")
            .size(px(28.))
            .flex_none()
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .when(enabled, |element| element.cursor_pointer())
            .when(!enabled, |element| element.opacity(0.5))
            .when(enabled, |element| {
                element.hover(|style| style.bg(rgb(theme.surface2)))
            })
            .child(crate::ui::assets::fluent_icon(
                "ChevronDownRegular",
                icon_tone,
                15.,
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                if enabled {
                    this.call_menu_open = !this.call_menu_open;
                    cx.notify();
                }
            }));

        let video_chat_id = chat_id.clone();
        let video_item = self.conversation_call_menu_item(
            "conversation-call-video-option",
            "VideoRegular",
            video_label,
            icon_tone,
            cx.listener(move |this, _, _, cx| {
                if enabled {
                    this.call_menu_open = false;
                    this.emit(ChatAction::StartCall {
                        chat_id: video_chat_id.clone(),
                        video: true,
                    });
                    cx.notify();
                }
            }),
        );
        let audio_chat_id = chat_id;
        let audio_item = self.conversation_call_menu_item(
            "conversation-call-audio-option",
            "CallRegular",
            audio_label,
            icon_tone,
            cx.listener(move |this, _, _, cx| {
                if enabled {
                    this.call_menu_open = false;
                    this.emit(ChatAction::StartCall {
                        chat_id: audio_chat_id.clone(),
                        video: false,
                    });
                    cx.notify();
                }
            }),
        );

        let menu_open = self.call_menu_open;
        let menu_anchor = self.call_menu_anchor;
        let anchor_view = cx.entity().downgrade();
        let menu = div()
            .id("conversation-call-menu")
            .w(px(218.))
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .rounded(px(8.))
            .bg(rgb(theme.call_popover_background()))
            .border_1()
            .border_color(rgb(theme.line))
            .shadow(crate::ui::shared::floating_surface_shadow());
        let menu = if group_conversation {
            menu.child(audio_item)
        } else {
            menu.child(video_item).child(audio_item)
        };
        let overlay = menu_anchor.map(|anchor| {
            deferred(
                anchored()
                    .attach(anchor, Anchor::BottomRight)
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.), px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .priority(100)
        });
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(1.))
            .child(primary)
            .child(dropdown)
            .on_children_prepainted(move |children, _, app| {
                if let Some(bounds) = children.get(1).copied()
                    && let Some(view) = anchor_view.upgrade()
                {
                    view.update(app, |this, _| {
                        this.call_menu_anchor = Some(bounds);
                    });
                }
            })
            .when(menu_open, |element| {
                if let Some(overlay) = overlay {
                    element.child(overlay)
                } else {
                    element
                }
            })
            .into_any_element()
    }

    fn composer_format_action(
        &self,
        icon: &'static str,
        label: SharedString,
        tone: &'static str,
        pressed: gpui::Rgba,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        let theme = self.theme;
        div()
            .id(label.clone())
            .size(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::navigation::basic_tool_button_background(theme))
            .active(move |style| style.bg(pressed))
            .cursor_pointer()
            .child(crate::ui::assets::fluent_icon(icon, tone, 15.))
            .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(theme, label.clone())).into())
            .on_click(on_click)
    }

    fn render_conversation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        conversation_width: f32,
        calls_reservation: f32,
        calls_panel_width: f32,
    ) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.conversation");
        let bottom_right_corner =
            crate::ui::windowing::client_window_corner_mask(window).bottom_right;
        let corner_radius = px(crate::ui::windowing::CLIENT_WINDOW_CORNER_RADIUS_POINTS);
        let theme = self.theme;
        let locale = self.locale;
        let icon_tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let selected = if self.loading && self.conversations.is_empty() {
            // Do not render a saved selection placeholder before the local
            // catalog arrives; it makes a not-yet-hydrated conversation look
            // like a real, empty chat instead of an in-progress startup.
            None
        } else {
            self.selected_chat_id
                .as_deref()
                .and_then(|id| self.conversations.iter().find(|chat| chat.chat_id == id))
                .map(|chat| (*chat.model).clone())
                .or_else(|| {
                    let (chat_id, title) = (
                        self.selected_chat_id.as_ref()?,
                        self.selected_chat_title_override.as_ref()?,
                    );
                    Some(ConversationViewModel {
                        chat_id: chat_id.clone(),
                        title: title.clone(),
                        initials: title.chars().take(2).collect::<String>().to_uppercase(),
                        tint: Theme::dark().avatar_palette_color(0),
                        ..ConversationViewModel::default()
                    })
                })
        };
        let Some(chat) = selected else {
            if self.loading {
                return conversation_loading_skeleton(
                    theme,
                    locale,
                    conversation_width,
                    window.scale_factor(),
                    bottom_right_corner,
                );
            }
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .h_full()
                .bg(rgb(theme.color_rgb("surface1")))
                .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .text_center()
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(tr(
                                    locale,
                                    "chat-list.selectConversation",
                                    "Selecione uma conversa",
                                )),
                        )
                        .child(
                            div()
                                .mt(px(7.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "chat-list.selectConversationDescription",
                                    "Suas conversas e mensagens aparecerão aqui.",
                                )),
                        ),
                )
                .into_any_element();
        };
        let chat_title = chat.title.clone();
        let title: SharedString = localize_backend_text(locale, &chat_title).into();
        let mut title_font = window.text_style().font();
        title_font.weight = gpui::FontWeight::SEMIBOLD;
        let title_width = window
            .text_system()
            .layout_line(
                title.clone(),
                px(16.),
                &[gpui::TextRun {
                    len: title.len(),
                    font: title_font,
                    color: rgb(theme.text).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            )
            .width
            .ceil()
            .clamp(px(36.), px(320.));
        let header_initials: String = chat_title
            .split_whitespace()
            .take(2)
            .filter_map(|part| part.chars().next())
            .flat_map(char::to_uppercase)
            .collect();
        let window_width = window.bounds().size.width;
        let group_conversation = chat.group;
        let avatar_data = self
            .avatar_data
            .get(&chat.chat_id)
            .cloned()
            .unwrap_or_default();
        let normalized_current_user_id = normalize_chat_user_id(&self.current_user_id);
        let header_members = avatar_data
            .members
            .iter()
            .filter(|member| normalize_chat_user_id(&member.user_id) != normalized_current_user_id)
            .take(4)
            .cloned()
            .collect::<Vec<_>>();
        let avatar_roster_missing = header_members.is_empty()
            || header_members
                .iter()
                .any(|member| member.photo.as_deref().is_none_or(str::is_empty));
        let custom_avatar_missing = chat.has_custom_avatar
            && avatar_data
                .custom_avatar
                .as_deref()
                .is_none_or(str::is_empty);
        let custom_avatar_metadata_unknown =
            group_conversation && !chat.avatar_photo_metadata_known;
        if group_conversation
            && !chat.meeting
            && (avatar_roster_missing || custom_avatar_missing || custom_avatar_metadata_unknown)
            && self.requested_avatar_rosters.insert(chat.chat_id.clone())
        {
            self.emit(ChatAction::RequestChatAvatarMembers {
                chat_id: chat.chat_id.clone(),
            });
        }
        let header_avatar = chat_list_item::render_conversation_avatar(
            theme,
            &header_initials,
            chat.tint,
            group_conversation,
            chat.meeting,
            &header_members,
            avatar_data.profile_photo.as_deref(),
            crate::domain::message::ConversationParticipantKind::from_provider_id(&chat.profile_id)
                == crate::domain::message::ConversationParticipantKind::Application,
            avatar_data.custom_avatar.as_deref(),
            &chat.chat_id,
            rgb(if chat.meeting {
                theme.meeting_chat_header_background()
            } else {
                theme.color_rgb("surface1")
            }),
        );
        if self.selected_tab == "chat" {
            self.request_missing_message_sender_profiles(&chat);
        }
        let tabs = [
            ("chat", tr(locale, "chat-list.chat", "Chat")),
            ("shared", tr(locale, "chat-list.shared", "Compartilhado")),
        ];
        let tab_strip = div()
            .flex()
            .items_center()
            .h(px(chat_layout::HEADER_HEIGHT))
            .flex_none()
            .gap(px(2.))
            .children(tabs.into_iter().map(|(key, label)| {
                let active = self.selected_tab == key;
                div()
                    .id(SharedString::from(format!("conversation-tab-{key}")))
                    .h_full()
                    .px(px(10.))
                    .flex()
                    .flex_none()
                    .relative()
                    .items_center()
                    .text_color(rgb(if active { theme.text } else { theme.muted }))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .child(label)
                    .when(active, |tab| {
                        tab.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom(px(1.))
                                .h(px(3.))
                                .rounded(px(1.5))
                                .bg(rgb(theme.brand)),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_tab = key.into();
                        this.emit(ChatAction::OpenConversationTab { tab: key.into() });
                        cx.notify();
                    }))
            }));
        let search_button = self.conversation_icon_action(
            "SearchRegular",
            tr(
                locale,
                "chat-list.searchThisConversation",
                "Buscar nesta conversa",
            ),
            icon_tone,
            None,
            cx.listener(|this, _, window, cx| this.open_conversation_search(window, cx)),
        );
        let members_button = self.conversation_icon_action(
            "PersonAddRegular",
            tr(locale, "chat-list.participants", "Participantes"),
            icon_tone,
            None,
            cx.listener(|this, _, _, cx| {
                this.members_open = true;
                this.emit(ChatAction::OpenMembers {
                    chat_id: this.selected_chat_id().into(),
                });
                cx.notify();
            }),
        );
        let calls_button = self.conversation_icon_action(
            if self.calls_open {
                "PanelRightContractRegular"
            } else {
                "PanelRightExpandRegular"
            },
            if self.calls_open {
                tr(
                    locale,
                    "chat-screen-labels.collapseCallPanel",
                    "Fechar painel de chamadas",
                )
            } else {
                tr(
                    locale,
                    "chat-screen-labels.expandCallPanel",
                    "Abrir painel de chamadas",
                )
            },
            icon_tone,
            None,
            cx.listener(|this, _, _, cx| this.toggle_calls(cx)),
        );
        let call_control = self.conversation_call_control(
            chat.chat_id.clone(),
            group_conversation,
            self.authenticated && !chat.is_team_channel && !chat.chat_id.starts_with("local:"),
            window_width,
            icon_tone,
            cx,
        );
        let header_menu_focus = self
            .context_menu_trigger_focus
            .as_ref()
            .filter(|(focus_id, _)| focus_id == "header")
            .map(|(_, handle)| handle.clone())
            .unwrap_or_else(|| cx.focus_handle());
        let header_menu_focus_for_open = header_menu_focus.clone();
        let header_typing_preview =
            self.typing_preview_for(&chat.chat_id, group_conversation, &chat_title);
        let header = div()
            .flex()
            .items_center()
            .h(px(chat_layout::HEADER_HEIGHT))
            .flex_none()
            .bg(rgb(if chat.meeting {
                theme.meeting_chat_header_background()
            } else {
                theme.color_rgb("surface1")
            }))
            .pl(px(12.))
            .pr(px(16.))
            .gap(px(12.))
            .when(chat.meeting, |header| {
                header.border_t_1().border_color(rgb(theme.line))
            })
            .child(header_avatar)
            .child(
                div()
                    .w(title_width)
                    .min_w(px(36.))
                    .truncate()
                    .text_size(px(16.))
                    .line_height(px(20.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when(group_conversation, |header| {
                header.child(
                    div()
                        .id("conversation-rename")
                        .size(px(24.))
                        .flex_none()
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme.surface2)))
                        // EditRegular is U+E837 in the Qt Fluent font.
                        .child(crate::ui::assets::tinted_fluent_icon(
                            "EditRegular",
                            theme.muted,
                            13.,
                        ))
                        .tooltip(move |_, cx| {
                            cx.new(|_| {
                                StyledToolTip::new(
                                    theme,
                                    tr(locale, "chat-list.renameGroup", "Renomear grupo"),
                                )
                            })
                            .into()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.rename_chat_name = chat_title.clone();
                            this.rename_chat_open = true;
                            this.rename_chat_focus_pending = true;
                            cx.notify();
                        })),
                )
            })
            .when(!header_typing_preview.is_empty(), |header| {
                header.child(chat_list_item::render_header_typing_badge(
                    theme,
                    &chat.chat_id,
                    &header_typing_preview,
                ))
            })
            .child(tab_strip)
            .child(div().flex_1().min_w(px(0.)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .when(window_width >= px(760.), |row| row.child(call_control))
                    .when(window_width >= px(580.), |row| row.child(members_button))
                    .when(window_width >= px(430.), |row| row.child(search_button))
                    .when(window_width >= px(760.), |row| row.child(calls_button))
                    .child(self.conversation_icon_action(
                        "MoreHorizontalRegular",
                        tr(
                            locale,
                            "chat-screen-labels.conversationActions",
                            "Ações da conversa",
                        ),
                        icon_tone,
                        Some(header_menu_focus),
                        cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                            this.context_menu_open = true;
                            this.context_menu_chat_id = this.selected_chat_id.clone();
                            this.context_menu_trigger_focus =
                                Some(("header".to_owned(), header_menu_focus_for_open.clone()));
                            this.context_menu_from_header = true;
                            this.context_menu_position = event.position();
                            this.context_menu_anchor = Anchor::TopRight;
                            this.context_menu_focus_pending = true;
                            this.context_menu_move_submenu_open = false;
                            this.context_menu_move_anchor = None;
                            this.context_menu_move_focus_pending = false;
                            cx.notify();
                        }),
                    )),
            );
        if self.authenticated
            && !chat.is_team_channel
            && !chat.chat_id.starts_with("local:")
            && self.requested_pinned_chats.insert(chat.chat_id.clone())
        {
            self.emit(ChatAction::LoadPinnedMessages {
                chat_id: chat.chat_id.clone(),
            });
        }
        let pinned_keys = self
            .pinned_message_keys
            .get(&chat.chat_id)
            .cloned()
            .unwrap_or_default();
        let pinned_primary = self
            .messages
            .iter()
            .enumerate()
            .find(|(_, message)| pinned_keys.contains(&message_projection_key(message)))
            .map(|(index, message)| (index, message.author.clone(), message.body.clone()));
        let pinned_preview = self.pinned_message_previews.get(&chat.chat_id).cloned();
        let pinned_target = pinned_primary
            .as_ref()
            .and_then(|(index, _, _)| self.messages.get(*index).map(|message| message.id.clone()))
            .or_else(|| pinned_preview.as_ref().map(|preview| preview.0.clone()));
        let pinned_date = pinned_primary
            .as_ref()
            .and_then(|(index, _, _)| {
                self.messages
                    .get(*index)
                    .map(|message| message.date.clone())
            })
            .or_else(|| pinned_preview.as_ref().map(|preview| preview.3.clone()))
            .unwrap_or_default();
        let pinned_date = chrono::DateTime::parse_from_rfc3339(&pinned_date)
            .ok()
            .map(|date| {
                date.with_timezone(&chrono::Local)
                    .format(if locale.resolved() == crate::ui::i18n::Locale::EnUs {
                        "%m/%d"
                    } else {
                        "%d/%m"
                    })
                    .to_string()
            })
            .unwrap_or(pinned_date);
        let pinned_banner_visible = !pinned_keys.is_empty();
        let pinned_banner = if pinned_banner_visible {
            let (message_index, author, body) = pinned_primary
                .clone()
                .map(|(index, author, body)| (Some(index), author, body))
                .unwrap_or_else(|| {
                    pinned_preview
                        .map(|(_, author, body, _)| (None, author, body))
                        .unwrap_or((None, String::new(), String::new()))
                });
            Some(
                div()
                    .id("chat-pinned-message-banner")
                    .flex()
                    .items_center()
                    .h(px(40.))
                    .gap(px(6.))
                    .px(px(12.))
                    .bg(theme.color("chatPinnedBackground"))
                    .text_color(theme.color("chatPinnedText"))
                    .child(crate::ui::assets::fluent_icon("PinRegular", "muted", 14.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::NORMAL)
                            .child(author),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .child(if body.is_empty() {
                                tr(
                                    locale,
                                    "chat-screen.pinnedUnavailable",
                                    "Mensagem indisponível",
                                )
                            } else {
                                body.into()
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(pinned_date),
                    )
                    .child(
                        div()
                            .id("chat-open-pinned-messages")
                            .size(px(32.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(theme.muted))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme.surface)))
                            .child("⋯")
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.pinned_messages_open = true;
                                cx.notify();
                            })),
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(index) = message_index {
                            this.message_scroll_handle.scroll_to_item(index);
                        } else if let Some(message_id) = &pinned_target {
                            this.emit(ChatAction::OpenMessageResult {
                                chat_id: this.selected_chat_id().to_owned(),
                                message_id: message_id.clone(),
                            });
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            )
        } else {
            None
        };
        let body = if self.selected_tab == "chat" {
            self.render_messages(window, cx, conversation_width, calls_reservation)
                .into_any_element()
        } else if self.selected_tab == "shared" {
            div()
                .id("shared-files-list")
                .flex()
                .flex_col()
                .flex_1()
                .gap(px(8.))
                .p(px(20.))
                .overflow_y_scroll()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(tr(
                            locale,
                            "shared-files.label",
                            "Arquivos compartilhados nesta conversa",
                        )),
                )
                .children(self.shared_files.iter().map(|(name, category, size)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .p(px(11.))
                        .rounded(px(6.))
                        .bg(rgb(theme.surface))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .child(
                            div()
                                .text_color(rgb(theme.brand_bright))
                                .child(if category == "Imagem" { "▧" } else { "▤" }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .child(div().text_size(px(11.)).child(name.clone()))
                                .child(
                                    div()
                                        .text_size(px(9.))
                                        .text_color(rgb(theme.muted))
                                        .child(format!("{} · {}", category, size)),
                                ),
                        )
                        .child(self.header_action(
                            "↓",
                            tr(locale, "message-actions.download", "Baixar"),
                            cx.listener({
                                let name = name.clone();
                                move |this, _, _, _| {
                                    this.emit(ChatAction::OpenSharedFile { name: name.clone() })
                                }
                            }),
                        ))
                }))
                .into_any_element()
        } else {
            let site_name_input = self.ensure_chat_site_name_input(cx);
            let site_url_input = self.ensure_chat_site_url_input(cx);
            let can_add_site = !self.site_name.trim().is_empty()
                && (self.site_url.trim().starts_with("https://")
                    || self.site_url.trim().starts_with("http://"));
            let site_name_input_view = site_name_input.clone();
            let site_url_input_view = site_url_input.clone();
            let app_cards = self.chat_website_tabs.iter().enumerate().map(|(index, tab)| {
                let app_name = tab.app_name.clone();
                let pending_remove = self.pending_remove_site.as_deref() == Some(&app_name);
                div()
                    .id(SharedString::from(format!("chat-website-tab-{index}")))
                    .h(px(66.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .rounded(px(8.))
                    .bg(rgb(theme.surface))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .child(crate::ui::assets::fluent_icon("WindowHeaderHorizontalRegular", "brand", 20.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(app_name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(9.))
                                    .text_color(rgb(theme.muted))
                                    .child(tab.app_type.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("chat-website-open-{index}")))
                            .size(px(30.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(theme.muted))
                            .hover(|style| style.bg(rgb(theme.surface2)))
                            .cursor_pointer()
                            .child(crate::ui::assets::fluent_icon(
                                "OpenRegular",
                                icon_tone,
                                15.,
                            ))
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    StyledToolTip::new(
                                        theme,
                                        tr(locale, "channel-tabs.open", "Abrir site"),
                                    )
                                })
                                .into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.conversation_issue = tr(
                                    this.locale,
                                    "channel-tabs.externalDisabled",
                                    "A abertura de sites externos está desativada nesta demonstração local.",
                                ).to_string();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("chat-website-remove-{index}")))
                            .size(px(30.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(if pending_remove { theme.brand_bright } else { theme.muted }))
                            .hover(|style| style.bg(rgb(theme.surface2)))
                            .cursor_pointer()
                            .child(crate::ui::assets::fluent_icon(
                                if pending_remove { "CheckmarkRegular" } else { "DeleteRegular" },
                                if pending_remove { "brand" } else { icon_tone },
                                15.,
                            ))
                            .tooltip(move |_, cx| {
                                let tooltip_text = if pending_remove {
                                    tr(locale, "chat-tabs.confirmTitle", "Confirmar desafixação")
                                } else {
                                    tr(locale, "chat-tabs.unpinTitle", "Remover guia da conversa")
                                };
                                cx.new(|_| StyledToolTip::new(theme, tooltip_text)).into()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.pending_remove_site.as_deref() == Some(&app_name) {
                                    this.chat_website_tabs.remove(index);
                                    this.pending_remove_site = None;
                                } else {
                                    this.pending_remove_site = Some(app_name.clone());
                                }
                                cx.notify();
                            })),
                    )
            }).collect::<Vec<_>>();
            let mut cards = div().grid().grid_cols(2).gap(px(9.));
            for card in app_cards {
                cards = cards.child(card);
            }
            div()
                .flex()
                .flex_col()
                .flex_1()
                .p(px(20.))
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(locale, "chat-tabs.section", "Apps e guias da conversa")),
                        )
                        .child(
                            div()
                                .id("chat-apps-add-site")
                                .size(px(30.))
                                .rounded(px(5.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|style| style.bg(rgb(theme.surface2)))
                                .cursor_pointer()
                                .child(crate::ui::assets::fluent_icon("AddRegular", icon_tone, 16.))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        StyledToolTip::new(
                                            theme,
                                            tr(locale, "chat-tabs.addSite", "Adicionar site"),
                                        )
                                    })
                                    .into()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.add_chat_site_open = !this.add_chat_site_open;
                                    cx.notify();
                                })),
                        ),
                )
                .when_some(self.pending_remove_site.clone(), |element, name| {
                    element.child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.warning))
                            .child(
                                tr(
                                    locale,
                                    "chat-tabs.confirmUnpinFor",
                                    "Confirme a desafixação de {name}",
                                )
                                .replace("{name}", &name),
                            ),
                    )
                })
                .when(!self.conversation_issue.is_empty(), |element| {
                    element.child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(self.conversation_issue.clone()),
                    )
                })
                .when(self.add_chat_site_open, |element| {
                    element.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .h(px(90.))
                            .p(px(10.))
                            .rounded(px(7.))
                            .bg(rgb(theme.surface))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
                                    .child(site_name_input_view.clone())
                                    .child(site_url_input_view.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .id("chat-apps-confirm-add")
                                            .h(px(30.))
                                            .px(px(8.))
                                            .rounded(px(5.))
                                            .bg(rgb(theme.brand))
                                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                                            .text_size(px(10.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(can_add_site, |el| el.cursor_pointer())
                                            .when(!can_add_site, |el| el.opacity(0.55))
                                            .child(tr(locale, "chat-tabs.addTab", "Adicionar guia"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let app_name = this.site_name.trim().to_owned();
                                                let site_url = this.site_url.trim().to_owned();
                                                if app_name.is_empty()
                                                    || !(site_url.starts_with("https://")
                                                        || site_url.starts_with("http://"))
                                                {
                                                    return;
                                                }
                                                this.chat_website_tabs.push(ChatWebsiteTab {
                                                    app_name,
                                                    app_type: "Website".into(),
                                                });
                                                this.site_name.clear();
                                                this.site_url.clear();
                                                if let Some(input) = this.site_name_input.clone() {
                                                    input.update(cx, |field, field_cx| {
                                                        field.set_text("", field_cx)
                                                    });
                                                }
                                                if let Some(input) = this.site_url_input.clone() {
                                                    input.update(cx, |field, field_cx| {
                                                        field.set_text("", field_cx)
                                                    });
                                                }
                                                this.add_chat_site_open = false;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("chat-apps-cancel-add")
                                            .h(px(30.))
                                            .px(px(8.))
                                            .rounded(px(5.))
                                            .text_size(px(10.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|style| style.bg(rgb(theme.surface2)))
                                            .child(tr(locale, "chat-members.cancel", "Cancelar"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.add_chat_site_open = false;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                })
                .when(self.chat_website_tabs.is_empty(), |element| {
                    element.child(
                        div()
                            .p(px(14.))
                            .rounded(px(7.))
                            .mt(px(25.))
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .text_center()
                            .child(tr(
                                locale,
                                "chat-tabs.emptyTitle",
                                "Nenhum app ou guia foi encontrado",
                            )),
                    )
                })
                .child(cards)
                .into_any_element()
        };
        let mut conversation_body = div()
            .id("conversation-body")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .when_some(pinned_banner, |element, banner| element.child(banner))
            .when(pinned_banner_visible, |element| {
                element.child(div().h(px(1.)).flex_none().bg(rgb(theme.line)))
            })
            .child(body);
        if self.calls_panel_visible {
            let panel_width = calls_panel_width;
            let active_tab = self.calls_active_tab.clone();
            let active_filter = self.calls_active_filter.clone();
            let (join_invitation_input, join_passcode_input) = self.ensure_calls_meeting_inputs(cx);
            let weak_chat = cx.entity().downgrade();
            let weak_filter_chat = weak_chat.clone();
            let weak_call_chat = weak_filter_chat.clone();
            let weak_refresh_chat = weak_filter_chat.clone();
            let weak_join_chat = weak_filter_chat.clone();
            let weak_join_input_chat = weak_filter_chat.clone();
            let call_history_json = self.calls_history_json.clone();
            let call_history_busy = self.calls_history_busy;
            let call_history_issue = self.calls_history_issue.clone();
            let agenda_json = self.calls_agenda_json.clone();
            let calls_panel_closing = self.calls_panel_closing;
            let calls_panel_generation = self.calls_panel_generation;
            let panel_top = if pinned_banner_visible { 40. } else { 0. };
            let panel = div()
                .absolute()
                .top(px(panel_top))
                .bottom(px(0.))
                .right(px(0.))
                .w(px(panel_width))
                .child(calls_sidebar::render(
                    self.theme,
                    self.locale,
                    active_tab,
                    active_filter,
                    Some(join_invitation_input),
                    Some(join_passcode_input),
                    call_history_json,
                    call_history_busy,
                    call_history_issue,
                    agenda_json,
                    panel_width,
                    cx.listener(|this, _, _, cx| {
                        this.close_calls_panel(cx);
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.close_calls_panel(cx);
                        this.emit(ChatAction::OpenCalendar);
                        cx.notify();
                    }),
                    move |tab, app| {
                        if let Some(entity) = weak_chat.upgrade() {
                            entity.update(app, |this, cx| {
                                this.calls_active_tab = tab;
                                cx.notify();
                            });
                        }
                    },
                    move |filter, app| {
                        if let Some(entity) = weak_filter_chat.upgrade() {
                            entity.update(app, |this, cx| {
                                this.calls_active_filter = filter;
                                cx.notify();
                            });
                        }
                    },
                    move |_, _, app| {
                        if let Some(entity) = weak_refresh_chat.upgrade() {
                            entity.update(app, |this, cx| {
                                this.calls_history_busy = true;
                                this.emit(ChatAction::LoadCallHistory);
                                cx.notify();
                            });
                        }
                    },
                    move |entry, _, _, app| {
                        if let Some(entity) = weak_call_chat.upgrade() {
                            entity.update(app, |this, cx| {
                                this.close_calls_panel(cx);
                                if entry.is_meeting {
                                    if let Some(thread_id) = entry.thread_id.clone() {
                                        this.emit(ChatAction::OpenChat {
                                            chat_id: thread_id,
                                            title: entry.peer_name.clone().unwrap_or_else(|| {
                                                tr(
                                                    this.locale,
                                                    "calls.teamsMeeting",
                                                    "Reunião do Teams",
                                                )
                                                .to_string()
                                            }),
                                        });
                                    }
                                } else if let Some(peer_id) = entry.peer_id.clone() {
                                    this.emit(ChatAction::CallBack { peer_id });
                                }
                                cx.notify();
                            });
                        }
                    },
                    move |event, _, _, app| {
                        if let Some(entity) = weak_join_chat.upgrade() {
                            entity.update(app, |this, cx| {
                                this.close_calls_panel(cx);
                                this.emit(ChatAction::JoinLiveMeeting {
                                    thread_id: event.thread_id.unwrap_or_default(),
                                    title: event.title,
                                    join_url: event.join_url.unwrap_or_default(),
                                });
                            });
                        }
                    },
                    move |_, _, app| {
                        if let Some(entity) = weak_join_input_chat.upgrade() {
                            entity.update(app, |this, cx| {
                                this.emit(ChatAction::JoinMeetingInput {
                                    value: this.calls_meeting_input.trim().to_owned(),
                                    passcode: this.calls_meeting_passcode.trim().to_owned(),
                                });
                                cx.notify();
                            });
                        }
                    },
                ));
            let panel = if calls_panel_closing {
                panel.with_animation(
                    ("calls-sidebar-exit", calls_panel_generation),
                    Animation::new(CALLS_PANEL_TRANSITION_DURATION)
                        .with_easing(cubic_bezier_easing(0.4, 0.0, 1.0, 1.0)),
                    move |panel, progress| {
                        panel
                            .opacity(1. - progress)
                            .right(px(-panel_width * progress))
                    },
                )
            } else {
                panel.with_animation(
                    ("calls-sidebar-enter", calls_panel_generation),
                    Animation::new(CALLS_PANEL_TRANSITION_DURATION)
                        .with_easing(cubic_bezier_easing(0.16, 1.0, 0.3, 1.0)),
                    move |panel, progress| {
                        panel
                            .opacity(progress)
                            .right(px(-panel_width * (1. - progress)))
                    },
                )
            };
            conversation_body = conversation_body.child(panel);
        }
        let live_meeting_bar = self.live_meetings.get(&chat.chat_id).cloned().map(|live| {
            let live_thread = live.thread_id.clone();
            let live_title = live.title.clone();
            let live_url = live.join_url.clone().unwrap_or_default();
            let status_text = match live.participant_count {
                Some(n) if n > 1 => {
                    let count = n.to_string();
                    tr_args(
                        locale,
                        "chat-screen.liveMeetingParticipants",
                        "Reunião em andamento · {count} participantes",
                        [("count", count.as_str())],
                    )
                    .to_string()
                }
                Some(1) => tr(
                    locale,
                    "chat-screen.liveMeetingOneParticipant",
                    "Reunião em andamento · 1 participante",
                )
                .to_string(),
                _ => tr(
                    locale,
                    "chat-screen.liveMeetingNow",
                    "Reunião em andamento agora",
                )
                .to_string(),
            };
            div()
                .id("chat-live-meeting-bar")
                .flex()
                .items_center()
                .justify_between()
                .h(px(38.))
                .flex_none()
                .px(px(14.))
                .gap(px(10.))
                .bg(rgb(theme.color_rgb("brandWash")))
                .border_b_1()
                .border_color(rgb(theme.line))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .size(px(8.))
                                .rounded_full()
                                .bg(rgb(theme.color_rgb("meetingStatusSuccess"))),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .child(status_text),
                        ),
                )
                .child(
                    div()
                        .id("chat-live-meeting-join-now")
                        .px(px(12.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(rgb(theme.brand))
                        .hover(|s| s.bg(rgb(theme.brand_bright)))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.color_rgb("textOnAccent")))
                        .on_click(cx.listener(move |this, _, _, _| {
                            this.emit(ChatAction::JoinLiveMeeting {
                                thread_id: live_thread.clone(),
                                title: live_title.clone(),
                                join_url: live_url.clone(),
                            });
                        }))
                        .child(tr(locale, "meeting.joinNow", "Ingressar agora")),
                )
        });
        let message_image_cache = self.ensure_message_image_cache(cx);
        let header_divider_height = chat_layout::physical_hairline(window.scale_factor());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .image_cache(message_image_cache)
            .bg(rgb(theme.color_rgb("surface1")))
            .when(bottom_right_corner, |root| root.rounded_br(corner_radius))
            .child(header)
            .child(
                div()
                    .flex_none()
                    .h(px(header_divider_height))
                    .bg(rgb(theme.chat_surface_recessed_divider())),
            )
            .when_some(live_meeting_bar, |container, bar| container.child(bar))
            .child(conversation_body)
            .into_any_element()
    }
    fn render_chat_assistant_panel(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        if self.assistant_prompt_input.is_none() {
            let parent = cx.entity().downgrade();
            let submit_parent = parent.clone();
            let initial = self.assistant_prompt.clone();
            self.assistant_prompt_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "chat-assistant.promptPlaceholder",
                    "Pergunte sobre esta conversa",
                    initial,
                    Some(4000),
                    36.,
                    rgb(theme.surface2),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = parent.upgrade() {
                            let _ = view.update(app, |this, cx| {
                                this.assistant_prompt = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("chat-assistant-prompt-input")
                .with_font_size(12.)
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_parent.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            let prompt = this.assistant_prompt.trim().to_owned();
                            this.submit_assistant_prompt(&prompt, cx);
                        });
                    }
                })
            }));
        }
        let prompt_input = self
            .assistant_prompt_input
            .clone()
            .expect("chat assistant prompt field initialized");
        let can_submit = !self.assistant_busy && !prompt_input.read(cx).text.trim().is_empty();
        let locale = self.locale;
        let suggestions = [
            (
                "summary",
                "chat-assistant.summaryPrompt",
                "chat-assistant.summaryLabel",
            ),
            (
                "open-items",
                "chat-assistant.openItemsPrompt",
                "chat-assistant.openItemsLabel",
            ),
            (
                "decisions",
                "chat-assistant.decisionsPrompt",
                "chat-assistant.decisionsLabel",
            ),
            (
                "questions",
                "chat-assistant.questionsPrompt",
                "chat-assistant.questionsLabel",
            ),
        ];
        let suggestion_rows = suggestions.into_iter().map(|(key, prompt_key, label_key)| {
            let prompt = tr(locale, prompt_key, prompt_key).to_string();
            let label = tr(locale, label_key, label_key);
            div()
                .id(SharedString::from(format!("chat-assistant-prompt-{key}")))
                .w_full()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(theme.line))
                .text_size(px(11.))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme.surface2)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.submit_assistant_prompt(&prompt, cx);
                }))
        });
        let answer = self.assistant_answer.clone();
        let answer_for_draft = answer.clone();
        let issue = self.assistant_issue.clone();
        let busy = self.assistant_busy;
        let panel = div()
            .id("chat-assistant-pane")
            .absolute()
            .top(px(52.))
            .right(px(14.))
            .w(px(350.))
            .max_h(px(560.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .p(px(13.))
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(theme.color("surface1"))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(crate::ui::assets::fluent_icon(
                        "SparkleRegular",
                        "brand",
                        17.,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(locale, "chat-assistant.title", "Copilot da conversa")),
                    )
                    .child(
                        div()
                            .id("close-chat-assistant")
                            .px(px(6.))
                            .text_color(rgb(theme.muted))
                            .cursor_pointer()
                            .child("×")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.assistant_panel_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child(tr(
                        locale,
                        "chat-assistant.contextNotice",
                        "As respostas usam esta conversa como contexto.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().min_w(px(0.)).child(prompt_input))
                    .child(
                        div()
                            .id("chat-assistant-ask")
                            .px(px(11.))
                            .py(px(8.))
                            .rounded(px(5.))
                            .text_size(px(11.))
                            .text_color(rgb(if can_submit { theme.text } else { theme.muted }))
                            .when(can_submit, |button| {
                                button
                                    .cursor_pointer()
                                    .bg(rgb(theme.surface2))
                                    .hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
                            })
                            .child(tr(locale, "chat-assistant.ask", "Perguntar"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let prompt = this.assistant_prompt.trim().to_owned();
                                this.submit_assistant_prompt(&prompt, cx);
                            })),
                    ),
            )
            .children(suggestion_rows)
            .when(busy, |panel| {
                panel.child(
                    div()
                        .py(px(10.))
                        .text_size(px(11.))
                        .text_color(rgb(theme.muted))
                        .child(tr(
                            locale,
                            "chat-assistant.working",
                            "Analisando a conversa…",
                        )),
                )
            })
            .when_some(issue, |panel, _| {
                panel.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.danger))
                        .child(tr(
                            locale,
                            "chat-assistant.unavailable",
                            "O Copilot não está disponível para esta conta ou conversa.",
                        )),
                )
            })
            .when(!answer.is_empty(), |panel| {
                panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("chat-assistant-answer")
                                .max_h(px(320.))
                                .overflow_y_scroll()
                                .p(px(10.))
                                .rounded(px(6.))
                                .bg(rgb(theme.color_rgb("surface2")))
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .child(message_content_view::styled_markdown_text(
                                    locale, &answer, true,
                                )),
                        )
                        .child(dialog_button(
                            "chat-assistant-use-draft",
                            tr(
                                locale,
                                "message-composer.useCopilotDraft",
                                "Usar no rascunho",
                            ),
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.draft.clone_from(&answer_for_draft);
                                this.outgoing_mentions.clear();
                                let cursor = this.draft.len();
                                this.pending_composer_selection = Some(cursor..cursor);
                                this.sync_composer_text_with_undo(cx);
                                this.composer_draft_revision =
                                    this.composer_draft_revision.wrapping_add(1);
                                this.schedule_composer_draft_save(cx);
                                this.assistant_panel_open = false;
                                cx.notify();
                            }),
                        )),
                )
            });
        panel.into_any_element()
    }

    fn render_message_actions_menu(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let Some((_, message)) = self.message_for_action() else {
            self.message_actions_open = false;
            return div().into_any_element();
        };
        let key = message_projection_key(&message);
        let chat_id = self.selected_chat_id().to_owned();
        let is_pinned = self
            .pinned_message_keys
            .get(&chat_id)
            .is_some_and(|pins| pins.contains(&key));
        let is_saved = self.is_message_saved(&message);
        let action_message_id = message.id.clone();
        let is_uncertain_outgoing = message.mine
            && matches!(message.delivery_state.as_str(), "uncertain" | "failed")
            && message.id.starts_with("local:")
            && !chat_id.starts_with("local:");
        let rows = if is_uncertain_outgoing {
            vec![(
                "delete",
                tr(
                    locale,
                    "message-actions.discardUnconfirmed",
                    "Remover cópia local…",
                ),
                true,
            )]
        } else {
            vec![
                (
                    "quote",
                    tr(locale, "message-actions.reply", "Responder com citação"),
                    true,
                ),
                (
                    "forward",
                    tr(locale, "message-actions.forward", "Encaminhar"),
                    true,
                ),
                (
                    "copy-link",
                    tr(locale, "message-actions.copyLink", "Copiar link"),
                    true,
                ),
                (
                    "pin",
                    tr(
                        locale,
                        if is_pinned {
                            "message-actions.unpin"
                        } else {
                            "message-actions.pin"
                        },
                        if is_pinned { "Desafixar" } else { "Fixar" },
                    ),
                    true,
                ),
                (
                    "save",
                    tr(
                        locale,
                        if is_saved {
                            "message-actions.unsave"
                        } else {
                            "message-actions.save"
                        },
                        if is_saved {
                            "Remover das salvas"
                        } else {
                            "Salvar mensagem"
                        },
                    ),
                    true,
                ),
                (
                    "translate",
                    tr(locale, "message-actions.translate", "Traduzir mensagem"),
                    !message.mine,
                ),
                (
                    "unread",
                    tr(locale, "message-actions.markUnread", "Marcar como não lida"),
                    true,
                ),
                (
                    "important",
                    tr(
                        locale,
                        if message.important {
                            "message-actions.unimportant"
                        } else {
                            "message-actions.important"
                        },
                        if message.important {
                            "Remover importância"
                        } else {
                            "Marcar como importante"
                        },
                    ),
                    true,
                ),
                (
                    "edit",
                    tr(locale, "message-actions.edit", "Editar mensagem"),
                    message.mine,
                ),
                (
                    "delete",
                    tr(locale, "message-actions.delete", "Excluir mensagem"),
                    message.mine,
                ),
            ]
        };
        let items = rows.into_iter().map(|(action, label, enabled)| {
            let action_message_id = action_message_id.clone();
            div()
                .id(SharedString::from(format!("message-action-{action}")))
                .w_full()
                .px(px(10.))
                .py(px(7.))
                .rounded(px(4.))
                .text_size(px(10.))
                .text_color(rgb(if enabled { theme.text } else { theme.muted2 }))
                .when(enabled, |element| {
                    element
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme.surface2)))
                })
                .child(label)
                .when(enabled, |element| {
                    element.on_click(cx.listener(move |this, _, window, cx| match action {
                        "quote" => this.reply_with_quote(window, cx),
                        "forward" => this.open_forward_dialog(cx),
                        "copy-link" => {
                            this.notice = Some(
                                tr(
                                    this.locale,
                                    "message-actions.copyLinkLocal",
                                    "Link local da mensagem copiado para demonstração.",
                                )
                                .to_string(),
                            );
                            this.message_actions_open = false;
                            cx.notify();
                        }
                        "pin" => this.toggle_message_pin(cx),
                        "save" => this.toggle_message_saved(cx),
                        "translate" => {
                            this.request_message_translation(action_message_id.clone(), cx)
                        }
                        "unread" => this.mark_selected_unread(cx),
                        "important" => this.toggle_message_important(cx),
                        "edit" => this.open_edit_message(cx),
                        "delete" => this.open_delete_message(cx),
                        _ => {}
                    }))
                })
        });
        div()
            .id("message-actions-menu")
            .absolute()
            .bottom(px(96.))
            .right(px(340.))
            .w(px(228.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .children(items)
            .into_any_element()
    }

    fn render_pinned_messages_dialog(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let chat_id = self.selected_chat_id().to_owned();
        let pins = self
            .pinned_message_keys
            .get(&chat_id)
            .cloned()
            .unwrap_or_default();
        let pinned_rows = pins
            .iter()
            .map(|key| {
                let target_chat_id = chat_id.clone();
                let found = self
                    .messages
                    .iter()
                    .enumerate()
                    .find(|(_, message)| message_projection_key(message) == *key)
                    .map(|(index, message)| (index, message.clone()));
                let row_key = key.clone();
                let body = found.as_ref().map_or_else(
                    || {
                        tr(
                            locale,
                            "message-dialog.messageUnavailable",
                            "Mensagem não disponível neste momento.",
                        )
                    },
                    |(_, message)| SharedString::from(message.body.clone()),
                );
                let author = found.as_ref().map_or_else(
                    || {
                        tr(
                            locale,
                            "chat-screen.pinnedNotFound",
                            "A mensagem fixada não está disponível.",
                        )
                    },
                    |(_, message)| SharedString::from(message.author.clone()),
                );
                let open_key = row_key.clone();
                div()
                    .id(SharedString::from(format!("pinned-message-{key}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .min_h(px(56.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(theme.surface2))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(3.))
                            .child(div().text_size(px(9.)).child(author))
                            .child(
                                div()
                                    .text_size(px(9.))
                                    .text_color(rgb(theme.muted))
                                    .overflow_hidden()
                                    .child(body),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("pinned-message-open-{key}")))
                            .px(px(6.))
                            .py(px(4.))
                            .text_size(px(10.))
                            .cursor_pointer()
                            .child("↗")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some((index, _)) =
                                    this.messages.iter().enumerate().find(|(_, message)| {
                                        message_projection_key(message) == open_key
                                    })
                                {
                                    this.message_scroll_handle.scroll_to_item(index);
                                }
                                this.pinned_messages_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("pinned-message-remove-{key}")))
                            .px(px(6.))
                            .py(px(4.))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .child("×")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(pins) =
                                    this.pinned_message_keys.get_mut(&target_chat_id)
                                {
                                    pins.remove(&row_key);
                                }
                                cx.notify();
                            })),
                    )
            })
            .collect::<Vec<_>>();
        let empty = pins.is_empty();
        div()
            .id("pinned-messages-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(400.))
                    .max_h(px(360.))
                    .gap(px(8.))
                    .p(px(14.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(tr(
                                        locale,
                                        "message-dialog.pinnedTitle",
                                        "Mensagens fixadas",
                                    )),
                            )
                            .child(
                                div()
                                    .id("pinned-messages-close")
                                    .px(px(6.))
                                    .cursor_pointer()
                                    .child("×")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_messages_open = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(theme.muted))
                            .child(format!(
                                "{} · {}",
                                tr(
                                    locale,
                                    "message-dialog.pinnedActions",
                                    "Ações de mensagens fixadas"
                                ),
                                self.selected_chat_title()
                            )),
                    )
                    .child(div().h(px(1.)).bg(rgb(theme.line)))
                    .child(
                        div()
                            .id("pinned-message-list")
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .overflow_y_scroll()
                            .children(pinned_rows)
                            .when(empty, |element| {
                                element.child(
                                    div()
                                        .h(px(100.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(tr(
                                            locale,
                                            "message-dialog.noPins",
                                            "Esta conversa não tem mensagens fixadas.",
                                        )),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_saved_messages_dialog(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let rows = self
            .saved_messages
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, saved)| {
                div()
                    .id(SharedString::from(format!("saved-message-{index}")))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .p(px(9.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.surface2))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(9.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(format!("{} · {}", saved.author, saved.chat_title)),
                            )
                            .child(
                                div()
                                    .text_size(px(8.))
                                    .text_color(rgb(theme.muted))
                                    .child(saved.time.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(saved.body.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(5.))
                            .child(dialog_button(
                                SharedString::from(format!("saved-message-open-{index}")),
                                tr(locale, "calls.openConversation", "Abrir conversa"),
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_saved_message(saved.clone(), cx);
                                }),
                            ))
                            .child(dialog_button(
                                SharedString::from(format!("saved-message-remove-{index}")),
                                tr(locale, "message-dialog.removeSaved", "Remover das salvas"),
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    if index < this.saved_messages.len() {
                                        this.saved_messages.remove(index);
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
            });
        let empty = self.saved_messages.is_empty();
        div()
            .id("saved-messages-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(490.))
                    .max_h(px(480.))
                    .gap(px(9.))
                    .p(px(14.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .child(overlay_title(
                        "saved-messages-title",
                        tr(locale, "message-dialog.savedTitle", "Mensagens salvas"),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.saved_messages_open = false;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                locale,
                                "demo.savedMessagesDescription",
                                "Mensagens de exemplo salvas localmente nesta demonstração.",
                            )),
                    )
                    .child(
                        div()
                            .id("saved-message-list")
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .overflow_y_scroll()
                            .children(rows)
                            .when(empty, |element| {
                                element.child(
                                    div()
                                        .h(px(100.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(tr(
                                            locale,
                                            "message-dialog.noneSaved",
                                            "Nenhuma mensagem salva",
                                        )),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_mentions_dialog(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let mentions = self.mention_items.clone();
        let rows = mentions.into_iter().enumerate().map(|(index, mention)| {
            div()
                .id(SharedString::from(format!("mention-item-{index}")))
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(9.))
                .rounded(px(7.))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(if mention.read {
                    theme.surface2
                } else {
                    theme.surface
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(9.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(mention.author.clone()),
                                )
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(8.))
                                        .bg(rgb(theme.surface))
                                        .text_size(px(8.))
                                        .text_color(rgb(theme.muted))
                                        .child(mention_kind_label(locale, &mention.kind)),
                                )
                                .when(!mention.read, |element| {
                                    element.child(
                                        div()
                                            .size(px(7.))
                                            .rounded_full()
                                            .bg(rgb(theme.brand_bright)),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(8.))
                                .text_color(rgb(theme.muted))
                                .child(mention.time.clone()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(8.))
                        .text_color(rgb(theme.muted))
                        .child(mention.chat_title.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(mention.body.clone()),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(5.))
                        .when(!mention.read, |element| {
                            element.child(dialog_button(
                                SharedString::from(format!("mention-mark-read-{index}")),
                                tr(locale, "chat-context.markRead", "Marcar como lida"),
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(item) = this.mention_items.get_mut(index) {
                                        item.read = true;
                                    }
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(dialog_button(
                            SharedString::from(format!("mention-open-chat-{index}")),
                            tr(locale, "calls.openConversation", "Abrir conversa"),
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.open_mention_conversation(&mention.chat_title, cx);
                            }),
                        )),
                )
        });
        let empty = self.mention_items.is_empty();
        let unread_count = self
            .mention_items
            .iter()
            .filter(|mention| !mention.read)
            .count();
        div()
            .id("mentions-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(490.))
                    .max_h(px(480.))
                    .gap(px(9.))
                    .p(px(14.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .child(overlay_title(
                        "mentions-title",
                        tr(locale, "message-dialog.mentionsTitle", "Menções"),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.mentions_open = false;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(10.)).text_color(rgb(theme.muted)).child(
                                format!(
                                    "{unread_count} {}",
                                    tr(locale, "message-dialog.mentionsTitle", "Menções")
                                ),
                            ))
                            .child(dialog_button(
                                "mention-mark-all-read",
                                tr(
                                    locale,
                                    "message-dialog.markAllRead",
                                    "Marcar todas como lidas",
                                ),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    for mention in &mut this.mention_items {
                                        mention.read = true;
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                locale,
                                "demo.mentionsDescription",
                                "Menções de exemplo disponíveis nesta demonstração local.",
                            )),
                    )
                    .child(
                        div()
                            .id("mention-item-list")
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .overflow_y_scroll()
                            .children(rows)
                            .when(empty, |element| {
                                element.child(
                                    div()
                                        .h(px(100.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(tr(
                                            locale,
                                            "message-dialog.noMentions",
                                            "Nenhuma menção encontrada",
                                        )),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_forward_message_dialog(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let target_id = self.forward_target_chat_id.clone();
        let rows = self
            .conversations
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, chat)| {
                let selected = target_id.as_deref() == Some(chat.chat_id.as_str());
                let chat_id = chat.chat_id.clone();
                div()
                    .id(SharedString::from(format!("forward-target-{index}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .px(px(9.))
                    .py(px(7.))
                    .rounded(px(5.))
                    .bg(rgb(if selected {
                        theme.color_rgb("brandWash")
                    } else {
                        theme.surface2
                    }))
                    .cursor_pointer()
                    .child(if selected { "●" } else { "○" })
                    .child(div().flex_1().text_size(px(10.)).child(chat.title.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.forward_target_chat_id = Some(chat_id.clone());
                        cx.notify();
                    }))
            });
        let message_body = self
            .forward_message
            .as_ref()
            .map(|message| message.body.clone())
            .unwrap_or_else(|| {
                tr(
                    locale,
                    "message-dialog.messageUnavailable",
                    "Mensagem indisponível",
                )
                .to_string()
            });
        div()
            .id("forward-message-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(370.))
                    .max_h(px(430.))
                    .gap(px(10.))
                    .p(px(16.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .child(overlay_title(
                        "forward-message-title",
                        tr(
                            locale,
                            "message-actions.forwardTitle",
                            "Encaminhar mensagem",
                        ),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.forward_message = None;
                            this.forward_target_chat_id = None;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .max_h(px(90.))
                            .overflow_hidden()
                            .text_size(px(10.))
                            .text_color(rgb(theme.text))
                            .child(message_body),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                locale,
                                "message-dialog.openConversation",
                                "Enviar para uma conversa",
                            )),
                    )
                    .child(
                        div()
                            .id("forward-target-list")
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .max_h(px(190.))
                            .overflow_y_scroll()
                            .children(rows),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(6.))
                            .child(dialog_button(
                                "forward-cancel",
                                tr(locale, "common.cancel", "Cancelar"),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.forward_message = None;
                                    this.forward_target_chat_id = None;
                                    cx.notify();
                                }),
                            ))
                            .child(dialog_button(
                                "forward-confirm",
                                tr(locale, "message-actions.forward", "Encaminhar"),
                                theme,
                                cx.listener(|this, _, _, cx| this.forward_message_to_target(cx)),
                            )),
                    ),
            )
            .into_any_element()
    }

    fn render_edit_message_dialog(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        if self.edit_message_focus.is_none() {
            self.edit_message_focus = Some(cx.focus_handle());
        }
        let focus = self
            .edit_message_focus
            .clone()
            .expect("edit message focus initialized");
        let text = if self.edit_message_draft.is_empty() {
            tr(locale, "message-dialog.editMessage", "Editar mensagem")
        } else {
            SharedString::from(self.edit_message_draft.clone())
        };
        div()
            .id("edit-message-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(430.))
                    .gap(px(9.))
                    .p(px(16.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .child(overlay_title(
                        "edit-message-title",
                        tr(locale, "message-dialog.editMessage", "Editar mensagem"),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.edit_message_key = None;
                            this.edit_message_draft.clear();
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .id("edit-message-input")
                            .track_focus(&focus)
                            .w_full()
                            .h(px(110.))
                            .p(px(8.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .rounded(px(5.))
                            .bg(rgb(theme.background))
                            .text_size(px(11.))
                            .text_color(rgb(if self.edit_message_draft.is_empty() {
                                theme.muted
                            } else {
                                theme.text
                            }))
                            .child(text)
                            .on_mouse_down(MouseButton::Left, {
                                let focus = focus.clone();
                                move |_, window, cx| window.focus(&focus, cx)
                            })
                            .on_key_down(cx.listener(|this, event, _, cx| {
                                this.edit_message_key_down(event, cx)
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(6.))
                            .child(dialog_button(
                                "edit-message-cancel",
                                tr(locale, "common.cancel", "Cancelar"),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.edit_message_key = None;
                                    this.edit_message_draft.clear();
                                    cx.notify();
                                }),
                            ))
                            .child(dialog_button(
                                "edit-message-save",
                                tr(locale, "common.save", "Salvar"),
                                theme,
                                cx.listener(|this, _, _, cx| this.save_edit_message(cx)),
                            )),
                    ),
            )
            .into_any_element()
    }

    fn open_snippet_editor(&mut self, editing_index: Option<usize>, cx: &mut Context<Self>) {
        if let Some(index) = editing_index
            && let Some(existing) = self.composer_snippets.get(index).cloned()
        {
            self.snippet_language = existing.language;
            self.snippet_code_draft = existing.code;
            self.snippet_editing_index = Some(index);
        } else {
            self.snippet_language = "json".to_owned();
            self.snippet_code_draft.clear();
            self.snippet_editing_index = None;
        }
        self.snippet_language_menu_open = false;
        self.snippet_code_input = None;
        self.snippet_editor_open = true;
        cx.notify();
    }

    fn render_composer_snippets(&self, cx: &mut Context<Self>) -> gpui::Div {
        let theme = self.theme;
        let locale = self.locale;
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(12.))
            .pt(px(4.))
            .pb(px(6.));
        for (index, snippet) in self.composer_snippets.iter().enumerate() {
            let line_count = snippet.code.lines().count().max(1);
            let preview_line = snippet
                .code
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("")
                .trim();
            let preview_line: String = preview_line.chars().take(72).collect();
            list = list.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.surface2))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(rgb(theme.color_rgb("surface3")))
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.brand_bright))
                                    .child(snippet.language.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.text))
                                    .child(preview_line),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(format!("{line_count}L")),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "composer-snippet-edit-{index}"
                                    )))
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.brand_bright))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(theme.color_rgb("surface3"))))
                                    .child(tr(locale, "common.edit", "Editar"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_snippet_editor(Some(index), cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "composer-snippet-remove-{index}"
                                    )))
                                    .size(px(22.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .text_color(rgb(theme.muted))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(theme.color_rgb("surface3"))))
                                    .child("×")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if index < this.composer_snippets.len() {
                                            this.composer_snippets.remove(index);
                                            cx.notify();
                                        }
                                    })),
                            ),
                    ),
            );
        }
        list
    }

    fn render_snippet_editor_dialog(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let languages = crate::syntax_highlighting::supported_languages();
        if self.snippet_code_input.is_none() {
            let weak_self = cx.entity().downgrade();
            let language = self.snippet_language.clone();
            let initial_code = self.snippet_code_draft.clone();
            let input = cx.new(|field_cx| {
                let mut area = TeamTextArea::new(
                    field_cx,
                    theme,
                    locale,
                    "Cole ou digite o código aqui…",
                    "Código",
                    initial_code,
                    500.,
                    220.,
                    theme.color("surface2"),
                    theme.line,
                    move |value, app| {
                        let _ = weak_self.update(app, |view, cx| {
                            view.snippet_code_draft = value;
                            cx.notify();
                        });
                    },
                )
                .with_text_metrics(12.5, 19.);
                area.set_code_language(language, false, field_cx);
                area
            });
            self.snippet_code_input = Some(input);
        }
        let code_input = self
            .snippet_code_input
            .clone()
            .expect("snippet code input initialized");
        let current_language = self.snippet_language.clone();
        code_input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_code_language(current_language, false, field_cx);
        });
        let can_insert = !self.snippet_code_draft.trim().is_empty();
        let editing = self.snippet_editing_index.is_some();

        div()
            .id("snippet-editor-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(theme))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.snippet_editor_open = false;
                    this.snippet_language_menu_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("snippet-editor-dialog")
                    .w(px(560.))
                    .max_w(px(560.))
                    .p(px(20.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(crate::ui::shared::modal_text_primary_color(
                                        theme,
                                    )))
                                    .child(tr(
                                        locale,
                                        "message-composer.codeBlock",
                                        "Bloco de código",
                                    )),
                            )
                            .child(
                                div()
                                    .id("snippet-language-selector")
                                    .relative()
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(5.))
                                    .border_1()
                                    .border_color(rgb(theme.line))
                                    .bg(rgb(theme.surface2))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.text))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.snippet_language_menu_open =
                                            !this.snippet_language_menu_open;
                                        cx.notify();
                                    }))
                                    .child(
                                        languages
                                            .iter()
                                            .find(|(token, _)| token == &self.snippet_language)
                                            .map(|(_, name)| name.clone())
                                            .unwrap_or_else(|| self.snippet_language.clone()),
                                    )
                                    .child(crate::ui::assets::tinted_fluent_icon(
                                        "ChevronDownRegular",
                                        theme.muted,
                                        13.,
                                    )),
                            ),
                    )
                    .when(self.snippet_language_menu_open, |dialog| {
                        let mut menu = div()
                            .id("snippet-language-menu")
                            .w_full()
                            .max_h(px(150.))
                            .overflow_y_scroll()
                            .p(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.surface2))
                            .flex()
                            .flex_wrap()
                            .gap(px(4.));
                        for (token, display_name) in languages {
                            let selected = self.snippet_language == *token;
                            let token_owned = token.clone();
                            menu = menu.child(
                                div()
                                    .id(SharedString::from(format!("snippet-lang-{token}")))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(4.))
                                    .bg(rgb(if selected {
                                        theme.brand
                                    } else {
                                        theme.color_rgb("surface3")
                                    }))
                                    .text_size(px(12.))
                                    .text_color(rgb(if selected {
                                        theme.color_rgb("textOnAccent")
                                    } else {
                                        theme.text
                                    }))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.snippet_language = token_owned.clone();
                                        this.snippet_language_menu_open = false;
                                        cx.notify();
                                    }))
                                    .child(display_name.clone()),
                            );
                        }
                        dialog.child(menu)
                    })
                    .child(code_input)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("snippet-editor-cancel")
                                    .h(px(32.))
                                    .px(px(14.))
                                    .rounded(px(5.))
                                    .border_1()
                                    .border_color(rgb(theme.line))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.text))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(theme.surface2)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.snippet_editor_open = false;
                                        this.snippet_language_menu_open = false;
                                        cx.notify();
                                    }))
                                    .child(tr(locale, "common.cancel", "Cancelar")),
                            )
                            .child(
                                div()
                                    .id("snippet-editor-save")
                                    .h(px(32.))
                                    .px(px(14.))
                                    .rounded(px(5.))
                                    .bg(rgb(theme.brand))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                                    .when(!can_insert, |btn| btn.opacity(0.45))
                                    .when(can_insert, |btn| {
                                        btn.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                let code = this.snippet_code_draft.clone();
                                                if code.trim().is_empty() {
                                                    return;
                                                }
                                                let snippet = ComposerCodeSnippet {
                                                    language: this.snippet_language.clone(),
                                                    code,
                                                };
                                                if let Some(index) = this.snippet_editing_index {
                                                    if index < this.composer_snippets.len() {
                                                        this.composer_snippets[index] = snippet;
                                                    }
                                                } else {
                                                    this.composer_snippets.push(snippet);
                                                }
                                                this.snippet_editor_open = false;
                                                this.snippet_language_menu_open = false;
                                                this.snippet_code_draft.clear();
                                                this.snippet_code_input = None;
                                                this.snippet_editing_index = None;
                                                cx.notify();
                                            },
                                        ))
                                    })
                                    .child(if editing {
                                        tr(locale, "common.save", "Salvar")
                                    } else {
                                        tr(locale, "common.insert", "Inserir")
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_delete_message_dialog(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let uncertain_outgoing = self
            .delete_message_key
            .as_deref()
            .and_then(|key| {
                self.messages
                    .iter()
                    .find(|message| message_projection_key(message) == key)
            })
            .is_some_and(|message| {
                message.mine
                    && matches!(message.delivery_state.as_str(), "uncertain" | "failed")
                    && message.id.starts_with("local:")
                    && !self.selected_chat_id().starts_with("local:")
            });
        div()
            .id("delete-message-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(350.))
                    .gap(px(10.))
                    .p(px(16.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .child(overlay_title(
                        "delete-message-title",
                        tr(
                            locale,
                            if uncertain_outgoing {
                                "message-dialog.discardUnconfirmedTitle"
                            } else {
                                "message-dialog.deleteMessage"
                            },
                            if uncertain_outgoing {
                                "Remover o envio local?"
                            } else {
                                "Excluir mensagem?"
                            },
                        ),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.delete_message_key = None;
                            cx.notify();
                        }),
                    ))
                    .when(uncertain_outgoing, |dialog| {
                        dialog.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "message-dialog.discardUnconfirmedBody",
                                    "Confira primeiro no Teams. Esta ação remove somente a cópia local e a fila de reenvio; não apaga uma mensagem que já tenha sido enviada.",
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(6.))
                            .child(dialog_button(
                                "delete-message-no",
                                tr(locale, "common.no", "Não"),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.delete_message_key = None;
                                    cx.notify();
                                }),
                            ))
                            .child(dialog_button(
                                "delete-message-yes",
                                tr(
                                    locale,
                                    if uncertain_outgoing {
                                        "message-dialog.discardUnconfirmedConfirm"
                                    } else {
                                        "common.yes"
                                    },
                                    if uncertain_outgoing {
                                        "Remover localmente"
                                    } else {
                                        "Sim"
                                    },
                                ),
                                theme,
                                cx.listener(|this, _, _, cx| this.delete_message(cx)),
                            )),
                    ),
            )
            .into_any_element()
    }

    fn render_attachment_preview_card(
        &self,
        index: usize,
        attachment: &ChatAttachment,
        upload_progress: Option<f32>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let extension = attachment
            .name
            .rsplit('.')
            .next()
            .filter(|_| attachment.name.contains('.'))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let (icon, preview_label) = match extension.as_str() {
            "pdf" => ("DocumentTextRegular", "PDF"),
            "doc" | "docx" | "odt" | "rtf" => ("DocumentTextRegular", "DOC"),
            "xls" | "xlsx" | "csv" | "ods" => ("DocumentMultipleRegular", "XLS"),
            "ppt" | "pptx" | "odp" => ("DocumentMultipleRegular", "PPT"),
            "rs" | "toml" | "json" | "js" | "ts" | "tsx" | "jsx" | "py" | "html" | "css"
            | "xml" | "yaml" | "yml" | "sql" | "sh" | "md" => ("CodeRegular", "</>"),
            "zip" | "7z" | "rar" | "tar" | "gz" => ("ArchiveRegular", "ZIP"),
            "mp4" | "mov" | "mkv" | "avi" => ("VideoRegular", "VÍDEO"),
            "mp3" | "wav" | "m4a" | "aac" | "flac" => ("Speaker2Regular", "ÁUDIO"),
            _ if attachment.kind == ChatAttachmentKind::Image => ("ImageAddRegular", "IMAGEM"),
            _ => ("DocumentRegular", "ARQUIVO"),
        };
        let preview = if attachment.kind == ChatAttachmentKind::Image {
            let path = url::Url::parse(&attachment.path)
                .ok()
                .and_then(|url| url.to_file_path().ok())
                .unwrap_or_else(|| PathBuf::from(&attachment.path));
            img(ImageSource::from(path))
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Contain)
                .with_fallback(|| {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::ui::assets::fluent_icon(
                            "ImageAddRegular",
                            "muted",
                            38.,
                        ))
                        .into_any_element()
                })
                .into_any_element()
        } else {
            div()
                .w_full()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_color(rgb(theme.muted))
                .child(crate::ui::assets::fluent_icon(icon, "muted", 38.))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if extension.is_empty() {
                            preview_label.to_owned()
                        } else {
                            extension.to_ascii_uppercase()
                        }),
                )
                .into_any_element()
        };
        let filename = attachment.name.clone();
        let remove_label = tr(locale, "message-composer.removeAttachment", "Remover anexo");
        let high_contrast = theme.variant == crate::ui::theme::ThemeVariant::HighContrast;
        let card_border = if theme.is_dark && !high_contrast {
            rgb(theme.color_rgb("line"))
        } else {
            theme.color("composerBorder")
        };
        let header_background = if theme.is_dark && !high_contrast {
            rgb(theme.color_rgb("surface3"))
        } else {
            theme.color("surface2")
        };
        div()
            .id(SharedString::from(format!("chat-attachment-card-{index}")))
            .w(px(320.))
            .max_w_full()
            .h(px(238.))
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(card_border)
            .bg(theme.color("surface1"))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(14.))
                    .h(px(58.))
                    .px(px(16.))
                    .bg(header_background)
                    .child(crate::ui::assets::fluent_icon(icon, "muted", 26.))
                    .child(
                        div()
                            .id(SharedString::from(format!("chat-attachment-name-{index}")))
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .truncate()
                            .child(filename.clone())
                            .tooltip(move |_, cx| {
                                cx.new(|_| StyledToolTip::new(theme, filename.clone()))
                                    .into()
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "remove-chat-attachment-{index}"
                            )))
                            .size(px(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .text_size(px(18.))
                            .text_color(rgb(theme.muted))
                            .hover(|button| button.bg(rgb(theme.color_rgb("surface3"))))
                            .child("×")
                            .tooltip(move |_, cx| {
                                cx.new(|_| StyledToolTip::new(theme, remove_label.clone()))
                                    .into()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_composer_attachment(index, cx);
                                this.mention_query = None;
                                this.mention_candidates.clear();
                            })),
                    ),
            )
            .child(
                div()
                    .h(px(3.))
                    .w_full()
                    .flex_none()
                    .bg(rgb(theme.color_rgb("surface3")))
                    .when_some(upload_progress, |bar, progress| {
                        bar.child(
                            div()
                                .h_full()
                                .w(gpui::relative(progress.clamp(0., 1.)))
                                .bg(rgb(theme.color_rgb("brandBright"))),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .bg(theme.color("surface"))
                    .child(preview),
            )
            .into_any_element()
    }

    fn render_attachment_menu(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        div()
            .id("chat-attachment-menu")
            .absolute()
            .right(px(16.))
            .bottom(px(74.))
            .w(px(230.))
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface2))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(self.header_action(
                "📎",
                tr(locale, "message-composer.selectFile", "Selecionar arquivo"),
                cx.listener(|this, _, _, cx| {
                    this.attachment_menu_open = false;
                    this.emit(ChatAction::AttachFile {
                        kind: ChatAttachmentKind::File,
                    });
                    cx.notify();
                }),
            ))
            .child(self.header_action(
                "▧",
                tr(locale, "message-composer.selectImage", "Selecionar imagem"),
                cx.listener(|this, _, _, cx| {
                    this.attachment_menu_open = false;
                    this.emit(ChatAction::AttachFile {
                        kind: ChatAttachmentKind::Image,
                    });
                    cx.notify();
                }),
            ))
            .child(self.header_action(
                "◷",
                tr(
                    locale,
                    "message-composer.sendIn30Minutes",
                    "Enviar em 30 minutos",
                ),
                cx.listener(|this, _, _, cx| {
                    this.schedule_message_after(chrono::Duration::minutes(30), cx);
                }),
            ))
            .child(self.header_action(
                "◷",
                tr(locale, "message-composer.sendInOneHour", "Enviar em 1 hora"),
                cx.listener(|this, _, _, cx| {
                    this.schedule_message_after(chrono::Duration::hours(1), cx);
                }),
            ))
            .child(self.header_action(
                "◷",
                tr(
                    locale,
                    "message-composer.sendTomorrowMorning",
                    "Enviar amanhã às 09:00",
                ),
                cx.listener(|this, _, _, cx| {
                    this.schedule_message_tomorrow_morning(cx);
                }),
            ))
            .child(self.header_action(
                "✦",
                tr(
                    locale,
                    "message-composer.copilotRewrite",
                    "Reescrever com Copilot",
                ),
                cx.listener(|this, _, _, cx| {
                    this.attachment_menu_open = false;
                    this.request_composer_assistant("rewrite", cx);
                }),
            ))
            .child(self.header_action(
                "✓",
                tr(
                    locale,
                    "message-composer.copilotProofread",
                    "Revisar com Copilot",
                ),
                cx.listener(|this, _, _, cx| {
                    this.attachment_menu_open = false;
                    this.request_composer_assistant("proofread", cx);
                }),
            ))
            .child(self.header_action(
                "↗",
                tr(
                    locale,
                    "message-composer.copilotAdjust",
                    "Ajustar tom com Copilot",
                ),
                cx.listener(|this, _, _, cx| {
                    this.attachment_menu_open = false;
                    this.request_composer_assistant("adjust", cx);
                }),
            ))
            .child(self.header_action(
                "</>",
                tr(locale, "message-composer.addCode", "Adicionar código"),
                cx.listener(|this, _, _, cx| {
                    this.insert_composer_text("\n```\n// bloco de código\n```\n", cx);
                    this.attachment_menu_open = false;
                }),
            ))
            .child(self.header_action(
                "!",
                tr(
                    locale,
                    "message-composer.important",
                    "Marcar como importante",
                ),
                cx.listener(|this, _, _, cx| {
                    this.important_draft = !this.important_draft;
                    this.attachment_menu_open = false;
                    this.composer_draft_revision = this.composer_draft_revision.wrapping_add(1);
                    this.schedule_composer_draft_save(cx);
                    cx.notify();
                }),
            ))
            .child(self.header_action(
                "⌖",
                tr(
                    locale,
                    "message-composer.shareLocation",
                    "Compartilhar localização",
                ),
                cx.listener(|this, _, _, cx| {
                    this.insert_composer_text(" Localização compartilhada", cx);
                    this.notice = Some(
                        tr(
                            this.locale,
                            "chat-screen.locationInsertedLocal",
                            "Localização simulada inserida na mensagem.",
                        )
                        .to_string(),
                    );
                    this.attachment_menu_open = false;
                    cx.notify();
                }),
            ))
            .child(self.header_action(
                "▦",
                tr(locale, "schedule-meeting.schedule", "Agendar reunião"),
                cx.listener(|this, _, _, cx| {
                    this.emit(ChatAction::ScheduleMeeting);
                    this.attachment_menu_open = false;
                    cx.notify();
                }),
            ))
            .into_any_element()
    }
    fn render_messages(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        conversation_width: f32,
        calls_reservation: f32,
    ) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.messages");
        let theme = self.theme;
        let locale = self.locale;
        let selected_chat_id = self.selected_chat_id().to_owned();
        let message_list_width = (conversation_width - calls_reservation).max(0.);
        let rail_inset = chat_layout::rail_inset(message_list_width);
        self.apply_pending_mention_choice(cx);
        let composer_inset = chat_layout::rail_inset(message_list_width);
        let composer_content_width = (message_list_width - 2. * composer_inset).max(0.);
        let composer_width = composer_content_width.min(chat_layout::COMPOSER_MAX_WIDTH);
        let composer_outer_inset = composer_inset + (composer_content_width - composer_width) / 2.;
        // Fluent action buttons keep 32 pt hitboxes. The visible divider gets
        // 4 pt of breathing room on each side and the row keeps a 5 pt inset.
        let composer_actions_width = 5. * chat_layout::COMPOSER_ACTION_BUTTON_SIZE + 1. + 8. + 5.;
        let compact_input_width = (composer_width - 2. - composer_actions_width).max(0.);
        let minimum_input_height = if self.formatting_open {
            98.
        } else {
            chat_layout::COMPOSER_MIN_INPUT_HEIGHT
        };
        let (line_height, compact_input_height) = message_composer::input_metrics(
            &self.draft,
            compact_input_width,
            minimum_input_height,
            window,
        );
        let composer_has_attachments = !self.attachments.is_empty()
            || !self.composer_snippets.is_empty()
            || self
                .composer_attachment_upload
                .as_ref()
                .is_some_and(|upload| upload.chat_id == selected_chat_id);
        let composer_expanded = self.formatting_open
            || composer_has_attachments
            || composer_width < composer_actions_width + 120.
            || compact_input_height > chat_layout::COMPOSER_MIN_INPUT_HEIGHT;
        let composer_input_width = if composer_expanded {
            (composer_width - 2.).max(0.)
        } else {
            compact_input_width
        };
        let (_, composer_input_height) = if composer_expanded {
            message_composer::input_metrics(
                &self.draft,
                composer_input_width,
                minimum_input_height,
                window,
            )
        } else {
            (line_height, compact_input_height)
        };
        if self.composer_input.is_none() {
            let weak_self = cx.entity().downgrade();
            let change_weak = weak_self.clone();
            let key_weak = weak_self.clone();
            let submit_weak = weak_self;
            let initial = self.draft.clone();
            self.composer_input = Some(cx.new(|field_cx| {
                TeamTextArea::new(
                    field_cx,
                    theme,
                    locale,
                    "message-composer.placeholder",
                    "Digite uma mensagem",
                    initial,
                    composer_input_width,
                    composer_input_height,
                    theme.color("composerBg"),
                    theme.line,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            let _ = view.update(app, |this, cx| {
                                this.on_composer_draft_changed(text, cx);
                            });
                        }
                    },
                )
                .with_id("chat-message-composer-input")
                .without_frame()
                .hide_placeholder_on_focus()
                .with_key_handler(move |event, app| {
                    key_weak.upgrade().is_some_and(|view| {
                        view.update(app, |this, cx| this.handle_composer_key(event, cx))
                    })
                })
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_weak.upgrade() {
                        let _ = view.update(app, |this, cx| this.send_draft(cx));
                    }
                })
            }));
            if let Some(input) = &self.composer_input {
                let focus = input.read(cx).focus_handle(cx);
                cx.on_focus(&focus, window, |_, _, cx| cx.notify()).detach();
                cx.on_blur(&focus, window, |_, _, cx| cx.notify()).detach();
            }
        }
        let composer_input = self
            .composer_input
            .as_ref()
            .expect("composer input initialized")
            .clone();
        let draft = self.draft.clone();
        let placeholder = tr(
            locale,
            "chat-screen.composerPlaceholder",
            "Digite uma mensagem",
        )
        .to_string();
        composer_input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.configure_metrics(
                chat_layout::COMPOSER_FONT_SIZE,
                line_height,
                chat_layout::COMPOSER_INPUT_PADDING_X,
                chat_layout::COMPOSER_INPUT_PADDING_Y,
                field_cx,
            );
            field.configure_size(composer_input_width, composer_input_height, field_cx);
            field.configure_placeholder(placeholder, field_cx);
            field.set_text(draft, field_cx);
        });
        if let Some(selection) = self.pending_composer_selection.take() {
            composer_input.update(cx, |field, field_cx| {
                field.select_range(selection.start, selection.end, field_cx);
            });
        }
        let selection = composer_input.read(cx).selected_range();
        let composer_focused = composer_input.read(cx).focus_handle(cx).is_focused(window);
        self.refresh_composer_mentions(selection);
        let bubble_max_width = (composer_width * chat_layout::MESSAGE_WIDTH_RATIO).min(
            (message_list_width
                - rail_inset * 2.
                - chat_layout::AVATAR_SIZE
                - chat_layout::AVATAR_GUTTER
                - 22.)
                .max(0.),
        );
        let group_chat = self
            .conversations
            .iter()
            .any(|chat| chat.chat_id == selected_chat_id && chat.group);
        let weak = cx.entity().downgrade();
        let list_state = self.message_scroll_handle.list.clone();
        let scroll_view = weak.clone();
        list_state.set_scroll_handler(move |_, _, app| {
            // GPUI holds the ListState borrow during this callback. Defer page
            // requests until the updated offset can be read after it is released.
            let scroll_view = scroll_view.clone();
            app.defer(move |app| {
                let _ = scroll_view.update(app, |this, cx| {
                    this.initial_message_scroll_generation =
                        this.initial_message_scroll_generation.wrapping_add(1);
                    if this.request_message_pages_if_needed(true) {
                        cx.notify();
                    }
                });
            });
        });
        let list = div()
            .id("chat-message-list")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .px(px(rail_inset))
            .pt(px(8.))
            .pb(px(12.))
            .child(
                div().relative().flex_1().min_h(px(0.)).child(
                    gpui::list(list_state, move |index, window, app| {
                        weak.update(app, |this, cx| {
                            this.render_timeline_row(
                                index,
                                group_chat,
                                bubble_max_width,
                                window,
                                cx,
                            )
                        })
                        .unwrap_or_else(|_| div().into_any_element())
                    })
                    .size_full(),
                ),
            )
            .when(
                self.loading_older_messages
                    && self.message_scroll_handle.logical_scroll_top().0 == 0,
                |list| {
                    list.child(
                        div()
                            .absolute()
                            .top(px(4.))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(6.))
                                    .bg(rgb(theme.surface2))
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(
                                        locale,
                                        "chat-screen-labels.loadingOlderMessages",
                                        "Carregando mensagens…",
                                    )),
                            ),
                    )
                },
            );
        let list = if self.calls_panel_visible && calls_reservation > 0. {
            let closing = self.calls_panel_closing;
            list.with_animation(
                ("calls-content-reservation", self.calls_panel_generation),
                Animation::new(CALLS_PANEL_TRANSITION_DURATION).with_easing(if closing {
                    cubic_bezier_easing(0.4, 0.0, 1.0, 1.0)
                } else {
                    cubic_bezier_easing(0.16, 1.0, 0.3, 1.0)
                }),
                move |element, progress| {
                    let fraction = if closing { 1. - progress } else { progress };
                    element.mr(px(calls_reservation * fraction))
                },
            )
            .into_any_element()
        } else {
            list.into_any_element()
        };
        let notice = self.notice.clone();
        let attachment_upload = self
            .composer_attachment_upload
            .as_ref()
            .filter(|upload| upload.chat_id == selected_chat_id);
        let attachment_source = attachment_upload
            .map(|upload| upload.attachments.as_slice())
            .unwrap_or(self.attachments.as_slice());
        let attachment_cards = attachment_source
            .iter()
            .enumerate()
            .map(|(index, attachment)| {
                let progress = attachment_upload.and_then(|upload| {
                    upload.progress.map(|(upload_index, loaded, total)| {
                        if index < upload_index {
                            1.0
                        } else if index == upload_index {
                            loaded as f32 / total.max(1) as f32
                        } else {
                            0.0
                        }
                    })
                });
                self.render_attachment_preview_card(index, attachment, progress, cx)
            })
            .collect::<Vec<_>>();
        let upload_failed = attachment_upload.is_some_and(|upload| upload.failed);
        let can_send =
            (!self.draft.trim().is_empty() || !self.attachments.is_empty() || upload_failed)
                && (attachment_upload.is_none() || upload_failed);
        let composer_icon_tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let format_button_pressed =
            crate::ui::navigation::basic_tool_button_pressed(theme, window.appearance());
        let composer_actions = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(chat_layout::COMPOSER_ACTIONS_HEIGHT))
            .justify_end()
            .pr(px(5.))
            .gap(px(0.))
            .child(self.header_icon_action(
                "TextEditStyleRegular",
                tr(
                    locale,
                    if self.formatting_open {
                        "message-composer.hideFormatting"
                    } else {
                        "message-composer.showFormatting"
                    },
                    if self.formatting_open {
                        "Ocultar formatação"
                    } else {
                        "Mostrar formatação"
                    },
                ),
                if self.formatting_open {
                    "brand"
                } else {
                    composer_icon_tone
                },
                true,
                cx.listener(|this, _, _, cx| {
                    this.formatting_open = !this.formatting_open;
                    cx.notify();
                }),
            ))
            .child({
                let is_open = self.composer_emoji_open;
                let label = tr(locale, "message-composer.emoji", "Emoji");
                let anchor_view = cx.entity().downgrade();
                div()
                    .on_children_prepainted(move |children, _, app| {
                        if let Some(bounds) = children.first().copied()
                            && let Some(view) = anchor_view.upgrade()
                        {
                            view.update(app, |this, _| {
                                this.composer_picker_anchor = Some(bounds);
                            });
                        }
                    })
                    .id("composer-rich-media-toggle-anchor")
                    .child(
                        div()
                            .id("composer-rich-media-toggle")
                            .size(px(chat_layout::COMPOSER_ACTION_BUTTON_SIZE))
                            .flex_none()
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .focusable()
                            .tab_stop(true)
                            .when(is_open, |button| {
                                button.bg(rgb(theme.color_rgb("brandWash")))
                            })
                            .when(!is_open, |button| {
                                button.hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
                            })
                            .focus_visible(|style| {
                                style
                                    .border_1()
                                    .border_color(rgb(theme.color_rgb("focusOutline")))
                            })
                            .child(crate::ui::assets::fluent_icon(
                                "EmojiRegular",
                                if is_open { "brand" } else { composer_icon_tone },
                                chat_layout::COMPOSER_ACTION_ICON_SIZE,
                            ))
                            .when(!is_open, |button| {
                                button.tooltip(move |_, cx| {
                                    cx.new(|_| StyledToolTip::new(theme, label.clone())).into()
                                })
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_composer_picker(window, cx);
                            })),
                    )
            })
            .child(self.header_icon_action(
                "AttachRegular",
                tr(locale, "message-composer.addFile", "Anexar arquivo"),
                composer_icon_tone,
                true,
                cx.listener(|this, _, _, cx| {
                    this.attachment_menu_open = !this.attachment_menu_open;
                    this.close_composer_picker(cx);
                    cx.notify();
                }),
            ))
            .child(self.header_icon_action(
                "AddRegular",
                tr(locale, "message-composer.moreOptions", "Mais opções"),
                composer_icon_tone,
                true,
                cx.listener(|this, _, _, cx| {
                    this.attachment_menu_open = !this.attachment_menu_open;
                    this.close_composer_picker(cx);
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .flex_none()
                    .w(px(1.))
                    .h(px(chat_layout::COMPOSER_DIVIDER_HEIGHT))
                    .mx(px(4.))
                    .bg(theme.color("composerBorder")),
            )
            .child(self.header_icon_action(
                "SendRegular",
                tr(locale, "message-composer.send", "Enviar mensagem"),
                if can_send {
                    "brand"
                } else {
                    composer_icon_tone
                },
                can_send,
                cx.listener(|this, _, _, cx| this.send_draft(cx)),
            ));
        let composer_editor = div()
            .h(px(composer_input_height))
            .w_full()
            .min_w(px(0.))
            .child(composer_input.clone());
        let composer_attachments = div()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .px(px(12.))
            .pt(px(5.))
            .pb(px(10.))
            .children(attachment_cards);
        let composer_input_and_actions = if composer_expanded {
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w(px(0.))
                .child(composer_editor)
                .when(!self.composer_snippets.is_empty(), |composer| {
                    composer.child(self.render_composer_snippets(cx))
                })
                .when(!attachment_source.is_empty(), |composer| {
                    composer.child(composer_attachments)
                })
                .child(composer_actions)
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .h(px(chat_layout::COMPOSER_MIN_INPUT_HEIGHT))
                .w_full()
                .min_w(px(0.))
                .child(div().flex_1().min_w(px(0.)).child(composer_editor))
                .child(composer_actions)
                .into_any_element()
        };
        let composer_panel = div()
            .flex()
            .flex_col()
            .relative()
            .rounded(px(chat_layout::COMPOSER_RADIUS))
            .border_1()
            .border_color(theme.color("composerBorder"))
            .bg(theme.color("composerBg"))
            .when(self.formatting_open, |element| {
                element.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .min_h(px(32.))
                        .flex_none()
                        .py(px(2.))
                        .px(px(5.))
                        .child(self.composer_format_action(
                            "TextBoldRegular",
                            tr(locale, "message-composer.bold", "Negrito"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.wrap_composer_selection("**", "**", cx)
                            }),
                        ))
                        .child(self.composer_format_action(
                            "TextItalicRegular",
                            tr(locale, "message-composer.italic", "Itálico"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.wrap_composer_selection("_", "_", cx)
                            }),
                        ))
                        .child(self.composer_format_action(
                            "TextUnderlineRegular",
                            tr(locale, "message-composer.underline", "Sublinhado"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.wrap_composer_selection("<u>", "</u>", cx)
                            }),
                        ))
                        .child(self.composer_format_action(
                            "TextStrikethroughRegular",
                            tr(locale, "message-composer.strike", "Tachado"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.wrap_composer_selection("~~", "~~", cx)
                            }),
                        ))
                        .child(self.composer_format_action(
                            "TextBulletListRegular",
                            tr(locale, "message-composer.bulleted", "Lista com marcadores"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.insert_composer_text("\n- ", cx);
                            }),
                        ))
                        .child(self.composer_format_action(
                            "TextNumberListLtrRegular",
                            tr(locale, "message-composer.numbered", "Lista numerada"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.insert_composer_text("\n1. ", cx);
                            }),
                        ))
                        .child(self.composer_format_action(
                            "TextQuoteRegular",
                            tr(locale, "message-composer.quote", "Citação"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.insert_composer_text("\n> ", cx);
                            }),
                        ))
                        .child(self.composer_format_action(
                            "CodeRegular",
                            tr(locale, "message-composer.code", "Código"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.wrap_composer_selection("`", "`", cx);
                            }),
                        ))
                        .child(self.composer_format_action(
                            "LinkRegular",
                            tr(locale, "message-composer.insertLink", "Inserir link"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| this.insert_composer_link(cx)),
                        ))
                        .child(self.composer_format_action(
                            "CodeRegular",
                            tr(locale, "message-composer.codeBlock", "Bloco de código"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.open_snippet_editor(None, cx);
                            }),
                        ))
                        .child(self.composer_format_action(
                            "TextFontSizeRegular",
                            tr(locale, "message-composer.small", "Texto pequeno"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.wrap_composer_selection("<small>", "</small>", cx);
                            }),
                        ))
                        .child(self.composer_format_action(
                            "TextFontSizeRegular",
                            tr(locale, "message-composer.large", "Texto grande"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.wrap_composer_selection("<big>", "</big>", cx);
                            }),
                        ))
                        .child(div().flex_1())
                        .child(self.composer_format_action(
                            "DeleteRegular",
                            tr(locale, "message-composer.clearDraft", "Limpar rascunho"),
                            composer_icon_tone,
                            format_button_pressed,
                            cx.listener(|this, _, _, cx| {
                                this.draft.clear();
                                this.composer_format_markdown = true;
                                this.composer_snippets.clear();
                                this.sync_composer_text_with_undo(cx);
                                this.attachments.clear();
                                this.important_draft = false;
                                this.outgoing_mentions.clear();
                                this.mention_query = None;
                                this.mention_candidates.clear();
                                this.active_mention_index = 0;
                                this.pending_composer_selection = Some(0..0);
                                this.composer_draft_revision =
                                    this.composer_draft_revision.wrapping_add(1);
                                this.schedule_composer_draft_save(cx);
                                cx.notify();
                            }),
                        )),
                )
            })
            .when_some(self.quoted_reply.as_ref(), |el, quote| {
                let preview = quote.preview.chars().take(140).collect::<String>();
                let preview = if quote.preview.chars().count() > 140 {
                    format!("{preview}…")
                } else {
                    preview
                };
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .mx(px(9.))
                        .mt(px(4.))
                        .mb(px(2.))
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(5.))
                        .bg(rgb(theme.surface2))
                        .border_l_2()
                        .border_color(rgb(theme.brand))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text))
                                        .child(format!(
                                            "{} · {}",
                                            tr(locale, "message-composer.quote", "Citação"),
                                            quote.sender_name
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.))
                                        .text_color(rgb(theme.muted))
                                        .child(preview),
                                ),
                        )
                        .child(
                            div()
                                .id("remove-quoted-message")
                                .size(px(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .cursor_pointer()
                                .text_color(rgb(theme.muted))
                                .hover(|button| button.bg(rgb(theme.color_rgb("surface3"))))
                                .child("×")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.quoted_reply = None;
                                    this.composer_draft_revision =
                                        this.composer_draft_revision.wrapping_add(1);
                                    this.schedule_composer_draft_save(cx);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(composer_input_and_actions)
            .when(composer_focused, |panel| {
                panel.child(message_composer::focus_indicator(theme))
            });
        let mention_rows = self
            .mention_candidates
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, candidate)| {
                let query = self.mention_query.clone();
                let input = composer_input.clone();
                div()
                    .id(SharedString::from(format!(
                        "composer-mention-candidate-{index}"
                    )))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(38.))
                    .px(px(9.))
                    .rounded(px(5.))
                    .bg(rgb(if index == self.active_mention_index {
                        theme.surface2
                    } else {
                        theme.surface
                    }))
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(26.))
                            .rounded_full()
                            .bg(rgb(theme.brand))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(9.))
                            .text_color(rgb(theme.text))
                            .child(candidate.initials.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(rgb(theme.text))
                            .child(candidate.display_name.clone()),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        this.active_mention_index = index;
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(query) = query.clone() {
                            this.pending_mention_choice = Some((query, candidate.clone()));
                            this.mention_query = None;
                            this.mention_candidates.clear();
                            this.active_mention_index = 0;
                            input.update(cx, |input, cx| input.focus(window, cx));
                            cx.notify();
                        }
                    }))
            })
            .collect::<Vec<_>>();
        let mention_popup_height = self.mention_candidates.len().min(8) as f32 * 38. + 8.;
        let composer_closing = self.calls_panel_closing;
        let composer_generation = self.calls_panel_generation;
        let composer = div()
            .relative()
            .flex_none()
            .ml(px(composer_outer_inset))
            .mr(px(composer_outer_inset))
            .mb(px(chat_layout::COMPOSER_BOTTOM_MARGIN))
            .child(composer_panel)
            .when(!mention_rows.is_empty(), |element| {
                element.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .top(px(-mention_popup_height - 7.))
                        .w(px((composer_width - 16.).clamp(190., 300.)))
                        .max_h(px(312.))
                        .p(px(4.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .bg(theme.color("surface1"))
                        .shadow(crate::ui::shared::floating_surface_shadow())
                        .children(mention_rows),
                )
            });
        let composer = if self.calls_panel_visible && calls_reservation > 0. {
            composer
                .with_animation(
                    ("calls-sidebar-composer", composer_generation),
                    Animation::new(CALLS_PANEL_TRANSITION_DURATION).with_easing(
                        if composer_closing {
                            cubic_bezier_easing(0.4, 0.0, 1.0, 1.0)
                        } else {
                            cubic_bezier_easing(0.16, 1.0, 0.3, 1.0)
                        },
                    ),
                    move |element, progress| {
                        let fraction = if composer_closing {
                            1. - progress
                        } else {
                            progress
                        };
                        element.mr(px(composer_outer_inset + calls_reservation * fraction))
                    },
                )
                .into_any_element()
        } else {
            composer.into_any_element()
        };
        let conversation_issue = self.conversation_issue.clone();
        let can_undo_hidden_chat = self.undo_hidden_chat_id.is_some();
        let can_drop_files = self
            .conversations
            .iter()
            .find(|chat| chat.chat_id == selected_chat_id)
            .is_none_or(|chat| !chat.is_team_channel);
        let drop_overlay =
            (self.file_drop_hovered && can_drop_files).then(|| self.render_file_drop_overlay());
        let mut conversation_body = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .child(list)
            .when(notice.is_some(), |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .mx(px(18.))
                        .mb(px(7.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(5.))
                        .bg(rgb(theme.surface2))
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(notice.clone().unwrap_or_default())
                        .when(can_undo_hidden_chat, |banner| {
                            banner.child(
                                div()
                                    .id("undo-hidden-chat")
                                    .px(px(6.))
                                    .py(px(3.))
                                    .rounded(px(4.))
                                    .text_color(rgb(theme.text))
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(theme.surface)))
                                    .child(tr(locale, "common.undo", "Desfazer"))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.undo_hide_chat(cx)),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("dismiss-chat-notice")
                                .text_size(px(14.))
                                .cursor_pointer()
                                .child("×")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.notice = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(!conversation_issue.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .mx(px(18.))
                        .mb(px(7.))
                        .h(px(29.))
                        .px(px(9.))
                        .rounded(px(4.))
                        .bg(rgb(theme.surface2))
                        .text_size(px(9.))
                        .text_color(rgb(theme.muted))
                        .child(div().flex_1().truncate().child(conversation_issue))
                        .child(
                            div()
                                .id("dismiss-conversation-issue")
                                .px(px(4.))
                                .text_size(px(14.))
                                .cursor_pointer()
                                .child("×")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.conversation_issue.clear();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(composer);
        if can_drop_files {
            conversation_body = conversation_body
                .can_drop(|dragged, _, _| dragged.is::<ExternalPaths>())
                .on_drag_move(
                    cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                        let in_bounds = event.bounds.contains(&event.event.position);
                        let count = event.drag(cx).paths().len();
                        this.set_file_drop_hovered(in_bounds, count, cx);
                    }),
                )
                .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                    this.accept_dropped_paths(dropped, cx);
                }))
                .on_mouse_exit(cx.listener(|this, _, _, cx| {
                    this.set_file_drop_hovered(false, 0, cx);
                }))
                .on_file_drop_exit(cx.listener(|this, _, _, cx| {
                    this.set_file_drop_hovered(false, 0, cx);
                }));
        }
        if let Some(drop_overlay) = drop_overlay {
            conversation_body = conversation_body.child(drop_overlay);
        }
        conversation_body
    }
    fn render_context_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let l = self.locale;
        let menu_border_color = t.color("chatMenuBorder");
        let target_id = self.context_menu_chat_id.clone().unwrap_or_default();
        let target = self
            .conversations
            .iter()
            .find(|chat| chat.chat_id == target_id);
        let unread = target.is_some_and(|chat| !chat.unread.is_empty());
        let muted = target.is_some_and(|chat| chat.muted);
        let target_is_channel = target.is_some_and(|chat| chat.is_team_channel);
        let target_is_group = target.is_some_and(|chat| chat.group && !chat.is_team_channel);
        let target_team_hidden =
            target.is_some_and(|chat| self.hidden_team_ids.contains(&chat.team_id));
        // Keep pointer positions in GPUI's window-coordinate space. The old
        // implementation mixed list-local bounds with scroll offsets, then
        // clamped a guessed menu size to the chat panel. `anchored` measures
        // the real menu and resolves collisions against the window viewport.
        let viewport = window.viewport_size();
        let client_inset = window.client_inset().unwrap_or(px(0.)) / px(1.);
        let available_width = (viewport.width / px(1.) - 16. - 2. * client_inset).max(1.);
        let max_menu_height = (viewport.height / px(1.) - 16. - 2. * client_inset).max(1.);
        let anchor = self.context_menu_anchor;
        let anchor_position = self.context_menu_position;
        let anchor_offset = if anchor == Anchor::TopRight {
            point(px(0.), px(4.))
        } else {
            point(px(0.), px(0.))
        };
        let rows = if self.context_menu_from_header {
            vec![
                (
                    "open-window",
                    "WindowNew20Regular",
                    tr(l, "chat-context.openWindow", "Abrir em uma nova janela"),
                    false,
                    false,
                ),
                (
                    "members",
                    "PeopleTeamRegular",
                    tr(l, "chat-list.participants", "Participantes"),
                    false,
                    false,
                ),
                (
                    "search",
                    "SearchRegular",
                    tr(l, "chat-list.searchConversation", "Buscar nesta conversa"),
                    false,
                    false,
                ),
                (
                    "calendar",
                    "CalendarMonthRegular",
                    tr(l, "meeting.openCalendar", "Abrir calendário"),
                    false,
                    false,
                ),
                (
                    "calls",
                    "CallRegular",
                    tr(
                        l,
                        if self.calls_open {
                            "chat-screen-labels.collapseCallPanel"
                        } else {
                            "chat-screen-labels.expandCallPanel"
                        },
                        if self.calls_open {
                            "Fechar painel de chamadas"
                        } else {
                            "Abrir painel de chamadas"
                        },
                    ),
                    false,
                    false,
                ),
                (
                    "pinned",
                    "PinRegular",
                    tr(l, "message-dialog.pinnedTitle", "Mensagens fixadas"),
                    false,
                    false,
                ),
            ]
        } else if target_is_channel {
            vec![
                (
                    "open-channel",
                    "OpenRegular",
                    tr(l, "chat-list.openChannel", "Abrir canal"),
                    false,
                    false,
                ),
                (
                    if target_team_hidden {
                        "show-team"
                    } else {
                        "hide-team"
                    },
                    if target_team_hidden {
                        "EyeRegular"
                    } else {
                        "EyeOff20Regular"
                    },
                    tr(
                        l,
                        if target_team_hidden {
                            "chat-list.showTeam"
                        } else {
                            "chat-list.hideTeam"
                        },
                        if target_team_hidden {
                            "Mostrar equipe"
                        } else {
                            "Ocultar equipe"
                        },
                    ),
                    false,
                    false,
                ),
            ]
        } else {
            let mut rows = vec![
                (
                    "open-window",
                    "WindowNew20Regular",
                    tr(l, "chat-context.openWindow", "Abrir em uma nova janela"),
                    false,
                    false,
                ),
                (
                    if unread { "read" } else { "unread" },
                    if unread {
                        "MailReadRegular"
                    } else {
                        "MailUnread20Regular"
                    },
                    tr(
                        l,
                        if unread {
                            "chat-context.markRead"
                        } else {
                            "chat-context.markUnread"
                        },
                        if unread {
                            "Marcar como lida"
                        } else {
                            "Marcar como não lida"
                        },
                    ),
                    false,
                    true,
                ),
                (
                    "move",
                    "Star20Regular",
                    tr(l, "chat-context.moveToSection", "Mover para a seção"),
                    false,
                    false,
                ),
                (
                    "mute",
                    if muted {
                        "AlertRegular"
                    } else {
                        "AlertOff20Regular"
                    },
                    tr(
                        l,
                        if muted {
                            "chat-context.unmute"
                        } else {
                            "chat-context.mute"
                        },
                        if muted {
                            "Desativar mudo"
                        } else {
                            "Ativar mudo"
                        },
                    ),
                    false,
                    false,
                ),
                (
                    "workflows",
                    "Flow20Regular",
                    tr(l, "chat-context.workflows", "Definir fluxos de trabalho"),
                    false,
                    false,
                ),
                (
                    "copy-link",
                    "Link20Regular",
                    tr(l, "chat-context.copyLink", "Copiar link"),
                    false,
                    false,
                ),
                (
                    "keep-offline",
                    "PinRegular",
                    tr(
                        l,
                        "chat-context.keepHistoryOffline",
                        "Manter histórico disponível offline",
                    ),
                    false,
                    true,
                ),
                (
                    "allow-eviction",
                    "PinRegular",
                    tr(
                        l,
                        "chat-context.allowHistoryEviction",
                        "Permitir remoção do histórico em cache",
                    ),
                    false,
                    false,
                ),
                (
                    "hide",
                    "EyeOff20Regular",
                    tr(l, "chat-context.hide", "Ocultar"),
                    false,
                    true,
                ),
                (
                    "report",
                    "FlagRegular",
                    tr(l, "chat-context.reportConcern", "Denunciar uma preocupação"),
                    false,
                    false,
                ),
            ];
            if target_is_group {
                rows.push((
                    "leave-group",
                    "PeopleProhibitedRegular",
                    tr(l, "chat-context.leaveGroup", "Sair do grupo"),
                    true,
                    false,
                ));
            }
            rows
        };
        // Use shaped text metrics from the same UI font and weight as the
        // rendered labels, then add the fixed icon, chevron and surface
        // gutters. This keeps long localized actions readable without a
        // hard-coded menu width; the anchored overlay still clamps to the
        // available window width.
        let mut menu_font = window.text_style().font();
        menu_font.weight = FontWeight::NORMAL;
        let measure_menu_label = |label: &SharedString, size: f32| {
            let text = label.clone();
            window
                .text_system()
                .shape_line(
                    text.clone(),
                    px(size),
                    &[TextRun {
                        len: text.len(),
                        font: menu_font.clone(),
                        ..Default::default()
                    }],
                    None,
                )
                .width()
                / px(1.)
        };
        let widest_row = rows
            .iter()
            .map(|(id, _, label, _, _)| {
                measure_menu_label(label, 14.)
                    + 16. // calibrated reserve for the rendered system-font advances
                    + 20. // icon column
                    + 8. // icon-to-label gap
                    + 8. // row horizontal padding
                    + 8. // surface padding and border
                    + if *id == "move" { 24. } else { 0. } // chevron plus gap
            })
            .fold(0_f32, f32::max);
        let title_width = if self.context_menu_from_header {
            let title = tr(
                l,
                "chat-screen-labels.conversationActions",
                "Ações da conversa",
            );
            measure_menu_label(&title, 14.) + 28. // title padding, surface padding and border
        } else {
            0.
        };
        let menu_width = widest_row.max(title_width).min(available_width);
        let move_submenu_width = 220_f32.min(available_width);
        let menu_item_ids = rows
            .iter()
            .map(|(id, _, _, _, _)| (*id).to_owned())
            .collect::<Vec<_>>();
        let move_child_index =
            rows.iter()
                .position(|(id, _, _, _, _)| *id == "move")
                .map(|move_index| {
                    rows[..move_index]
                        .iter()
                        .map(
                            |(_, _, _, _, divider_before)| {
                                if *divider_before { 2 } else { 1 }
                            },
                        )
                        .sum::<usize>()
                        + if self.context_menu_from_header { 2 } else { 0 }
                });
        self.context_menu_item_focus_handles
            .retain(|id, _| menu_item_ids.contains(id));
        let mut item_focus_handles = HashMap::with_capacity(menu_item_ids.len());
        for id in &menu_item_ids {
            let handle = self
                .context_menu_item_focus_handles
                .entry(id.clone())
                .or_insert_with(|| cx.focus_handle())
                .clone();
            item_focus_handles.insert(id.clone(), handle);
        }
        if self.context_menu_focus_pending {
            self.context_menu_focus_pending = false;
            if let Some(first_id) = menu_item_ids.first()
                && let Some(handle) = item_focus_handles.get(first_id)
            {
                window.focus(handle, cx);
            }
        }
        let item_ids_for_keyboard = menu_item_ids.clone();
        let focus_color = t.color_rgb("focusOutline");
        let icon_tone = if t.is_dark { "muted" } else { "light" };
        let items = rows
            .into_iter()
            .flat_map(|(id, icon, label, danger, divider_before)| {
                let separator = divider_before.then(|| {
                    div()
                        .mx(px(0.))
                        .my(px(2.))
                        .h(px(1.))
                        .bg(rgb(t.meeting_toolbar_divider()))
                        .into_any_element()
                });
                let item_id = id.to_owned();
                let item_focus = item_focus_handles[&item_id].clone();
                let keyboard_ids = item_ids_for_keyboard.clone();
                let focus_item_id = item_id.clone();
                let hover_item_id = item_id.clone();
                let tooltip_text = label.clone();
                let label_for_tooltip = tooltip_text.clone();
                let item = div()
                    .id(SharedString::from(format!("conversation-menu-{item_id}")))
                    .track_focus(&item_focus)
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(34.))
                    .gap(px(8.))
                    .px(px(4.))
                    .rounded(px(3.))
                    .border_2()
                    .border_color(t.color("transparent"))
                    .focus_visible(|style| style.border_2().border_color(rgb(focus_color)))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(t.meeting_control_hover())))
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(14.))
                    .line_height(px(18.))
                    .text_color(rgb(if danger { t.danger } else { t.color_rgb("chatPinnedText") }))
                    .child(
                        div()
                            .w(px(20.))
                            .h(px(20.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(crate::ui::assets::fluent_icon(icon, icon_tone, 18.)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "conversation-menu-label-{item_id}"
                            )))
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .truncate()
                            .child(label.clone())
                            .tooltip(move |_, cx| {
                                cx.new(|_| StyledToolTip::new(t, label_for_tooltip.clone()))
                                    .into()
                            }),
                    )
                    .when(id == "move", |row| {
                        row.child(
                            div()
                                .w(px(16.))
                                .h(px(20.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(crate::ui::assets::fluent_icon(
                                    "ChevronRight20Regular",
                                    icon_tone,
                                    16.,
                                )),
                        )
                    })
                    .when(id == "move" && self.context_menu_move_submenu_open, |row| {
                        row.bg(rgb(t.meeting_control_hover()))
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if !*hovered {
                            return;
                        }
                        this.set_context_move_submenu_open(hover_item_id == "move", cx);
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if key == "arrowright" && focus_item_id == "move" {
                            this.set_context_move_submenu_open(true, cx);
                            this.context_menu_move_focus_pending = true;
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        if !matches!(key, "arrowdown" | "arrowup") {
                            return;
                        }
                        let Some(index) = keyboard_ids
                            .iter()
                            .position(|candidate| candidate == &focus_item_id)
                        else {
                            return;
                        };
                        let next = if key == "arrowdown" {
                            (index + 1) % keyboard_ids.len()
                        } else {
                            (index + keyboard_ids.len() - 1) % keyboard_ids.len()
                        };
                        if let Some(handle) = this
                            .context_menu_item_focus_handles
                            .get(&keyboard_ids[next])
                        {
                            window.focus(handle, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        match id {
                        "open-window" => {
                            if let Some(chat_id) = this.context_menu_chat_id.clone() {
                                let title = this
                                    .conversations
                                    .iter()
                                    .find(|chat| chat.chat_id == chat_id)
                                    .map(|chat| chat.title.clone())
                                    .unwrap_or_default();
                                this.emit(ChatAction::OpenDetachedChat { chat_id, title });
                            }
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "search" => {
                            if let Some(chat_id) = this.context_menu_chat_id.clone() {
                                if let Some(index) = this
                                    .conversations
                                    .iter()
                                    .position(|chat| chat.chat_id == chat_id)
                                {
                                    if this.selected_chat_id.as_deref() != Some(chat_id.as_str()) {
                                        this.choose_chat(index, cx);
                                    }
                                }
                            }
                            this.open_conversation_search(window, cx);
                            this.context_menu_open = false;
                        }
                        "members" => {
                            this.members_open = true;
                            if let Some(chat_id) = this.context_menu_chat_id.clone() {
                                this.emit(ChatAction::OpenMembers { chat_id });
                            }
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "calendar" => {
                            this.emit(ChatAction::OpenCalendar);
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "calls" => {
                            this.toggle_calls(cx);
                            this.context_menu_open = false;
                        }
                        "pinned" => {
                            this.pinned_messages_open = true;
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "read" => this.update_context_unread(false, cx),
                        "unread" => this.update_context_unread(true, cx),
                        "mute" => this.toggle_context_mute(cx),
                        "open-channel" => {
                            if let Some(chat) = this
                                .context_menu_chat_id
                                .as_deref()
                                .and_then(|id| this.conversations.iter().find(|chat| chat.chat_id == id))
                            {
                                this.emit(ChatAction::OpenTeamChannel {
                                    team_id: chat.team_id.clone(),
                                    channel_id: chat.channel_id.clone(),
                                });
                            }
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "hide-team" | "show-team" => {
                            if let Some(team_id) = this
                                .context_menu_chat_id
                                .as_deref()
                                .and_then(|id| this.conversations.iter().find(|chat| chat.chat_id == id))
                                .map(|chat| chat.team_id.clone())
                            {
                                this.toggle_team_visibility(team_id, cx);
                            }
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "leave-group" => {
                            this.leave_chat_confirm_id = this.context_menu_chat_id.clone();
                            this.leave_chat_confirm_open = true;
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "keep-offline" | "allow-eviction" => {
                            if let Some(chat_id) = this.context_menu_chat_id.clone() {
                                let keep_offline = id == "keep-offline";
                                this.emit(ChatAction::SetChatHistoryOffline {
                                    chat_id,
                                    keep_offline,
                                });
                                this.notice = Some(
                                    tr(
                                        this.locale,
                                        if keep_offline {
                                            "chat-context.keepHistoryOffline"
                                        } else {
                                            "chat-context.allowHistoryEviction"
                                        },
                                        if keep_offline {
                                            "Manter histórico disponível offline"
                                        } else {
                                            "Permitir remoção do histórico em cache"
                                        },
                                    )
                                    .to_string(),
                                );
                            }
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "move" => {
                            this.set_context_move_submenu_open(true, cx);
                            this.context_menu_move_focus_pending = true;
                            cx.notify();
                        }
                        "workflows" => {
                            if let Some(chat_id) = this.context_menu_chat_id.clone() {
                                this.emit(ChatAction::OpenWorkflows { chat_id });
                            }
                            this.notice = Some(
                                tr(
                                    this.locale,
                                    "chat-context.workflows",
                                    "Definir fluxos de trabalho",
                                )
                                .to_string(),
                            );
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "copy-link" => {
                            if let Some(chat_id) = this.context_menu_chat_id.clone() {
                                this.emit(ChatAction::CopyChatLink { chat_id });
                            }
                            this.notice = Some(
                                tr(this.locale, "chat-context.copyLink", "Copiar link").to_string(),
                            );
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        "report" => {
                            this.notice = Some(
                                tr(
                                    this.locale,
                                    "chat-context.reportUnavailable",
                                    "Reporting this conversation is not available in Superior Teams yet.",
                                )
                                .to_string(),
                            );
                            this.context_menu_open = false;
                            cx.notify();
                        }
                        _ => this.hide_context_chat(cx),
                        }
                    }));
                separator
                    .into_iter()
                    .chain(std::iter::once(item.into_any_element()))
            })
            .collect::<Vec<_>>();
        let move_sections = self.sections.clone();
        let move_submenu_ids = move_sections
            .iter()
            .map(|section| section.section_id.clone())
            .chain(std::iter::once("new-section".to_owned()))
            .collect::<Vec<_>>();
        let render_move_submenu_items = self.context_menu_move_submenu_open
            || self
                .context_menu_move_submenu_transition
                .is_some_and(|(target_open, _)| !target_open);
        let move_submenu_open = self.context_menu_move_submenu_open;
        self.context_menu_move_focus_handles
            .retain(|id, _| move_submenu_ids.contains(id));
        let mut move_focus_handles = HashMap::with_capacity(move_submenu_ids.len());
        for id in &move_submenu_ids {
            let handle = self
                .context_menu_move_focus_handles
                .entry(id.clone())
                .or_insert_with(|| cx.focus_handle())
                .clone();
            move_focus_handles.insert(id.clone(), handle);
        }
        if self.context_menu_move_focus_pending && self.context_menu_move_submenu_open {
            self.context_menu_move_focus_pending = false;
            if let Some(first_id) = move_submenu_ids.first()
                && let Some(handle) = move_focus_handles.get(first_id)
            {
                window.focus(handle, cx);
            }
        }
        let move_ids_for_keyboard = move_submenu_ids.clone();
        let selected_chat_id = self.context_menu_chat_id.clone().unwrap_or_default();
        let selected_section_id = move_sections
            .iter()
            .find(|section| section.chat_ids.contains(&selected_chat_id))
            .map(|section| section.section_id.clone());
        let move_items = move_sections
            .into_iter()
            .map(|section| {
                let section_id = section.section_id.clone();
                let selected = selected_section_id.as_deref() == Some(section_id.as_str());
                let label = match section.kind.as_str() {
                    "favorites" => tr(l, "chat-sections.favorites", "Favoritos"),
                    "conversations" => tr(l, "chat-sections.conversations", "Conversas"),
                    _ => section.title.clone().into(),
                };
                let focus_id = section_id.clone();
                let focus_order = move_ids_for_keyboard.clone();
                let focus_handle = move_focus_handles[&section_id].clone();
                div()
                    .id(SharedString::from(format!(
                        "chat-move-section-{section_id}"
                    )))
                    .track_focus(&focus_handle)
                    .tab_index(if move_submenu_open { 0 } else { -1 })
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(32.))
                    .gap(px(8.))
                    .px(px(4.))
                    .rounded(px(3.))
                    .border_2()
                    .border_color(t.color("transparent"))
                    .focus_visible(|style| style.border_2().border_color(rgb(focus_color)))
                    .cursor_pointer()
                    .when(selected, |row| row.bg(rgb(t.meeting_control_hover())))
                    .hover(|row| row.bg(rgb(t.meeting_control_hover())))
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(14.))
                    .line_height(px(18.))
                    .text_color(rgb(t.color_rgb("chatPinnedText")))
                    .child(
                        div()
                            .w(px(20.))
                            .flex_none()
                            .text_color(rgb(t.muted))
                            .child(if selected { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "chat-move-section-label-{section_id}"
                            )))
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .truncate()
                            .child(label.clone())
                            .tooltip(move |_, cx| {
                                cx.new(|_| StyledToolTip::new(t, label.clone())).into()
                            }),
                    )
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if key == "arrowleft" {
                            this.set_context_move_submenu_open(false, cx);
                            if let Some(parent) = this.context_menu_item_focus_handles.get("move") {
                                window.focus(parent, cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        if !matches!(key, "arrowdown" | "arrowup") {
                            return;
                        }
                        let Some(index) = focus_order
                            .iter()
                            .position(|candidate| candidate == &focus_id)
                        else {
                            return;
                        };
                        let next = if key == "arrowdown" {
                            (index + 1) % focus_order.len()
                        } else {
                            (index + focus_order.len() - 1) % focus_order.len()
                        };
                        if let Some(handle) =
                            this.context_menu_move_focus_handles.get(&focus_order[next])
                        {
                            window.focus(handle, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.move_context_chat_to_section(section_id.clone(), cx);
                    }))
                    .into_any_element()
            })
            .chain(std::iter::once_with(|| {
                let focus_handle = move_focus_handles["new-section"].clone();
                let focus_id = "new-section".to_owned();
                let focus_order = move_ids_for_keyboard.clone();
                div()
                    .id("chat-move-new-section")
                    .track_focus(&focus_handle)
                    .tab_index(if move_submenu_open { 0 } else { -1 })
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(32.))
                    .gap(px(8.))
                    .px(px(4.))
                    .rounded(px(3.))
                    .border_2()
                    .border_color(t.color("transparent"))
                    .focus_visible(|style| style.border_2().border_color(rgb(focus_color)))
                    .cursor_pointer()
                    .hover(|row| row.bg(rgb(t.meeting_control_hover())))
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(14.))
                    .line_height(px(18.))
                    .text_color(rgb(t.color_rgb("chatPinnedText")))
                    .child(div().w(px(20.)).flex_none())
                    .child(div().id("chat-move-new-section-label").child(tr(
                        l,
                        "chat-context.newSection",
                        "Nova seção",
                    )))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if key == "arrowleft" {
                            this.set_context_move_submenu_open(false, cx);
                            if let Some(parent) = this.context_menu_item_focus_handles.get("move") {
                                window.focus(parent, cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        if !matches!(key, "arrowdown" | "arrowup") {
                            return;
                        }
                        let Some(index) = focus_order
                            .iter()
                            .position(|candidate| candidate == &focus_id)
                        else {
                            return;
                        };
                        let next = if key == "arrowdown" {
                            (index + 1) % focus_order.len()
                        } else {
                            (index + focus_order.len() - 1) % focus_order.len()
                        };
                        if let Some(handle) =
                            this.context_menu_move_focus_handles.get(&focus_order[next])
                        {
                            window.focus(handle, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.move_section_open = true;
                        this.move_section_target_id = this
                            .sections
                            .first()
                            .map(|section| section.section_id.clone());
                        this.move_section_new_section_open = false;
                        this.context_menu_open = false;
                        this.context_menu_move_submenu_open = false;
                        cx.notify();
                    }))
                    .into_any_element()
            }))
            .collect::<Vec<_>>();
        let natural_submenu_height =
            (move_submenu_ids.len() as f32 * 32. + 8.).min(max_menu_height);
        let target_submenu_height = if self.context_menu_move_submenu_open {
            natural_submenu_height
        } else {
            0.
        };
        let submenu_items = if render_move_submenu_items {
            move_items
        } else {
            Vec::new()
        };
        let submenu = div()
            .id("chat-context-move-submenu")
            .flex()
            .flex_col()
            .w(px(move_submenu_width))
            .h(px(target_submenu_height))
            .max_h(px(max_menu_height))
            .p(px(3.))
            .rounded(px(6.))
            .border_1()
            .border_color(menu_border_color)
            .bg(rgb(t.color_rgb("chatMenuBackground")))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .id("chat-context-move-submenu-scroll-content")
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_h(px((max_menu_height - 8.).max(1.)))
                    .overflow_y_scroll()
                    .children(submenu_items),
            )
            .with_spring(
                "chat-context-move-submenu-height",
                SpringAnimation::new(SpringConfig::new(560., 48., 1.))
                    .to(target_submenu_height)
                    .with_epsilon(0.5),
                move |submenu, height| {
                    let visible_height = height.clamp(0., natural_submenu_height);
                    let opacity = if natural_submenu_height > 0. {
                        visible_height / natural_submenu_height
                    } else {
                        0.
                    };
                    submenu.h(px(visible_height)).opacity(opacity)
                },
            );
        let move_submenu = self.context_menu_move_anchor.map(|anchor| {
            deferred(
                anchored()
                    .attach(anchor, Anchor::TopRight)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(2.), px(0.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(submenu),
            )
            .priority(201)
        });
        let title = div()
            .px(px(10.))
            .py(px(8.))
            .font_weight(FontWeight::NORMAL)
            .text_size(px(14.))
            .text_color(rgb(t.color_rgb("chatPinnedText")))
            .child(tr(
                l,
                "chat-screen-labels.conversationActions",
                "Ações da conversa",
            ));
        let move_anchor_view = cx.entity().downgrade();
        let move_anchor_child_index = move_child_index;
        let menu_content = div()
            .on_children_prepainted(move |children, _, app| {
                if let Some(index) = move_anchor_child_index
                    && let Some(bounds) = children.get(index).copied()
                    && let Some(view) = move_anchor_view.upgrade()
                {
                    view.update(app, |this, cx| {
                        if this.context_menu_move_anchor != Some(bounds) {
                            this.context_menu_move_anchor = Some(bounds);
                            cx.notify();
                        }
                    });
                }
            })
            .id("chat-context-menu-scroll-content")
            .flex()
            .flex_col()
            .w_full()
            .max_h(px((max_menu_height - 8.).max(1.)))
            .overflow_y_scroll()
            .when(self.context_menu_from_header, |content| {
                content.child(title).child(
                    div()
                        .mx(px(0.))
                        .mb(px(3.))
                        .h(px(1.))
                        .bg(rgb(t.meeting_toolbar_divider())),
                )
            })
            .children(items);
        let menu = div()
            .id("chat-context-menu")
            .flex()
            .flex_col()
            .w(px(menu_width))
            .max_h(px(max_menu_height))
            .p(px(3.))
            .rounded(px(6.))
            .border_1()
            .border_color(menu_border_color)
            .bg(rgb(t.color_rgb("chatMenuBackground")))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(menu_content);
        let anchored_menu = deferred(
            anchored()
                .position(anchor_position)
                .anchor(anchor)
                .offset(anchor_offset)
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
        .priority(200);
        let overlay = div()
            .id("chat-context-menu-overlay")
            .absolute()
            .inset_0()
            .child(anchored_menu);
        let overlay = overlay.when_some(move_submenu, |overlay, submenu| overlay.child(submenu));
        overlay.on_click(cx.listener(|this, _, window, cx| {
            if let Some((_, focus)) = &this.context_menu_trigger_focus {
                window.focus(focus, cx);
            }
            this.context_menu_open = false;
            this.context_menu_move_submenu_open = false;
            this.context_menu_move_anchor = None;
            this.context_menu_item_focus_handles.clear();
            this.context_menu_move_focus_handles.clear();
            cx.notify();
        }))
    }

    fn render_remove_history_confirmation(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        let chat_title = self
            .remove_history_chat_id
            .as_deref()
            .and_then(|id| self.conversations.iter().find(|chat| chat.chat_id == id))
            .map(|chat| chat.title.as_str())
            .unwrap_or_default()
            .to_owned();
        let question = format!(
            "{}",
            tr(
                locale,
                "chat-context.removeHistoryConfirm",
                "Remover o histórico de “{name}” deste chat?"
            )
            .to_string()
            .replace("{name}", &chat_title)
        );
        div()
            .id("remove-chat-history-confirmation")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(390.))
                    .gap(px(14.))
                    .p(px(20.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tr(
                                locale,
                                "chat-context.removeHistory",
                                "Remover histórico de chats",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(question),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("cancel-remove-chat-history")
                                    .px(px(12.))
                                    .py(px(7.))
                                    .rounded(px(5.))
                                    .text_size(px(10.))
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(theme.surface2)))
                                    .child(tr(locale, "common.cancel", "Cancelar"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.remove_history_confirm_open = false;
                                        this.remove_history_chat_id = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("confirm-remove-chat-history")
                                    .px(px(12.))
                                    .py(px(7.))
                                    .rounded(px(5.))
                                    .bg(rgb(theme.danger))
                                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                                    .text_size(px(10.))
                                    .cursor_pointer()
                                    .child(tr(locale, "common.yes", "Sim"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_remove_history(cx)
                                    })),
                            ),
                    ),
            )
    }

    fn render_leave_group_confirmation(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        let chat_title = self
            .leave_chat_confirm_id
            .as_deref()
            .and_then(|id| {
                self.conversation_catalog
                    .iter()
                    .find(|chat| chat.chat_id == id)
            })
            .map(|chat| chat.title.clone())
            .unwrap_or_default();
        let prompt = tr(
            locale,
            "chat-context.leaveGroupConfirm",
            "Você sairá do grupo “{name}” e deixará de receber mensagens.",
        )
        .to_string()
        .replace("{name}", &chat_title);
        div()
            .id("leave-group-confirmation-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(
                div()
                    .id("leave-group-confirmation")
                    .flex()
                    .flex_col()
                    .w(px(390.))
                    .gap(px(14.))
                    .p(px(20.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .shadow(crate::ui::shared::floating_surface_shadow())
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tr(locale, "chat-context.leaveGroup", "Sair do grupo")),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(prompt),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("cancel-leave-group")
                                    .px(px(12.))
                                    .py(px(7.))
                                    .rounded(px(5.))
                                    .text_size(px(10.))
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(theme.surface2)))
                                    .child(tr(locale, "common.cancel", "Cancelar"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.leave_chat_confirm_open = false;
                                        this.leave_chat_confirm_id = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("confirm-leave-group")
                                    .px(px(12.))
                                    .py(px(7.))
                                    .rounded(px(5.))
                                    .bg(rgb(theme.danger))
                                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                                    .text_size(px(10.))
                                    .cursor_pointer()
                                    .child(tr(locale, "chat-context.leaveGroup", "Sair do grupo"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_leave_group_chat(cx)
                                    })),
                            ),
                    ),
            )
    }

    fn render_move_section_dialog(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        if self.move_section_new_section_open {
            let input = div()
                .id("move-chat-new-section-input")
                .h(px(36.))
                .px(px(10.))
                .rounded(px(5.))
                .bg(rgb(theme.background))
                .text_size(px(12.))
                .text_color(rgb(if self.move_section_new_name.is_empty() {
                    theme.muted
                } else {
                    theme.text
                }))
                .flex()
                .items_center()
                .child(if self.move_section_new_name.is_empty() {
                    tr(locale, "chat-context.newSection", "Nova seção")
                } else {
                    self.move_section_new_name.clone().into()
                })
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "backspace" {
                        this.move_section_new_name.pop();
                    } else if event.keystroke.key == "escape" {
                        this.move_section_new_section_open = false;
                        this.move_section_new_name.clear();
                        cx.stop_propagation();
                    } else if let Some(ch) = &event.keystroke.key_char {
                        if this.move_section_new_name.chars().count() < 50 {
                            this.move_section_new_name.push_str(ch);
                        }
                    }
                    cx.notify();
                }));
            let panel = div()
                .flex()
                .flex_col()
                .w(px(340.))
                .gap(px(10.))
                .p(px(18.))
                .rounded(px(crate::ui::shared::MODAL_RADIUS))
                .border_1()
                .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                .bg(crate::ui::shared::modal_surface_color(theme))
                .shadow(crate::ui::shared::modal_shadow(theme))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(tr(locale, "chat-context.newSection", "Nova seção")),
                )
                .child(input)
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("cancel-move-new-chat-section")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(5.))
                                .text_size(px(10.))
                                .hover(|style| style.bg(rgb(theme.surface2)))
                                .cursor_pointer()
                                .child(tr(locale, "common.cancel", "Cancelar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.move_section_new_section_open = false;
                                    this.move_section_new_name.clear();
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("save-move-chat-new-section")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(5.))
                                .text_size(px(10.))
                                .text_color(rgb(theme.color_rgb("textOnAccent")))
                                .bg(rgb(theme.brand))
                                .cursor_pointer()
                                .child(tr(locale, "common.save", "Salvar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let name = this.move_section_new_name.trim().to_owned();
                                    if name.is_empty() {
                                        return;
                                    }
                                    this.emit(ChatAction::CreateSection { title: name });
                                    this.move_section_new_name.clear();
                                    this.move_section_new_section_open = false;
                                    cx.notify();
                                })),
                        ),
                );
            return section_manager_overlay(theme, panel.into_any_element());
        }
        let mut panel = div()
            .id("move-chat-section-dialog")
            .flex()
            .flex_col()
            .w(px(360.))
            .gap(px(8.))
            .p(px(18.))
            .rounded(px(crate::ui::shared::MODAL_RADIUS))
            .border_1()
            .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
            .bg(crate::ui::shared::modal_surface_color(theme))
            .shadow(crate::ui::shared::modal_shadow(theme))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(tr(
                        locale,
                        "chat-context.moveToSection",
                        "Mover para a seção",
                    )),
            );
        for section in self.sections.clone() {
            let section_id = section.section_id.clone();
            let selected = self.move_section_target_id.as_deref() == Some(&section.section_id);
            let title = match section.kind.as_str() {
                "favorites" => tr(locale, "chat-sections.favorites", "Favoritos"),
                "conversations" => tr(locale, "chat-sections.conversations", "Conversas"),
                _ => section.title.clone().into(),
            };
            panel = panel.child(
                div()
                    .id(SharedString::from(format!(
                        "move-chat-to-{}",
                        section.section_id
                    )))
                    .w_full()
                    .px(px(9.))
                    .py(px(7.))
                    .rounded(px(5.))
                    .text_size(px(11.))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme.surface2)))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(if selected { "◉" } else { "○" })
                    .child(title)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.move_section_target_id = Some(section_id.clone());
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id("new-chat-section-from-move-dialog")
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(5.))
                        .text_size(px(10.))
                        .hover(|style| style.bg(rgb(theme.surface2)))
                        .cursor_pointer()
                        .child(tr(locale, "chat-context.newSection", "Nova seção"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.move_section_new_section_open = true;
                            this.move_section_new_name.clear();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("cancel-move-chat-section")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(5.))
                                .text_size(px(10.))
                                .cursor_pointer()
                                .child(tr(locale, "common.cancel", "Cancelar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.move_section_open = false;
                                    this.move_section_target_id = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("confirm-move-chat-section")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(5.))
                                .text_size(px(10.))
                                .text_color(rgb(theme.color_rgb("textOnAccent")))
                                .bg(rgb(theme.brand))
                                .when(self.move_section_target_id.is_none(), |el| el.opacity(0.55))
                                .when(self.move_section_target_id.is_some(), |el| {
                                    el.cursor_pointer()
                                })
                                .child(tr(locale, "common.save", "Salvar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let Some(selected_id) = this.move_section_target_id.clone()
                                    else {
                                        return;
                                    };
                                    let Some(section_kind) = this
                                        .sections
                                        .iter()
                                        .find(|section| section.section_id == selected_id)
                                        .map(|section| section.kind.clone())
                                    else {
                                        return;
                                    };
                                    let backend_section_id = (section_kind != "conversations")
                                        .then(|| selected_id.clone());
                                    if let Some(chat_id) = this.context_menu_chat_id.clone() {
                                        if chat_id == "48:notes" && section_kind != "favorites" {
                                            this.move_section_open = false;
                                            this.move_section_target_id = None;
                                            cx.notify();
                                            return;
                                        }
                                        for section in &mut this.sections {
                                            if section.kind == "conversations" {
                                                continue;
                                            }
                                            if section.section_id == selected_id {
                                                if !section.chat_ids.contains(&chat_id) {
                                                    section.chat_ids.push(chat_id.clone());
                                                }
                                            } else {
                                                section.chat_ids.retain(|id| id != &chat_id);
                                            }
                                        }
                                        this.reproject_conversations();
                                        this.emit(ChatAction::MoveToSection {
                                            chat_id,
                                            section_id: backend_section_id,
                                        });
                                    }
                                    this.move_section_open = false;
                                    this.move_section_target_id = None;
                                    cx.notify();
                                })),
                        ),
                ),
        );
        section_manager_overlay(theme, panel.into_any_element())
    }

    fn ensure_chat_site_name_input(&mut self, cx: &mut Context<Self>) -> Entity<TeamTextField> {
        if self.site_name_input.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let initial_text = self.site_name.clone();
            let change_weak = cx.entity().downgrade();
            self.site_name_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "chat-tabs.tabName",
                    "Nome da guia",
                    initial_text,
                    None,
                    32.,
                    rgb(theme.surface2),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.site_name = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("chat-website-name")
            }));
        }
        let input = self
            .site_name_input
            .clone()
            .expect("chat site name input initialized");
        let text = self.site_name.clone();
        let theme = self.theme;
        let locale = self.locale;
        input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.surface2), theme.line, field_cx);
            field.configure(
                true,
                None,
                Some(tr(locale, "chat-tabs.tabName", "Nome da guia").to_string()),
                field_cx,
            );
            if field.text != text {
                field.set_text(text, field_cx);
            }
        });
        input
    }

    fn ensure_chat_site_url_input(&mut self, cx: &mut Context<Self>) -> Entity<TeamTextField> {
        if self.site_url_input.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let initial_text = self.site_url.clone();
            let change_weak = cx.entity().downgrade();
            self.site_url_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "chat-tabs.url",
                    "https://example.com",
                    initial_text,
                    None,
                    32.,
                    rgb(theme.surface2),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.site_url = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("chat-website-url")
            }));
        }
        let input = self
            .site_url_input
            .clone()
            .expect("chat site URL input initialized");
        let text = self.site_url.clone();
        let theme = self.theme;
        let locale = self.locale;
        input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.surface2), theme.line, field_cx);
            field.configure(
                true,
                None,
                Some("https://example.com".to_string()),
                field_cx,
            );
            if field.text != text {
                field.set_text(text, field_cx);
            }
        });
        input
    }

    fn ensure_new_chat_input(&mut self, cx: &mut Context<Self>) -> Entity<TeamTextField> {
        if self.new_chat_input.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let initial_text = self.new_chat_name.clone();
            let change_weak = cx.entity().downgrade();
            let submit_weak = change_weak.clone();
            let cancel_weak = change_weak.clone();
            self.new_chat_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "chat-list.groupName",
                    "Nome do grupo",
                    initial_text,
                    None,
                    34.,
                    rgb(theme.background),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.new_chat_name = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("new-chat-name")
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_weak.upgrade() {
                        view.update(app, |this, cx| this.submit_new_chat(cx));
                    }
                })
                .with_cancel_handler(move |app| {
                    if let Some(view) = cancel_weak.upgrade() {
                        view.update(app, |this, cx| {
                            this.new_chat_open = false;
                            cx.notify();
                        });
                    }
                })
            }));
        }
        let input = self
            .new_chat_input
            .clone()
            .expect("new-chat input initialized");
        let text = self.new_chat_name.clone();
        let theme = self.theme;
        let locale = self.locale;
        input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.background), theme.line, field_cx);
            field.configure(true, None, None, field_cx);
            if field.text != text {
                field.set_text(text, field_cx);
            }
        });
        input
    }

    fn ensure_new_chat_search_input(&mut self, cx: &mut Context<Self>) -> Entity<TeamTextField> {
        if self.new_chat_search_input.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let initial_text = self.new_chat_query.clone();
            let change_weak = cx.entity().downgrade();
            let cancel_weak = change_weak.clone();
            self.new_chat_search_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "chat-list.searchPeople",
                    "Buscar por nome ou e-mail",
                    initial_text,
                    None,
                    36.,
                    rgb(theme.surface2),
                    theme.line,
                    true,
                    move |query, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| this.update_new_chat_query(query, cx));
                        }
                    },
                )
                .with_id("new-chat-search-people")
                .with_cancel_handler(move |app| {
                    if let Some(view) = cancel_weak.upgrade() {
                        view.update(app, |this, cx| {
                            this.new_chat_open = false;
                            cx.notify();
                        });
                    }
                })
            }));
        }
        let input = self
            .new_chat_search_input
            .clone()
            .expect("new-chat search input initialized");
        let text = self.new_chat_query.clone();
        let theme = self.theme;
        let locale = self.locale;
        input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.surface2), theme.line, field_cx);
            field.configure(true, None, None, field_cx);
            if field.text != text {
                field.set_text(text, field_cx);
            }
        });
        input
    }

    fn ensure_rename_chat_input(&mut self, cx: &mut Context<Self>) -> Entity<TeamTextField> {
        if self.rename_chat_input.is_none() {
            let theme = self.theme;
            let locale = self.locale;
            let initial_text = self.rename_chat_name.clone();
            let change_weak = cx.entity().downgrade();
            let submit_weak = change_weak.clone();
            let cancel_weak = change_weak.clone();
            self.rename_chat_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "chat-list.groupName",
                    "Nome do grupo",
                    initial_text,
                    None,
                    34.,
                    rgb(theme.background),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.rename_chat_name = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("rename-chat-name")
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_weak.upgrade() {
                        view.update(app, |this, cx| this.apply_local_chat_rename(cx));
                    }
                })
                .with_cancel_handler(move |app| {
                    if let Some(view) = cancel_weak.upgrade() {
                        view.update(app, |this, cx| {
                            this.rename_chat_open = false;
                            cx.notify();
                        });
                    }
                })
            }));
        }
        let input = self
            .rename_chat_input
            .clone()
            .expect("rename-chat input initialized");
        let text = self.rename_chat_name.clone();
        let theme = self.theme;
        let locale = self.locale;
        input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.background), theme.line, field_cx);
            field.configure(true, None, None, field_cx);
            if field.text != text {
                field.set_text(text, field_cx);
            }
        });
        input
    }

    fn render_new_chat_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if !self.new_chat_open {
            return div().into_any_element();
        }
        let theme = self.theme;
        let locale = self.locale;
        let search_input = self.ensure_new_chat_search_input(cx);
        if self.new_chat_focus_pending {
            search_input.update(cx, |field, cx| window.focus(&field.focus_handle(), cx));
            self.new_chat_focus_pending = false;
        }
        let selected_count = self.new_chat_selected_people.len();
        let show_group_name = selected_count > 1;
        let group_input = show_group_name.then(|| self.ensure_new_chat_input(cx));
        let create_enabled = selected_count > 0
            && (!self.new_chat_open_in_window || selected_count == 1)
            && (!show_group_name || !self.new_chat_name.trim().is_empty())
            && !self.new_chat_busy;
        let selected_people = self
            .new_chat_selected_people
            .iter()
            .cloned()
            .map(|person| {
                let person_id = person.id.clone();
                let display_name = person
                    .display_name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| person.mail.clone())
                    .or_else(|| person.user_principal_name.clone())
                    .unwrap_or_else(|| person.id.clone());
                div()
                    .id(SharedString::from(format!("new-chat-selected-{person_id}")))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(9.))
                    .py(px(5.))
                    .rounded(px(14.))
                    .bg(theme.color("surface2"))
                    .text_size(px(10.))
                    .child(display_name)
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "remove-new-chat-person-{person_id}"
                            )))
                            .px(px(2.))
                            .text_color(rgb(theme.muted))
                            .cursor_pointer()
                            .child("×")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.new_chat_selected_people.retain(|selected| {
                                    !selected.id.eq_ignore_ascii_case(&person_id)
                                });
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let search_results = self
            .new_chat_search_results
            .iter()
            .cloned()
            .map(|person| {
                let person_id = person.id.clone();
                let display_name = person
                    .display_name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| person.mail.clone())
                    .or_else(|| person.user_principal_name.clone())
                    .unwrap_or_else(|| person.id.clone());
                let address = person
                    .mail
                    .clone()
                    .or(person.user_principal_name.clone())
                    .unwrap_or_default();
                div()
                    .id(SharedString::from(format!("new-chat-person-{person_id}")))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(9.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.color("surface2")))
                    .child(
                        div()
                            .size(px(30.))
                            .rounded_full()
                            .bg(theme.color("surface3"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .text_color(rgb(theme.text))
                            .child(section_projection_initials(&display_name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().truncate().text_size(px(11.)).child(display_name))
                            .when(!address.is_empty(), |row| {
                                row.child(
                                    div()
                                        .truncate()
                                        .text_size(px(9.))
                                        .text_color(rgb(theme.muted))
                                        .child(address),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(person) = this
                            .new_chat_search_results
                            .iter()
                            .find(|candidate| candidate.id.eq_ignore_ascii_case(&person_id))
                            .cloned()
                        {
                            this.toggle_new_chat_person(person, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let query_has_minimum = self.new_chat_query.chars().count() >= 2;
        let search_busy = self.new_chat_search_busy;
        let search_issue = self.new_chat_issue.clone();
        let panel = div()
            .flex()
            .flex_col()
            .w(px(440.))
            .max_h(px(620.))
            .p(px(18.))
            .gap(px(11.))
            .rounded(px(crate::ui::shared::MODAL_RADIUS))
            .border_1()
            .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
            .bg(crate::ui::shared::modal_surface_color(theme))
            .shadow(crate::ui::shared::modal_shadow(theme))
            .child(overlay_title(
                "close-new-chat",
                tr(locale, "chat-list.newMessage", "Nova mensagem"),
                theme,
                cx.listener(|this, _, _, cx| {
                    this.new_chat_open = false;
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child(tr(locale, "chat-list.participants", "Participantes")),
            )
            .when(!selected_people.is_empty(), |panel| {
                panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(selected_people),
                )
            })
            .child(search_input.into_any_element())
            .when(search_busy, |panel| {
                panel.child(
                    div()
                        .px(px(4.))
                        .py(px(7.))
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, "chat-list.searchingPeople", "Buscando pessoas…")),
                )
            })
            .when(!search_busy && !search_results.is_empty(), |panel| {
                panel.child(
                    div()
                        .id("new-chat-people-results")
                        .flex()
                        .flex_col()
                        .max_h(px(200.))
                        .overflow_y_scroll()
                        .children(search_results),
                )
            })
            .when(
                !search_busy
                    && query_has_minimum
                    && self.new_chat_search_results.is_empty()
                    && search_issue.is_none(),
                |panel| {
                    panel.child(
                        div()
                            .px(px(4.))
                            .py(px(7.))
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                locale,
                                "chat-list.noPeopleFound",
                                "Nenhuma pessoa encontrada.",
                            )),
                    )
                },
            )
            .when(!query_has_minimum && selected_count == 0, |panel| {
                panel.child(
                    div()
                        .px(px(4.))
                        .py(px(7.))
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(tr(
                            locale,
                            "chat-list.searchPeopleHint",
                            "Digite ao menos dois caracteres para buscar.",
                        )),
                )
            })
            .when_some(group_input, |panel, input| {
                panel
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(tr(locale, "chat-list.groupName", "Nome do grupo")),
                    )
                    .child(input.into_any_element())
            })
            .when_some(search_issue, |panel, issue| {
                panel.child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(5.))
                        .bg(theme.color("surface2"))
                        .text_size(px(10.))
                        .text_color(rgb(theme.danger))
                        .child(issue),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(dialog_button(
                        "cancel-new-chat",
                        tr(locale, "common.cancel", "Cancelar"),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.new_chat_open = false;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .id("create-new-chat")
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(5.))
                            .text_size(px(10.))
                            .text_color(rgb(if create_enabled {
                                theme.text
                            } else {
                                theme.muted
                            }))
                            .bg(theme.color("surface2"))
                            .when(create_enabled, |button| {
                                button
                                    .cursor_pointer()
                                    .hover(|style| style.bg(theme.color("surface3")))
                            })
                            .when(!create_enabled, |button| button.opacity(0.55))
                            .child(if self.new_chat_open_in_window {
                                tr(locale, "chat-list.openInNewWindow", "Abrir em nova janela")
                            } else {
                                tr(locale, "chat-list.startChat", "Iniciar chat")
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.submit_new_chat(cx))),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(panel)
            .into_any_element()
    }

    fn render_rename_chat_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if !self.rename_chat_open {
            return div().into_any_element();
        }
        let theme = self.theme;
        let locale = self.locale;
        let input = self.ensure_rename_chat_input(cx);
        if self.rename_chat_focus_pending {
            input.update(cx, |field, cx| window.focus(&field.focus_handle(), cx));
            self.rename_chat_focus_pending = false;
        }
        let panel = div()
            .flex()
            .flex_col()
            .w(px(390.))
            .p(px(18.))
            .gap(px(10.))
            .rounded(px(crate::ui::shared::MODAL_RADIUS))
            .border_1()
            .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
            .bg(crate::ui::shared::modal_surface_color(theme))
            .shadow(crate::ui::shared::modal_shadow(theme))
            .child(overlay_title(
                "close-rename-chat",
                tr(locale, "chat-list.renameGroup", "Renomear grupo"),
                theme,
                cx.listener(|this, _, _, cx| {
                    this.rename_chat_open = false;
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child(tr(locale, "chat-list.groupName", "Nome do grupo")),
            )
            .child(input.into_any_element())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(dialog_button(
                        "cancel-rename-chat",
                        tr(locale, "common.cancel", "Cancelar"),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.rename_chat_open = false;
                            cx.notify();
                        }),
                    ))
                    .child(dialog_button(
                        "save-rename-chat",
                        tr(locale, "common.save", "Salvar"),
                        theme,
                        cx.listener(|this, _, _, cx| this.apply_local_chat_rename(cx)),
                    )),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(panel)
            .into_any_element()
    }

    fn render_conversation_search(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        let search_focus = self
            .conversation_search_focus
            .clone()
            .expect("conversation search focus initialized");
        let sender_focus = self
            .conversation_sender_focus
            .clone()
            .expect("conversation sender focus initialized");
        let generation = self.conversation_search_generation;
        let results = self.conversation_search_page.as_ref();
        let next_offset = results.and_then(|page| page.next_offset);
        let page_offset = self.conversation_search_offset;
        let mut result_rows: Vec<gpui::AnyElement> = Vec::new();
        for (index, message) in results.into_iter().flat_map(|page| &page.items).enumerate() {
            let message_id = message.message_id.clone();
            let author = if message.is_mine {
                tr(locale, "search.conversation.you", "Você").to_string()
            } else {
                localize_backend_text(locale, &message.sender_name)
            };
            let timestamp = DateTime::parse_from_rfc3339(&message.created_at)
                .map(|date| date.with_timezone(&Local).format("%d/%m %H:%M").to_string())
                .unwrap_or_default();
            result_rows.push(
                div()
                    .id(SharedString::from(format!(
                        "conversation-search-result-{index}"
                    )))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .p(px(8.))
                    .rounded(px(5.))
                    .hover(|style| style.bg(rgb(theme.surface2)))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(author),
                            )
                            .child(
                                div()
                                    .text_size(px(9.))
                                    .text_color(rgb(theme.muted))
                                    .child(timestamp),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(localize_backend_text(locale, &message.summary)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_conversation_search_result(message_id.clone(), cx);
                    }))
                    .into_any_element(),
            );
        }
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(tr(
                        locale,
                        "search.conversation.aria",
                        "Pesquisar nesta conversa",
                    )),
            )
            .child(
                div()
                    .id("close-conversation-search")
                    .text_size(px(17.))
                    .cursor_pointer()
                    .child("×")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_conversation_search(cx);
                    })),
            );
        let query_field = div()
            .id("conversation-search-query")
            .track_focus(&search_focus)
            .h(px(36.))
            .px(px(9.))
            .flex()
            .items_center()
            .rounded(px(5.))
            .bg(rgb(theme.background))
            .text_size(px(11.))
            .text_color(rgb(if self.conversation_search_text.is_empty() {
                theme.muted
            } else {
                theme.text
            }))
            .child(if self.conversation_search_text.is_empty() {
                tr(
                    locale,
                    "search.conversation.placeholder",
                    "Insira uma palavra-chave de pesquisa…",
                )
            } else {
                self.conversation_search_text.clone().into()
            })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if let Some(focus) = &this.conversation_search_focus {
                        window.focus(focus, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event, window, cx| {
                this.on_conversation_search_key_down(event, false, window, cx)
            }));
        let filters = [
            (
                "attachments",
                tr(locale, "search.conversation.attachments", "Arquivos"),
                self.conversation_search_attachments,
            ),
            (
                "mentions",
                tr(locale, "chat-list.mentions", "Menções"),
                self.conversation_search_mentions,
            ),
        ];
        let filter_buttons = filters
            .into_iter()
            .map(|(id, label, active)| {
                div()
                    .id(SharedString::from(format!(
                        "conversation-search-filter-{id}"
                    )))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(12.))
                    .bg(rgb(if active { theme.brand } else { theme.surface2 }))
                    .text_color(rgb(if active {
                        theme.color_rgb("textOnAccent")
                    } else {
                        theme.muted
                    }))
                    .text_size(px(9.))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if id == "attachments" {
                            this.conversation_search_attachments =
                                !this.conversation_search_attachments;
                        } else {
                            this.conversation_search_mentions = !this.conversation_search_mentions;
                        }
                        this.request_conversation_search_page(0);
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        let sender_field = div()
            .id("conversation-search-sender")
            .track_focus(&sender_focus)
            .h(px(30.))
            .px(px(9.))
            .flex()
            .items_center()
            .rounded(px(14.))
            .bg(rgb(theme.surface2))
            .text_size(px(9.))
            .text_color(rgb(if self.conversation_search_sender.is_empty() {
                theme.muted
            } else {
                theme.text
            }))
            .child(if self.conversation_search_sender.is_empty() {
                tr(locale, "search.global.sender", "Remetente")
            } else {
                self.conversation_search_sender.clone().into()
            })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if let Some(focus) = &this.conversation_sender_focus {
                        window.focus(focus, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event, window, cx| {
                this.on_conversation_search_key_down(event, true, window, cx)
            }));
        let date_button = div()
            .id("conversation-search-date-toggle")
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .text_color(rgb(
                if self.conversation_search_after.is_empty()
                    && self.conversation_search_before.is_empty()
                {
                    theme.muted
                } else {
                    theme.brand_bright
                },
            ))
            .cursor_pointer()
            .child(crate::ui::assets::fluent_icon(
                "CalendarMonthRegular",
                "muted",
                15.,
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.search_date_open = !this.search_date_open;
                cx.notify();
            }));
        let date_popup = if self.search_date_open {
            let (after_input, before_input) = self.ensure_search_date_inputs(cx);
            div()
                .id("conversation-search-date-popup")
                .absolute()
                .top(px(108.))
                .right(px(14.))
                .w(px(238.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.surface))
                .shadow(crate::ui::shared::floating_surface_shadow())
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr(locale, "search.conversation.date", "Data")),
                )
                .child(after_input.into_any_element())
                .child(before_input.into_any_element())
                .child(div().flex().justify_end().child(dialog_button(
                    "clear-conversation-search-dates",
                    tr(locale, "search.flyout.clear", "Limpar"),
                    theme,
                    cx.listener(|this, _, _, cx| {
                        this.conversation_search_after.clear();
                        this.conversation_search_before.clear();
                        this.request_conversation_search_page(0);
                        cx.notify();
                    }),
                )))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let search_term = self.conversation_search_text.trim();
        let search_status = if search_term.chars().count() < 2 {
            div()
                .text_size(px(10.))
                .text_color(rgb(theme.muted))
                .child(tr(
                    locale,
                    "search.conversation.prompt",
                    "Digite pelo menos 2 caracteres para pesquisar mensagens neste chat.",
                ))
        } else if self.conversation_search_busy || self.conversation_search_failed {
            div().text_size(px(10.)).text_color(rgb(theme.muted)).child(
                if self.conversation_search_busy {
                    tr(
                        locale,
                        "search.conversation.searching",
                        "Pesquisando mensagens…",
                    )
                } else {
                    tr(
                        locale,
                        "search.conversation.searchError",
                        "Não foi possível pesquisar nesta conversa.",
                    )
                },
            )
        } else if result_rows.is_empty() {
            div()
                .text_size(px(10.))
                .text_color(rgb(theme.muted))
                .child(tr_args(
                    locale,
                    "search.conversation.noResults",
                    "Nenhuma mensagem encontrada para “{term}”.",
                    [("term", search_term)],
                ))
        } else {
            div()
                .text_size(px(10.))
                .text_color(rgb(theme.muted))
                .child(format!(
                    "{} {}",
                    result_rows.len(),
                    tr(locale, "search.conversation.results", "resultados")
                ))
        };
        div()
            .id("conversation-search-drawer")
            .absolute()
            .top(px(45.))
            .bottom(px(0.))
            .right(px(10.))
            .w(px(370.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .p(px(14.))
            .border_l_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(header)
            .child(query_field)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .children(filter_buttons)
                    .child(date_button),
            )
            .child(sender_field)
            .child(search_status)
            .child(
                div()
                    .id("conversation-search-results")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .gap(px(3.))
                    .overflow_y_scroll()
                    .children(result_rows),
            )
            .when(!self.conversation_search_busy && (page_offset > 0 || next_offset.is_some()), |drawer| {
                drawer.child(div().flex().gap(px(6.)).justify_end()
                    .when(page_offset > 0, |pager| {
                        pager.child(dialog_button(
                            "previous-conversation-search-page",
                            tr(locale, "search.global.back", "Voltar"),
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.request_conversation_search_page(page_offset.saturating_sub(
                                    crate::application::message_engine::CONVERSATION_SEARCH_PAGE_SIZE,
                                ));
                                cx.notify();
                            }),
                        ))
                    })
                    .when_some(next_offset, |pager, next_offset| {
                        pager.child(dialog_button(
                            "next-conversation-search-page",
                            tr(locale, "search.conversation.loadMore", "Carregar mais resultados"),
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.request_conversation_search_page(next_offset);
                                cx.notify();
                            }),
                        ))
                    }))
            })
            .child(date_popup)
            .with_animation(
                ("conversation-search-drawer-enter", generation),
                Animation::new(Duration::from_millis(180))
                    .with_easing(|progress| 1.0 - (1.0 - progress).powi(3)),
                |drawer, progress| drawer.right(px(-370. + 380. * progress)),
            )
    }

    fn ensure_search_date_inputs(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (Entity<TeamTextField>, Entity<TeamTextField>) {
        let theme = self.theme;
        let locale = self.locale;
        if self.search_date_after_input.is_none() {
            let initial = self.conversation_search_after.clone();
            let weak = cx.entity().downgrade();
            self.search_date_after_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "search.conversation.from",
                    "De · AAAA-MM-DD",
                    initial,
                    None,
                    30.,
                    rgb(theme.background),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.conversation_search_after = text;
                                this.request_conversation_search_page(0);
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("conversation-search-date-from")
                .with_digit_mask("9999-99-99")
                .with_font_size(10.)
            }));
        }
        if self.search_date_before_input.is_none() {
            let initial = self.conversation_search_before.clone();
            let weak = cx.entity().downgrade();
            self.search_date_before_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "search.conversation.to",
                    "Até · AAAA-MM-DD",
                    initial,
                    None,
                    30.,
                    rgb(theme.background),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(view) = weak.upgrade() {
                            view.update(app, |this, cx| {
                                this.conversation_search_before = text;
                                this.request_conversation_search_page(0);
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("conversation-search-date-to")
                .with_digit_mask("9999-99-99")
                .with_font_size(10.)
            }));
        }
        let after = self
            .search_date_after_input
            .clone()
            .expect("date-from input initialized");
        let before = self
            .search_date_before_input
            .clone()
            .expect("date-to input initialized");
        let after_text = self.conversation_search_after.clone();
        let before_text = self.conversation_search_before.clone();
        after.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.background), theme.line, field_cx);
            if field.text != after_text {
                field.set_text(after_text, field_cx);
            }
        });
        before.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.background), theme.line, field_cx);
            if field.text != before_text {
                field.set_text(before_text, field_cx);
            }
        });
        (after, before)
    }
    fn render_section_manager(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let l = self.locale;
        if let Some(delete_id) = self.section_manager_delete_id.clone() {
            let section_name = self
                .sections
                .iter()
                .find(|section| section.section_id == delete_id)
                .map(|section| section.title.clone())
                .unwrap_or_default();
            let description = tr(
                l,
                "chat-sections.sectionDeleteExplanation",
                "As conversas de “{name}” voltam para Conversas. O histórico será mantido.",
            )
            .to_string()
            .replace("{name}", &section_name);
            let panel = div()
                .flex()
                .flex_col()
                .w(px(360.))
                .p(px(18.))
                .gap(px(12.))
                .rounded(px(crate::ui::shared::MODAL_RADIUS))
                .border_1()
                .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                .bg(crate::ui::shared::modal_surface_color(t))
                .shadow(crate::ui::shared::modal_shadow(t))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(tr(l, "chat-sections.deleteSection", "Excluir seção")),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(t.muted))
                        .child(description),
                )
                .child(if self.section_manager_issue.is_some() {
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(t.danger))
                        .child(self.section_manager_issue.clone().unwrap_or_default())
                } else {
                    div()
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("cancel-delete-chat-section")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(5.))
                                .hover(|style| style.bg(rgb(t.surface2)))
                                .text_size(px(11.))
                                .text_color(rgb(t.muted))
                                .cursor_pointer()
                                .child(tr(l, "chat-sections.cancel", "Cancelar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.section_manager_delete_id = None;
                                    this.section_manager_issue = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("confirm-delete-chat-section")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(5.))
                                .text_size(px(11.))
                                .text_color(rgb(t.color_rgb("textOnAccent")))
                                .bg(rgb(t.danger))
                                .when(self.section_manager_saving, |el| el.opacity(0.55))
                                .when(!self.section_manager_saving, |el| el.cursor_pointer())
                                .child(tr(l, "chat-sections.deleteSection", "Excluir seção"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.section_manager_saving {
                                        return;
                                    }
                                    this.emit(ChatAction::DeleteSection {
                                        section_id: delete_id.clone(),
                                    });
                                    this.section_manager_delete_id = None;
                                    this.section_manager_open = false;
                                    this.section_manager_target_id = None;
                                    cx.notify();
                                })),
                        ),
                );
            return section_manager_overlay(t, panel.into_any_element()).into_any_element();
        }

        if let Some(rename_id) = self.section_manager_rename_id.clone() {
            let section_name = self
                .sections
                .iter()
                .find(|section| section.section_id == rename_id)
                .map(|section| section.title.clone())
                .unwrap_or_default();
            let input = div()
                .id("rename-chat-section-input")
                .h(px(36.))
                .px(px(10.))
                .rounded(px(5.))
                .bg(rgb(t.background))
                .text_size(px(12.))
                .text_color(rgb(if self.section_manager_rename_name.is_empty() {
                    t.muted
                } else {
                    t.text
                }))
                .flex()
                .items_center()
                .child(if self.section_manager_rename_name.is_empty() {
                    section_name
                } else {
                    self.section_manager_rename_name.clone()
                })
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    match event.keystroke.key.as_str() {
                        "backspace" => {
                            this.section_manager_rename_name.pop();
                        }
                        "escape" => {
                            this.section_manager_rename_id = None;
                            this.section_manager_rename_name.clear();
                            cx.stop_propagation();
                        }
                        "enter" | "return" => {
                            let name = this.section_manager_rename_name.trim().to_owned();
                            if !name.is_empty() && !this.section_manager_saving {
                                if let Some(section_id) = this.section_manager_rename_id.clone() {
                                    this.emit(ChatAction::RenameSection { section_id, name });
                                }
                                this.section_manager_rename_id = None;
                                this.section_manager_rename_name.clear();
                                this.section_manager_open = false;
                            }
                        }
                        _ => {
                            if let Some(ch) = &event.keystroke.key_char {
                                if this.section_manager_rename_name.chars().count() < 50 {
                                    this.section_manager_rename_name.push_str(ch);
                                }
                            }
                        }
                    }
                    cx.notify();
                }));
            let panel = div()
                .flex()
                .flex_col()
                .w(px(340.))
                .p(px(18.))
                .gap(px(10.))
                .rounded(px(crate::ui::shared::MODAL_RADIUS))
                .border_1()
                .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                .bg(crate::ui::shared::modal_surface_color(t))
                .shadow(crate::ui::shared::modal_shadow(t))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(tr(l, "chat-sections.renameSection", "Renomear seção")),
                )
                .child(div().text_size(px(11.)).child(tr(
                    l,
                    "chat-sections.sectionName",
                    "Nome da seção",
                )))
                .child(input)
                .child(if let Some(issue) = self.section_manager_issue.clone() {
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(t.danger))
                        .child(issue)
                } else {
                    div()
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("cancel-rename-chat-section")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(5.))
                                .hover(|style| style.bg(rgb(t.surface2)))
                                .text_size(px(11.))
                                .text_color(rgb(t.muted))
                                .cursor_pointer()
                                .child(tr(l, "chat-sections.cancel", "Cancelar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.section_manager_rename_id = None;
                                    this.section_manager_rename_name.clear();
                                    this.section_manager_issue = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("save-chat-section-name")
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(5.))
                                .text_size(px(11.))
                                .text_color(rgb(t.color_rgb("textOnAccent")))
                                .bg(rgb(t.brand))
                                .when(self.section_manager_saving, |el| el.opacity(0.55))
                                .when(!self.section_manager_saving, |el| el.cursor_pointer())
                                .child(tr(l, "chat-sections.saveName", "Salvar nome"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let name = this.section_manager_rename_name.trim().to_owned();
                                    if name.is_empty() || this.section_manager_saving {
                                        return;
                                    }
                                    this.emit(ChatAction::RenameSection {
                                        section_id: rename_id.clone(),
                                        name,
                                    });
                                    this.section_manager_rename_id = None;
                                    this.section_manager_rename_name.clear();
                                    this.section_manager_open = false;
                                    cx.notify();
                                })),
                        ),
                );
            return section_manager_overlay(t, panel.into_any_element()).into_any_element();
        }

        let target = self.section_manager_target_id.as_deref();
        let selected_section = target.and_then(|id| {
            self.sections
                .iter()
                .enumerate()
                .find(|(_, section)| section.section_id == id)
        });
        let is_specific = selected_section.is_some();
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        if let Some((section_index, section)) = selected_section {
            let section_id = section.section_id.clone();
            let section_kind = section.kind.clone();
            let current_title = section.title.clone();
            rows.push(
                div()
                    .pb(px(5.))
                    .text_size(px(11.))
                    .text_color(rgb(t.muted))
                    .child(current_title)
                    .into_any_element(),
            );
            if let Some(issue) = self.section_manager_issue.clone() {
                rows.push(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(t.danger))
                        .child(issue)
                        .into_any_element(),
                );
            }
            let move_up_enabled = section_index > 0 && !self.section_manager_saving;
            let previous_id = section_index
                .checked_sub(1)
                .and_then(|index| self.sections.get(index))
                .map(|section| section.section_id.clone());
            let up_section_id = section_id.clone();
            rows.push(
                div()
                    .id("chat-section-move-up")
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(5.))
                    .text_size(px(11.))
                    .text_color(rgb(if move_up_enabled { t.text } else { t.muted }))
                    .when(move_up_enabled, |el| {
                        el.cursor_pointer().hover(|style| style.bg(rgb(t.surface2)))
                    })
                    .child("↑")
                    .child(tr(l, "chat-sections.moveUp", "Mover para cima"))
                    .when(move_up_enabled, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(target_id) = previous_id.clone() {
                                this.move_section_order(up_section_id.clone(), target_id, cx);
                            }
                        }))
                    })
                    .into_any_element(),
            );
            let next_id = self
                .sections
                .get(section_index + 1)
                .map(|section| section.section_id.clone());
            let move_down_enabled = next_id.is_some() && !self.section_manager_saving;
            let down_section_id = section_id.clone();
            rows.push(
                div()
                    .id("chat-section-move-down")
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(5.))
                    .text_size(px(11.))
                    .text_color(rgb(if move_down_enabled { t.text } else { t.muted }))
                    .when(move_down_enabled, |el| {
                        el.cursor_pointer().hover(|style| style.bg(rgb(t.surface2)))
                    })
                    .child("↓")
                    .child(tr(l, "chat-sections.moveDown", "Mover para baixo"))
                    .when(move_down_enabled, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(target_id) = next_id.clone() {
                                this.move_section_order(down_section_id.clone(), target_id, cx);
                            }
                        }))
                    })
                    .into_any_element(),
            );
            rows.push(
                div()
                    .my(px(4.))
                    .h(px(1.))
                    .bg(rgb(t.line))
                    .into_any_element(),
            );
            if section_kind == "custom" {
                let rename_id = section_id.clone();
                rows.push(
                    div()
                        .id("chat-section-rename")
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(5.))
                        .hover(|style| style.bg(rgb(t.surface2)))
                        .text_size(px(11.))
                        .cursor_pointer()
                        .child(tr(l, "chat-sections.rename", "Renomear"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.section_manager_rename_id = Some(rename_id.clone());
                            this.section_manager_rename_name = this
                                .sections
                                .iter()
                                .find(|section| section.section_id == rename_id)
                                .map(|section| section.title.clone())
                                .unwrap_or_default();
                            this.section_manager_issue = None;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                let delete_id = section_id.clone();
                rows.push(
                    div()
                        .id("chat-section-delete")
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(5.))
                        .hover(|style| style.bg(rgb(t.surface2)))
                        .text_size(px(11.))
                        .text_color(rgb(t.danger))
                        .cursor_pointer()
                        .child(tr(l, "chat-sections.deleteSection", "Excluir seção"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.section_manager_delete_id = Some(delete_id.clone());
                            this.section_manager_issue = None;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        } else {
            for section in self.sections.clone() {
                let section_id = section.section_id.clone();
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .p(px(8.))
                        .rounded(px(5.))
                        .bg(rgb(t.surface2))
                        .text_size(px(11.))
                        .child(section.title)
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "organize-chat-section-{section_id}"
                                )))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(4.))
                                .hover(|style| style.bg(rgb(t.brand)))
                                .cursor_pointer()
                                .child("⋯")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.section_manager_target_id = Some(section_id.clone());
                                    this.section_manager_issue = None;
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                );
            }
        }

        let title = if is_specific {
            tr(l, "chat-sections.organizeSectionDialog", "Organizar seção")
        } else {
            tr(l, "chat-sections.manageTitle", "Gerenciar seções")
        };
        let description = if is_specific {
            None
        } else {
            Some(tr(
                l,
                "chat-sections.manageDescription",
                "Organize seus chats em seções personalizadas.",
            ))
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .w(px(if is_specific { 320. } else { 420. }))
            .p(px(if is_specific { 14. } else { 20. }))
            .gap(px(10.))
            .rounded(px(crate::ui::shared::MODAL_RADIUS))
            .border_1()
            .border_color(rgb(crate::ui::shared::modal_border_color(t)))
            .bg(crate::ui::shared::modal_surface_color(t))
            .shadow(crate::ui::shared::modal_shadow(t))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("close-chat-section-manager")
                            .size(px(26.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(t.muted))
                            .hover(|style| style.bg(rgb(t.surface2)))
                            .cursor_pointer()
                            .child("×")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.section_manager_open = false;
                                this.section_manager_target_id = None;
                                this.section_manager_rename_id = None;
                                this.section_manager_issue = None;
                                cx.notify();
                            })),
                    ),
            );
        if let Some(description) = description {
            panel = panel.child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(t.muted))
                    .child(description),
            );
        }
        panel = panel.child(div().flex().flex_col().gap(px(4.)).children(rows));
        if is_specific {
            panel = panel.child(
                div().flex().justify_end().child(
                    div()
                        .id("close-chat-section-organizer")
                        .w(px(70.))
                        .px(px(8.))
                        .py(px(7.))
                        .rounded(px(5.))
                        .flex()
                        .justify_center()
                        .text_size(px(11.))
                        .text_color(rgb(t.muted))
                        .hover(|style| style.bg(rgb(t.surface2)))
                        .cursor_pointer()
                        .child(tr(l, "chat-sections.close", "Fechar"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.section_manager_open = false;
                            this.section_manager_target_id = None;
                            this.section_manager_issue = None;
                            cx.notify();
                        })),
                ),
            );
        } else {
            let new_name = self.section_manager_new_name.clone();
            let input = div()
                .id("section-manager-input")
                .flex_1()
                .h(px(34.))
                .px(px(10.))
                .rounded(px(5.))
                .bg(rgb(t.surface2))
                .text_size(px(11.))
                .text_color(rgb(if new_name.is_empty() { t.muted } else { t.text }))
                .flex()
                .items_center()
                .child(if new_name.is_empty() {
                    tr(l, "chat-sections.addPlaceholder", "Nome da nova seção")
                } else {
                    new_name.into()
                })
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "backspace" {
                        this.section_manager_new_name.pop();
                    } else if event.keystroke.key == "escape" {
                        this.section_manager_new_name.clear();
                        cx.stop_propagation();
                    } else if event.keystroke.key == "enter" || event.keystroke.key == "return" {
                        let name = this.section_manager_new_name.trim().to_owned();
                        if !name.is_empty() && !this.section_manager_saving {
                            this.emit(ChatAction::CreateSection { title: name });
                            this.section_manager_new_name.clear();
                            this.section_manager_open = false;
                        }
                    } else if let Some(ch) = &event.keystroke.key_char {
                        if this.section_manager_new_name.chars().count() < 50 {
                            this.section_manager_new_name.push_str(ch);
                        }
                    }
                    cx.notify();
                }));
            panel = panel.child(
                div().flex().gap(px(8.)).child(input).child(
                    div()
                        .id("section-manager-add")
                        .px(px(11.))
                        .py(px(7.))
                        .rounded(px(5.))
                        .bg(rgb(t.brand))
                        .text_color(rgb(t.color_rgb("textOnAccent")))
                        .text_size(px(10.))
                        .when(self.section_manager_saving, |el| el.opacity(0.55))
                        .when(!self.section_manager_saving, |el| el.cursor_pointer())
                        .child(tr(l, "chat-sections.add", "Adicionar"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let name = this.section_manager_new_name.trim().to_owned();
                            if !name.is_empty() && !this.section_manager_saving {
                                this.emit(ChatAction::CreateSection { title: name });
                                this.section_manager_new_name.clear();
                                this.section_manager_open = false;
                            }
                            cx.notify();
                        })),
                ),
            );
            if let Some(issue) = self.section_manager_issue.clone() {
                panel = panel.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(t.danger))
                        .child(issue),
                );
            }
            panel = panel.child(
                div().flex().justify_end().child(
                    div()
                        .id("close-section-manager")
                        .px(px(14.))
                        .py(px(7.))
                        .rounded(px(5.))
                        .bg(rgb(t.surface2))
                        .text_size(px(10.))
                        .cursor_pointer()
                        .child(tr(l, "chat-sections.close", "Fechar"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.section_manager_open = false;
                            this.section_manager_target_id = None;
                            cx.notify();
                        })),
                ),
            );
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .child(panel)
            .into_any_element()
    }

    fn move_section_order(
        &mut self,
        section_id: String,
        target_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(source_index) = self
            .sections
            .iter()
            .position(|section| section.section_id == section_id)
        else {
            return;
        };
        let Some(target_index) = self
            .sections
            .iter()
            .position(|section| section.section_id == target_id)
        else {
            return;
        };
        if source_index == target_index || self.section_manager_saving {
            return;
        }
        self.sections.swap(source_index, target_index);
        self.emit(ChatAction::MoveSection {
            section_id,
            target_id,
        });
        cx.notify();
    }
}

fn section_manager_overlay(theme: Theme, panel: gpui::AnyElement) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(crate::ui::shared::modal_backdrop_color(theme))
        .child(panel)
}

#[cfg(test)]
mod typing_view_tests {
    use super::*;
    use crate::application::typing_manager::{
        TypingEvent, TypingManager, TypingParticipantSnapshot, TypingStateSnapshot,
    };
    use std::time::Instant;

    fn make_chat(
        id: &str,
        title: &str,
        preview: &str,
        time: &str,
        unread: &str,
        group: bool,
        profile_id: &str,
    ) -> Arc<ConversationViewModel> {
        Arc::new(ConversationViewModel {
            chat_id: id.into(),
            title: title.into(),
            preview: preview.into(),
            time: time.into(),
            unread: unread.into(),
            group,
            profile_id: profile_id.into(),
            ..ConversationViewModel::default()
        })
    }

    fn setup_view_with_sections() -> ChatView {
        let mut view = ChatView::new(Theme::dark(), Locale::PtBr);
        view.authenticated = true;
        let chats = vec![
            make_chat(
                "19:direct-1",
                "Ana Silva",
                "Oi!",
                "10:00",
                "1",
                false,
                "u-ana",
            ),
            make_chat(
                "19:group-1",
                "Time Core",
                "Tudo certo",
                "09:50",
                "",
                true,
                "",
            ),
            make_chat(
                "19:direct-2",
                "Bruno Costa",
                "Valeu",
                "09:40",
                "",
                false,
                "u-bruno",
            ),
            make_chat(
                "19:offscreen",
                "Carla Dias",
                "Até logo",
                "08:00",
                "",
                false,
                "u-carla",
            ),
        ];
        // Note: 19:group-1 appears in BOTH Favorites AND Custom section simultaneously!
        let sections = vec![
            ChatSectionViewModel {
                section_id: "favorites".into(),
                title: "Favoritos".into(),
                kind: "favorites".into(),
                expanded: true,
                chat_ids: vec!["19:group-1".into()],
            },
            ChatSectionViewModel {
                section_id: "custom-projects".into(),
                title: "Projetos".into(),
                kind: "custom".into(),
                expanded: true,
                chat_ids: vec!["19:group-1".into(), "19:direct-1".into()],
            },
            ChatSectionViewModel {
                section_id: "conversations".into(),
                title: "Conversas".into(),
                kind: "conversations".into(),
                expanded: true,
                chat_ids: Vec::new(),
            },
        ];
        view.set_catalog_projection(Some(chats), Some(sections), Arc::new(HashSet::new()));
        view.avatar_data.insert(
            "19:group-1".into(),
            ChatAvatarData {
                members: vec![
                    ChatAvatarMember {
                        user_id: "8:orgid:u-ana".into(),
                        display_name: "Ana Silva".into(),
                        photo: None,
                        presence: String::new(),
                    },
                    ChatAvatarMember {
                        user_id: "8:orgid:u-bruno".into(),
                        display_name: "Bruno Costa".into(),
                        photo: None,
                        presence: String::new(),
                    },
                ],
                ..ChatAvatarData::default()
            },
        );
        view
    }

    #[test]
    fn typing_direct_non_selected_and_navigation_preserves_state_and_metadata() {
        let mut view = setup_view_with_sections();
        // Currently selected chat is direct-2; direct-1 is NOT selected.
        view.set_selected_chat(Some("19:direct-2".into()));
        let mut snap: TypingStateSnapshot = HashMap::new();
        snap.insert(
            "19:direct-1".into(),
            vec![TypingParticipantSnapshot {
                participant_id: "u-ana".into(),
                display_name: String::new(), // tests zero-HTTP fallback to direct chat title!
            }],
        );
        view.typing_by_conversation = Arc::new(snap);

        // Non-selected direct chat shows typing immediately using first name only from local title fallback.
        assert_eq!(
            view.typing_preview_for("19:direct-1", false, "Ana Silva"),
            "Ana está digitando..."
        );
        // Selected chat has no typing.
        assert_eq!(
            view.typing_preview_for("19:direct-2", false, "Bruno Costa"),
            ""
        );

        // Ordering, timestamps, and unread markers remain completely untouched!
        let direct1 = view
            .conversation_catalog
            .iter()
            .find(|c| c.chat_id == "19:direct-1")
            .unwrap();
        assert_eq!(direct1.time, "10:00");
        assert_eq!(direct1.unread, "1");
        assert_eq!(direct1.preview, "Oi!");

        // Navigating to 19:direct-1 preserves the exact same typing state for ChatView header!
        view.set_selected_chat(Some("19:direct-1".into()));
        assert_eq!(
            view.typing_preview_for_chat_id("19:direct-1"),
            "Ana está digitando..."
        );
    }

    #[test]
    fn typing_group_transitions_three_two_one_zero_and_local_name_resolution() {
        let mut view = setup_view_with_sections();
        let mut mgr = TypingManager::new();
        let t0 = Instant::now();

        // 1 person (empty display_name resolved locally from avatar_data.members -> zero HTTP)
        mgr.on_typing(
            TypingEvent {
                conversation_id: "19:group-1".into(),
                participant_id: "u-ana".into(),
                display_name: String::new(),
                active: true,
                event_timestamp_ms: Some(1),
            },
            t0,
        );
        view.typing_by_conversation = Arc::new(mgr.snapshot());
        assert_eq!(
            view.typing_preview_for_chat_id("19:group-1"),
            "Ana está digitando..."
        );

        // 2 people
        mgr.on_typing(
            TypingEvent {
                conversation_id: "19:group-1".into(),
                participant_id: "u-bruno".into(),
                display_name: String::new(),
                active: true,
                event_timestamp_ms: Some(2),
            },
            t0,
        );
        view.typing_by_conversation = Arc::new(mgr.snapshot());
        assert_eq!(
            view.typing_preview_for_chat_id("19:group-1"),
            "Ana e Bruno estão digitando..."
        );

        // 3 people (3rd resolved from 1:1 conversation_catalog row!)
        mgr.on_typing(
            TypingEvent {
                conversation_id: "19:group-1".into(),
                participant_id: "u-carla".into(),
                display_name: String::new(),
                active: true,
                event_timestamp_ms: Some(3),
            },
            t0,
        );
        view.typing_by_conversation = Arc::new(mgr.snapshot());
        assert_eq!(
            view.typing_preview_for_chat_id("19:group-1"),
            "Várias pessoas estão digitando..."
        );

        // 3 -> 2
        mgr.on_typing(
            TypingEvent {
                conversation_id: "19:group-1".into(),
                participant_id: "u-bruno".into(),
                display_name: String::new(),
                active: false,
                event_timestamp_ms: Some(4),
            },
            t0,
        );
        view.typing_by_conversation = Arc::new(mgr.snapshot());
        assert_eq!(
            view.typing_preview_for_chat_id("19:group-1"),
            "Ana e Carla estão digitando..."
        );

        // 2 -> 1
        mgr.on_typing(
            TypingEvent {
                conversation_id: "19:group-1".into(),
                participant_id: "u-ana".into(),
                display_name: String::new(),
                active: false,
                event_timestamp_ms: Some(5),
            },
            t0,
        );
        view.typing_by_conversation = Arc::new(mgr.snapshot());
        assert_eq!(
            view.typing_preview_for_chat_id("19:group-1"),
            "Carla está digitando..."
        );

        // 1 -> 0 restores original preview (empty typing label)
        mgr.on_typing(
            TypingEvent {
                conversation_id: "19:group-1".into(),
                participant_id: "u-carla".into(),
                display_name: String::new(),
                active: false,
                event_timestamp_ms: Some(6),
            },
            t0,
        );
        view.typing_by_conversation = Arc::new(mgr.snapshot());
        assert_eq!(view.typing_preview_for_chat_id("19:group-1"), "");
    }

    #[test]
    fn typing_shared_across_multiple_sections_and_virtualization_and_catalog_refresh() {
        let mut view = setup_view_with_sections();
        let mut snap: TypingStateSnapshot = HashMap::new();
        snap.insert(
            "19:group-1".into(),
            vec![TypingParticipantSnapshot {
                participant_id: "u-ana".into(),
                display_name: "Ana".into(),
            }],
        );
        snap.insert(
            "19:offscreen".into(),
            vec![TypingParticipantSnapshot {
                participant_id: "u-carla".into(),
                display_name: "Carla".into(),
            }],
        );
        view.typing_by_conversation = Arc::new(snap);

        // Verify Favorites, custom section, and Conversations all read the centralized state,
        // and if the same conversation is projected in two sections simultaneously, both share
        // identical typing state while keeping distinct GPUI row keys.
        let model = view
            .conversation_catalog
            .iter()
            .find(|c| c.chat_id == "19:group-1")
            .cloned()
            .unwrap();
        let multi_section_rows = vec![
            ProjectedConversationRow::new(Arc::clone(&model), SharedString::from("favorites")),
            ProjectedConversationRow::new(
                Arc::clone(&model),
                SharedString::from("custom-projects"),
            ),
        ];
        let keys: HashSet<String> = multi_section_rows.iter().map(chat_list_row_key).collect();
        assert_eq!(keys.len(), 2);
        for row in &multi_section_rows {
            assert_eq!(
                view.typing_preview_for(&row.chat_id, row.group, &row.title),
                "Ana está digitando..."
            );
        }
        // Also verify direct-1 (custom section) and offscreen (conversations section)
        assert!(
            view.conversations
                .iter()
                .any(|row| row.chat_id == "19:group-1" && row.section_id.as_ref() == "favorites")
        );
        assert!(view.conversations.iter().any(
            |row| row.chat_id == "19:direct-1" && row.section_id.as_ref() == "custom-projects"
        ));
        assert!(
            view.conversations
                .iter()
                .any(|row| row.chat_id == "19:offscreen"
                    && row.section_id.as_ref() == "conversations")
        );

        // Virtualized off-screen item queries centralized state directly when scrolled into view
        assert_eq!(
            view.typing_preview_for("19:offscreen", false, "Carla Dias"),
            "Carla está digitando..."
        );

        // Full catalog refresh (e.g., new message or section hydration) MUST NOT wipe typing state!
        let refreshed_catalog = view.conversation_catalog.clone();
        view.set_catalog_projection(Some(refreshed_catalog), None, Arc::new(HashSet::new()));
        assert_eq!(
            view.typing_preview_for_chat_id("19:group-1"),
            "Ana está digitando..."
        );
        assert_eq!(
            view.typing_preview_for_chat_id("19:offscreen"),
            "Carla está digitando..."
        );
    }

    #[test]
    fn typing_cleared_on_logout_and_account_switch() {
        let mut view = setup_view_with_sections();
        let mut snap: TypingStateSnapshot = HashMap::new();
        snap.insert(
            "19:direct-1".into(),
            vec![TypingParticipantSnapshot {
                participant_id: "u-ana".into(),
                display_name: "Ana".into(),
            }],
        );
        view.typing_by_conversation = Arc::new(snap);
        assert!(!view.typing_preview_for_chat_id("19:direct-1").is_empty());

        // Logout clears ephemeral typing state immediately
        view.set_authenticated(false);
        assert!(view.typing_by_conversation.is_empty());
        assert_eq!(view.typing_preview_for_chat_id("19:direct-1"), "");
    }
}
