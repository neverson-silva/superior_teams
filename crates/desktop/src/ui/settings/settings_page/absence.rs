use super::*;
use crate::domain::absence::{AutomaticReplies, ReplyDateTime};
use crate::ui::teams::TeamTextArea;

#[derive(Default)]
pub(super) struct AbsenceEditor {
    pub open: bool,
    busy: bool,
    loaded: bool,
    error: String,
    original: AutomaticReplies,
    draft: AutomaticReplies,
    internal: Option<gpui::Entity<TeamTextArea>>,
    external: Option<gpui::Entity<TeamTextArea>>,
    dates: Vec<gpui::Entity<TeamTextField>>,
}

impl SettingsPageView {
    pub fn reset_absence(&mut self, cx: &mut Context<Self>) {
        self.absence = AbsenceEditor::default();
        cx.notify();
    }

    pub(super) fn open_absence(&mut self, cx: &mut Context<Self>) {
        self.absence = AbsenceEditor {
            open: true,
            busy: true,
            ..Default::default()
        };
        self.emit_intent(SettingsIntent::LoadAbsence);
        cx.notify();
    }

    pub fn receive_absence(
        &mut self,
        result: Result<AutomaticReplies, String>,
        saving: bool,
        cx: &mut Context<Self>,
    ) {
        self.absence.busy = false;
        match result {
            Ok(value) => {
                self.absence.loaded = true;
                self.absence.original = value.clone();
                self.absence.draft = value;
                self.absence.error.clear();
                self.absence.internal = None;
                self.absence.external = None;
                self.absence.dates.clear();
                if saving {
                    self.absence.open = false;
                }
            }
            Err(key) => self.absence.error = key,
        }
        cx.notify();
    }

    pub(super) fn absence_button(
        &self,
        id: &'static str,
        key: &'static str,
        primary: bool,
        enabled: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let p = SettingsPalette::from_theme(self.theme);
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(self.text(key, ""))
            .when(enabled, |e| e.tab_index(0))
            .h(px(32.))
            .min_w(px(96.))
            .px(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(if primary { p.accent } else { p.section_border }))
            .bg(rgb(if primary { p.accent } else { p.input }))
            .text_size(px(14.))
            .text_color(rgb(p.text))
            .when(!enabled, |e| e.opacity(0.4))
            .when(enabled, |e| {
                e.cursor_pointer().hover(|e| e.bg(rgb(p.hover)))
            })
            .child(self.text(key, ""))
    }

    fn absence_area(
        &mut self,
        external: bool,
        enabled: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<TeamTextArea> {
        let p = SettingsPalette::from_theme(self.theme);
        let existing = if external {
            &self.absence.external
        } else {
            &self.absence.internal
        };
        let field = if let Some(field) = existing {
            field.clone()
        } else {
            let raw = if external {
                &self.absence.draft.external_reply_message
            } else {
                &self.absence.draft.internal_reply_message
            };
            let value = crate::application::settings_service::absence_message_text(raw);
            let root = cx.weak_entity();
            let theme = self.theme;
            let locale = self.locale;
            let field = cx.new(|cx| {
                TeamTextArea::new(
                    cx,
                    theme,
                    locale,
                    "common.input",
                    "",
                    value,
                    650.,
                    100.,
                    rgb(p.input),
                    p.section_border,
                    move |text, app| {
                        let _ = root.update(app, |this, cx| {
                            // Retain the original HTML until the user actually edits the message.
                            let html =
                                crate::application::settings_service::absence_message_html(&text);
                            if external {
                                this.absence.draft.external_reply_message = html;
                            } else {
                                this.absence.draft.internal_reply_message = html;
                            }
                            cx.notify();
                        });
                    },
                )
                .with_text_metrics(14., 20.)
                .with_id(if external {
                    "absence-external-message"
                } else {
                    "absence-message"
                })
            });
            if external {
                self.absence.external = Some(field.clone());
            } else {
                self.absence.internal = Some(field.clone());
            }
            field
        };
        field.update(cx, |field, cx| {
            field.configure_size(width, 100., cx);
            field.set_theme_locale(self.theme, self.locale, cx);
            field.configure_enabled(enabled, cx);
            field.set_colors(
                rgb(if enabled { p.input } else { p.section }),
                p.section_border,
                cx,
            );
        });
        field
    }

    fn absence_date(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<TeamTextField> {
        if self.absence.dates.len() > index {
            return self.absence.dates[index].clone();
        }
        let date = if index == 0 {
            &self.absence.draft.scheduled_start_date_time
        } else {
            &self.absence.draft.scheduled_end_date_time
        };
        let value = date
            .as_ref()
            .map(|d| d.date_time.clone())
            .unwrap_or_default();
        let root = cx.weak_entity();
        let p = SettingsPalette::from_theme(self.theme);
        let theme = self.theme;
        let locale = self.locale;
        let field = cx.new(|cx| {
            TeamTextField::new(
                cx,
                theme,
                locale,
                "settings.absence.dateFormat",
                "",
                value,
                Some(32),
                32.,
                rgb(p.input),
                p.section_border,
                true,
                move |value, app| {
                    let _ = root.update(app, |this, cx| {
                        let date = if index == 0 {
                            &mut this.absence.draft.scheduled_start_date_time
                        } else {
                            &mut this.absence.draft.scheduled_end_date_time
                        };
                        if let Some(date) = date {
                            date.date_time = value;
                        }
                        cx.notify();
                    });
                },
            )
            .with_font_size(14.)
            .with_id(if index == 0 {
                "absence-start"
            } else {
                "absence-end"
            })
        });
        self.absence.dates.push(field.clone());
        field
    }

    fn save_absence(&mut self, cx: &mut Context<Self>) {
        if self.absence.busy || !self.absence.loaded {
            return;
        }
        if let Err(key) = self.absence.draft.validate() {
            self.absence.error = key.into();
            cx.notify();
            return;
        }
        self.absence.busy = true;
        self.absence.error.clear();
        self.emit_intent(SettingsIntent::SaveAbsence(self.absence.draft.clone()));
        cx.notify();
    }

    pub(super) fn render_absence(
        &mut self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> (gpui::Div, gpui::Stateful<gpui::Div>) {
        let p = SettingsPalette::from_theme(self.theme);
        let busy = self.absence.busy;
        let available = self.absence.loaded && !busy;
        let enabled = self.absence.draft.status != "disabled";
        let edit = available && enabled;
        let external = self.absence.draft.external_audience != "none";
        let scheduled = self.absence.draft.status == "scheduled";
        let header = div()
            .h(px(62.))
            .flex_none()
            .px(px(20.))
            .flex()
            .items_center()
            .gap(px(14.))
            .border_b_1()
            .border_color(rgb(p.border))
            .text_size(px(18.))
            .text_color(rgb(p.text))
            .child(
                div()
                    .id("absence-back")
                    .when(!busy, |element| element.cursor_pointer())
                    .child(self.text("settings.general", ""))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !busy {
                            this.reset_absence(cx);
                        }
                    })),
            )
            .child(fluent_icon("ChevronRightRegular", "muted", 12.))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.text("settings.absence.title", "")),
            );
        let message = self.absence_area(false, edit, width, cx);
        let mut card = div()
            .w_full()
            .p(px(20.))
            .border_1()
            .border_color(rgb(p.section_border))
            .rounded(px(8.))
            .flex()
            .flex_col()
            .text_size(px(14.))
            .text_color(rgb(p.text))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(20.))
                    .child(div().flex_none().child(absence_icon(p)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(self.text("settings.absence.activate", ""))
                            .child(
                                div()
                                    .w_full()
                                    .text_size(px(12.5))
                                    .line_height(px(16.))
                                    .text_color(rgb(p.secondary))
                                    .child(self.text("settings.absence.help", "")),
                            ),
                    )
                    .child(
                        div()
                            .id("absence-toggle")
                            .flex_none()
                            .role(gpui::Role::Switch)
                            .aria_label(self.text("settings.absence.activate", ""))
                            .aria_toggled(if enabled {
                                gpui::Toggled::True
                            } else {
                                gpui::Toggled::False
                            })
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .when(!available, |e| e.opacity(0.4))
                            .child(self.text(
                                if enabled {
                                    "settings.absence.on"
                                } else {
                                    "settings.absence.off"
                                },
                                "",
                            ))
                            .child(self.toggle_control(enabled))
                            .when(available, |element| element.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if available {
                                    this.absence.draft.status =
                                        if enabled { "disabled" } else { "alwaysEnabled" }.into();
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .mt(px(18.))
                    .max_w(px(650.))
                    .flex()
                    .flex_col()
                    .when(!edit, |e| e.opacity(0.4))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .mb(px(6.))
                            .child(div().child(self.text("settings.absence.message", "")))
                            .child(div().id("absence-message-info").child(fluent_icon(
                                "InfoRegular",
                                "muted",
                                16.,
                            ))),
                    )
                    .child(message),
            )
            .child(
                div()
                    .id("absence-external")
                    .role(gpui::Role::CheckBox)
                    .aria_label(self.text("settings.absence.external", ""))
                    .aria_toggled(if external {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .mt(px(26.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when(!edit, |e| e.opacity(0.4))
                    .child(self.checkbox_control(external, edit))
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .child(self.text("settings.absence.external", "")),
                    )
                    .when(edit, |element| element.cursor_pointer())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if edit {
                            this.absence.draft.external_audience =
                                if external { "none" } else { "all" }.into();
                            cx.notify();
                        }
                    })),
            );
        if external {
            let field = self.absence_area(true, edit, width, cx);
            let contacts = self.absence.draft.external_audience == "contactsOnly";
            card = card.child(
                div()
                    .mt(px(14.))
                    .max_w(px(650.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.text("settings.absence.externalMessage", ""))
                    .child(field)
                    .child(
                        div()
                            .id("absence-contacts")
                            .role(gpui::Role::CheckBox)
                            .aria_label(self.text("settings.absence.contacts", ""))
                            .aria_toggled(if contacts {
                                gpui::Toggled::True
                            } else {
                                gpui::Toggled::False
                            })
                            .flex()
                            .gap(px(12.))
                            .child(self.checkbox_control(contacts, edit))
                            .child(self.text("settings.absence.contacts", ""))
                            .when(edit, |element| element.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if edit {
                                    this.absence.draft.external_audience =
                                        if contacts { "all" } else { "contactsOnly" }.into();
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        card = card.child(
            div()
                .id("absence-scheduled")
                .role(gpui::Role::CheckBox)
                .aria_label(self.text("settings.absence.period", ""))
                .aria_toggled(if scheduled {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                })
                .mt(px(28.))
                .flex()
                .items_center()
                .gap(px(12.))
                .when(!edit, |e| e.opacity(0.4))
                .child(self.checkbox_control(scheduled, edit))
                .child(
                    div()
                        .text_color(rgb(p.secondary))
                        .child(self.text("settings.absence.period", "")),
                )
                .when(edit, |element| element.cursor_pointer())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if edit {
                        this.absence.draft.status = if scheduled {
                            "alwaysEnabled"
                        } else {
                            "scheduled"
                        }
                        .into();
                        if !scheduled && this.absence.draft.scheduled_start_date_time.is_none() {
                            let now = chrono::Local::now();
                            let zone =
                                iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_owned());
                            let date = |dt: chrono::DateTime<chrono::Local>| {
                                Some(ReplyDateTime {
                                    date_time: dt.format("%Y-%m-%dT%H:%M:%S").to_string(),
                                    time_zone: zone.clone(),
                                })
                            };
                            this.absence.draft.scheduled_start_date_time = date(now);
                            this.absence.draft.scheduled_end_date_time =
                                date(now + chrono::Duration::days(1));
                        }
                        cx.notify();
                    }
                })),
        );
        if scheduled {
            let mut dates = div()
                .mt(px(16.))
                .max_w(px(650.))
                .flex()
                .flex_col()
                .gap(px(8.));
            for index in 0..2 {
                let zone = if index == 0 {
                    &self.absence.draft.scheduled_start_date_time
                } else {
                    &self.absence.draft.scheduled_end_date_time
                };
                let zone = zone
                    .as_ref()
                    .map(|d| d.time_zone.clone())
                    .unwrap_or_else(|| "UTC".into());
                let field = self.absence_date(index, cx);
                field.update(cx, |f, cx| {
                    f.enabled = edit;
                    f.theme = self.theme;
                    f.locale = self.locale;
                    cx.notify();
                });
                dates = dates
                    .child(
                        div()
                            .child(self.text(
                                if index == 0 {
                                    "settings.absence.start"
                                } else {
                                    "settings.absence.end"
                                },
                                "",
                            ))
                            .child(format!(" ({zone})")),
                    )
                    .child(field);
            }
            card = card.child(dates);
        }
        if busy {
            card = card.child(
                div()
                    .mt(px(16.))
                    .child(self.text("settings.absence.loading", "")),
            );
        }
        if !self.absence.error.is_empty() {
            card = card.child(div().mt(px(16.)).child(self.text(&self.absence.error, "")));
            if !self.absence.loaded && !busy {
                card = card.child(
                    self.absence_button("absence-retry", "settings.absence.retry", false, true)
                        .on_click(cx.listener(|this, _, _, cx| this.open_absence(cx))),
                );
            }
        }
        let can_save = available && self.absence.draft != self.absence.original;
        card = card.child(
            div()
                .mt(px(38.))
                .flex()
                .gap(px(10.))
                .child(
                    self.absence_button("absence-cancel", "settings.absence.cancel", false, !busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !busy {
                                this.reset_absence(cx);
                            }
                        })),
                )
                .child(
                    self.absence_button("absence-save", "settings.absence.save", true, can_save)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if can_save {
                                this.save_absence(cx);
                            }
                        })),
                ),
        );
        let content = div()
            .id("absence-content")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(12.))
            .child(card);
        (header, content)
    }
}

pub(super) fn absence_icon(p: SettingsPalette) -> gpui::Div {
    div()
        .size(px(16.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(rgb(p.secondary))
        .flex()
        .items_center()
        .justify_center()
        .child(fluent_icon("ArrowLeftRegular", "muted", 12.))
}
