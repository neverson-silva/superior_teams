use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::Theme,
};
use gpui::{Context, Entity, FocusHandle, Render, SharedString, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

use super::team_text_field::TeamTextField;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamTagViewModel {
    pub tag_id: String,
    pub team_name: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamTagMemberViewModel {
    pub tag_id: String,
    pub team_name: String,
    pub display_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamTagPersonViewModel {
    pub team_name: String,
    pub display_name: String,
    pub role: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamTagIntent {
    Created {
        tag: TeamTagViewModel,
        members: Vec<String>,
    },
    Renamed {
        tag_id: String,
        name: String,
    },
    Removed {
        tag_id: String,
    },
    MemberRemoved {
        tag_id: String,
        display_name: String,
    },
}

type IntentHandler = Rc<dyn Fn(TeamTagIntent)>;

pub struct TeamTagsDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub team_name: String,
    pub archived: bool,
    pub query: String,
    pub new_tag_name: String,
    pub edit_tag_name: String,
    pub visible: bool,
    pub tags: Vec<TeamTagViewModel>,
    pub tag_members: Vec<TeamTagMemberViewModel>,
    pub team_members: Vec<TeamTagPersonViewModel>,
    pub selected_tag_id: Option<String>,
    pub selected_user_names: Vec<String>,
    pub pending_remove_member: Option<String>,
    pub confirm_delete_tag: bool,
    pub notice: Option<String>,
    pub last_intent: Option<TeamTagIntent>,
    member_filter_input: Option<Entity<TeamTextField>>,
    new_tag_input: Option<Entity<TeamTextField>>,
    edit_tag_input: Option<Entity<TeamTextField>>,
    next_tag_id: u64,
    action_handler: Option<IntentHandler>,
    focus_handle: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    was_visible: bool,
}

impl TeamTagsDialog {
    pub fn new(theme: Theme, locale: Locale, team: impl Into<String>) -> Self {
        Self {
            theme,
            locale,
            team_name: team.into(),
            archived: false,
            query: String::new(),
            new_tag_name: String::new(),
            edit_tag_name: String::new(),
            visible: false,
            tags: demo_tags(),
            tag_members: demo_tag_members(),
            team_members: demo_people(),
            selected_tag_id: None,
            selected_user_names: Vec::new(),
            pending_remove_member: None,
            confirm_delete_tag: false,
            notice: None,
            last_intent: None,
            member_filter_input: None,
            new_tag_input: None,
            edit_tag_input: None,
            next_tag_id: 1,
            action_handler: None,
            focus_handle: None,
            previous_focus: None,
            was_visible: false,
        }
    }

    pub fn open(&mut self) {
        self.visible = true;
        self.query.clear();
        self.new_tag_name.clear();
        self.selected_user_names.clear();
        self.pending_remove_member = None;
        self.confirm_delete_tag = false;
        self.notice = None;
        self.choose_initial_tag();
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.selected_user_names.clear();
        self.pending_remove_member = None;
        self.confirm_delete_tag = false;
    }

    pub fn set_tags(&mut self, tags: Vec<TeamTagViewModel>) {
        self.tags = tags;
        if self
            .selected_tag_id
            .as_ref()
            .is_some_and(|id| !self.tags.iter().any(|tag| &tag.tag_id == id))
        {
            self.selected_tag_id = None;
        }
    }

    /// Replace the shared team tag projection and notify the mounted dialog.
    pub fn replace_tags(&mut self, tags: Vec<TeamTagViewModel>, cx: &mut Context<Self>) {
        self.set_tags(tags);
        self.choose_initial_tag();
        cx.notify();
    }

    pub fn set_tag_members(&mut self, members: Vec<TeamTagMemberViewModel>) {
        self.tag_members = members;
    }

    pub fn replace_tag_members(
        &mut self,
        members: Vec<TeamTagMemberViewModel>,
        cx: &mut Context<Self>,
    ) {
        self.set_tag_members(members);
        cx.notify();
    }

    pub fn set_team_members(&mut self, members: Vec<TeamTagPersonViewModel>) {
        self.team_members = members;
    }

    pub fn replace_team_members(
        &mut self,
        members: Vec<TeamTagPersonViewModel>,
        cx: &mut Context<Self>,
    ) {
        self.set_team_members(members);
        cx.notify();
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(TeamTagIntent) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    fn emit(&mut self, intent: TeamTagIntent, cx: &mut Context<Self>) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.action_handler {
            handler(intent);
        }
        cx.notify();
    }

    fn selected_tag(&self) -> Option<&TeamTagViewModel> {
        let id = self.selected_tag_id.as_deref()?;
        self.tags
            .iter()
            .find(|tag| tag.tag_id == id && tag.team_name == self.team_name)
    }

    fn team_tags(&self) -> Vec<TeamTagViewModel> {
        self.tags
            .iter()
            .filter(|tag| tag.team_name == self.team_name)
            .cloned()
            .collect()
    }

    fn current_tag_members(&self) -> Vec<TeamTagMemberViewModel> {
        let Some(tag_id) = self.selected_tag_id.as_deref() else {
            return Vec::new();
        };
        self.tag_members
            .iter()
            .filter(|member| member.tag_id == tag_id)
            .cloned()
            .collect()
    }

    fn filtered_people(&self) -> Vec<TeamTagPersonViewModel> {
        let query = self.query.trim().to_lowercase();
        self.team_members
            .iter()
            .filter(|person| {
                person.team_name == self.team_name
                    && person.display_name.to_lowercase().contains(&query)
            })
            .cloned()
            .collect()
    }

    fn choose_initial_tag(&mut self) {
        let selected_is_valid = self.selected_tag_id.as_ref().is_some_and(|id| {
            self.tags
                .iter()
                .any(|tag| tag.team_name == self.team_name && &tag.tag_id == id)
        });
        if !selected_is_valid {
            self.selected_tag_id = self
                .tags
                .iter()
                .find(|tag| tag.team_name == self.team_name)
                .map(|tag| tag.tag_id.clone());
        }
        self.edit_tag_name = self
            .selected_tag()
            .map_or_else(String::new, |tag| tag.name.clone());
    }

    fn toggle_person(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.archived {
            return;
        }
        if let Some(index) = self
            .selected_user_names
            .iter()
            .position(|selected| selected == name)
        {
            self.selected_user_names.remove(index);
        } else if self.selected_user_names.len() < 25 {
            self.selected_user_names.push(name.to_owned());
        }
        cx.notify();
    }

    fn create_tag(&mut self, cx: &mut Context<Self>) {
        let name = self.new_tag_name.trim().to_owned();
        if self.archived || name.is_empty() || self.selected_user_names.is_empty() {
            return;
        }
        if self.tags.iter().any(|tag| {
            tag.team_name == self.team_name && tag.name.to_lowercase() == name.to_lowercase()
        }) {
            self.notice = Some(local_text(
                self.locale,
                "Já existe uma tag com esse nome.",
                "A tag with this name already exists.",
                "Ya existe una etiqueta con este nombre.",
                "Une étiquette portant ce nom existe déjà.",
            ));
            cx.notify();
            return;
        }
        let tag_id = loop {
            let id = format!("tag-local-{}", self.next_tag_id);
            self.next_tag_id += 1;
            if !self.tags.iter().any(|tag| tag.tag_id == id) {
                break id;
            }
        };
        let tag = TeamTagViewModel {
            tag_id,
            team_name: self.team_name.clone(),
            name,
        };
        let members = self.selected_user_names.clone();
        for display_name in &members {
            self.tag_members.push(TeamTagMemberViewModel {
                tag_id: tag.tag_id.clone(),
                team_name: self.team_name.clone(),
                display_name: display_name.clone(),
            });
        }
        self.tags.push(tag.clone());
        self.selected_tag_id = Some(tag.tag_id.clone());
        self.edit_tag_name = tag.name.clone();
        self.new_tag_name.clear();
        self.selected_user_names.clear();
        self.notice = None;
        self.emit(TeamTagIntent::Created { tag, members }, cx);
    }

    fn save_tag_name(&mut self, cx: &mut Context<Self>) {
        if self.archived {
            return;
        }
        let Some(tag_id) = self.selected_tag_id.clone() else {
            return;
        };
        let name = self.edit_tag_name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        if self.tags.iter().any(|tag| {
            tag.team_name == self.team_name
                && tag.tag_id != tag_id
                && tag.name.to_lowercase() == name.to_lowercase()
        }) {
            self.notice = Some(local_text(
                self.locale,
                "Já existe uma tag com esse nome.",
                "A tag with this name already exists.",
                "Ya existe una etiqueta con este nombre.",
                "Une étiquette portant ce nom existe déjà.",
            ));
            cx.notify();
            return;
        }
        if let Some(tag) = self.tags.iter_mut().find(|tag| tag.tag_id == tag_id) {
            tag.name = name.clone();
        }
        self.notice = None;
        self.emit(TeamTagIntent::Renamed { tag_id, name }, cx);
    }

    fn remove_selected_tag(&mut self, cx: &mut Context<Self>) {
        if self.archived {
            return;
        }
        let Some(tag_id) = self.selected_tag_id.clone() else {
            return;
        };
        self.tags.retain(|tag| tag.tag_id != tag_id);
        self.tag_members.retain(|member| member.tag_id != tag_id);
        self.selected_tag_id = self
            .tags
            .iter()
            .find(|tag| tag.team_name == self.team_name)
            .map(|tag| tag.tag_id.clone());
        self.edit_tag_name = self
            .selected_tag()
            .map_or_else(String::new, |tag| tag.name.clone());
        self.confirm_delete_tag = false;
        self.pending_remove_member = None;
        self.emit(TeamTagIntent::Removed { tag_id }, cx);
    }

    fn remove_tag_member(&mut self, display_name: &str, cx: &mut Context<Self>) {
        if self.archived {
            return;
        }
        let Some(tag_id) = self.selected_tag_id.clone() else {
            return;
        };
        self.tag_members
            .retain(|member| !(member.tag_id == tag_id && member.display_name == display_name));
        self.pending_remove_member = None;
        self.emit(
            TeamTagIntent::MemberRemoved {
                tag_id,
                display_name: display_name.to_owned(),
            },
            cx,
        );
    }
}

impl Render for TeamTagsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            if self.was_visible {
                if let (Some(focus), Some(previous)) =
                    (&self.focus_handle, self.previous_focus.take())
                {
                    if focus.contains_focused(window, cx) {
                        window.focus(&previous, cx);
                    }
                }
                self.was_visible = false;
            }
            return div().into_any_element();
        }
        let focus = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if !self.was_visible {
            self.previous_focus = window.focused(cx);
            window.focus(&focus, cx);
        }
        self.was_visible = true;
        let theme = self.theme;
        let locale = self.locale;
        let weak_self = cx.entity().downgrade();
        if self.member_filter_input.is_none() {
            let weak = weak_self.clone();
            let enabled = !self.archived;
            self.member_filter_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "team-tags.filterMembers",
                    "Filtrar membros da equipe",
                    String::new(),
                    None,
                    30.,
                    rgb(theme.surface2),
                    theme.line,
                    enabled,
                    move |text, app| {
                        if let Some(dialog) = weak.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.query = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("team-tags-member-filter")
            }));
        }
        if self.new_tag_input.is_none() {
            let weak = weak_self.clone();
            let enabled = !self.archived;
            self.new_tag_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "team-tags.nameLimit",
                    "Nome (até 40 caracteres)",
                    String::new(),
                    Some(40),
                    30.,
                    rgb(theme.surface2),
                    theme.line,
                    enabled,
                    move |text, app| {
                        if let Some(dialog) = weak.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.new_tag_name = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("team-tags-new-name")
            }));
        }
        if self.edit_tag_input.is_none() {
            let weak = weak_self.clone();
            let enabled = !self.archived;
            let initial = self.edit_tag_name.clone();
            self.edit_tag_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "team-tags.tagName",
                    "Nome da tag",
                    initial,
                    Some(40),
                    30.,
                    rgb(theme.surface2),
                    theme.line,
                    enabled,
                    move |text, app| {
                        if let Some(dialog) = weak.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.edit_tag_name = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("team-tags-tag-name")
            }));
        }
        let member_filter_input = self.member_filter_input.as_ref().unwrap().clone();
        let query = self.query.clone();
        member_filter_input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.surface2), theme.line, field_cx);
            field.set_text(query, field_cx);
            field.configure(!self.archived, None, None, field_cx);
        });
        let new_tag_input = self.new_tag_input.as_ref().unwrap().clone();
        let new_tag_name = self.new_tag_name.clone();
        new_tag_input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.surface2), theme.line, field_cx);
            field.set_text(new_tag_name, field_cx);
            field.configure(!self.archived, Some(40), None, field_cx);
        });
        let edit_tag_input = self.edit_tag_input.as_ref().unwrap().clone();
        let edit_tag_name = self.edit_tag_name.clone();
        edit_tag_input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.surface2), theme.line, field_cx);
            field.set_text(edit_tag_name, field_cx);
            field.configure(!self.archived, Some(40), None, field_cx);
        });
        let tags = self.team_tags();
        let people = self.filtered_people();
        let selected_tag = self.selected_tag().cloned();
        let selected_members = self.current_tag_members();
        let team_tag_count = tags.len();
        let selected_count = self.selected_user_names.len();
        let rows = tags.iter().map(|tag| {
            let id = tag.tag_id.clone();
            let name = tag.name.clone();
            let count = self
                .tag_members
                .iter()
                .filter(|member| member.tag_id == id)
                .count();
            let selected = self.selected_tag_id.as_deref() == Some(id.as_str());
            div()
                .id(SharedString::from(format!("team-tag-row-{id}")))
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(7.))
                .h(px(40.))
                .rounded(px(5.))
                .bg(rgb(if selected {
                    theme.surface2
                } else {
                    theme.surface
                }))
                .cursor_pointer()
                .child(fluent_icon("TagRegular", "brand", 14.0))
                .child(div().flex_1().text_size(px(9.)).child(name.clone()))
                .child(
                    div()
                        .text_size(px(8.))
                        .text_color(rgb(theme.muted))
                        .child(count.to_string()),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_tag_id = Some(id.clone());
                    this.edit_tag_name = name.clone();
                    this.pending_remove_member = None;
                    this.confirm_delete_tag = false;
                    this.notice = None;
                    cx.notify();
                }))
        });
        let member_rows = selected_members.iter().map(|member| {
            let name = member.display_name.clone();
            let tooltip_name = name.clone();
            let cancel_name = name.clone();
            let pending = self.pending_remove_member.as_deref() == Some(name.as_str());
            let show_remove_button = self.pending_remove_member.is_none() || pending;
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(32.))
                .child(div().flex_1().text_size(px(9.)).child(name.clone()))
                .when(show_remove_button, |row| {
                    row.child(
                        div()
                            .id(SharedString::from(format!("team-tag-member-remove-{name}")))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(px(4.))
                            .text_size(px(8.))
                            .text_color(rgb(if self.archived {
                                theme.muted2
                            } else {
                                theme.danger
                            }))
                            .child(if pending {
                                tr(locale, "team-tags.confirm", "Confirmar")
                            } else {
                                "−".into()
                            })
                            .tooltip(move |_, cx| {
                                let tooltip =
                                    tr(locale, "team-tags.removePerson", "Remover {name} da tag")
                                        .to_string()
                                        .replace("{name}", &tooltip_name);
                                cx.new(|_| StyledToolTip::new(theme, tooltip)).into()
                            })
                            .when(!self.archived, |button| {
                                button.cursor_pointer().on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if this.pending_remove_member.as_deref()
                                            == Some(name.as_str())
                                        {
                                            this.remove_tag_member(&name, cx);
                                        } else {
                                            this.pending_remove_member = Some(name.clone());
                                            cx.notify();
                                        }
                                    },
                                ))
                            }),
                    )
                })
                .when(pending, |row| {
                    row.child(
                        div()
                            .id(SharedString::from(format!(
                                "team-tag-member-cancel-{cancel_name}"
                            )))
                            .px(px(5.))
                            .py(px(3.))
                            .text_size(px(8.))
                            .text_color(rgb(theme.muted))
                            .cursor_pointer()
                            .child(tr(locale, "team-tags.cancel", "Cancelar"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pending_remove_member = None;
                                cx.notify();
                            })),
                    )
                })
        });
        let people_rows = people.iter().map(|person| {
            let name = person.display_name.clone();
            let checked = self.selected_user_names.contains(&name);
            let enabled = !self.archived && (checked || selected_count < 25);
            div()
                .id(SharedString::from(format!("team-tag-person-{name}")))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(31.))
                .opacity(if enabled { 1. } else { 0.55 })
                .child(
                    div()
                        .size(px(15.))
                        .rounded(px(2.))
                        .border_1()
                        .border_color(rgb(if checked { theme.brand } else { theme.line }))
                        .bg(rgb(if checked { theme.brand } else { theme.surface }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .text_color(rgb(0xffffff))
                        .child(if checked { "✓" } else { "" }),
                )
                .child(div().flex_1().text_size(px(9.)).child(name.clone()))
                .child(
                    div()
                        .text_size(px(8.))
                        .text_color(rgb(theme.muted))
                        .child(person.role.clone()),
                )
                .when(enabled, |row| {
                    row.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_person(&name, cx)))
                })
        });
        let tag_visible = selected_tag.is_some();
        let selected_tag_title = selected_tag
            .as_ref()
            .map_or_else(String::new, |tag| tag.name.clone());
        let new_tag_name = self.new_tag_name.clone();
        let edit_tag_name = self.edit_tag_name.clone();
        let archived = self.archived;
        let can_create = !archived && !new_tag_name.trim().is_empty() && selected_count > 0;
        div().track_focus(&focus).absolute().inset_0().flex().items_center().justify_center().bg(gpui::rgba(0x00000099))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.close();
                    cx.notify();
                }
            }))
            .child(div().flex().flex_col().w(px(760.)).h(px(620.)).max_h(px(740.)).p(px(17.)).gap(px(8.))
                .rounded(px(9.)).border_1().border_color(rgb(theme.line)).bg(rgb(theme.surface))
                .child(div().flex().items_center().justify_between()
                    .child(div().flex().flex_col().child(div().text_size(px(14.)).font_weight(gpui::FontWeight::BOLD).child(tr(locale, "team-tags.title", "Tags da equipe")))
                        .child(div().text_size(px(9.)).text_color(rgb(theme.muted)).child(self.team_name.clone())))
                    .child(div().id("team-tags-close").px(px(7.)).text_size(px(17.)).text_color(rgb(theme.muted)).cursor_pointer().child("×")
                        .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(theme, tr(locale, "team-tags.close", "Fechar"))).into())
                        .on_click(cx.listener(|this, _, _, cx| { this.close(); cx.notify(); }))))
                .child(div().flex().flex_1().min_h(px(0.)).gap(px(12.))
                    .child(div().flex().flex_col().flex_1().min_w(px(0.)).gap(px(6.))
                        .child(div().flex().items_center().justify_between()
                            .child(div().flex_1().text_size(px(10.)).font_weight(gpui::FontWeight::BOLD)
                                .child(tr(locale, "team-tags.existing", "Tags existentes ({count})").to_string().replace("{count}", &team_tag_count.to_string())))
                            .child(div().id("team-tags-refresh").px(px(5.)).text_color(rgb(theme.muted)).cursor_pointer().child("↻")
                            .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(theme, tr(locale, "team-tags.refreshAria", "Atualizar tags"))).into())
                            .on_click(cx.listener(|this, _, _, cx| { this.notice = Some(local_text(this.locale, "As tags locais estão atualizadas.", "Local tags are up to date.", "Las etiquetas locales están actualizadas.", "Les étiquettes locales sont à jour.")); cx.notify(); }))))
                        .child(div().id("team-tags-list").flex().flex_col().gap(px(2.)).max_h(px(180.)).overflow_y_scroll().children(rows))
                        .child(div().flex().flex_col().flex_1().min_h(px(0.)).gap(px(6.)).p(px(8.)).rounded(px(6.)).border_1().border_color(rgb(theme.line)).bg(rgb(theme.background))
                            .when(tag_visible, |panel| panel
                                .child(div().flex().gap(px(5.))
                                    .child(edit_tag_input.clone().into_any_element())
                                    .child(action_button(theme, "team-tags-save-name", tr(locale, "team-tags.saveName", "Salvar nome"), !archived && !edit_tag_name.trim().is_empty(), cx.listener(|this, _, _, cx| this.save_tag_name(cx)))))
                                .child(div().flex().items_center().justify_between().child(div().text_size(px(9.)).font_weight(gpui::FontWeight::BOLD)
                                    .child(tr(locale, "team-tags.tagMembers", "Membros da tag ({count})").to_string().replace("{count}", &selected_members.len().to_string())))
                                    .child(action_button(theme, "team-tags-delete", tr(locale, "team-tags.deleteTag", "Excluir tag"), !archived, cx.listener(|this, _, _, cx| { this.confirm_delete_tag = true; cx.notify(); }))))
                                .when(self.confirm_delete_tag, |panel| panel
                                    .child(div().text_size(px(8.)).text_color(rgb(theme.danger)).child(tr(locale, "team-tags.permanentDelete", "Exclusão permanente.")))
                                    .child(div().flex().gap(px(5.))
                                        .child(action_button(theme, "team-tags-delete-confirm", tr(locale, "team-tags.confirm", "Confirmar"), true, cx.listener(|this, _, _, cx| this.remove_selected_tag(cx))))
                                        .child(action_button(theme, "team-tags-delete-cancel", tr(locale, "team-tags.cancel", "Cancelar"), true, cx.listener(|this, _, _, cx| { this.confirm_delete_tag = false; cx.notify(); })))))
                                .child(div().id("team-tag-member-list").flex().flex_col().flex_1().min_h(px(0.)).gap(px(2.)).overflow_y_scroll().children(member_rows)
                                    .when(selected_members.is_empty(), |list| list.child(note(theme, tr(locale, "team-tags.noPeople", "Nenhuma pessoa nesta tag.")))))
                                .when(archived, |panel| panel.child(note(theme, tr(locale, "team-tags.archivedReadOnly", "Tags de equipes arquivadas estão em modo de leitura."))))
                                .child(note(theme, tr(locale, "team-tags.addExistingUnsupported", "A inclusão de pessoas é definida ao criar a tag."))))
                            .when(!tag_visible, |panel| panel.child(note(theme, tr(locale, "team-tags.noTags", "Esta equipe ainda não tem tags.")))))
                    )
                    .child(div().w(px(1.)).bg(rgb(theme.line)))
                    .child(div().flex().flex_col().flex_1().min_w(px(0.)).gap(px(6.))
                        .child(div().text_size(px(11.)).font_weight(gpui::FontWeight::BOLD).child(tr(locale, "team-tags.create", "Criar tag")))
                        .child(new_tag_input.clone().into_any_element())
                        .child(member_filter_input.clone().into_any_element())
                        .child(div().flex().items_center().justify_between().child(note(theme, tr(locale, "team-tags.createLimit", "Até 25 membros podem ser adicionados a uma tag."))).child(div().text_size(px(8.)).text_color(rgb(theme.muted)).child(format!("{selected_count}/25"))))
                        .child(div().id("team-tag-create-people-list").flex().flex_col().flex_1().min_h(px(0.)).gap(px(1.)).overflow_y_scroll().children(people_rows)
                            .when(people.is_empty(), |list| list.child(note(theme, tr(locale, "team-tags.noMembers", "Nenhum membro disponível neste resultado.")))))
                        .child(note(theme, local_text(locale, "Selecione pelo menos uma pessoa para a nova tag.", "Select at least one person for the new tag.", "Selecciona al menos una persona para la nueva etiqueta.", "Sélectionnez au moins une personne pour la nouvelle étiquette.")))
                        .when(archived, |panel| panel.child(note(theme, tr(locale, "team-tags.archivedReadOnly", "Tags de equipes arquivadas estão em modo de leitura."))))
                        .when(self.notice.is_some(), |panel| panel.child(div().text_size(px(8.)).text_color(rgb(theme.danger)).child(self.notice.clone().unwrap_or_default())))
                        .child(action_button(theme, "team-tags-create-submit", tr(locale, "team-tags.create", "Criar tag"), can_create, cx.listener(|this, _, _, cx| this.create_tag(cx))))
                    )
                )
                .when(!tag_visible && !selected_tag_title.is_empty(), |panel| panel.child(note(theme, selected_tag_title)))
                .child(div().flex().justify_end().pt(px(3.))
                    .child(action_button(theme, "team-tags-close-footer", tr(locale, "team-members.close", "Fechar"), true, cx.listener(|this, _, _, cx| { this.close(); cx.notify(); }))))
            ).into_any_element()
    }
}

fn demo_tags() -> Vec<TeamTagViewModel> {
    [
        ("dev-backend", "Devs Sem Líderes", "Backend"),
        ("dev-platform", "Devs Sem Líderes", "Plataforma"),
        ("dev-oncall", "Devs Sem Líderes", "On-call"),
        ("product-design", "Produto", "Design"),
        ("cx-support", "Experiência do Cliente", "Suporte"),
    ]
    .into_iter()
    .map(|(tag_id, team_name, name)| TeamTagViewModel {
        tag_id: tag_id.into(),
        team_name: team_name.into(),
        name: name.into(),
    })
    .collect()
}

fn demo_tag_members() -> Vec<TeamTagMemberViewModel> {
    [
        ("dev-backend", "Devs Sem Líderes", "Robert Frederico"),
        ("dev-backend", "Devs Sem Líderes", "Rafael Ozelin"),
        ("dev-platform", "Devs Sem Líderes", "Natan de Souza Costa"),
        ("dev-oncall", "Devs Sem Líderes", "Neverson Bento"),
        ("product-design", "Produto", "Camila Silva Nunes"),
        ("cx-support", "Experiência do Cliente", "Vitor Hugo Arthuzo"),
    ]
    .into_iter()
    .map(|(tag_id, team_name, display_name)| TeamTagMemberViewModel {
        tag_id: tag_id.into(),
        team_name: team_name.into(),
        display_name: display_name.into(),
    })
    .collect()
}

fn demo_people() -> Vec<TeamTagPersonViewModel> {
    [
        ("Devs Sem Líderes", "Neverson Bento", "Proprietário"),
        ("Devs Sem Líderes", "Robert Frederico", "Membro"),
        ("Devs Sem Líderes", "Rafael Ozelin", "Membro"),
        ("Devs Sem Líderes", "Camila Silva Nunes", "Membro"),
        ("Produto", "Neverson Bento", "Proprietário"),
        ("Produto", "Camila Silva Nunes", "Membro"),
        ("Produto", "Robert Frederico", "Membro"),
        ("Experiência do Cliente", "Neverson Bento", "Proprietário"),
        ("Experiência do Cliente", "Vitor Hugo Arthuzo", "Membro"),
        ("Experiência do Cliente", "Natan de Souza Costa", "Membro"),
    ]
    .into_iter()
    .map(|(team_name, display_name, role)| TeamTagPersonViewModel {
        team_name: team_name.into(),
        display_name: display_name.into(),
        role: role.into(),
    })
    .collect()
}

fn local_text(locale: Locale, pt: &str, en: &str, es: &str, fr: &str) -> String {
    let locale = if locale == Locale::System {
        Locale::from_system()
    } else {
        locale
    };
    match locale {
        Locale::EnUs => en,
        Locale::Es => es,
        Locale::Fr => fr,
        _ => pt,
    }
    .to_owned()
}
fn note(theme: Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(8.))
        .text_color(rgb(theme.muted))
        .child(text.into())
}
fn action_button(
    theme: Theme,
    id: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(8.))
        .py(px(5.))
        .rounded(px(4.))
        .bg(rgb(if enabled { theme.brand } else { theme.surface2 }))
        .text_color(rgb(if enabled { 0xffffff } else { theme.muted }))
        .text_size(px(8.))
        .child(label.into())
        .when(enabled, |button| button.cursor_pointer().on_click(on_click))
}
