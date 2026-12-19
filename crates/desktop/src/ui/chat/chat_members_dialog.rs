use super::ChatMemberViewModel;
use crate::ui::{
    i18n::{Locale, tr},
    teams::TeamTextField,
    theme::Theme,
};
use gpui::{
    Context, Entity, InteractiveElement, KeyDownEvent, Render, SharedString, Window, div,
    prelude::*, px, rgb,
};
use std::rc::Rc;

pub struct ChatMembersDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub conversation_title: String,
    pub group_conversation: bool,
    pub add_member_query: String,
    pub members: Vec<ChatMemberViewModel>,
    pub visible: bool,
    add_member_input: Option<Entity<TeamTextField>>,
}
impl ChatMembersDialog {
    pub fn new(theme: Theme, locale: Locale, title: impl Into<String>, group: bool) -> Self {
        Self {
            theme,
            locale,
            conversation_title: title.into(),
            group_conversation: group,
            add_member_query: String::new(),
            members: Vec::new(),
            visible: true,
            add_member_input: None,
        }
    }
    pub fn set_members(&mut self, members: Vec<ChatMemberViewModel>) {
        self.members = members;
    }

    fn edit_add_query(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        edit_text(&mut self.add_member_query, event);
        cx.notify();
    }

    fn add_member(&mut self, cx: &mut Context<Self>) {
        let display_name = self.add_member_query.trim().to_owned();
        if display_name.is_empty() {
            return;
        }
        self.members.push(ChatMemberViewModel {
            user_id: format!("local-chat-member-{}", self.members.len()),
            initials: display_name
                .split_whitespace()
                .take(2)
                .filter_map(|part| part.chars().next())
                .flat_map(char::to_uppercase)
                .collect(),
            display_name,
            role: tr(self.locale, "chat-members.participant", "Participante").to_string(),
            tint: self.theme.brand,
        });
        self.add_member_query.clear();
        if let Some(input) = &self.add_member_input {
            input.update(cx, |field, cx| field.set_text(String::new(), cx));
        }
        cx.notify();
    }
}
fn localized_member_text(locale: Locale, value: &str) -> SharedString {
    match value {
        "⟪i18n:chat-preview.you⟫" => tr(locale, "chat-preview.you", "Você"),
        "⟪i18n:chat-members.owner⟫" => tr(locale, "chat-members.owner", "Organizador"),
        "⟪i18n:chat-members.participant⟫" => {
            tr(locale, "chat-members.participant", "Participante")
        }
        _ => value.to_owned().into(),
    }
}

fn read_only_members_text(locale: Locale) -> SharedString {
    tr(
        locale,
        "chat-members.readOnly",
        "This conversation's participant list is read-only.",
    )
}

pub(super) fn render(
    theme: Theme,
    locale: Locale,
    title: &str,
    group_conversation: bool,
    add_member_query: &str,
    members: &[ChatMemberViewModel],
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_add_query: impl Fn(&KeyDownEvent, &mut Window, &mut gpui::App) + 'static,
    on_add: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_remove: impl Fn(usize, &gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let _profile = crate::dev_profiling::profile_scope("ui.chat.chat_members_dialog.render_fn_1");
    render_with_optional_input(
        theme,
        locale,
        title,
        group_conversation,
        add_member_query,
        members,
        None,
        on_close,
        on_add_query,
        on_add,
        on_remove,
    )
}

/// Native-input variant for parents which own the input entity. This preserves
/// GPUI cursor, selection, clipboard and IME behavior through TeamTextField.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_with_text_field(
    theme: Theme,
    locale: Locale,
    title: &str,
    group_conversation: bool,
    add_member_query: &str,
    members: &[ChatMemberViewModel],
    add_member_input: Entity<TeamTextField>,
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_add_query: impl Fn(&KeyDownEvent, &mut Window, &mut gpui::App) + 'static,
    on_add: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_remove: impl Fn(usize, &gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    render_with_optional_input(
        theme,
        locale,
        title,
        group_conversation,
        add_member_query,
        members,
        Some(add_member_input),
        on_close,
        on_add_query,
        on_add,
        on_remove,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_with_optional_input(
    theme: Theme,
    locale: Locale,
    title: &str,
    group_conversation: bool,
    add_member_query: &str,
    members: &[ChatMemberViewModel],
    add_member_input: Option<Entity<TeamTextField>>,
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_add_query: impl Fn(&KeyDownEvent, &mut Window, &mut gpui::App) + 'static,
    on_add: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_remove: impl Fn(usize, &gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let on_close: Rc<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)> = Rc::new(on_close);
    let on_add_query: Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut gpui::App)> =
        Rc::new(on_add_query);
    let on_add: Rc<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)> = Rc::new(on_add);
    let on_remove: Rc<dyn Fn(usize, &gpui::ClickEvent, &mut Window, &mut gpui::App)> =
        Rc::new(on_remove);
    let close_header = on_close.clone();
    let close_footer = on_close.clone();
    let count = members.len();
    let rows = members.iter().enumerate().map(|(index, member)| {
        let name = localized_member_text(locale, &member.display_name);
        let role = localized_member_text(locale, &member.role);
        let on_remove = on_remove.clone();
        let initials: SharedString = if member.initials.is_empty() {
            "?".into()
        } else {
            member.initials.clone().into()
        };
        div()
            .flex()
            .items_center()
            .h(px(45.))
            .gap(px(9.))
            .child(
                div()
                    .size(px(32.))
                    .rounded_full()
                    .bg(rgb(member.tint))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.))
                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                    .child(initials),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(theme.muted))
                            .child(role),
                    ),
            )
            .when(group_conversation, |element| {
                element.child(
                    div()
                        .id(SharedString::from(format!("chat-member-remove-{index}")))
                        .size(px(28.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(15.))
                        .text_color(rgb(theme.muted))
                        .hover(|style| style.bg(rgb(theme.surface)))
                        .child("−")
                        .cursor_pointer()
                        .on_click(move |event, window, app| on_remove(index, event, window, app)),
                )
            })
    });
    let member_rows = if count == 0 {
        div()
            .flex()
            .items_center()
            .justify_center()
            .h(px(72.))
            .text_size(px(10.))
            .text_color(rgb(theme.muted))
            .child(tr(
                locale,
                "chat-members.empty",
                "Nenhum participante encontrado.",
            ))
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .children(rows)
            .into_any_element()
    };
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(crate::ui::shared::modal_backdrop_color(theme))
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(420.))
                .max_h(px(560.))
                .p(px(20.))
                .gap(px(12.))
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
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_size(px(17.))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child(tr(locale, "chat-members.title", "Participantes")),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .overflow_hidden()
                                        .text_size(px(10.))
                                        .text_color(rgb(theme.muted))
                                        .line_clamp(1)
                                        .child(format!(
                                            "{} · {count} {}",
                                            title,
                                            tr(
                                                locale,
                                                "chat-members.participantsCount",
                                                "participantes"
                                            )
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id("close-chat-members-header")
                                .cursor_pointer()
                                .text_size(px(18.))
                                .text_color(rgb(theme.muted))
                                .child("×")
                                .on_click(move |event, window, app| {
                                    close_header(event, window, app)
                                }),
                        ),
                )
                .child(
                    div()
                        .id("chat-members-list")
                        .max_h(px(280.))
                        .overflow_y_scroll()
                        .child(member_rows),
                )
                .when(group_conversation, |element| {
                    let query = add_member_query.trim();
                    let enabled = !query.is_empty();
                    let query_input = if let Some(input) = add_member_input {
                        input.into_any_element()
                    } else {
                        div()
                            .id("chat-member-add-query")
                            .flex_1()
                            .h(px(34.))
                            .px(px(10.))
                            .rounded(px(5.))
                            .bg(rgb(theme.surface2))
                            .text_size(px(10.))
                            .text_color(rgb(if enabled { theme.text } else { theme.muted }))
                            .flex()
                            .items_center()
                            .child(if enabled {
                                SharedString::from(query.to_owned())
                            } else {
                                tr(
                                    locale,
                                    "chat-members.searchPlaceholder",
                                    "Buscar por nome ou e-mail",
                                )
                            })
                            .on_key_down(move |event, window, app| on_add_query(event, window, app))
                            .into_any_element()
                    };
                    element.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(div().flex_1().child(query_input))
                            .child(
                                div()
                                    .id("chat-member-add")
                                    .px(px(10.))
                                    .py(px(7.))
                                    .rounded(px(5.))
                                    .bg(rgb(if enabled { theme.brand } else { theme.surface2 }))
                                    .text_color(rgb(if enabled {
                                        theme.color_rgb("textOnAccent")
                                    } else {
                                        theme.muted
                                    }))
                                    .text_size(px(10.))
                                    .child(tr(locale, "chat-members.addParticipant", "Adicionar"))
                                    .when(enabled, |button| {
                                        button.cursor_pointer().on_click(
                                            move |event, window, app| on_add(event, window, app),
                                        )
                                    }),
                            ),
                    )
                })
                .when(!group_conversation, |element| {
                    element.child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(theme.muted))
                            .child(read_only_members_text(locale)),
                    )
                })
                .child(
                    div().flex().justify_end().pt(px(6.)).child(
                        div()
                            .id("close-chat-members-footer")
                            .px(px(14.))
                            .py(px(7.))
                            .rounded(px(5.))
                            .bg(rgb(theme.brand))
                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                            .text_size(px(10.))
                            .child(tr(locale, "chat-members.close", "Fechar"))
                            .cursor_pointer()
                            .on_click(move |event, window, app| close_footer(event, window, app)),
                    ),
                ),
        )
}

impl Render for ChatMembersDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.chat_members_dialog.ChatMembersDialog");
        if !self.visible {
            return div().into_any_element();
        }
        let weak_dialog = cx.entity().downgrade();
        let title = self.conversation_title.clone();
        let theme = self.theme;
        let locale = self.locale;
        if self.group_conversation && self.add_member_input.is_none() {
            let weak_input_dialog = weak_dialog.clone();
            let initial_query = self.add_member_query.clone();
            self.add_member_input = Some(cx.new(|field_cx| {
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
                        if let Some(dialog) = weak_input_dialog.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.add_member_query = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("chat-member-add-query")
                .with_font_size(10.)
                .with_line_height(18.)
                .with_horizontal_padding(10.)
            }));
        }
        let add_member_input = self.add_member_input.clone();
        if let Some(input) = &add_member_input {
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
            });
        }
        let close_input = add_member_input.clone();
        let on_close = cx.listener(move |this, _, _, cx| {
            this.visible = false;
            this.add_member_query.clear();
            if let Some(input) = &close_input {
                input.update(cx, |field, field_cx| {
                    field.set_text(String::new(), field_cx)
                });
            }
            cx.notify();
        });
        let on_add_query = cx.listener(|this, event, _, cx| this.edit_add_query(event, cx));
        let on_add = cx.listener(|this, _, _, cx| this.add_member(cx));
        let on_remove =
            move |index: usize, _: &gpui::ClickEvent, _: &mut Window, app: &mut gpui::App| {
                if let Some(entity) = weak_dialog.upgrade() {
                    entity.update(app, |this, cx| {
                        if index < this.members.len() {
                            this.members.remove(index);
                        }
                        cx.notify();
                    });
                }
            };
        if let Some(input) = add_member_input {
            render_with_text_field(
                theme,
                locale,
                &title,
                self.group_conversation,
                &self.add_member_query,
                &self.members,
                input,
                on_close,
                on_add_query,
                on_add,
                on_remove,
            )
            .into_any_element()
        } else {
            render(
                theme,
                locale,
                &title,
                self.group_conversation,
                &self.add_member_query,
                &self.members,
                on_close,
                on_add_query,
                on_add,
                on_remove,
            )
            .into_any_element()
        }
    }
}

fn edit_text(value: &mut String, event: &KeyDownEvent) {
    if event.keystroke.key == "backspace" {
        value.pop();
    } else if event.keystroke.key == "escape" {
        value.clear();
    } else if let Some(character) = event.keystroke.key_char.as_ref() {
        value.push_str(character);
    }
}
