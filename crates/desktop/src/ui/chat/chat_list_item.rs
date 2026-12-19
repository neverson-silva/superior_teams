use super::ChatAvatarMember;
use crate::ui::i18n::{Locale, tr};
use crate::ui::shared::StyledToolTip;
use crate::ui::theme::Theme;
use std::time::Duration;

use base64::Engine as _;
use gpui::{
    Animation, AnimationExt, AnyElement, Div, FillOptions, FillRule, FocusHandle, ImageSource,
    InteractiveElement, ObjectFit, PathBuilder, PathStyle, Rgba, SharedString, Stateful, canvas,
    div, img, point, prelude::*, px, rgb,
};
use std::{
    collections::{HashMap, VecDeque},
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

/// Theme.qml `chatAvatarSize`.
const AVATAR_SIZE: f32 = 34.;
/// Theme.qml `chatItemHeight`.
pub(super) const CHAT_LIST_ROW_HEIGHT: f32 = 51.;
/// Theme.qml `chatListRowGap`.
pub(super) const CHAT_LIST_ROW_GAP: f32 = 2.;
/// One row from the sectioned conversation list.
pub struct ChatListItem {
    pub title: String,
    pub preview: String,
    pub initials: String,
    pub tint: u32,
    pub time: String,
    pub unread: String,
    pub presence: String,
    pub selected: bool,
    pub group: bool,
    pub muted: bool,
    pub draft: bool,
}

impl ChatListItem {
    pub fn render(&self, theme: Theme) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.chat_list_item.render_fn_1");
        render_row(
            theme,
            &self.initials,
            self.tint,
            &self.title,
            &self.preview,
            &self.time,
            &self.unread,
            &self.presence,
            self.selected,
            self.group,
            false,
            self.muted,
            self.draft,
        )
    }
}

pub(super) fn render_row(
    theme: Theme,
    initials: &str,
    tint: u32,
    title: &str,
    preview: &str,
    time: &str,
    unread: &str,
    presence: &str,
    selected: bool,
    group: bool,
    is_channel: bool,
    muted: bool,
    draft: bool,
) -> Stateful<Div> {
    render_row_with_members(
        theme,
        initials,
        tint,
        title,
        preview,
        time,
        unread,
        presence,
        selected,
        group,
        is_channel,
        muted,
        draft,
        &[],
    )
}

pub(super) fn render_row_with_members(
    theme: Theme,
    initials: &str,
    tint: u32,
    title: &str,
    preview: &str,
    time: &str,
    unread: &str,
    presence: &str,
    selected: bool,
    group: bool,
    is_channel: bool,
    muted: bool,
    draft: bool,
    members: &[String],
) -> Stateful<Div> {
    let avatar =
        if muted {
            muted_chat_avatar(theme)
        } else if is_channel {
            div()
                .size(px(AVATAR_SIZE))
                .rounded_full()
                .bg(theme.color("surface2"))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::ui::assets::fluent_icon(
                    "NumberSymbolRegular",
                    if theme.is_dark { "muted" } else { "light" },
                    17.,
                ))
                .into_any_element()
        } else if group && !members.is_empty() {
            let faces = members
                .iter()
                .take(4)
                .enumerate()
                .map(|(index, name)| ChatAvatarMember {
                    user_id: index.to_string(),
                    display_name: name.clone(),
                    photo: None,
                    presence: String::new(),
                })
                .collect::<Vec<_>>();
            render_member_mosaic(
                theme,
                &faces,
                selected,
                title,
                theme.chat_list_surface_background(),
                AVATAR_SIZE,
            )
        } else {
            div()
                .relative()
                .size(px(AVATAR_SIZE))
                .child(photo_avatar(theme, "", initials, tint, group))
                .when(!group && !muted, |el| {
                    el.child(div().absolute().right_0().bottom_0().child(
                        super::presence_badge::badge(
                            theme,
                            presence,
                            super::presence_badge::PresenceBadgeVariant::ChatList,
                            theme.color_rgb("surface1"),
                        ),
                    ))
                })
                .into_any_element()
        };
    build_row(
        title,
        theme,
        avatar,
        initials,
        tint,
        &title,
        &preview,
        time,
        unread,
        false,
        selected,
        muted,
        draft,
        false,
        false,
        "",
        Locale::PtBr,
        false,
        |_, _, _| {},
        None,
    )
}

fn muted_chat_avatar(theme: Theme) -> AnyElement {
    div()
        .size(px(AVATAR_SIZE))
        .rounded_full()
        .bg(rgb(theme.color_rgb("surface3")))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::ui::assets::fluent_icon(
            "AlertOff20Regular",
            if theme.is_dark { "muted" } else { "light" },
            18.,
        ))
        .into_any_element()
}

/// Variant used by the owning chat view to bind a profile card to its avatar
/// and keep the hover state alive while the pointer crosses onto the card.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_row_with_profile_hover(
    theme: Theme,
    locale: Locale,
    chat_id: &str,
    initials: &str,
    tint: u32,
    title: &str,
    preview: &str,
    time: &str,
    unread: &str,
    mention: bool,
    presence: &str,
    selected: bool,
    group: bool,
    is_channel: bool,
    muted: bool,
    meeting: bool,
    active_meeting: bool,
    draft: bool,
    typing_preview: &str,
    animate_typing: bool,
    members: &[ChatAvatarMember],
    profile_photo: Option<&str>,
    application_identity: bool,
    custom_avatar: Option<&str>,
    has_profile_hover: bool,
    on_profile_avatar_hover: impl Fn(&bool, &mut gpui::Window, &mut gpui::App) + 'static,
    on_profile_avatar_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    on_menu: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    menu_focus: FocusHandle,
) -> Stateful<Div> {
    let title = localize_preview(title, locale);
    let typing_preview = typing_preview.trim();
    // Teams replaces the avatar with its alert-off symbol for muted chats.
    let avatar = if muted {
        muted_chat_avatar(theme)
    } else if meeting {
        div()
            .relative()
            .size(px(AVATAR_SIZE))
            .rounded_full()
            .bg(rgb(theme.brand))
            .flex()
            .items_center()
            .justify_center()
            .child(crate::ui::assets::tinted_fluent_icon(
                "CalendarMonthRegular",
                theme.color_rgb("textOnAccent"),
                20.,
            ))
            .into_any_element()
    } else if is_channel {
        div()
            .size(px(AVATAR_SIZE))
            .rounded_full()
            .bg(theme.color("surface2"))
            .flex()
            .items_center()
            .justify_center()
            .child(crate::ui::assets::fluent_icon(
                "NumberSymbolRegular",
                if theme.is_dark { "muted" } else { "light" },
                17.,
            ))
            .into_any_element()
    } else if group {
        match project_group_avatar(custom_avatar, !members.is_empty()) {
            GroupAvatarProjection::CustomPhoto(source) => {
                photo_avatar(theme, source, initials, tint, true)
            }
            GroupAvatarProjection::MemberMosaic => render_member_mosaic(
                theme,
                members,
                selected,
                chat_id,
                theme.chat_list_surface_background(),
                AVATAR_SIZE,
            ),
            GroupAvatarProjection::Fallback => photo_avatar(theme, "", initials, tint, true),
        }
    } else if application_identity {
        let configured_photo = custom_avatar.filter(|source| !source.trim().is_empty());
        application_avatar(
            theme,
            configured_photo.or(profile_photo).unwrap_or_default(),
            tint,
        )
    } else {
        let configured_photo = custom_avatar.filter(|source| !source.trim().is_empty());
        let source = configured_photo.or(profile_photo).unwrap_or_default();
        div()
            .relative()
            .size(px(AVATAR_SIZE))
            .child(photo_avatar_shape(
                theme,
                source,
                initials,
                tint,
                false,
                configured_photo.is_none(),
            ))
            .child(div().absolute().right_0().bottom_0().when(
                !muted && !application_identity,
                |element| {
                    element.child(super::presence_badge::badge(
                        theme,
                        presence,
                        super::presence_badge::PresenceBadgeVariant::ChatList,
                        theme.color_rgb("surface1"),
                    ))
                },
            ))
            .into_any_element()
    };
    let mut avatar_wrapper = div()
        .id(SharedString::from(format!("chat-avatar-hover-{chat_id}")))
        .relative()
        .flex_none()
        .size(px(AVATAR_SIZE));
    avatar_wrapper = avatar_wrapper.child(avatar);
    if has_profile_hover {
        avatar_wrapper = avatar_wrapper
            .cursor_pointer()
            .on_hover(on_profile_avatar_hover)
            .on_click(on_profile_avatar_click);
    }
    let avatar = avatar_wrapper.into_any_element();
    // Teams marks ad-hoc calls in group chats (not scheduled meeting threads)
    // with an italic "Meeting started" preview and a waveform glyph.
    let group_call_live = group && !meeting && active_meeting;
    build_row(
        chat_id,
        theme,
        avatar,
        initials,
        tint,
        &title,
        preview,
        time,
        unread,
        mention,
        selected,
        muted,
        draft,
        active_meeting && !group_call_live,
        group_call_live,
        &typing_preview,
        locale,
        animate_typing,
        on_menu,
        Some(menu_focus),
    )
}

/// Avatar used by the conversation header. Keep it in sync with the chat list:
/// direct chats show the peer's photo, configured groups show their photo, and
/// other groups use the participant photo mosaic when the roster is available.
pub(super) fn render_conversation_avatar(
    theme: Theme,
    initials: &str,
    tint: u32,
    group: bool,
    meeting: bool,
    members: &[ChatAvatarMember],
    profile_photo: Option<&str>,
    application_identity: bool,
    custom_avatar: Option<&str>,
    chat_id: &str,
    surface_color: Rgba,
) -> AnyElement {
    render_conversation_avatar_sized(
        theme,
        initials,
        tint,
        group,
        meeting,
        members,
        profile_photo,
        application_identity,
        custom_avatar,
        chat_id,
        surface_color,
        AVATAR_SIZE,
    )
}

pub(in crate::ui) fn render_conversation_avatar_sized(
    theme: Theme,
    initials: &str,
    tint: u32,
    group: bool,
    meeting: bool,
    members: &[ChatAvatarMember],
    profile_photo: Option<&str>,
    application_identity: bool,
    custom_avatar: Option<&str>,
    chat_id: &str,
    surface_color: Rgba,
    avatar_size: f32,
) -> AnyElement {
    let avatar = if group {
        match project_group_avatar(custom_avatar, !members.is_empty()) {
            GroupAvatarProjection::CustomPhoto(source) => {
                photo_avatar_sized(theme, source, initials, tint, true, avatar_size)
            }
            GroupAvatarProjection::MemberMosaic => {
                render_member_mosaic(theme, members, false, chat_id, surface_color, avatar_size)
            }
            GroupAvatarProjection::Fallback => {
                photo_avatar_sized(theme, "", initials, tint, true, avatar_size)
            }
        }
    } else if application_identity {
        let configured_photo = custom_avatar.filter(|source| !source.trim().is_empty());
        application_avatar_sized(
            theme,
            configured_photo.or(profile_photo).unwrap_or_default(),
            tint,
            avatar_size,
        )
    } else {
        let configured_photo = custom_avatar.filter(|source| !source.trim().is_empty());
        photo_avatar_shape_sized(
            theme,
            configured_photo.or(profile_photo).unwrap_or_default(),
            initials,
            tint,
            false,
            configured_photo.is_none(),
            avatar_size,
        )
    };

    if meeting {
        div()
            .size(px(avatar_size))
            .rounded_full()
            .overflow_hidden()
            .child(avatar)
            .into_any_element()
    } else {
        avatar
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupAvatarProjection<'a> {
    CustomPhoto(&'a str),
    MemberMosaic,
    Fallback,
}

fn project_group_avatar(
    custom_avatar: Option<&str>,
    has_members: bool,
) -> GroupAvatarProjection<'_> {
    if let Some(source) = custom_avatar.filter(|source| !source.is_empty()) {
        GroupAvatarProjection::CustomPhoto(source)
    } else if has_members {
        GroupAvatarProjection::MemberMosaic
    } else {
        GroupAvatarProjection::Fallback
    }
}

#[allow(clippy::too_many_arguments)]
fn build_row(
    stable_id: &str,
    theme: Theme,
    avatar: AnyElement,
    _initials: &str,
    _tint: u32,
    title: &str,
    preview: &str,
    time: &str,
    unread: &str,
    mention: bool,
    selected: bool,
    _muted: bool,
    draft: bool,
    active_meeting: bool,
    group_call_live: bool,
    typing_preview: &str,
    locale: Locale,
    animate_typing: bool,
    on_menu: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    menu_focus: Option<FocusHandle>,
) -> Stateful<Div> {
    let typing = !typing_preview.is_empty();
    let joined_meeting = preview == crate::domain::message::MEETING_MEMBER_JOINED_LABEL;
    let ended_meeting = preview == crate::domain::message::MEETING_ENDED_LABEL;
    let (preview, draft) = if group_call_live {
        (
            tr(locale, "chat-screen.meetingStarted", "Reunião iniciada").to_string(),
            false,
        )
    } else {
        (localize_preview(preview, locale), draft)
    };
    let italic_preview = ((joined_meeting || ended_meeting) && !draft) || group_call_live;
    let has_unread = !unread.is_empty();
    let group_name = format!("chat-list-row-{stable_id}");
    // Qt paints a transparent row and only fills the selected one. Use RGBA
    // tokens: `chatItemBackground` is fully transparent.
    let unselected_background = theme.color("chatItemBackground");
    let selected_background = theme.color("chatItemSelectedBackground");
    let row_id = SharedString::from(format!("chat-list-item-{stable_id}"));
    let avatar = div()
        .relative()
        .flex_none()
        .size(px(AVATAR_SIZE))
        .child(avatar)
        .into_any_element();
    let trailing = div()
        .relative()
        .size(px(42.))
        .flex_none()
        .debug_selector(|| "chat-list-trailing".to_owned())
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .w_full()
                .h(px(16.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_right()
                .truncate()
                .line_clamp(1)
                .text_color(rgb(if has_unread {
                    theme.color_rgb("chatItemUnreadText")
                } else {
                    theme.muted
                }))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(time.to_owned())
                .group_hover(group_name.clone(), |style| style.invisible()),
        )
        .child(
            div()
                .absolute()
                .right_0()
                .bottom_0()
                .h(px(16.))
                .flex()
                .items_center()
                .gap(px(6.))
                .when(active_meeting, |element| {
                    element.child(crate::ui::assets::fluent_icon(
                        "Video20Filled",
                        "brand",
                        14.,
                    ))
                })
                .when(group_call_live, |element| {
                    element.child(group_call_waveform(theme))
                })
                .when(mention, |element| {
                    element.child(
                        div()
                            .id(SharedString::from(format!(
                                "chat-list-item-mention-{stable_id}"
                            )))
                            .size(px(16.))
                            .rounded_full()
                            .bg(rgb(theme.warning))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(9.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme.color_rgb("surface1")))
                            .child("@")
                            .tooltip(move |_, cx| {
                                let label =
                                    tr(locale, "chat-list.mentionMarker", "Menção não lida");
                                cx.new(|_| StyledToolTip::new(theme, label)).into()
                            }),
                    )
                }),
        )
        .when(has_unread, |element| {
            // Keep the unread mark aligned with the preview line. The numeric
            // count remains in the conversation state; only its visual
            // representation in the list changes here.
            element.child(
                div()
                    .id(SharedString::from(format!(
                        "chat-list-item-unread-{stable_id}"
                    )))
                    .absolute()
                    .top(px(27.))
                    .right(px(0.))
                    .size(px(8.))
                    .rounded_full()
                    .bg(rgb(theme.color_rgb("chatItemUnreadIndicator")))
                    .aria_label(tr(locale, "chat-list.unread", "Não lido")),
            )
        })
        .child(
            div()
                .id(SharedString::from(format!(
                    "chat-list-item-menu-{stable_id}"
                )))
                .absolute()
                .top_0()
                .right_0()
                .size(px(32.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                // GPUI 0.3.0 applies group hover during paint. With display:none
                // at prepaint, the icon would be painted without being prepared.
                .invisible()
                .group_hover(group_name.clone(), |style| style.visible())
                .child(crate::ui::assets::fluent_icon(
                    "MoreHorizontalRegular",
                    if theme.is_dark { "muted" } else { "light" },
                    20.,
                )),
        );
    let preview_line = if typing {
        // Qt `ChatListItem.qml:296-332` & original Tauri `ChatScreen.tsx:4909`:
        // typing replaces the preview in-place without changing row height or
        // shifting layout, with Medium weight, theme typing color, and pulsing dots.
        Some(
            div()
                .flex()
                .items_center()
                .w_full()
                .h(px(17.))
                .min_w(px(0.))
                .overflow_hidden()
                .debug_selector(|| "chat-list-preview-line".to_owned())
                .child(
                    div()
                        .flex_1()
                        .flex_shrink_1()
                        .min_w(px(0.))
                        .h(px(17.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .truncate()
                        .line_clamp(1)
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .text_color(rgb(theme.color_rgb("chatTypingIndicator")))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(typing_preview.to_owned())
                        .debug_selector(|| "chat-list-preview-text".to_owned()),
                )
                .child(typing_indicator(theme, stable_id, animate_typing)),
        )
    } else if !preview.trim().is_empty() {
        Some(
            div()
                .flex()
                .items_center()
                .w_full()
                .h(px(17.))
                .min_w(px(0.))
                .overflow_hidden()
                .debug_selector(|| "chat-list-preview-line".to_owned())
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(17.))
                        .whitespace_nowrap()
                        .truncate()
                        .line_clamp(1)
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .text_color(rgb(if has_unread {
                            theme.color_rgb("chatItemUnreadText")
                        } else {
                            theme.color_rgb("chatItemSecondaryText")
                        }))
                        .font_weight(if has_unread {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .when(italic_preview, |preview| preview.italic())
                        .child(if draft {
                            draft_preview(&preview, locale)
                        } else {
                            preview
                        })
                        .debug_selector(|| "chat-list-preview-text".to_owned()),
                ),
        )
    } else {
        None
    };
    let mut menu_hit = div()
        .id(SharedString::from(format!(
            "chat-list-item-menu-hit-{stable_id}"
        )))
        .absolute()
        .top(px((CHAT_LIST_ROW_HEIGHT - 32.) / 2.))
        .right_0()
        .size(px(32.))
        .rounded(px(4.))
        .cursor_pointer();
    if let Some(focus) = menu_focus {
        let focus_color = theme.color_rgb("focusOutline");
        menu_hit = menu_hit
            .track_focus(&focus)
            .tab_index(0)
            .border_2()
            .border_color(theme.color("transparent"))
            .focus_visible(|style| style.border_2().border_color(rgb(focus_color)));
    }
    let menu_hit = menu_hit.on_click(on_menu);
    let row = div()
        .group(group_name.clone())
        .relative()
        .flex()
        .items_center()
        // Theme.qml `chatItemColumnGap`, `chatItemHeight`, `chatItemRadius`;
        // ChatListItem.qml row margins 5/4.
        .gap(px(10.))
        .w_full()
        .h(px(CHAT_LIST_ROW_HEIGHT))
        .debug_selector(|| "chat-list-item-row".to_owned())
        .pl(px(5.))
        .pr(px(4.))
        .rounded(px(8.))
        // Reserve the border in the idle state so hover never shifts the
        // avatar, text, or trailing indicators by a pixel.
        .border_1()
        .border_color(theme.color("transparent"))
        .hover(|style| style.border_color(theme.color("chatItemHoverBorder")))
        .cursor_pointer()
        .bg(if selected {
            selected_background
        } else {
            unselected_background
        })
        .child(avatar)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child({
                    let tooltip_title = title.to_owned();
                    div()
                        .id("chat-list-item-title-tooltip")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .w_full()
                        .min_w(px(0.))
                        .h(px(18.))
                        .overflow_hidden()
                        .debug_selector(|| "chat-list-title-line".to_owned())
                        .child(
                            div()
                                .min_w(px(0.))
                                .flex_1()
                                .whitespace_nowrap()
                                .truncate()
                                .line_clamp(1)
                                .text_size(px(14.))
                                .line_height(px(18.))
                                .text_color(rgb(if has_unread {
                                    theme.color_rgb("chatItemUnreadText")
                                } else {
                                    theme.color_rgb("chatItemPrimaryText")
                                }))
                                .font_weight(if has_unread {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::NORMAL
                                })
                                .child(title.to_owned())
                                .debug_selector(|| "chat-list-title-text".to_owned()),
                        )
                        .tooltip(move |_, cx| {
                            cx.new(|_| StyledToolTip::new(theme, tooltip_title.clone()))
                                .into()
                        })
                })
                .children(preview_line),
        )
        .child(trailing)
        .child(menu_hit);
    // Qt animates the selected fill (`chatAnimationDuration`). Keying the
    // animation by selection state restarts it when this row becomes selected
    // without fading every unselected row on its first frame.
    let row = if selected {
        row.with_animation(
            SharedString::from(format!("chat-row-selection-{stable_id}-selected")),
            Animation::new(Duration::from_millis(200)),
            move |element, progress| {
                element.bg(mix_rgba(
                    unselected_background,
                    selected_background,
                    progress,
                ))
            },
        )
        .into_any_element()
    } else {
        row.into_any_element()
    };
    // ChatList.qml insets each ChatListItem 18 px left and 19 px right.
    div().id(row_id).pl(px(18.)).pr(px(19.)).child(row)
}

/// Small static audio-waveform glyph shown while a group chat has a live call.
fn group_call_waveform(theme: Theme) -> AnyElement {
    const BAR_HEIGHTS: [f32; 5] = [4., 8., 11., 7., 4.];
    let color = rgb(theme.muted);
    div()
        .h(px(12.))
        .mr(px(2.))
        .flex()
        .items_center()
        .gap(px(1.5))
        .children(
            BAR_HEIGHTS
                .iter()
                .map(|height| div().w(px(1.5)).h(px(*height)).rounded_full().bg(color)),
        )
        .into_any_element()
}

fn mix_rgba(from: Rgba, to: Rgba, progress: f32) -> Rgba {
    let progress = progress.clamp(0.0, 1.0);
    let mix = |from: f32, to: f32| from + (to - from) * progress;
    Rgba {
        r: mix(from.r, to.r),
        g: mix(from.g, to.g),
        b: mix(from.b, to.b),
        a: mix(from.a, to.a),
    }
}

fn localize_preview(value: &str, locale: Locale) -> String {
    let mut result = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("⟪i18n:") {
        result.push_str(&rest[..start]);
        let after_token_start = &rest[start + "⟪i18n:".len()..];
        let Some(end) = after_token_start.find('⟫') else {
            result.push_str(&rest[start..]);
            return result;
        };
        let token = &rest[start..start + "⟪i18n:".len() + end + '⟫'.len_utf8()];
        let descriptor = &after_token_start[..end];
        let mut fields = descriptor.split('|');
        let key = fields.next().unwrap_or_default();
        let mut translated = tr(locale, key, token).to_string();
        if let Some(count) = fields
            .find_map(|field| field.strip_prefix("count="))
            .and_then(|count| count.parse::<i64>().ok())
        {
            translated = localize_plural(&translated, count);
        }
        result.push_str(&translated);
        rest = &after_token_start[end + '⟫'.len_utf8()..];
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod preview_i18n_tests {
    use super::*;

    #[test]
    fn normalized_plural_preview_resolves_its_count() {
        assert_eq!(
            localize_preview("⟪i18n:chat-preview.images|count=2⟫", Locale::PtBr),
            "Enviou 2 imagens"
        );
    }

    #[test]
    fn typing_format_rules_direct_and_group_all_counts() {
        // Direct chat: 0 -> empty, 1 -> singular
        assert_eq!(format_typing_indicator_text(Locale::PtBr, false, &[]), "");
        assert_eq!(
            format_typing_indicator_text(Locale::PtBr, false, &["Ana"]),
            "Ana está digitando..."
        );

        // Group chat: 0 -> empty, 1 -> singular, 2 -> "e", 3+ -> "Várias pessoas"
        assert_eq!(format_typing_indicator_text(Locale::PtBr, true, &[]), "");
        assert_eq!(
            format_typing_indicator_text(Locale::PtBr, true, &["Ana"]),
            "Ana está digitando..."
        );
        assert_eq!(
            format_typing_indicator_text(Locale::PtBr, true, &["Ana", "Bruno"]),
            "Ana e Bruno estão digitando..."
        );
        assert_eq!(
            format_typing_indicator_text(Locale::PtBr, true, &["Ana", "Bruno", "Carla"]),
            "Várias pessoas estão digitando..."
        );
        assert_eq!(
            format_typing_indicator_text(Locale::PtBr, true, &["Ana", "Bruno", "Carla", "Diego"]),
            "Várias pessoas estão digitando..."
        );

        // Full names must collapse to first name only
        assert_eq!(
            format_typing_indicator_text(Locale::PtBr, false, &["Jonathan Camargo Fonseca"]),
            "Jonathan está digitando..."
        );
        assert_eq!(
            format_typing_indicator_text(
                Locale::PtBr,
                true,
                &["Jonathan Camargo Fonseca", "Rafael Ozelin"]
            ),
            "Jonathan e Rafael estão digitando..."
        );
        assert_eq!(
            format_typing_indicator_text(Locale::PtBr, false, &["Fonseca, Jonathan Camargo"]),
            "Jonathan está digitando..."
        );

        // Fallback when display name is empty
        assert_eq!(
            format_typing_indicator_text(Locale::PtBr, false, &[""]),
            "Alguém está digitando..."
        );

        // Multi-locale check
        assert_eq!(
            format_typing_indicator_text(Locale::EnUs, true, &["Ana"]),
            "Ana is typing..."
        );
        assert_eq!(
            format_typing_indicator_text(Locale::EnUs, true, &["Ana", "Bruno"]),
            "Ana and Bruno are typing..."
        );
        assert_eq!(
            format_typing_indicator_text(Locale::EnUs, true, &["Ana", "Bruno", "Carla"]),
            "Several people are typing..."
        );

        // The ChatList renders the ellipsis as a separate animated element,
        // while text-only surfaces keep their localized punctuation.
        assert_eq!(
            format_chat_list_typing_text(Locale::PtBr, false, &["Jonathan Camargo Fonseca"]),
            "Jonathan está digitando"
        );
        assert_eq!(
            format_chat_list_typing_text(Locale::PtBr, true, &["Ana", "Bruno"]),
            "Ana e Bruno estão digitando"
        );
        assert_eq!(
            format_chat_list_typing_text(Locale::EnUs, true, &["Ana", "Bruno", "Carla"]),
            "Several people are typing"
        );
    }
}

#[cfg(test)]
mod chat_list_layout_tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, VisualTestContext, Window, div, px, size};

    struct PreviewRowFixture {
        title: String,
        preview: String,
        typing: String,
        time: String,
        unread: String,
        theme: Theme,
    }

    impl Render for PreviewRowFixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            build_row(
                "preview-layout-fixture",
                self.theme,
                div().size(px(AVATAR_SIZE)).into_any_element(),
                "T",
                self.theme.avatar_palette_color(0),
                &self.title,
                &self.preview,
                &self.time,
                &self.unread,
                false,
                false,
                false,
                false,
                false,
                false,
                &self.typing,
                Locale::PtBr,
                false,
                |_, _, _| {},
                None,
            )
        }
    }

    fn assert_single_line_geometry(cx: &mut VisualTestContext) {
        let row = cx
            .debug_bounds("chat-list-item-row")
            .expect("chat row should be laid out");
        let title = cx
            .debug_bounds("chat-list-title-text")
            .expect("title text should be laid out");
        let preview_line = cx
            .debug_bounds("chat-list-preview-line")
            .expect("preview line should be laid out");
        let preview = cx
            .debug_bounds("chat-list-preview-text")
            .expect("preview text should be laid out");
        let trailing = cx
            .debug_bounds("chat-list-trailing")
            .expect("timestamp region should be laid out");

        assert_eq!(row.size.height, px(CHAT_LIST_ROW_HEIGHT));
        assert_eq!(title.size.height, px(18.));
        assert_eq!(preview_line.size.height, px(17.));
        assert_eq!(preview.size.height, px(17.));
        assert!(preview.size.width <= preview_line.size.width);
        assert!(preview.origin.x + preview.size.width <= trailing.origin.x);
        assert!(title.origin.x + title.size.width <= trailing.origin.x);
    }

    #[gpui::test]
    fn fixed_height_and_text_width_hold_across_sidebar_widths_and_typing(cx: &mut TestAppContext) {
        let preview = crate::domain::message_content::normalize_message_preview_text(&format!(
            "Oziel Pereira Neves:\r\nVitor, eu consegui finalizar a implementação 👩🏽‍💻 {}",
            "x".repeat(2048)
        ));
        let (_, visual) = cx.add_window_view(|_, _| PreviewRowFixture {
            title: "Trinus IA 🤖 — conversa com nome bem extenso".to_owned(),
            preview,
            typing: String::new(),
            time: "16/12/2026 23:59".to_owned(),
            unread: "3".to_owned(),
            theme: Theme::dark(),
        });
        for width in [280., 353., 500.] {
            visual.simulate_resize(size(px(width), px(100.)));
            visual.run_until_parked();
            assert_single_line_geometry(visual);
        }
        visual.simulate_scale_factor_change(2.);
        visual.run_until_parked();
        assert_single_line_geometry(visual);
    }

    #[gpui::test]
    fn typing_indicator_uses_the_same_fixed_preview_line(cx: &mut TestAppContext) {
        let (_, visual) = cx.add_window_view(|_, _| PreviewRowFixture {
            title: "Trinus IA 🤖".to_owned(),
            preview: String::new(),
            typing: "Jonathan está digitando...".to_owned(),
            time: "16/12".to_owned(),
            unread: String::new(),
            theme: Theme::dark(),
        });
        for width in [280., 500.] {
            visual.simulate_resize(size(px(width), px(100.)));
            visual.run_until_parked();
            assert_single_line_geometry(visual);
        }
    }
}

fn localize_plural(value: &str, count: i64) -> String {
    let prefix = "{count, plural, one {";
    let Some(start) = value.find(prefix) else {
        return value.to_owned();
    };
    let one_start = start + prefix.len();
    let Some(other_marker) = value[one_start..].find("} other {") else {
        return value.to_owned();
    };
    let one_end = one_start + other_marker;
    let other_start = one_end + "} other {".len();
    let Some(other_end_rel) = value[other_start..].find("}}") else {
        return value.to_owned();
    };
    let other_end = other_start + other_end_rel;
    let selected = if count == 1 {
        &value[one_start..one_end]
    } else {
        &value[other_start..other_end]
    }
    .replace('#', &count.to_string());
    let mut result = value.to_owned();
    result.replace_range(start..other_end + 2, &selected);
    result
}

/// Extracts only the first name from a participant's display name for compact
/// typing indicators (`"Jonathan Camargo Fonseca"` -> `"Jonathan"`,
/// `"Fonseca, Jonathan"` -> `"Jonathan"`).
fn first_name_for_typing(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "";
    }
    if let Some((_, after_comma)) = trimmed.split_once(',') {
        let candidate = after_comma.trim();
        if let Some(first) = candidate.split_whitespace().next() {
            return first;
        }
    }
    trimmed.split_whitespace().next().unwrap_or(trimmed)
}

/// Formats the localized typing indicator label for conversation headers and
/// other text-only surfaces, using only the participant's first name:
///
/// - Direct chat (0): `""`
/// - Direct chat (1+): `"{first_name} está digitando..."`
/// - Group chat (0): `""`
/// - Group chat (1): `"{first_name} está digitando..."`
/// - Group chat (2): `"{first_name1} e {first_name2} estão digitando..."`
/// - Group chat (3+): `"Várias pessoas estão digitando..."`
pub(crate) fn format_typing_indicator_text(
    locale: Locale,
    is_group: bool,
    names: &[&str],
) -> String {
    format_typing_indicator_text_with_ellipsis(locale, is_group, names, true)
}

/// Formats the ChatList typing label without punctuation because the row adds
/// its own animated ellipsis immediately after this text.
pub(crate) fn format_chat_list_typing_text(
    locale: Locale,
    is_group: bool,
    names: &[&str],
) -> String {
    format_typing_indicator_text_with_ellipsis(locale, is_group, names, false)
}

fn format_typing_indicator_text_with_ellipsis(
    locale: Locale,
    is_group: bool,
    names: &[&str],
    include_ellipsis: bool,
) -> String {
    if names.is_empty() {
        return String::new();
    }
    let unknown = tr(locale, "chat-screen.unknownPerson", "Alguém").to_string();
    let resolve = |raw: &str| -> String {
        let localized = localize_preview(raw.trim(), locale);
        let first = first_name_for_typing(&localized);
        if first.is_empty() {
            unknown.clone()
        } else {
            first.to_owned()
        }
    };
    if !is_group || names.len() == 1 {
        let first = resolve(names[0]);
        let template = tr(locale, "chat-screen.typingOne", "{name} está digitando...").to_string();
        typing_template_without_ellipsis(&template, include_ellipsis).replace("{name}", &first)
    } else if names.len() == 2 {
        let first = resolve(names[0]);
        let second = resolve(names[1]);
        let template = tr(
            locale,
            "chat-screen.typingTwo",
            "{name1} e {name2} estão digitando...",
        )
        .to_string();
        typing_template_without_ellipsis(&template, include_ellipsis)
            .replace("{name1}", &first)
            .replace("{name2}", &second)
    } else {
        let template = tr(
            locale,
            "chat-screen.typingMany",
            "Várias pessoas estão digitando...",
        )
        .to_string();
        typing_template_without_ellipsis(&template, include_ellipsis)
    }
}

fn typing_template_without_ellipsis(template: &str, include_ellipsis: bool) -> String {
    if include_ellipsis {
        return template.to_owned();
    }
    template
        .strip_suffix("...")
        .or_else(|| template.strip_suffix('…'))
        .unwrap_or(template)
        .trim_end()
        .to_owned()
}

/// Renders the compact conversation-header typing status badge matching
/// original Tauri `ChatScreen.tsx:4380-4383` (pulsing green dot + truncated text).
pub(crate) fn render_header_typing_badge(
    theme: Theme,
    stable_id: &str,
    typing_text: &str,
) -> AnyElement {
    let good = rgb(theme.color_rgb("good"));
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .min_w(px(0.))
        .max_w(px(260.))
        .child(
            div()
                .id(SharedString::from(format!(
                    "chat-header-typing-dot-{stable_id}"
                )))
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(good)
                .with_animation(
                    SharedString::from(format!("chat-header-typing-pulse-{stable_id}")),
                    Animation::new(Duration::from_millis(1200)).repeat(),
                    move |dot, progress| {
                        let wave = (progress * std::f32::consts::TAU).sin();
                        let alpha = 0.35 + 0.65 * ((wave + 1.0) * 0.5);
                        dot.opacity(alpha)
                    },
                ),
        )
        .child(
            div()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(good)
                .child(typing_text.to_owned()),
        )
        .into_any_element()
}

fn draft_preview(value: &str, locale: Locale) -> String {
    let prefix = tr(locale, "chat-preview.draft", "Draft: ").to_string();
    if value.starts_with(&prefix) {
        value.to_owned()
    } else {
        format!("{prefix}{value}")
    }
}

fn typing_indicator(theme: Theme, stable_id: &str, animate: bool) -> AnyElement {
    let dots = (0..3).map(|index| {
        let dot = div()
            .id(SharedString::from(format!(
                "chat-typing-dot-{stable_id}-{index}"
            )))
            .flex_none()
            .size(px(3.))
            .rounded_full()
            .bg(rgb(theme.color_rgb("chatTypingIndicator")));
        if animate {
            dot.with_animation(
                SharedString::from(format!("chat-typing-pulse-{stable_id}-{index}")),
                Animation::new(Duration::from_millis(1350))
                    .repeat_synced()
                    .with_max_fps(30.),
                move |element, progress| {
                    // Each dot fades in, holds, then fades out over one third
                    // of the shared cycle. The phase offset makes them pulse
                    // in sequence while their bounds remain fixed.
                    let phase = (progress - index as f32 / 3.0).rem_euclid(1.0);
                    let fade_in_end = 0.12;
                    let hold_end = 0.22;
                    let fade_out_end = 0.34;
                    let opacity = if phase < fade_in_end {
                        0.24 + 0.76 * sine_ease(phase / fade_in_end)
                    } else if phase < hold_end {
                        1.0
                    } else if phase < fade_out_end {
                        1.0 - 0.76 * sine_ease((phase - hold_end) / (fade_out_end - hold_end))
                    } else {
                        0.24
                    };
                    element.opacity(opacity)
                },
            )
            .into_any_element()
        } else {
            // Reduced motion keeps the status legible without starting a loop.
            dot.opacity(0.72).into_any_element()
        }
    });

    div()
        .flex_none()
        .flex()
        .items_center()
        .relative()
        .top(px(4.))
        .h(px(17.))
        .gap(px(2.))
        .children(dots)
        .into_any_element()
}

fn sine_ease(progress: f32) -> f32 {
    (1.0 - (std::f32::consts::PI * progress.clamp(0.0, 1.0)).cos()) * 0.5
}

fn render_member_mosaic(
    theme: Theme,
    members: &[ChatAvatarMember],
    selected: bool,
    stable_id: &str,
    surface_color: Rgba,
    diameter: f32,
) -> AnyElement {
    // Qt `ChatListItem.qml:131-190`: up to three columns, otherwise a 2x2
    // grid, separated by 1 px and masked to a circle. GPUI clips children to
    // rectangles, so paint the exact circular mask over the rectangular tiles.
    let count = members.len().min(4);
    let horizontal = count <= 3;
    let item_width = if horizontal {
        (diameter - count.saturating_sub(1) as f32) / count.max(1) as f32
    } else {
        (diameter - 1.) / 2.
    };
    let item_height = if horizontal {
        diameter
    } else {
        (diameter - 1.) / 2.
    };
    let tiles = div()
        .absolute()
        .inset_0()
        .flex()
        .flex_wrap()
        .size_full()
        // Qt binds this backdrop to `theme.stroke`, which Theme.qml does not
        // define, so QML keeps the Rectangle default (white).
        .bg(theme.color("avatarGroupGap"))
        .gap(px(1.))
        .children(members.iter().take(4).enumerate().map(|(index, member)| {
            let corners = if horizontal {
                TileCorners {
                    top_left: index == 0,
                    bottom_left: index == 0,
                    top_right: index + 1 == count,
                    bottom_right: index + 1 == count,
                }
            } else {
                TileCorners {
                    top_left: index == 0,
                    top_right: index == 1,
                    bottom_left: index == 2,
                    bottom_right: index == 3,
                }
            };
            render_avatar_face(
                theme,
                &member.display_name,
                member.photo.as_deref(),
                item_width,
                item_height,
                corners,
                diameter,
            )
        }));

    let mut avatar = div()
        .relative()
        .flex_none()
        .size(px(diameter))
        .child(tiles)
        // Rows are transparent when unselected, so restore the exact chat-list
        // surface in the four corners outside the circle.
        .child(
            div()
                .absolute()
                .inset_0()
                .child(circular_mosaic_mask(surface_color)),
        );

    if selected {
        let selection_mask = div()
            .absolute()
            .inset_0()
            .child(circular_mosaic_mask(
                theme.color("chatItemSelectedBackground"),
            ))
            .with_animation(
                SharedString::from(format!("chat-row-selection-mask-{stable_id}-selected")),
                Animation::new(Duration::from_millis(200)),
                |element, progress| element.opacity(progress),
            );
        avatar = avatar.child(selection_mask);
    }

    avatar.into_any_element()
}

fn circular_mosaic_mask(color: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let left = bounds.origin.x;
            let top = bounds.origin.y;
            let right = left + bounds.size.width;
            let bottom = top + bounds.size.height;
            let center_x = left + bounds.size.width / 2.;
            let radius = bounds.size.width.min(bounds.size.height) / 2.;

            // Even-odd fill paints the rectangular corners while leaving the
            // circle transparent. Two half-circle arcs keep the mask smooth.
            let mut path = PathBuilder::fill();
            path.style = PathStyle::Fill(FillOptions {
                fill_rule: FillRule::EvenOdd,
            });
            path.move_to(point(left, top));
            path.line_to(point(right, top));
            path.line_to(point(right, bottom));
            path.line_to(point(left, bottom));
            path.close();

            path.move_to(point(center_x, top));
            path.arc_to(
                point(radius, radius),
                px(0.),
                false,
                true,
                point(center_x, bottom),
            );
            path.arc_to(
                point(radius, radius),
                px(0.),
                false,
                true,
                point(center_x, top),
            );
            path.close();

            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size_full()
}

#[derive(Clone, Copy)]
struct TileCorners {
    top_left: bool,
    top_right: bool,
    bottom_left: bool,
    bottom_right: bool,
}

impl TileCorners {
    fn apply<E: Styled>(self, element: E, diameter: f32) -> E {
        let radius = |round: bool| px(if round { diameter / 2. } else { 0. });
        element
            .rounded_tl(radius(self.top_left))
            .rounded_tr(radius(self.top_right))
            .rounded_bl(radius(self.bottom_left))
            .rounded_br(radius(self.bottom_right))
    }
}

fn render_avatar_face(
    theme: Theme,
    name: &str,
    photo: Option<&str>,
    width: f32,
    height: f32,
    corners: TileCorners,
    diameter: f32,
) -> AnyElement {
    let tile = corners.apply(
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .bg(rgb(theme.color_rgb("surface3")))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(9. * diameter / AVATAR_SIZE))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(theme.color_rgb("chatItemPrimaryText")))
            .child(member_initials(name)),
        diameter,
    );
    // The initials stay underneath while the photo loads or when it fails,
    // matching Qt's `photo.status !== Image.Ready` fallback.
    tile.when_some(photo.and_then(avatar_image_source), |element, source| {
        element.child(
            corners.apply(
                img(source)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(|| div().into_any_element()),
                diameter,
            ),
        )
    })
    .into_any_element()
}

/// Circular photo over the tinted initials. `source` may be empty, in which
/// case only the initials are painted (Qt `ChatListItem.qml:125-238`).
fn photo_avatar(theme: Theme, source: &str, initials: &str, tint: u32, group: bool) -> AnyElement {
    photo_avatar_sized(theme, source, initials, tint, group, AVATAR_SIZE)
}

fn photo_avatar_sized(
    theme: Theme,
    source: &str,
    initials: &str,
    tint: u32,
    group: bool,
    diameter: f32,
) -> AnyElement {
    photo_avatar_shape_sized(theme, source, initials, tint, group, true, diameter)
}

fn photo_avatar_shape(
    theme: Theme,
    source: &str,
    initials: &str,
    tint: u32,
    group: bool,
    circle: bool,
) -> AnyElement {
    photo_avatar_shape_sized(theme, source, initials, tint, group, circle, AVATAR_SIZE)
}

fn photo_avatar_shape_sized(
    theme: Theme,
    source: &str,
    initials: &str,
    tint: u32,
    group: bool,
    circle: bool,
    diameter: f32,
) -> AnyElement {
    let initials_size = diameter
        * if group {
            11. / AVATAR_SIZE
        } else {
            12. / AVATAR_SIZE
        };
    div()
        .relative()
        .flex_none()
        .size(px(diameter))
        .when(circle, |avatar| avatar.rounded_full())
        .when(!circle, |avatar| avatar.rounded(px(8.)))
        .bg(rgb(tint))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(initials_size))
        .text_color(rgb(theme.color_rgb("textOnAccent")))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(initials.to_owned())
        .when_some(avatar_image_source(source), |element, image| {
            element.child(
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .when(circle, |photo| photo.rounded_full())
                    .when(!circle, |photo| photo.rounded(px(8.)))
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(|| div().into_any_element()),
            )
        })
        .into_any_element()
}

fn application_avatar(theme: Theme, source: &str, tint: u32) -> AnyElement {
    application_avatar_sized(theme, source, tint, AVATAR_SIZE)
}

fn application_avatar_sized(theme: Theme, source: &str, tint: u32, diameter: f32) -> AnyElement {
    div()
        .relative()
        .flex_none()
        .size(px(diameter))
        .rounded(px(8.))
        .bg(rgb(tint))
        .flex()
        .items_center()
        .justify_center()
        .child(bot_avatar_fallback(theme, 18. * diameter / AVATAR_SIZE))
        .when_some(avatar_image_source(source), |element, image| {
            element.child(
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(8.))
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(|| div().into_any_element()),
            )
        })
        .into_any_element()
}

/// A small native bot mark stays visible while an app photo is loading and
/// when Teams has no usable image for that bot.
fn bot_avatar_fallback(theme: Theme, size: f32) -> AnyElement {
    let scale = size / 20.;
    let white = rgb(theme.color_rgb("textOnAccent"));
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(
            div()
                .absolute()
                .top(px(3.5 * scale))
                .left(px(9.25 * scale))
                .w(px(1.5 * scale))
                .h(px(3. * scale))
                .bg(white),
        )
        .child(
            div()
                .absolute()
                .top(px(1. * scale))
                .left(px(8. * scale))
                .size(px(4. * scale))
                .rounded_full()
                .bg(white),
        )
        .child(
            div()
                .absolute()
                .top(px(6. * scale))
                .left(px(3.5 * scale))
                .w(px(13. * scale))
                .h(px(10.5 * scale))
                .rounded(px(3. * scale))
                .border_1()
                .border_color(white),
        )
        .child(
            div()
                .absolute()
                .top(px(9.5 * scale))
                .left(px(6. * scale))
                .size(px(2. * scale))
                .rounded_full()
                .bg(white),
        )
        .child(
            div()
                .absolute()
                .top(px(9.5 * scale))
                .left(px(12. * scale))
                .size(px(2. * scale))
                .rounded_full()
                .bg(white),
        )
        .child(
            div()
                .absolute()
                .top(px(13.5 * scale))
                .left(px(8. * scale))
                .w(px(4. * scale))
                .h(px(1.2 * scale))
                .rounded_full()
                .bg(white),
        )
        .into_any_element()
}

/// Resolve an avatar source from the chat projections. Microsoft Graph photos
/// arrive as `data:<mime>;base64,...` (see
/// `infrastructure/remote/teams/avatars.rs::graph_photo_data_url`), so they
/// are decoded into an in-memory GPUI image instead of being treated as a
/// file path. Local files and bundled assets keep their path loading.
pub(in crate::ui) fn avatar_image_source(source: &str) -> Option<ImageSource> {
    let source = source.trim();
    if source.is_empty() {
        return None;
    }
    if let Some(image) = predecoded_startup_avatar(source) {
        return Some(ImageSource::from(image));
    }
    if source.starts_with("data:") {
        return decoded_data_image(source).map(ImageSource::from);
    }
    if let Ok(url) = url::Url::parse(source)
        && url.scheme() == "file"
    {
        return url.to_file_path().ok().map(ImageSource::from);
    }
    if source.starts_with("http://") || source.starts_with("https://") {
        return None;
    }
    Some(ImageSource::from(PathBuf::from(
        super::resolve_chat_asset_path(source),
    )))
}

// The cache stores compressed bytes. GPUI manages the asynchronous pixel decode.
const AVATAR_IMAGE_CACHE_BYTES: usize = 8 * 1024 * 1024;
const AVATAR_IMAGE_CACHE_ENTRIES: usize = 512;
const STARTUP_AVATAR_CACHE_BYTES: usize = 2 * 1024 * 1024;
const STARTUP_AVATAR_CACHE_ENTRIES: usize = 128;

#[derive(Default)]
struct AvatarImageCache {
    images: HashMap<u64, Option<Arc<gpui::Image>>>,
    order: VecDeque<u64>,
    bytes: usize,
}

static AVATAR_IMAGES: OnceLock<Mutex<AvatarImageCache>> = OnceLock::new();
static EVICTED_AVATAR_IMAGES: OnceLock<Mutex<Vec<Arc<gpui::Image>>>> = OnceLock::new();

#[derive(Default)]
struct StartupAvatarPixelCache {
    images: HashMap<u64, (Arc<gpui::RenderImage>, usize)>,
    order: VecDeque<u64>,
    bytes: usize,
}

static STARTUP_AVATAR_PIXELS: OnceLock<Mutex<StartupAvatarPixelCache>> = OnceLock::new();

pub(in crate::ui) fn prime_startup_avatar_images(
    images: impl IntoIterator<Item = (String, Arc<gpui::RenderImage>)>,
) -> (usize, usize) {
    let cache =
        STARTUP_AVATAR_PIXELS.get_or_init(|| Mutex::new(StartupAvatarPixelCache::default()));
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    let mut installed = 0;
    let mut bytes_added = 0;

    for (source, image) in images {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        source.hash(&mut hasher);
        let key = hasher.finish();
        let bytes = image.as_bytes(0).map_or(0, <[u8]>::len);
        if bytes == 0 || bytes > STARTUP_AVATAR_CACHE_BYTES {
            continue;
        }
        if let Some((_, previous_bytes)) = cache.images.remove(&key) {
            cache.bytes = cache.bytes.saturating_sub(previous_bytes);
            cache.order.retain(|candidate| *candidate != key);
        }
        while cache.bytes.saturating_add(bytes) > STARTUP_AVATAR_CACHE_BYTES
            || cache.images.len() >= STARTUP_AVATAR_CACHE_ENTRIES
        {
            let Some(oldest) = cache.order.pop_front() else {
                break;
            };
            if let Some((_, previous_bytes)) = cache.images.remove(&oldest) {
                cache.bytes = cache.bytes.saturating_sub(previous_bytes);
            }
        }
        if cache.bytes.saturating_add(bytes) > STARTUP_AVATAR_CACHE_BYTES {
            continue;
        }
        cache.images.insert(key, (image, bytes));
        cache.order.push_back(key);
        cache.bytes += bytes;
        installed += 1;
        bytes_added += bytes;
    }

    (installed, bytes_added)
}

fn predecoded_startup_avatar(source: &str) -> Option<Arc<gpui::RenderImage>> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    let key = hasher.finish();
    let cache = STARTUP_AVATAR_PIXELS.get()?;
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    let image = cache.images.get(&key)?.0.clone();
    if let Some(index) = cache.order.iter().position(|candidate| *candidate == key) {
        cache.order.remove(index);
    }
    cache.order.push_back(key);
    Some(image)
}

fn queue_evicted_avatar_image(image: Arc<gpui::Image>) {
    let slot = EVICTED_AVATAR_IMAGES.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
    guard.push(image);
}

pub(in crate::ui) fn drain_evicted_avatar_images(cx: &mut gpui::App) {
    let Some(slot) = EVICTED_AVATAR_IMAGES.get() else {
        return;
    };
    let evicted = {
        let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.is_empty() {
            return;
        }
        std::mem::take(&mut *guard)
    };
    for image in evicted {
        image.remove_asset(cx);
    }
}

pub(in crate::ui) fn clear_avatar_images() {
    if let Some(cache) = STARTUP_AVATAR_PIXELS.get() {
        *cache.lock().unwrap_or_else(PoisonError::into_inner) = StartupAvatarPixelCache::default();
    }
    if let Some(cache) = AVATAR_IMAGES.get() {
        let cleared = {
            let mut guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *guard)
        };
        for (_, maybe_image) in cleared.images {
            if let Some(image) = maybe_image {
                queue_evicted_avatar_image(image);
            }
        }
    }
}

fn decoded_data_image(source: &str) -> Option<Arc<gpui::Image>> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    let key = hasher.finish();
    let cache = AVATAR_IMAGES.get_or_init(|| Mutex::new(AvatarImageCache::default()));
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(cached) = cache.images.get(&key) {
        return cached.clone();
    }
    let started = crate::startup_trace::enabled().then(std::time::Instant::now);
    let decoded = decode_data_image(source).map(Arc::new);
    if let Some(started) = started {
        crate::startup_trace::event(
            "avatar_compressed_decode",
            crate::startup_trace::generation(),
            "gpui",
            &format!(
                "duration_us={} success={}",
                started.elapsed().as_micros(),
                decoded.is_some()
            ),
        );
    }
    let bytes = decoded.as_ref().map_or(0, |image| image.bytes.len());
    if bytes <= AVATAR_IMAGE_CACHE_BYTES {
        while cache.bytes + bytes > AVATAR_IMAGE_CACHE_BYTES
            || cache.images.len() >= AVATAR_IMAGE_CACHE_ENTRIES
        {
            let Some(oldest) = cache.order.pop_front() else {
                break;
            };
            if let Some(Some(image)) = cache.images.remove(&oldest) {
                cache.bytes -= image.bytes.len();
                queue_evicted_avatar_image(image);
            }
        }
        cache.images.insert(key, decoded.clone());
        cache.order.push_back(key);
        cache.bytes += bytes;
    }
    decoded
}

fn decode_data_image(source: &str) -> Option<gpui::Image> {
    let (header, payload) = source.strip_prefix("data:")?.split_once(',')?;
    let mut parts = header.split(';');
    let mime = parts.next()?.trim().to_ascii_lowercase();
    if !parts.any(|part| part.trim().eq_ignore_ascii_case("base64")) {
        return None;
    }
    let format = match mime.as_str() {
        "image/jpeg" | "image/jpg" => gpui::ImageFormat::Jpeg,
        "image/png" => gpui::ImageFormat::Png,
        "image/webp" => gpui::ImageFormat::Webp,
        "image/gif" => gpui::ImageFormat::Gif,
        "image/bmp" => gpui::ImageFormat::Bmp,
        "image/svg+xml" => gpui::ImageFormat::Svg,
        _ => return None,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .ok()?;
    (!bytes.is_empty()).then(|| gpui::Image::from_bytes(format, bytes))
}

/// Qt group tile initials: one word gives its first two characters, several
/// words give the first and last initials, and an empty name gives `?`.
fn member_initials(name: &str) -> String {
    let words = name.split_whitespace().collect::<Vec<_>>();
    match words.as_slice() {
        [] => "?".into(),
        [word] => word.chars().take(2).collect::<String>().to_uppercase(),
        [first, .., last] => first
            .chars()
            .take(1)
            .chain(last.chars().take(1))
            .collect::<String>()
            .to_uppercase(),
    }
}

#[cfg(test)]
mod avatar_projection_tests {
    use super::*;

    #[test]
    fn custom_group_photo_takes_precedence_over_member_mosaic() {
        assert_eq!(
            project_group_avatar(Some("cached-photo"), true),
            GroupAvatarProjection::CustomPhoto("cached-photo")
        );
    }

    #[test]
    fn group_without_custom_avatar_can_use_member_mosaic() {
        assert_eq!(
            project_group_avatar(None, true),
            GroupAvatarProjection::MemberMosaic
        );
    }
}
