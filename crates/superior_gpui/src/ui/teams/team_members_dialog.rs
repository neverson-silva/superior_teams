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
pub struct TeamMemberViewModel {
    pub team_name: String,
    pub channel_name: String,
    pub display_name: String,
    pub role: String,
    pub initials: String,
    pub tint: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryPersonViewModel {
    pub display_name: String,
    pub role: String,
    pub initials: String,
    pub tint: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamMemberIntent {
    Added(TeamMemberViewModel),
    InvitedGuest(String),
    Removed {
        display_name: String,
        channel_name: String,
    },
    PromotedOwner {
        display_name: String,
        channel_name: String,
    },
}

type IntentHandler = Rc<dyn Fn(TeamMemberIntent)>;

pub struct TeamMembersDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub team_name: String,
    pub channel_name: String,
    /// Search text for the current member list (kept as `query` for shell compatibility).
    pub query: String,
    pub directory_query: String,
    pub mode: String,
    pub membership_type: String,
    pub archived: bool,
    pub visible: bool,
    pub show_linked_teams: bool,
    pub pending_remove: Option<String>,
    pub pending_owner: Option<String>,
    pub guest_invite_target: Option<String>,
    pub notice: Option<String>,
    pub members: Vec<TeamMemberViewModel>,
    pub directory_people: Vec<DirectoryPersonViewModel>,
    pub last_intent: Option<TeamMemberIntent>,
    member_search_input: Option<Entity<TeamTextField>>,
    directory_search_input: Option<Entity<TeamTextField>>,
    action_handler: Option<IntentHandler>,
    focus_handle: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    was_visible: bool,
}

impl TeamMembersDialog {
    pub fn new(theme: Theme, locale: Locale, team: impl Into<String>) -> Self {
        let team_name = team.into();
        Self {
            theme,
            locale,
            team_name: team_name.clone(),
            channel_name: String::new(),
            query: String::new(),
            directory_query: String::new(),
            mode: "team".into(),
            membership_type: "standard".into(),
            archived: false,
            visible: false,
            show_linked_teams: false,
            pending_remove: None,
            pending_owner: None,
            guest_invite_target: None,
            notice: None,
            members: demo_members(),
            directory_people: demo_directory(),
            last_intent: None,
            member_search_input: None,
            directory_search_input: None,
            action_handler: None,
            focus_handle: None,
            previous_focus: None,
            was_visible: false,
        }
    }

    pub fn open(&mut self) {
        self.visible = true;
        self.query.clear();
        self.directory_query.clear();
        self.pending_remove = None;
        self.pending_owner = None;
        self.guest_invite_target = None;
        self.notice = None;
        self.show_linked_teams = false;
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.query.clear();
        self.directory_query.clear();
        self.pending_remove = None;
        self.pending_owner = None;
        self.guest_invite_target = None;
        self.notice = None;
        self.show_linked_teams = false;
    }

    pub fn set_scope(
        &mut self,
        mode: impl Into<String>,
        channel_name: impl Into<String>,
        membership_type: impl Into<String>,
        archived: bool,
    ) {
        self.mode = mode.into();
        self.channel_name = channel_name.into();
        self.membership_type = membership_type.into();
        self.archived = archived;
    }

    pub fn set_members(&mut self, members: Vec<TeamMemberViewModel>) {
        self.members = members;
    }

    /// Replace the shared team/channel member projection and notify the mounted dialog.
    pub fn replace_members(&mut self, members: Vec<TeamMemberViewModel>, cx: &mut Context<Self>) {
        self.set_members(members);
        cx.notify();
    }

    pub fn set_directory_people(&mut self, people: Vec<DirectoryPersonViewModel>) {
        self.directory_people = people;
    }

    pub fn replace_directory_people(
        &mut self,
        people: Vec<DirectoryPersonViewModel>,
        cx: &mut Context<Self>,
    ) {
        self.set_directory_people(people);
        cx.notify();
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(TeamMemberIntent) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    pub fn can_manage(&self) -> bool {
        if self.archived {
            return false;
        }
        self.mode == "team" || self.membership_type != "standard"
    }

    pub fn allow_manual_upn(&self) -> bool {
        self.mode == "team" || self.membership_type == "shared"
    }

    fn in_scope(&self, member: &TeamMemberViewModel) -> bool {
        member_in_scope(
            &self.team_name,
            &self.mode,
            &self.membership_type,
            &self.channel_name,
            member,
        )
    }

    fn visible_members(&self) -> Vec<TeamMemberViewModel> {
        let needle = self.query.trim().to_lowercase();
        self.members
            .iter()
            .filter(|member| {
                self.in_scope(member)
                    && (needle.is_empty() || member.display_name.to_lowercase().contains(&needle))
            })
            .cloned()
            .collect()
    }

    fn already_member(&self, display_name: &str) -> bool {
        self.members.iter().any(|member| {
            self.in_scope(member)
                && member.display_name.to_lowercase() == display_name.to_lowercase()
        })
    }

    fn emit(&mut self, intent: TeamMemberIntent, cx: &mut Context<Self>) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.action_handler {
            handler(intent);
        }
        cx.notify();
    }

    fn add_person(&mut self, person: DirectoryPersonViewModel, cx: &mut Context<Self>) {
        if self.already_member(&person.display_name) {
            self.notice =
                Some(tr(self.locale, "team-members.alreadyMember", "Já é membro").to_string());
            cx.notify();
            return;
        }
        if !self.can_manage() {
            return;
        }
        let member = TeamMemberViewModel {
            team_name: self.team_name.clone(),
            channel_name: if self.mode == "team" {
                String::new()
            } else {
                self.channel_name.clone()
            },
            display_name: person.display_name,
            role: "Membro".into(),
            initials: person.initials,
            tint: person.tint,
        };
        self.members.push(member.clone());
        self.directory_query.clear();
        self.guest_invite_target = None;
        self.notice = Some(
            tr(
                self.locale,
                "team-members.localAdded",
                "Adicionado à demonstração local.",
            )
            .to_string(),
        );
        self.emit(TeamMemberIntent::Added(member), cx);
    }

    fn add_manual_upn(&mut self, cx: &mut Context<Self>) {
        let upn = self.directory_query.trim();
        if !is_valid_upn(upn) || !self.allow_manual_upn() {
            self.notice = Some(
                tr(
                    self.locale,
                    "team-members.invalidUpn",
                    "Informe um UPN válido.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        let display_name = upn.split('@').next().unwrap_or_default().to_owned();
        let initials = display_name
            .split(|character: char| matches!(character, '.' | '_' | '-'))
            .filter_map(|part| part.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase();
        self.add_person(
            DirectoryPersonViewModel {
                display_name,
                role: tr(
                    self.locale,
                    "team-members.manualPerson",
                    "Membro adicionado por UPN",
                )
                .to_string(),
                initials,
                tint: 0x7772b4,
            },
            cx,
        );
    }

    fn invite_guest(&mut self, cx: &mut Context<Self>) {
        let email = self.directory_query.trim().to_owned();
        if self.mode != "team" || !is_valid_upn(&email) {
            return;
        }
        let display_name = email.split('@').next().unwrap_or_default().to_owned();
        let initials = display_name
            .chars()
            .take(2)
            .collect::<String>()
            .to_uppercase();
        let member = TeamMemberViewModel {
            team_name: self.team_name.clone(),
            channel_name: String::new(),
            display_name,
            role: "Guest".into(),
            initials,
            tint: 0x7772b4,
        };
        self.members.push(member);
        self.guest_invite_target = None;
        self.directory_query.clear();
        self.notice = Some(local_text(
            self.locale,
            "Convite simulado localmente.",
            "Invite simulated locally.",
            "Invitación simulada localmente.",
            "Invitation simulée localement.",
        ));
        self.emit(TeamMemberIntent::InvitedGuest(email), cx);
    }

    fn promote_owner(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.can_manage() {
            return;
        }
        let team_name = self.team_name.clone();
        let mode = self.mode.clone();
        let membership_type = self.membership_type.clone();
        let channel_name = self.channel_name.clone();
        for member in &mut self.members {
            if member_in_scope(&team_name, &mode, &membership_type, &channel_name, member)
                && is_owner(&member.role)
            {
                member.role = "Membro".into();
            }
        }
        if let Some(member) = self.members.iter_mut().find(|member| {
            member_in_scope(&team_name, &mode, &membership_type, &channel_name, member)
                && member.display_name.eq_ignore_ascii_case(name)
        }) {
            member.role = "Proprietário".into();
        }
        self.pending_owner = None;
        self.notice = Some(local_text(
            self.locale,
            "Proprietário atualizado nesta demonstração local.",
            "Owner updated in the local demo.",
            "Propietario actualizado en la demostración local.",
            "Propriétaire mis à jour dans la démo locale.",
        ));
        self.emit(
            TeamMemberIntent::PromotedOwner {
                display_name: name.to_owned(),
                channel_name: if self.mode == "team" {
                    String::new()
                } else {
                    self.channel_name.clone()
                },
            },
            cx,
        );
    }

    fn remove_member(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.can_manage() {
            return;
        }
        let channel_name = if self.mode == "team" {
            String::new()
        } else {
            self.channel_name.clone()
        };
        let team_name = self.team_name.clone();
        let mode = self.mode.clone();
        let membership_type = self.membership_type.clone();
        self.members.retain(|member| {
            !(member_in_scope(&team_name, &mode, &membership_type, &channel_name, member)
                && member.display_name.eq_ignore_ascii_case(name)
                && !is_owner(&member.role))
        });
        self.pending_remove = None;
        self.notice = Some(local_text(
            self.locale,
            "Acesso removido nesta demonstração.",
            "Access removed in this demo.",
            "Acceso eliminado en esta demostración.",
            "Accès supprimé dans cette démo.",
        ));
        self.emit(
            TeamMemberIntent::Removed {
                display_name: name.to_owned(),
                channel_name,
            },
            cx,
        );
    }
}

impl Render for TeamMembersDialog {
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
        if self.member_search_input.is_none() {
            let weak = weak_self.clone();
            self.member_search_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "team-members.searchMember",
                    "Buscar membro",
                    String::new(),
                    None,
                    32.,
                    rgb(theme.surface2),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(dialog) = weak.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.query = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("team-members-filter")
            }));
        }
        if self.directory_search_input.is_none() {
            let weak = weak_self.clone();
            let placeholder = if self.mode == "team" {
                tr(
                    locale,
                    "team-members.searchTeam",
                    "Buscar pessoas para adicionar à equipe",
                )
            } else {
                tr(
                    locale,
                    "team-members.searchChannel",
                    "Buscar pessoas para adicionar ao canal",
                )
            };
            self.directory_search_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "team-members.searchTeam",
                    "Buscar pessoas para adicionar",
                    String::new(),
                    None,
                    30.,
                    rgb(theme.background),
                    theme.line,
                    true,
                    move |text, app| {
                        if let Some(dialog) = weak.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.directory_query = text;
                                this.guest_invite_target = None;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("team-members-directory-query")
            }));
            if let Some(input) = self.directory_search_input.as_ref() {
                input.update(cx, |field, field_cx| {
                    field.configure(true, None, Some(placeholder.to_string()), field_cx);
                });
            }
        }
        let member_search_input = self.member_search_input.as_ref().unwrap().clone();
        let query = self.query.clone();
        member_search_input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.surface2), theme.line, field_cx);
            field.set_text(query, field_cx);
        });
        let directory_search_input = self.directory_search_input.as_ref().unwrap().clone();
        let directory_query = self.directory_query.clone();
        let directory_placeholder = if self.mode == "team" {
            tr(
                locale,
                "team-members.searchTeam",
                "Buscar pessoas para adicionar à equipe",
            )
        } else {
            tr(
                locale,
                "team-members.searchChannel",
                "Buscar pessoas para adicionar ao canal",
            )
        }
        .to_string();
        directory_search_input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(rgb(theme.background), theme.line, field_cx);
            field.set_text(directory_query, field_cx);
            field.configure(true, None, Some(directory_placeholder), field_cx);
        });
        let title = if self.mode == "team" {
            tr(locale, "team-members.teamMembers", "Membros da equipe")
        } else {
            tr(locale, "team-members.channelMembers", "Membros do canal")
        };
        let subtitle = if self.mode == "team" {
            &self.team_name
        } else {
            &self.channel_name
        };
        let rows = self.visible_members().into_iter().map(|member| {
            let name = member.display_name.clone();
            let owner_name = name.clone();
            let remove_name = name.clone();
            let role = role_label(locale, &member.role);
            let initials = if member.initials.is_empty() {
                "?"
            } else {
                &member.initials
            };
            let can_manage = self.can_manage() && !is_owner(&member.role);
            let pending_remove = self.pending_remove.as_deref() == Some(name.as_str());
            let pending_owner = self.pending_owner.as_deref() == Some(name.as_str());
            let owner_tooltip = tr(
                locale,
                "team-members.makeOwner",
                "Tornar {name} proprietário",
            )
            .to_string()
            .replace("{name}", &name);
            let remove_tooltip = tr(
                locale,
                "team-members.removeMember",
                "Remover {name} {scope}",
            )
            .to_string()
            .replace("{name}", &name)
            .replace(
                "{scope}",
                &tr(
                    locale,
                    if self.mode == "team" {
                        "team-members.teamScope"
                    } else {
                        "team-members.channelScope"
                    },
                    if self.mode == "team" {
                        "da equipe"
                    } else {
                        "do canal"
                    },
                )
                .to_string(),
            );
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .p(px(7.))
                .rounded(px(6.))
                .hover(|style| style.bg(rgb(theme.surface2)))
                .child(
                    div()
                        .size(px(32.))
                        .rounded_full()
                        .bg(rgb(member.tint))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(9.))
                        .text_color(rgb(0xffffff))
                        .child(initials.to_owned()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(8.))
                                .text_color(rgb(theme.muted))
                                .child(role),
                        ),
                )
                .when(can_manage, |row| {
                    row.child(
                        div()
                            .id(SharedString::from(format!("team-member-owner-{name}")))
                            .px(px(6.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .text_color(rgb(theme.brand_bright))
                            .cursor_pointer()
                            .child(fluent_icon(
                                if pending_owner {
                                    "CheckmarkRegular"
                                } else {
                                    "PeopleTeamRegular"
                                },
                                if pending_owner { "brand" } else { "muted" },
                                16.0,
                            ))
                            .tooltip(move |_, cx| {
                                cx.new(|_| StyledToolTip::new(theme, owner_tooltip.clone()))
                                    .into()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.pending_owner.as_deref() == Some(owner_name.as_str()) {
                                    this.promote_owner(&owner_name, cx);
                                } else {
                                    this.pending_owner = Some(owner_name.clone());
                                    this.pending_remove = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("team-member-remove-{name}")))
                            .px(px(6.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .text_color(rgb(theme.danger))
                            .cursor_pointer()
                            .child(fluent_icon(
                                if pending_remove {
                                    "CheckmarkRegular"
                                } else {
                                    "PersonSubtractRegular"
                                },
                                if pending_remove { "brand" } else { "muted" },
                                16.0,
                            ))
                            .tooltip(move |_, cx| {
                                cx.new(|_| StyledToolTip::new(theme, remove_tooltip.clone()))
                                    .into()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.pending_remove.as_deref() == Some(remove_name.as_str()) {
                                    this.remove_member(&remove_name, cx);
                                } else {
                                    this.pending_remove = Some(remove_name.clone());
                                    this.pending_owner = None;
                                    cx.notify();
                                }
                            })),
                    )
                })
                .when(pending_remove || pending_owner, |row| {
                    row.child(
                        div()
                            .id(SharedString::from(format!("team-member-cancel-{name}")))
                            .px(px(5.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .text_size(px(8.))
                            .text_color(rgb(theme.muted))
                            .cursor_pointer()
                            .child(tr(locale, "team-members.cancel", "Cancelar"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pending_remove = None;
                                this.pending_owner = None;
                                cx.notify();
                            })),
                    )
                })
        });
        let directory_query = self.directory_query.trim().to_lowercase();
        let directory_source_empty = self.directory_people.is_empty();
        let directory_people = self
            .directory_people
            .iter()
            .filter(|person| {
                directory_query.len() >= 2
                    && person
                        .display_name
                        .to_lowercase()
                        .contains(&directory_query)
            })
            .cloned()
            .collect::<Vec<_>>();
        let directory_rows = directory_people.into_iter().map(|person| {
            let already = self.already_member(&person.display_name);
            let name = person.display_name.clone();
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .p(px(5.))
                .rounded(px(4.))
                .hover(|style| style.bg(rgb(theme.surface2)))
                .child(div().flex_1().text_size(px(9.)).child(name.clone()))
                .child(
                    div()
                        .id(SharedString::from(format!("team-directory-add-{name}")))
                        .px(px(7.))
                        .py(px(4.))
                        .rounded(px(4.))
                        .bg(rgb(if already { theme.surface2 } else { theme.brand }))
                        .text_size(px(8.))
                        .text_color(rgb(if already { theme.muted } else { 0xffffff }))
                        .cursor_pointer()
                        .child(if already {
                            tr(locale, "team-members.alreadyMember", "Já é membro")
                        } else {
                            tr(locale, "team-members.add", "Adicionar")
                        })
                        .when(!already && self.can_manage(), |button| {
                            button.on_click(cx.listener(move |this, _, _, cx| {
                                this.add_person(person.clone(), cx)
                            }))
                        }),
                )
        });
        let visible_member_count = self.visible_members().len();
        let manual_upn_visible =
            self.allow_manual_upn() && is_valid_upn(self.directory_query.trim());
        let guest_target = self.guest_invite_target.clone();
        let can_manage = self.can_manage();
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .pt(px(4.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(8.))
                    .text_color(rgb(theme.muted))
                    .child(format!(
                        "{} {}",
                        visible_member_count,
                        tr(locale, "team-members.membersLoaded", "membros")
                    )),
            )
            .child(action_button(
                "team-members-close-footer",
                theme,
                tr(locale, "team-members.close", "Fechar"),
                cx.listener(|this, _, _, cx| {
                    this.close();
                    cx.notify();
                }),
            ));
        let overlay = div().flex().flex_col().w(px(540.)).h(px(640.)).max_h(px(720.))
                .p(px(18.)).gap(px(8.)).rounded(px(9.)).border_1().border_color(rgb(theme.line)).bg(rgb(theme.surface))
                .child(div().flex().items_center().justify_between().gap(px(9.))
                    .child(div().size(px(36.)).rounded_full().bg(theme.color("brandWash")).flex().items_center().justify_center().text_color(rgb(theme.brand_bright)).child("♙"))
                    .child(div().flex().flex_col().flex_1().child(div().text_size(px(13.)).font_weight(gpui::FontWeight::BOLD).child(title))
                        .child(div().text_size(px(9.)).text_color(rgb(theme.muted)).child(subtitle.clone())))
                    .child(div().id("team-members-close-header").px(px(7.)).text_size(px(17.)).text_color(rgb(theme.muted)).cursor_pointer().child("×")
                        .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(theme, tr(locale, "team-members.close", "Fechar"))).into())
                        .on_click(cx.listener(|this, _, _, cx| { this.close(); cx.notify(); }))))
                .child(member_search_input.clone().into_any_element())
                .when(self.mode == "channel" && self.membership_type == "standard", |panel| {
                    panel.child(note(theme, tr(locale, "team-members.standardNotice", "As pessoas deste canal padrão são os membros da equipe. Gerencie a participação pela lista de membros da equipe.")))
                })
                .when(self.mode == "channel" && self.membership_type == "shared", |panel| {
                    panel.child(div().p(px(7.)).rounded(px(5.)).border_1().border_color(rgb(theme.line)).bg(rgb(theme.surface2))
                        .child(div().flex().items_center().justify_between().child(div().text_size(px(9.)).child(tr(locale, "team-members.linkedTeams", "Equipes vinculadas")))
                            .child(div().id("team-members-linked-toggle").px(px(5.)).cursor_pointer().child(if self.show_linked_teams { "⌄" } else { "›" })
                                .on_click(cx.listener(|this, _, _, cx| { this.show_linked_teams = !this.show_linked_teams; cx.notify(); }))))
                        .when(self.show_linked_teams, |info| info.child(note(theme, tr(locale, "team-members.noLinkedTeams", "Nenhuma equipe vinculada foi retornada."))).child(note(theme, tr(locale, "team-members.sharedAccessNote", "O acesso por equipes vinculadas pode permanecer após remover uma associação direta.")))))
                })
                .when(can_manage, |panel| {
                    panel.child(div().flex().flex_col().gap(px(5.)).p(px(8.)).rounded(px(5.)).border_1().border_color(rgb(theme.line)).bg(rgb(theme.surface2))
                        .child(div().text_size(px(9.)).font_weight(gpui::FontWeight::BOLD).child(if self.mode == "team" { tr(locale, "team-members.addToTeam", "Adicionar à equipe") } else { tr(locale, "team-members.addToChannel", "Adicionar ao canal") }))
                        .child(directory_search_input.clone().into_any_element())
                        .when(directory_query.len() >= 2, |panel| {
                            panel.child(div().id("team-directory-results").flex().flex_col().max_h(px(100.)).overflow_y_scroll().children(directory_rows))
                        })
                        .when(directory_query.len() >= 2 && directory_source_empty, |panel| {
                            panel.child(note(
                                theme,
                                tr(
                                    locale,
                                    "team-members.noPersonFound",
                                    "Nenhuma pessoa encontrada.",
                                ),
                            ))
                        })
                        .when(manual_upn_visible, |panel| {
                            let controls = div()
                                .flex()
                                .gap(px(5.))
                                .child(action_button(
                                    "team-members-add-by-upn",
                                    theme,
                                    tr(locale, "team-members.addByUpn", "Adicionar pelo UPN"),
                                    cx.listener(|this, _, _, cx| this.add_manual_upn(cx)),
                                ))
                                .when(self.mode == "team", |controls| {
                                    controls.child(action_button(
                                        "team-members-invite-guest",
                                        theme,
                                        if guest_target.as_deref() == Some(self.directory_query.as_str()) {
                                            tr(locale, "team-members.confirmInvite", "Confirmar convite")
                                        } else {
                                            tr(locale, "team-members.inviteExternal", "Convidar pessoa externa")
                                        },
                                        cx.listener(|this, _, _, cx| {
                                            if this.guest_invite_target.as_deref() == Some(this.directory_query.as_str()) {
                                                this.invite_guest(cx);
                                            } else {
                                                this.guest_invite_target = Some(this.directory_query.clone());
                                                cx.notify();
                                            }
                                        }),
                                    ))
                                });
                            panel.child(controls)
                        })
                        .when(guest_target.is_some(), |panel| panel.child(note(theme, tr(locale, "team-members.inviteWarning", "Um convite será simulado para {email}.").to_string().replace("{email}", guest_target.as_deref().unwrap_or_default()))))
                        .child(note(theme, tr(locale, "team-members.memberPermissionNote", "As permissões para gerenciar membros e papéis dependem do consentimento do administrador.")))
                        .when(self.mode == "channel" && self.membership_type == "shared", |panel| panel.child(note(theme, tr(locale, "team-members.manualChannel", "Adicionar ao canal compartilhado pelo UPN, inclusive de outro tenant.")))))
                })
                .child(div().id("team-members-list").flex().flex_col().flex_1().min_h(px(0.)).gap(px(3.)).overflow_y_scroll().children(rows)
                    .when(visible_member_count == 0, |list| list.child(div().py(px(10.)).text_size(px(9.)).text_color(rgb(theme.muted)).child(if self.query.is_empty() { tr(locale, "team-members.noMembersReturned", "Nenhum membro foi retornado.") } else { tr(locale, "team-members.noMemberMatches", "Nenhum membro corresponde à busca.") }))))
                .when(self.notice.is_some(), |panel| panel.child(note(theme, self.notice.clone().unwrap_or_default())))
                .child(footer);
        div()
            .track_focus(&focus)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000099))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.close();
                    cx.notify();
                }
            }))
            .child(overlay)
            .into_any_element()
    }
}

fn demo_members() -> Vec<TeamMemberViewModel> {
    let mut rows = Vec::new();
    let teams = [
        (
            "Devs Sem Líderes",
            [
                ("Neverson Bento", "Proprietário", "NB", 0x52a788),
                ("Robert Frederico", "Membro", "RF", 0x55a9c8),
                ("Rafael Ozelin", "Membro", "RO", 0x27a69a),
                ("Camila Silva Nunes", "Membro", "CS", 0x7858ba),
            ],
        ),
        (
            "Produto",
            [
                ("Neverson Bento", "Proprietário", "NB", 0x52a788),
                ("Camila Silva Nunes", "Membro", "CS", 0x7858ba),
                ("Robert Frederico", "Membro", "RF", 0x55a9c8),
                ("", "", "", 0),
            ],
        ),
        (
            "Experiência do Cliente",
            [
                ("Neverson Bento", "Proprietário", "NB", 0x52a788),
                ("Vitor Hugo Arthuzo", "Membro", "VH", 0x7289a8),
                ("Natan de Souza Costa", "Membro", "NS", 0xbf884b),
                ("", "", "", 0),
            ],
        ),
    ];
    for (team, members) in teams {
        for (name, role, initials, tint) in members {
            if !name.is_empty() {
                rows.push(TeamMemberViewModel {
                    team_name: team.into(),
                    channel_name: String::new(),
                    display_name: name.into(),
                    role: role.into(),
                    initials: initials.into(),
                    tint,
                });
            }
        }
    }
    for (team, channel, name, role, initials, tint) in [
        (
            "Devs Sem Líderes",
            "Hotfixes",
            "Neverson Bento",
            "Proprietário",
            "NB",
            0x52a788,
        ),
        (
            "Devs Sem Líderes",
            "Hotfixes",
            "Robert Frederico",
            "Membro",
            "RF",
            0x55a9c8,
        ),
        (
            "Produto",
            "Pesquisa",
            "Neverson Bento",
            "Proprietário",
            "NB",
            0x52a788,
        ),
        (
            "Produto",
            "Pesquisa",
            "Camila Silva Nunes",
            "Membro",
            "CS",
            0x7858ba,
        ),
        (
            "Experiência do Cliente",
            "Feedback",
            "Neverson Bento",
            "Proprietário",
            "NB",
            0x52a788,
        ),
        (
            "Experiência do Cliente",
            "Feedback",
            "Vitor Hugo Arthuzo",
            "Membro",
            "VH",
            0x7289a8,
        ),
    ] {
        rows.push(TeamMemberViewModel {
            team_name: team.into(),
            channel_name: channel.into(),
            display_name: name.into(),
            role: role.into(),
            initials: initials.into(),
            tint,
        });
    }
    rows
}

fn member_in_scope(
    team_name: &str,
    mode: &str,
    membership_type: &str,
    channel_name: &str,
    member: &TeamMemberViewModel,
) -> bool {
    member.team_name == team_name
        && if mode == "team" || membership_type == "standard" {
            member.channel_name.is_empty()
        } else {
            member.channel_name == channel_name
        }
}

fn demo_directory() -> Vec<DirectoryPersonViewModel> {
    [
        ("Neverson Bento", "Engenharia de software", "NB", 0x52a788),
        ("Rafael Ozelin", "Desenvolvedor de software", "RO", 0x27a69a),
        (
            "Vitor Hugo Arthuzo",
            "Gerente de engenharia",
            "VH",
            0x7289a8,
        ),
        ("Camila Silva Nunes", "Design de produto", "CS", 0x7858ba),
        ("Robert Frederico", "Arquiteto de soluções", "RF", 0x55a9c8),
        (
            "Natan de Souza Costa",
            "Engenharia de plataforma",
            "NS",
            0xbf884b,
        ),
    ]
    .into_iter()
    .map(
        |(display_name, role, initials, tint)| DirectoryPersonViewModel {
            display_name: display_name.into(),
            role: role.into(),
            initials: initials.into(),
            tint,
        },
    )
    .collect()
}

fn is_owner(role: &str) -> bool {
    role == "Proprietário" || role == "owner"
}
fn role_label(locale: Locale, role: &str) -> SharedString {
    if is_owner(role) {
        tr(locale, "team-members.owner", "Proprietário")
    } else if role == "Guest" || role == "guest" {
        tr(locale, "team-members.guestRole", "Convidado")
    } else {
        tr(locale, "team-members.memberRole", "Membro")
    }
}
fn is_valid_upn(value: &str) -> bool {
    let value = value.trim();
    if value.matches('@').count() != 1 {
        return false;
    }
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !value.chars().any(char::is_whitespace)
        && !domain.ends_with('.')
}
fn local_text(locale: Locale, pt: &str, en: &str, es: &str, fr: &str) -> String {
    let locale = if locale == Locale::System {
        Locale::from_system()
    } else {
        locale
    };
    let value = match locale {
        Locale::EnUs => en,
        Locale::Es => es,
        Locale::Fr => fr,
        _ => pt,
    };
    value.to_owned()
}
fn note(theme: Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(8.))
        .text_color(rgb(theme.muted))
        .child(text.into())
}
fn action_button(
    id: &'static str,
    theme: Theme,
    label: impl Into<SharedString>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(9.))
        .py(px(5.))
        .rounded(px(4.))
        .bg(rgb(theme.brand))
        .text_color(rgb(0xffffff))
        .text_size(px(8.))
        .cursor_pointer()
        .child(label.into())
        .on_click(on_click)
}
