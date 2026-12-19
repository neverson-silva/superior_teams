use crate::ui::{
    assets::fluent_icon,
    chat::HoverProfile,
    i18n::{Locale, tr, tr_static},
    shared::StyledToolTip,
    teams::TeamTextField,
    theme::Theme,
};
use gpui::{
    Animation, AnimationExt, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    MouseButton, ObjectFit, Render, Window, div, img, prelude::*, px, rgb,
};
use std::{rc::Rc, time::Duration};

#[derive(Clone, Debug)]
pub enum UserProfileDialogIntent {
    RetryRequested,
    ConversationRequested {
        chat_title: String,
    },
    QuickMessageRequested {
        conversation_id: String,
        message: String,
    },
    StartCallRequested {
        conversation_id: String,
        video: bool,
    },
}

type IntentHandler = Rc<dyn Fn(UserProfileDialogIntent)>;

pub struct UserProfileDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub display_name: String,
    pub initials: String,
    pub chat_title: String,
    pub photo: Option<String>,
    pub presence: String,
    pub dialog_presence_text: String,
    pub email: String,
    pub department: String,
    pub job_title: String,
    pub status_message: String,
    pub out_of_office_message: String,
    pub out_of_office: bool,
    pub work_location: String,
    pub last_seen_text: String,
    pub working_hours_text: String,
    pub local_time: String,
    pub local_time_label: String,
    pub manager_name: String,
    pub manager_title: String,
    pub direct_reports: Vec<(String, String)>,
    pub active_tab: String,
    pub loading: bool,
    pub issue: Option<String>,
    pub quick_message_conversation_id: String,
    quick_message_draft: String,
    quick_message_input: Option<Entity<TeamTextField>>,
    organization_open: bool,
    focus_handle: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    focus_pending: bool,
    restore_focus_pending: bool,
    was_visible: bool,
    closing: bool,
    transition_generation: u64,
    on_intent: Option<IntentHandler>,
}
impl UserProfileDialog {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            visible: false,
            display_name: String::new(),
            initials: String::new(),
            chat_title: String::new(),
            photo: None,
            presence: String::new(),
            dialog_presence_text: String::new(),
            email: String::new(),
            department: String::new(),
            job_title: String::new(),
            status_message: String::new(),
            out_of_office_message: String::new(),
            out_of_office: false,
            work_location: String::new(),
            last_seen_text: String::new(),
            working_hours_text: String::new(),
            local_time: String::new(),
            local_time_label: String::new(),
            manager_name: String::new(),
            manager_title: String::new(),
            direct_reports: Vec::new(),
            active_tab: "overview".into(),
            loading: false,
            issue: None,
            quick_message_conversation_id: String::new(),
            quick_message_draft: String::new(),
            quick_message_input: None,
            organization_open: false,
            focus_handle: None,
            previous_focus: None,
            focus_pending: false,
            restore_focus_pending: false,
            was_visible: false,
            closing: false,
            transition_generation: 0,
            on_intent: None,
        }
    }

    pub fn set_intent_handler(&mut self, on_intent: impl Fn(UserProfileDialogIntent) + 'static) {
        self.on_intent = Some(Rc::new(on_intent));
    }

    fn emit(&self, intent: UserProfileDialogIntent) {
        if let Some(handler) = &self.on_intent {
            handler(intent);
        }
    }

    pub fn open(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.closing || !self.was_visible {
            self.transition_generation = self.transition_generation.wrapping_add(1);
            self.was_visible = true;
            self.closing = false;
            self.organization_open = false;
            self.active_tab = "overview".into();
        }
        self.visible = true;
        self.focus_pending = true;
        self.restore_focus_pending = false;
        self.quick_message_draft.clear();
        cx.notify();
    }

    pub fn apply_cached_profile(&mut self, profile: &HoverProfile, cx: &mut Context<Self>) {
        if !profile.display_name.trim().is_empty() {
            self.display_name.clone_from(&profile.display_name);
        }
        if !profile.initials.trim().is_empty() {
            self.initials.clone_from(&profile.initials);
        }
        if let Some(photo) = &profile.photo {
            self.photo = Some(photo.to_string());
        }
        if !profile.presence.is_empty() {
            self.presence.clone_from(&profile.presence);
        }
        if !profile.presence_text.is_empty() {
            self.dialog_presence_text.clone_from(&profile.presence_text);
        }
        if !profile.chat_title.is_empty() {
            self.chat_title.clone_from(&profile.chat_title);
        }
        if !profile.email.is_empty() {
            self.email.clone_from(&profile.email);
        }
        if !profile.department.is_empty() {
            self.department.clone_from(&profile.department);
        }
        if !profile.job_title.is_empty() {
            self.job_title.clone_from(&profile.job_title);
        }
        if !profile.status_message.is_empty() {
            self.status_message.clone_from(&profile.status_message);
        }
        if !profile.out_of_office_message.is_empty() {
            self.out_of_office_message
                .clone_from(&profile.out_of_office_message);
        }
        self.out_of_office |= profile.out_of_office;
        if !profile.work_location.is_empty() {
            self.work_location.clone_from(&profile.work_location);
        }
        if !profile.last_seen_text.is_empty() {
            self.last_seen_text.clone_from(&profile.last_seen_text);
        }
        if !profile.working_hours_text.is_empty() {
            self.working_hours_text
                .clone_from(&profile.working_hours_text);
        }
        if !profile.local_time.is_empty() {
            self.local_time.clone_from(&profile.local_time);
        }
        if !profile.local_time_label.is_empty() {
            self.local_time_label.clone_from(&profile.local_time_label);
        }
        if !profile.manager_name.is_empty() {
            self.manager_name.clone_from(&profile.manager_name);
        }
        if !profile.manager_title.is_empty() {
            self.manager_title.clone_from(&profile.manager_title);
        }
        if !profile.direct_reports.is_empty() {
            self.direct_reports.clone_from(&profile.direct_reports);
        }
        if !profile.conversation_id.is_empty() {
            self.quick_message_conversation_id
                .clone_from(&profile.conversation_id);
        }
        cx.notify();
    }

    fn send_quick_message(&mut self, cx: &mut Context<Self>) {
        let message = self.quick_message_draft.trim().to_owned();
        let conversation_id = self.quick_message_conversation_id.trim().to_owned();
        if message.is_empty() || conversation_id.is_empty() {
            return;
        }
        self.quick_message_draft.clear();
        if let Some(input) = &self.quick_message_input {
            input.update(cx, |field, field_cx| {
                field.set_text(String::new(), field_cx)
            });
        }
        self.emit(UserProfileDialogIntent::QuickMessageRequested {
            conversation_id,
            message,
        });
        cx.notify();
    }

    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.closing {
            return;
        }
        self.visible = false;
        self.closing = true;
        self.restore_focus_pending = true;
        self.transition_generation = self.transition_generation.wrapping_add(1);
        let generation = self.transition_generation;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.transition_generation == generation && !this.visible {
                        this.closing = false;
                        this.was_visible = false;
                        this.organization_open = false;
                        this.active_tab = "overview".into();
                        cx.notify();
                    }
                });
            },
        )
        .detach();
        cx.notify();
    }
}

impl Focusable for UserProfileDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle
            .as_ref()
            .expect("profile dialog focus handle is initialized during render")
            .clone()
    }
}

impl Render for UserProfileDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.user_profile_dialog.UserProfileDialog");
        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.visible && self.focus_pending {
            self.previous_focus = window.focused(cx);
            window.focus(&focus_handle, cx);
            self.focus_pending = false;
        }
        if self.visible && (self.closing || !self.was_visible) {
            self.was_visible = true;
            self.closing = false;
            self.transition_generation = self.transition_generation.wrapping_add(1);
            self.organization_open = false;
            self.active_tab = "overview".into();
        } else if !self.visible && self.closing && self.restore_focus_pending {
            if focus_handle.contains_focused(window, cx)
                && let Some(previous_focus) = self.previous_focus.take()
            {
                window.focus(&previous_focus, cx);
            }
            self.restore_focus_pending = false;
        } else if !self.visible && self.was_visible && !self.closing {
            self.closing = true;
            self.transition_generation = self.transition_generation.wrapping_add(1);
            let generation = self.transition_generation;
            cx.spawn(
                async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                    cx.background_executor()
                        .timer(Duration::from_millis(160))
                        .await;
                    let _ = view.update(cx, |this, cx| {
                        if this.transition_generation == generation && !this.visible {
                            this.closing = false;
                            this.was_visible = false;
                            this.organization_open = false;
                            this.active_tab = "overview".into();
                            cx.notify();
                        }
                    });
                },
            )
            .detach();
        }
        if !self.visible && !self.closing {
            return div().size_0().into_any_element();
        }

        let t = self.theme;
        let l = self.locale;
        let generation = self.transition_generation;
        let closing = self.closing;
        let window_width = window.bounds().size.width / px(1.);
        let window_height = window.bounds().size.height / px(1.);
        let panel_width = (window_width - 40.).min(720.).max(0.);
        let panel_height = (window_height - 40.).min(560.).max(0.);
        let profile_name = if self.display_name.trim().is_empty() {
            tr(l, "profile-hover.unknownUser", "Pessoa desconhecida")
        } else {
            self.display_name.clone().into()
        };
        let avatar_color = t.brand;
        let avatar_initials = self.initials.clone();
        let profile_photo = self.photo.clone();
        let profile_presence = self.presence.clone();
        let profile_chat_title = if self.chat_title.is_empty() {
            self.display_name.clone()
        } else {
            self.chat_title.clone()
        };
        let call_conversation_id = self.quick_message_conversation_id.clone();
        let can_call = !call_conversation_id.is_empty();

        if !self.quick_message_conversation_id.is_empty() && self.quick_message_input.is_none() {
            let on_change_dialog = cx.entity().downgrade();
            let on_submit_dialog = on_change_dialog.clone();
            let initial_text = self.quick_message_draft.clone();
            self.quick_message_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "profile-hover.quickMessage",
                    "Enviar uma mensagem rápida",
                    initial_text,
                    None,
                    38.,
                    t.color("profileQuickMessageBackground"),
                    crate::ui::shared::modal_border_color(t),
                    true,
                    move |text, app| {
                        if let Some(dialog) = on_change_dialog.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.quick_message_draft = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("user-profile-quick-message")
                .with_style(12., true)
                .with_submit_handler(move |app| {
                    if let Some(dialog) = on_submit_dialog.upgrade() {
                        dialog.update(app, |this, cx| this.send_quick_message(cx));
                    }
                })
            }));
        }
        let quick_message_draft = self.quick_message_draft.clone();
        let quick_message_enabled = !quick_message_draft.trim().is_empty();
        let quick_message_input = (!self.quick_message_conversation_id.is_empty())
            .then(|| self.quick_message_input.clone())
            .flatten();
        if let Some(input) = &quick_message_input {
            let placeholder = tr(
                l,
                "profile-hover.quickMessage",
                "Enviar uma mensagem rápida",
            )
            .to_string();
            input.update(cx, |field, field_cx| {
                field.set_theme_locale(t, l, field_cx);
                field.set_colors(
                    t.color("profileQuickMessageBackground"),
                    crate::ui::shared::modal_border_color(t),
                    field_cx,
                );
                field.configure(true, Some(1000), Some(placeholder), field_cx);
                if field.text != quick_message_draft {
                    field.set_text(quick_message_draft, field_cx);
                }
            });
        }
        let organization_label = match (self.job_title.trim(), self.department.trim()) {
            (job, department) if !job.is_empty() && !department.is_empty() => {
                format!("{job} · {department}")
            }
            (job, _) if !job.is_empty() => job.to_owned(),
            (_, department) if !department.is_empty() => department.to_owned(),
            _ => String::new(),
        };

        let identity = div()
            .relative()
            .h(px(126.))
            .flex()
            .items_center()
            .gap(px(18.))
            .px(px(20.))
            .py(px(14.))
            .border_b_1()
            .border_color(rgb(crate::ui::shared::modal_divider_color(t)))
            .child(
                div()
                    .relative()
                    .size(px(72.))
                    .rounded_full()
                    .bg(rgb(avatar_color))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(20.))
                    .text_color(rgb(t.color_rgb("textOnAccent")))
                    .child(avatar_initials)
                    .when_some(profile_photo, |element, photo| {
                        element.child(
                            div()
                                .id("user-profile-avatar-photo")
                                .absolute()
                                .inset_0()
                                .rounded_full()
                                .overflow_hidden()
                                .child(
                                    img(super::resolve_chat_asset_path(&photo))
                                        .size_full()
                                        .object_fit(ObjectFit::Cover),
                                ),
                        )
                    })
                    .when(!profile_presence.is_empty(), |element| {
                        element.child(super::presence_badge::render_for_context(
                            t,
                            &profile_presence,
                            super::presence_badge::PresenceBadgeVariant::UserProfile,
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(3.))
                    .pt(px(1.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(crate::ui::shared::modal_text_primary_color(t)))
                            .child(profile_name),
                    )
                    .when(!organization_label.is_empty(), |identity| {
                        identity.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(t.color_rgb("modalTextSecondary")))
                                .child(organization_label.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .mt(px(7.))
                            .child(profile_action(
                                t,
                                l,
                                "ChatRegular",
                                "profile-open-chat",
                                "profile-hover.chat",
                                "Conversar",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    if !profile_chat_title.is_empty() {
                                        this.emit(UserProfileDialogIntent::ConversationRequested {
                                            chat_title: profile_chat_title.clone(),
                                        });
                                    }
                                    this.close(cx);
                                }),
                            ))
                            .child(profile_action(
                                t,
                                l,
                                "OrganizationRegular",
                                "profile-open-organization",
                                "profile-hover.org",
                                "Organograma",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.organization_open = true;
                                    cx.notify();
                                }),
                            ))
                            .child(profile_action(
                                t,
                                l,
                                "VideoRegular",
                                "profile-video-call",
                                "profile-hover.videoCall",
                                "Chamada de vídeo",
                                !can_call,
                                cx.listener({
                                    let conversation_id = call_conversation_id.clone();
                                    move |this, _, _, cx| {
                                        if !conversation_id.is_empty() {
                                            this.emit(
                                                UserProfileDialogIntent::StartCallRequested {
                                                    conversation_id: conversation_id.clone(),
                                                    video: true,
                                                },
                                            );
                                            this.close(cx);
                                        }
                                    }
                                }),
                            ))
                            .child(profile_action(
                                t,
                                l,
                                "CallRegular",
                                "profile-audio-call",
                                "profile-hover.audioCall",
                                "Chamada de áudio",
                                !can_call,
                                cx.listener({
                                    let conversation_id = call_conversation_id.clone();
                                    move |this, _, _, cx| {
                                        if !conversation_id.is_empty() {
                                            this.emit(
                                                UserProfileDialogIntent::StartCallRequested {
                                                    conversation_id: conversation_id.clone(),
                                                    video: false,
                                                },
                                            );
                                            this.close(cx);
                                        }
                                    }
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .id("user-profile-close")
                    .absolute()
                    .top(px(12.))
                    .right(px(12.))
                    .size(px(28.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|style| style.bg(rgb(t.surface2)))
                    .cursor_pointer()
                    .child(fluent_icon(
                        "DismissRegular",
                        if t.variant == crate::ui::theme::ThemeVariant::HighContrast {
                            "brand"
                        } else if t.is_dark {
                            "muted"
                        } else {
                            "light"
                        },
                        16.,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );

        let tabs = div()
            .flex()
            .items_center()
            .gap(px(24.))
            .h(px(45.))
            .px(px(24.))
            .border_b_1()
            .border_color(rgb(crate::ui::shared::modal_divider_color(t)))
            .child(profile_tab(
                self,
                cx,
                "overview",
                tr(l, "profile-hover.overview", "Visão geral"),
            ))
            .child(profile_tab(
                self,
                cx,
                "profile",
                tr(l, "profile-hover.profile", "Perfil"),
            ));

        let body = if self.organization_open {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .py(px(20.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(l, "profile-hover.orgChart", "Organograma")),
                        )
                        .child(
                            div()
                                .id("profile-organization-back")
                                .px(px(10.))
                                .py(px(6.))
                                .text_size(px(11.))
                                .text_color(rgb(t.brand_bright))
                                .cursor_pointer()
                                .child(tr(l, "profile-hover.backToProfile", "Voltar ao perfil"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.organization_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(div().text_size(px(14.)).text_color(rgb(t.muted)).child(tr(
                    l,
                    "profile-hover.orgManager",
                    "Gestor",
                )))
                .when(self.manager_name.is_empty(), |element| {
                    element.child(div().text_size(px(12.)).text_color(rgb(t.muted)).child(tr(
                        l,
                        "profile-hover.noManager",
                        "Gestor não informado",
                    )))
                })
                .when(!self.manager_name.is_empty(), |element| {
                    element.child(profile_org_row(t, &self.manager_name, &self.manager_title))
                })
                .child(
                    div()
                        .mt(px(8.))
                        .text_size(px(14.))
                        .text_color(rgb(t.muted))
                        .child(tr(l, "profile-hover.directReports", "Relatórios diretos")),
                )
                .when(self.direct_reports.is_empty(), |element| {
                    element.child(div().text_size(px(12.)).text_color(rgb(t.muted)).child(tr(
                        l,
                        "profile-hover.noDirectReports",
                        "Nenhum relatório direto informado",
                    )))
                })
                .children(
                    self.direct_reports
                        .iter()
                        .map(|(name, title)| profile_org_row(t, name, title)),
                )
        } else if self.active_tab == "overview" {
            div()
                .flex()
                .flex_col()
                .gap(px(20.))
                .py(px(20.))
                .child(profile_presence_card(
                    t,
                    l,
                    &self.presence,
                    &self.dialog_presence_text,
                ))
                .when(!self.status_message.is_empty(), |element| {
                    element.child(profile_field_icon(
                        t,
                        l,
                        "ChatRegular",
                        "profile-hover.statusMessage",
                        "Mensagem de status",
                        &self.status_message,
                        false,
                    ))
                })
                .when(self.out_of_office, |element| {
                    element.child(profile_field_icon(
                        t,
                        l,
                        "CalendarLtrRegular",
                        "profile-hover.outOfOffice",
                        "Fora do escritório",
                        if self.out_of_office_message.is_empty() {
                            "Ausente do escritório"
                        } else {
                            &self.out_of_office_message
                        },
                        false,
                    ))
                })
                .when(!self.work_location.is_empty(), |element| {
                    element.child(profile_field_icon(
                        t,
                        l,
                        "BuildingRegular",
                        "profile-hover.workLocation",
                        "Local de trabalho",
                        match self.work_location.as_str() {
                            "Office" => tr_static(l, "top-bar.inOffice", "No escritório"),
                            "Remote" => tr_static(l, "top-bar.remoteWork", "Remoto"),
                            other => other,
                        },
                        false,
                    ))
                })
                .when(!self.local_time.is_empty(), |element| {
                    element.child(profile_field_icon(
                        t,
                        l,
                        "ClockRegular",
                        "profile-hover.localTime",
                        "Horário local",
                        if self.local_time_label.is_empty() {
                            &self.local_time
                        } else {
                            &self.local_time_label
                        },
                        false,
                    ))
                })
                .when(!self.last_seen_text.is_empty(), |element| {
                    element.child(profile_field_icon(
                        t,
                        l,
                        "ClockRegular",
                        "profile-hover.lastActivity",
                        "Última atividade",
                        &self.last_seen_text,
                        false,
                    ))
                })
                .when(!self.working_hours_text.is_empty(), |element| {
                    element.child(profile_field_icon(
                        t,
                        l,
                        "ClockRegular",
                        "profile-hover.workingHours",
                        "Horário de trabalho",
                        &self.working_hours_text,
                        false,
                    ))
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(
                                    l,
                                    "profile-hover.contactTitle",
                                    "Informações de contato",
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(24.))
                                .when(panel_width >= 648., |element| element.grid().grid_cols(3))
                                .when(panel_width < 648., |element| element.flex_col())
                                .when(!self.email.is_empty(), |element| {
                                    element.child(profile_field_icon(
                                        t,
                                        l,
                                        "MailRegular",
                                        "profile-hover.email",
                                        "Email",
                                        &self.email,
                                        true,
                                    ))
                                })
                                .when(!self.job_title.is_empty(), |element| {
                                    element.child(profile_field_icon(
                                        t,
                                        l,
                                        "BriefcaseRegular",
                                        "profile-hover.jobTitle",
                                        "Cargo",
                                        &self.job_title,
                                        false,
                                    ))
                                })
                                .when(!self.department.is_empty(), |element| {
                                    element.child(profile_field_icon(
                                        t,
                                        l,
                                        "BriefcaseRegular",
                                        "profile-hover.department",
                                        "Departamento",
                                        &self.department,
                                        false,
                                    ))
                                }),
                        ),
                )
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .py(px(20.))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr(l, "profile-hover.profile", "Perfil")),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(24.))
                        .when(!self.job_title.is_empty(), |element| {
                            element.child(profile_field_icon(
                                t,
                                l,
                                "BriefcaseRegular",
                                "profile-hover.jobTitle",
                                "Cargo",
                                &self.job_title,
                                false,
                            ))
                        })
                        .when(!self.department.is_empty(), |element| {
                            element.child(profile_field_icon(
                                t,
                                l,
                                "BriefcaseRegular",
                                "profile-hover.department",
                                "Departamento",
                                &self.department,
                                false,
                            ))
                        })
                        .when(!self.email.is_empty(), |element| {
                            element.child(profile_field_icon(
                                t,
                                l,
                                "MailRegular",
                                "profile-hover.email",
                                "Email",
                                &self.email,
                                false,
                            ))
                        }),
                )
        };

        let profile_issue = self.issue.clone();
        let quick_message_composer = div().when_some(quick_message_input, |row, input| {
            row.flex()
                .items_center()
                .gap(px(8.))
                .px(px(20.))
                .pt(px(12.))
                .pb(px(4.))
                .child(div().min_w(px(0.)).flex_1().child(input))
                .child(
                    div()
                        .id("user-profile-send-message")
                        .size(px(32.))
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(if quick_message_enabled {
                            t.brand_bright
                        } else {
                            t.muted
                        }))
                        .opacity(if quick_message_enabled { 1. } else { 0.55 })
                        .when(quick_message_enabled, |button| {
                            button
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(t.surface2)))
                        })
                        .child(fluent_icon("SendRegular", "muted", 16.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.send_quick_message(cx);
                        }))
                        .tooltip(move |_, cx| {
                            cx.new(|_| {
                                StyledToolTip::new(
                                    t,
                                    tr(l, "profile-hover.sendMessage", "Enviar mensagem"),
                                )
                            })
                            .into()
                        }),
                )
        });

        let panel = div()
            .flex()
            .flex_col()
            .w(px(panel_width))
            .max_h(px(panel_height))
            .max_w(px(720.))
            .rounded(px(crate::ui::shared::MODAL_RADIUS))
            .bg(crate::ui::shared::modal_surface_color(t))
            .border_1()
            .border_color(rgb(crate::ui::shared::modal_border_color(t)))
            .shadow(crate::ui::shared::modal_shadow(t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(identity)
            .child(tabs)
            .child(quick_message_composer)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .id("user-profile-scroll-content")
                    .overflow_y_scroll()
                    .px(px(24.))
                    .when(self.loading, |el| {
                        el.child(
                            div()
                                .py(px(7.))
                                .text_size(px(12.))
                                .text_color(rgb(crate::ui::shared::modal_text_secondary_color(t)))
                                .child(tr(
                                    l,
                                    "profile-hover.loadingContact",
                                    "Buscando informações adicionais…",
                                )),
                        )
                    })
                    .when_some(profile_issue, |el, issue| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .py(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(13.))
                                        .text_color(rgb(t.danger))
                                        .child(issue),
                                )
                                .child(
                                    div()
                                        .id("user-profile-retry")
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(4.))
                                        .bg(rgb(t.surface2))
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .child(tr(l, "profile-hover.retry", "Tentar novamente"))
                                        .on_click(cx.listener(|this, _, _, _| {
                                            this.emit(UserProfileDialogIntent::RetryRequested);
                                        })),
                                ),
                        )
                    })
                    .child(body),
            );

        let panel = panel.with_animation(
            ("user-profile-panel", generation),
            Animation::new(if closing {
                Duration::from_millis(160)
            } else {
                Duration::from_millis(220)
            })
            .with_easing({
                let opening_easing = cubic_bezier_easing(0.16, 1.0, 0.3, 1.0);
                move |progress| {
                    if closing {
                        progress.powi(3)
                    } else {
                        opening_easing(progress)
                    }
                }
            }),
            move |element, progress| {
                if closing {
                    element.opacity(1.0 - progress).mt(px(10.0 * progress))
                } else {
                    element.opacity(progress).mt(px(10.0 * (1.0 - progress)))
                }
            },
        );
        let backdrop = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(t))
            .track_focus(&focus_handle)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .child(panel)
            .with_animation(
                ("user-profile-backdrop", generation),
                Animation::new(Duration::from_millis(160))
                    .with_easing(cubic_bezier_easing(0.0, 0.0, 0.58, 1.0)),
                move |element, progress| {
                    element.opacity(if closing { 1.0 - progress } else { progress })
                },
            );
        backdrop.into_any_element()
    }
}

fn profile_action(
    theme: Theme,
    locale: Locale,
    icon: &'static str,
    id: &'static str,
    tooltip_key: &'static str,
    tooltip_fallback: &'static str,
    disabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    };
    div()
        .id(id)
        .size(px(28.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(theme.muted))
        .opacity(if disabled { 0.6 } else { 1.0 })
        .when(!disabled, |element| element.cursor_pointer())
        .when(!disabled, |element| {
            element.hover(|style| style.bg(rgb(theme.surface2)))
        })
        .child(fluent_icon(icon, tone, 16.))
        .tooltip(move |_, cx| {
            cx.new(|_| StyledToolTip::new(theme, tr(locale, tooltip_key, tooltip_fallback)))
                .into()
        })
        .on_click(move |event, window, cx| {
            if !disabled {
                on_click(event, window, cx);
            }
        })
}

fn profile_tab(
    dialog: &UserProfileDialog,
    cx: &mut Context<UserProfileDialog>,
    id: &'static str,
    label: impl Into<gpui::SharedString>,
) -> impl IntoElement {
    let active = !dialog.organization_open && dialog.active_tab == id;
    div()
        .id(gpui::SharedString::from(format!("user-profile-tab-{id}")))
        .h_full()
        .flex()
        .items_center()
        .border_b_2()
        .border_color(rgb(if active {
            dialog.theme.brand_bright
        } else {
            dialog.theme.surface
        }))
        .text_size(px(14.))
        .text_color(rgb(if active {
            dialog.theme.brand_bright
        } else {
            dialog.theme.text
        }))
        .cursor_pointer()
        .child(label.into())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.active_tab = id.into();
            this.organization_open = false;
            cx.notify();
        }))
}

fn profile_presence_card(
    theme: Theme,
    locale: Locale,
    presence: &str,
    dialog_presence_text: &str,
) -> impl IntoElement {
    let (key, fallback) = profile_presence_status(presence);
    let presence_for_badge = if presence.is_empty() {
        "unknown"
    } else {
        presence
    };
    let label = if dialog_presence_text.is_empty() && key == "unknown" {
        tr(
            locale,
            "profile-hover.presenceUnavailable",
            "Presença indisponível",
        )
    } else if dialog_presence_text.is_empty() {
        tr(locale, &format!("presence.status.{key}"), fallback)
    } else {
        dialog_presence_text.to_owned().into()
    };
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .p(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(theme.line))
        .child(
            div()
                .relative()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(super::presence_badge::render_for_context(
                    theme,
                    presence_for_badge,
                    super::presence_badge::PresenceBadgeVariant::ProfileStatusIcon,
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(tr(
                            locale,
                            "profile-hover.currentPresence",
                            "Presença atual do Teams",
                        )),
                ),
        )
}

fn profile_presence_status(presence: &str) -> (&'static str, &'static str) {
    match presence.to_ascii_lowercase().as_str() {
        "available" | "online" => ("online", "online"),
        "busy" => ("busy", "busy"),
        "dnd" => ("dnd", "dnd"),
        "away" => ("away", "away"),
        "offline" | "appear-offline" => ("offline", "offline"),
        _ => ("unknown", "Presença indisponível"),
    }
}

fn profile_org_row(theme: Theme, name: &str, title: &str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .min_h(px(48.))
        .px(px(10.))
        .rounded(px(4.))
        .bg(rgb(theme.surface2))
        .child(
            div()
                .size(px(30.))
                .rounded_full()
                .bg(rgb(theme.brand))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme.color_rgb("textOnAccent")))
                .child(
                    name.split_whitespace()
                        .filter_map(|part| part.chars().next())
                        .take(2)
                        .collect::<String>()
                        .to_uppercase(),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.text))
                        .child(name.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(title.to_owned()),
                ),
        )
}

fn profile_field_icon(
    theme: Theme,
    locale: Locale,
    icon: &'static str,
    key: &'static str,
    fallback: &'static str,
    value: &str,
    link: bool,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_start()
        .gap(px(16.))
        .child(fluent_icon(
            icon,
            if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
                "brand"
            } else if theme.is_dark {
                "muted"
            } else {
                "light"
            },
            16.,
        ))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, key, fallback)),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(rgb(if link { theme.brand_bright } else { theme.text }))
                        .child(value.to_owned()),
                ),
        )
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

#[cfg(test)]
mod tests {
    use super::profile_presence_status;

    #[test]
    fn unknown_presence_is_not_displayed_as_offline() {
        assert_eq!(
            profile_presence_status(""),
            ("unknown", "Presença indisponível")
        );
        assert_eq!(
            profile_presence_status("Unknown"),
            ("unknown", "Presença indisponível")
        );
        assert_eq!(profile_presence_status("offline"), ("offline", "offline"));
        assert_eq!(profile_presence_status("available"), ("online", "online"));
    }
}
