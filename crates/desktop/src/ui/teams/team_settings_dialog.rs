use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::Theme,
};
use gpui::{Context, FocusHandle, Render, SharedString, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TeamPermissionSettings {
    pub allow_create_update_channels: bool,
    pub allow_create_private_channels: bool,
    pub allow_delete_channels: bool,
    pub allow_user_edit_messages: bool,
    pub allow_user_delete_messages: bool,
}

impl Default for TeamPermissionSettings {
    fn default() -> Self {
        Self {
            allow_create_update_channels: true,
            allow_create_private_channels: true,
            allow_delete_channels: true,
            allow_user_edit_messages: true,
            allow_user_delete_messages: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamSettingsIntent {
    Saved(TeamPermissionSettings),
}

type IntentHandler = Rc<dyn Fn(TeamSettingsIntent)>;

pub struct TeamSettingsDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub team_name: String,
    pub archived: bool,
    pub visible: bool,
    pub initial_settings: TeamPermissionSettings,
    pub draft_settings: TeamPermissionSettings,
    pub saved: bool,
    pub last_intent: Option<TeamSettingsIntent>,
    action_handler: Option<IntentHandler>,
    focus_handle: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    was_visible: bool,
}

impl TeamSettingsDialog {
    pub fn new(theme: Theme, locale: Locale, team: impl Into<String>) -> Self {
        let initial_settings = TeamPermissionSettings::default();
        Self {
            theme,
            locale,
            team_name: team.into(),
            archived: false,
            visible: false,
            initial_settings,
            draft_settings: initial_settings,
            saved: false,
            last_intent: None,
            action_handler: None,
            focus_handle: None,
            previous_focus: None,
            was_visible: false,
        }
    }

    pub fn open(&mut self) {
        self.draft_settings = self.initial_settings;
        self.saved = false;
        self.visible = true;
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.draft_settings = self.initial_settings;
    }

    pub fn set_archived(&mut self, archived: bool) {
        self.archived = archived;
    }

    pub fn set_settings(&mut self, settings: TeamPermissionSettings) {
        self.initial_settings = settings;
        self.draft_settings = settings;
        self.saved = false;
    }

    pub fn settings(&self) -> TeamPermissionSettings {
        self.initial_settings
    }

    pub fn has_changes(&self) -> bool {
        self.draft_settings != self.initial_settings
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(TeamSettingsIntent) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    fn toggle_option(&mut self, option: usize, cx: &mut Context<Self>) {
        if self.archived {
            return;
        }
        let value = match option {
            0 => &mut self.draft_settings.allow_create_update_channels,
            1 => &mut self.draft_settings.allow_create_private_channels,
            2 => &mut self.draft_settings.allow_delete_channels,
            3 => &mut self.draft_settings.allow_user_edit_messages,
            _ => &mut self.draft_settings.allow_user_delete_messages,
        };
        *value = !*value;
        self.saved = false;
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.archived || !self.has_changes() {
            return;
        }
        self.initial_settings = self.draft_settings;
        self.saved = true;
        let intent = TeamSettingsIntent::Saved(self.initial_settings);
        self.last_intent = Some(intent);
        if let Some(handler) = &self.action_handler {
            handler(intent);
        }
        cx.notify();
    }
}

impl Render for TeamSettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.teams.team_settings_dialog.TeamSettingsDialog");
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
        let values = [
            self.draft_settings.allow_create_update_channels,
            self.draft_settings.allow_create_private_channels,
            self.draft_settings.allow_delete_channels,
            self.draft_settings.allow_user_edit_messages,
            self.draft_settings.allow_user_delete_messages,
        ];
        let options = [
            (
                "team-settings.options.0.label",
                "Criar e editar canais",
                "team-settings.options.0.detail",
                "Membros podem criar canais e alterar suas configurações.",
            ),
            (
                "team-settings.options.1.label",
                "Criar e editar canais privados",
                "team-settings.options.1.detail",
                "Membros podem criar e alterar canais privados.",
            ),
            (
                "team-settings.options.2.label",
                "Excluir canais",
                "team-settings.options.2.detail",
                "Membros podem excluir canais da equipe.",
            ),
            (
                "team-settings.options.3.label",
                "Editar mensagens próprias",
                "team-settings.options.3.detail",
                "Membros podem editar as mensagens que enviaram.",
            ),
            (
                "team-settings.options.4.label",
                "Excluir mensagens próprias",
                "team-settings.options.4.detail",
                "Membros podem excluir as mensagens que enviaram.",
            ),
        ];
        let option_rows = options.into_iter().enumerate().map(
            |(index, (label_key, label, detail_key, detail))| {
                let enabled = values[index];
                div()
                    .id(SharedString::from(format!("team-settings-option-{index}")))
                    .flex()
                    .items_start()
                    .gap(px(9.))
                    .p(px(8.))
                    .rounded(px(5.))
                    .hover(|style| style.bg(rgb(theme.surface2)))
                    .child(
                        div()
                            .size(px(18.))
                            .mt(px(1.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(rgb(if enabled { theme.brand } else { theme.muted }))
                            .bg(rgb(if enabled { theme.brand } else { theme.surface }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                            .child(if enabled { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(tr(locale, label_key, label)),
                            )
                            .child(
                                div()
                                    .text_size(px(9.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(locale, detail_key, detail)),
                            ),
                    )
                    .when(!self.archived, |row| {
                        row.cursor_pointer().on_click(
                            cx.listener(move |this, _, _, cx| this.toggle_option(index, cx)),
                        )
                    })
            },
        );
        let can_save = self.has_changes() && !self.archived;
        div().track_focus(&focus).absolute().inset_0().flex().items_center().justify_center().bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.close();
                    cx.notify();
                }
            }))
            .child(div().flex().flex_col().w(px(520.)).h(px(520.)).max_h(px(680.))
                .p(px(18.)).gap(px(9.)).rounded(px(crate::ui::shared::MODAL_RADIUS)).border_1().border_color(rgb(crate::ui::shared::modal_border_color(theme))).bg(crate::ui::shared::modal_surface_color(theme)).shadow(crate::ui::shared::modal_shadow(theme))
                .child(div().flex().items_center().gap(px(9.))
                    .child(div().size(px(34.)).rounded_full().bg(theme.color("brandWash")).flex().items_center().justify_center().child(fluent_icon("OptionsRegular", "brand", 17.0)))
                    .child(div().flex().flex_col().flex_1().child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr(locale, "team-settings.title", "Configurações da equipe")))
                        .child(div().text_size(px(10.)).text_color(rgb(theme.muted)).child(self.team_name.clone())))
                    .child(div().id("team-settings-close-header").px(px(7.)).text_size(px(17.)).text_color(rgb(theme.muted)).cursor_pointer().child("×")
                        .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(theme, tr(locale, "team-settings.close", "Fechar configurações"))).into())
                        .on_click(cx.listener(|this, _, _, cx| { this.close(); cx.notify(); }))))
                .child(div().text_size(px(11.)).text_color(rgb(theme.muted)).child(tr(locale, "team-settings.description", "Estas opções alteram o que os membros podem fazer nos canais e nas mensagens desta equipe.")))
                .child(div().id("team-settings-options-list").flex().flex_col().flex_1().min_h(px(0.)).gap(px(2.)).overflow_y_scroll().children(option_rows))
                .when(self.saved, |panel| panel.child(div().text_size(px(9.)).text_color(rgb(theme.success)).child(tr(locale, "team-settings.saved", "Configurações salvas."))))
                .child(note(theme, tr(locale, "team-settings.consent", "A alteração exige consentimento administrativo do tenant.")))
                .child(div().flex().justify_end().gap(px(7.)).pt(px(4.))
                    .child(button(theme, locale, "team-settings-close-footer", tr(locale, "team-settings.closeButton", "Fechar"), true, cx.listener(|this, _, _, cx| { this.close(); cx.notify(); })))
                    .child(button(theme, locale, "team-settings-save", tr(locale, "team-settings.save", "Salvar alterações"), can_save, cx.listener(|this, _, _, cx| this.save(cx)))))
            ).into_any_element()
    }
}

fn note(theme: Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(9.))
        .text_color(rgb(theme.muted))
        .child(text.into())
}

fn button(
    theme: Theme,
    locale: Locale,
    id: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let _ = locale;
    div()
        .id(id)
        .px(px(10.))
        .py(px(6.))
        .rounded(px(4.))
        .bg(rgb(if enabled { theme.brand } else { theme.surface2 }))
        .text_color(rgb(if enabled {
            theme.color_rgb("textOnAccent")
        } else {
            theme.muted
        }))
        .text_size(px(10.))
        .cursor_pointer()
        .child(label.into())
        .when(enabled, |button| button.on_click(on_click))
}
