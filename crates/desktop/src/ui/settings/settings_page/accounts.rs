//! Dedicated "Accounts" settings section (`SettingsSection::Accounts`).
//!
//! Pure GPUI presentation view: displays the active account, persisted
//! profiles from the shared registry, organizations for multi-tenant accounts,
//! and emits typed [`SettingsIntent`] messages back to `AppRoot`.

use super::*;
use crate::domain::account::{AccountCapabilities, AccountKind, AccountProfileRecord};
use crate::domain::teams::Organization;

#[derive(Clone, Debug)]
pub(crate) struct AccountsSettingsState {
    pub active_profile_id: String,
    pub active_account_kind: AccountKind,
    pub active_capabilities: AccountCapabilities,
    pub active_tenant_id: Option<String>,
    pub authenticated: bool,
    pub display_name: String,
    pub email: String,
    pub profiles: Vec<AccountProfileRecord>,
    pub organizations: Vec<Organization>,
    pub feedback: String,
    pub feedback_is_error: bool,
}

impl Default for AccountsSettingsState {
    fn default() -> Self {
        let active_account_kind = crate::infrastructure::local::instance_account_kind();
        Self {
            active_profile_id: crate::infrastructure::local::instance_profile().to_owned(),
            active_account_kind,
            active_capabilities: active_account_kind.capabilities(),
            active_tenant_id: crate::infrastructure::local::instance_tenant().map(str::to_owned),
            authenticated: false,
            display_name: String::new(),
            email: String::new(),
            profiles: Vec::new(),
            organizations: Vec::new(),
            feedback: String::new(),
            feedback_is_error: false,
        }
    }
}

fn account_initials(label: &str) -> String {
    let mut initials = label
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    if initials.is_empty() {
        initials.push_str("ST");
    }
    initials
}

impl SettingsPageView {
    pub fn set_accounts_state(&mut self, state: AccountsSettingsState, cx: &mut Context<Self>) {
        self.accounts = state;
        cx.notify();
    }

    pub(super) fn render_accounts_settings(
        &self,
        cx: &mut Context<Self>,
    ) -> (impl IntoElement, impl IntoElement) {
        let theme = self.theme;
        let palette = SettingsPalette::from_theme(theme);
        let locale = self.locale;
        let icon_tone = if theme.variant == ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let header_height = px(SETTINGS_HEADER_HEIGHT);

        let header = div()
            .h(header_height)
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .px(px(26.))
            .bg(rgb(palette.header))
            .text_size(px(18.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(palette.text))
            .child(self.text("settings.accounts.title", "Contas"));

        let active_name = if self.accounts.display_name.trim().is_empty() {
            if self.accounts.authenticated {
                tr(locale, "top-bar.microsoftAccount", "Conta Microsoft").to_string()
            } else {
                tr(locale, "top-bar.disconnected", "Desconectado").to_string()
            }
        } else {
            self.accounts.display_name.clone()
        };
        let active_email = if self.accounts.email.trim().is_empty() {
            tr(
                locale,
                "top-bar.identityUnavailable",
                "Identidade não carregada",
            )
            .to_string()
        } else {
            self.accounts.email.clone()
        };
        let kind_badge_label = match self.accounts.active_account_kind {
            AccountKind::WorkOrSchool => {
                tr(locale, "accounts.kind.workOrSchool", "Trabalho ou escola")
            }
            AccountKind::Personal => tr(locale, "accounts.kind.personal", "Pessoal"),
        };
        let active_org_name = self
            .accounts
            .active_tenant_id
            .as_deref()
            .and_then(|tenant| {
                self.accounts
                    .organizations
                    .iter()
                    .find(|org| org.id == tenant)
                    .map(|org| org.name.clone())
            });

        let active_card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(18.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.section))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text))
                    .child(self.text("settings.accounts.currentTitle", "Conta atual nesta janela")),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .size(px(40.))
                                    .flex_none()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(theme.color_rgb("topProfileBackground")))
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                                    .child(SharedString::from(account_initials(&active_name))),
                            )
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(14.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(palette.text))
                                                    .child(SharedString::from(active_name)),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .px(px(7.))
                                                    .py(px(2.))
                                                    .rounded(px(4.))
                                                    .border_1()
                                                    .border_color(rgb(palette.border))
                                                    .bg(rgb(palette.choice_surface))
                                                    .text_size(px(11.))
                                                    .text_color(rgb(palette.secondary))
                                                    .child(kind_badge_label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(rgb(palette.secondary))
                                            .child(SharedString::from(active_email)),
                                    )
                                    .when_some(active_org_name, |column, org_name| {
                                        column.child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(rgb(palette.secondary))
                                                .child(SharedString::from(format!(
                                                    "{}: {org_name}",
                                                    tr(
                                                        locale,
                                                        "settings.accounts.activeOrg",
                                                        "Organização ativa"
                                                    )
                                                ))),
                                        )
                                    }),
                            ),
                    )
                    .when(self.accounts.authenticated, |row| {
                        row.child(
                            div()
                                .id("settings-accounts-sign-out")
                                .flex_none()
                                .h(px(32.))
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(palette.border))
                                .bg(rgb(palette.choice_surface))
                                .hover(|style| style.bg(rgb(palette.hover)))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(palette.text))
                                .child(fluent_icon("SignOutRegular", icon_tone, 14.))
                                .child(tr(locale, "top-bar.signOut", "Sair"))
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.emit_intent(SettingsIntent::SignOutAccountRequested);
                                })),
                        )
                    }),
            );

        let profile_rows = self
            .accounts
            .profiles
            .iter()
            .map(|profile| {
                let is_active = profile.profile_id == self.accounts.active_profile_id;
                let profile_id = profile.profile_id.clone();
                let open_id = profile_id.clone();
                let remove_id = profile_id.clone();
                let title = profile
                    .primary_label()
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if profile.pending_login {
                            tr(
                                locale,
                                "settings.accounts.pendingLogin",
                                "Aguardando login…",
                            )
                            .to_string()
                        } else {
                            tr(locale, "top-bar.microsoftAccount", "Conta Microsoft").to_string()
                        }
                    });
                let subtitle = profile.secondary_label().map(str::to_owned);
                let kind_label = match profile.account_kind {
                    AccountKind::WorkOrSchool => {
                        tr(locale, "accounts.kind.workOrSchool", "Trabalho ou escola")
                    }
                    AccountKind::Personal => tr(locale, "accounts.kind.personal", "Pessoal"),
                };
                div()
                    .id(SharedString::from(format!(
                        "settings-account-row-{profile_id}"
                    )))
                    .w_full()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if is_active {
                        palette.selection_border
                    } else {
                        palette.border
                    }))
                    .bg(rgb(if is_active {
                        palette.nav_selected
                    } else {
                        palette.choice_surface
                    }))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .size(px(32.))
                                    .flex_none()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(theme.color_rgb("topProfileBackground")))
                                    .text_size(px(11.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                                    .child(SharedString::from(account_initials(&title))),
                            )
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(13.))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.text))
                                                    .child(SharedString::from(title)),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .px(px(6.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(rgb(palette.section))
                                                    .text_size(px(10.))
                                                    .text_color(rgb(palette.secondary))
                                                    .child(kind_label),
                                            ),
                                    )
                                    .when_some(subtitle, |column, email| {
                                        column.child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(rgb(palette.secondary))
                                                .child(SharedString::from(email)),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .when(is_active, |actions| {
                                actions.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(theme.brand_bright))
                                        .child(fluent_icon(
                                            "CheckmarkCircleRegular",
                                            icon_tone,
                                            14.,
                                        ))
                                        .child(tr(locale, "settings.accounts.active", "Ativa")),
                                )
                            })
                            .when(!is_active, |actions| {
                                actions
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "settings-account-open-{open_id}"
                                            )))
                                            .h(px(28.))
                                            .px(px(10.))
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(rgb(palette.border))
                                            .bg(rgb(palette.section))
                                            .hover(|style| style.bg(rgb(palette.hover)))
                                            .cursor_pointer()
                                            .text_size(px(12.))
                                            .text_color(rgb(palette.text))
                                            .child(fluent_icon("OpenRegular", icon_tone, 13.))
                                            .child(tr(locale, "settings.accounts.open", "Abrir"))
                                            .on_click(cx.listener(move |this, _, _, _| {
                                                this.emit_intent(
                                                    SettingsIntent::OpenAccountRequested(
                                                        open_id.clone(),
                                                    ),
                                                );
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "settings-account-remove-{remove_id}"
                                            )))
                                            .h(px(28.))
                                            .px(px(8.))
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(rgb(palette.border))
                                            .bg(rgb(palette.section))
                                            .hover(|style| style.bg(rgb(palette.hover)))
                                            .cursor_pointer()
                                            .text_size(px(12.))
                                            .text_color(rgb(theme.danger))
                                            .child(fluent_icon("DeleteRegular", icon_tone, 13.))
                                            .child(tr(
                                                locale,
                                                "settings.accounts.remove",
                                                "Remover",
                                            ))
                                            .on_click(cx.listener(move |this, _, _, _| {
                                                this.emit_intent(
                                                    SettingsIntent::RemoveAccountRequested(
                                                        remove_id.clone(),
                                                    ),
                                                );
                                            })),
                                    )
                            }),
                    )
            })
            .collect::<Vec<_>>();

        let saved_accounts_card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(18.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.section))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.text))
                                    .child(self.text(
                                        "settings.accounts.savedTitle",
                                        "Contas conectadas",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.secondary))
                                    .child(self.text(
                                        "settings.accounts.savedDescription",
                                        "Cada conta abre em uma janela isolada com credenciais, preferências e cache próprios.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-accounts-add-work")
                            .flex_none()
                            .h(px(32.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(6.))
                            .bg(rgb(palette.accent))
                            .hover(|style| style.bg(rgb(theme.color_rgb("brandHover"))))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                            .child(fluent_icon("PersonAddRegular", "dark", 14.))
                            .child(tr(
                                locale,
                                "settings.accounts.addWorkOrSchool",
                                "Adicionar conta (trabalho ou escola)",
                            ))
                            .on_click(cx.listener(|this, _, _, _| {
                                this.emit_intent(SettingsIntent::AddAccountRequested(
                                    AccountKind::WorkOrSchool,
                                ));
                            })),
                    ),
            )
            .when(!self.accounts.feedback.is_empty(), |card| {
                card.child(
                    div()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .bg(rgb(palette.choice_surface))
                        .text_size(px(12.))
                        .text_color(rgb(if self.accounts.feedback_is_error {
                            theme.danger
                        } else {
                            theme.success
                        }))
                        .child(SharedString::from(self.accounts.feedback.clone())),
                )
            })
            .children(profile_rows)
            .child(
                div()
                    .mt(px(4.))
                    .pt(px(10.))
                    .border_t_1()
                    .border_color(rgb(palette.border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(palette.text))
                                    .child(self.text(
                                        "settings.accounts.personalTitle",
                                        "Conta pessoal Microsoft (Outlook / Teams Free)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(palette.secondary))
                                    .child(self.text(
                                        "settings.accounts.personalDescription",
                                        "Usa login de consumidor (MSA) e transporte Skype token para chats e mensagens em tempo real. Equipes corporativas e organizações ficam ocultas.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-accounts-add-personal")
                            .flex_none()
                            .h(px(32.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .bg(rgb(palette.choice_surface))
                            .hover(|style| style.bg(rgb(palette.hover)))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(palette.text))
                            .child(fluent_icon("PersonAddRegular", icon_tone, 14.))
                            .child(tr(
                                locale,
                                "settings.accounts.addPersonal",
                                "Adicionar conta pessoal",
                            ))
                            .on_click(cx.listener(|this, _, _, _| {
                                this.emit_intent(SettingsIntent::AddAccountRequested(
                                    AccountKind::Personal,
                                ));
                            })),
                    ),
            );

        let show_organizations = self.accounts.active_capabilities.organizations_switcher
            && self.accounts.organizations.len() > 1;
        let org_rows = self
            .accounts
            .organizations
            .iter()
            .map(|organization| {
                let is_active = self
                    .accounts
                    .active_tenant_id
                    .as_deref()
                    .map_or(!organization.guest, |active| active == organization.id);
                let tenant_id = organization.id.clone();
                let label = if organization.guest {
                    format!(
                        "{} · {}",
                        organization.name,
                        tr(locale, "settings.accounts.guest", "Convidado")
                    )
                } else {
                    organization.name.clone()
                };
                div()
                    .id(SharedString::from(format!(
                        "settings-org-row-{}",
                        organization.id
                    )))
                    .w_full()
                    .px(px(12.))
                    .py(px(9.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if is_active {
                        palette.selection_border
                    } else {
                        palette.border
                    }))
                    .bg(rgb(palette.choice_surface))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(fluent_icon("BuildingRegular", icon_tone, 15.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(rgb(palette.text))
                                    .child(SharedString::from(label)),
                            ),
                    )
                    .when(is_active, |row| {
                        row.child(
                            div()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(theme.brand_bright))
                                .child(tr(locale, "settings.accounts.active", "Ativa")),
                        )
                    })
                    .when(!is_active, |row| {
                        row.child(
                            div()
                                .id(SharedString::from(format!(
                                    "settings-org-open-{}",
                                    organization.id
                                )))
                                .h(px(28.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .rounded(px(5.))
                                .border_1()
                                .border_color(rgb(palette.border))
                                .bg(rgb(palette.section))
                                .hover(|style| style.bg(rgb(palette.hover)))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(rgb(palette.text))
                                .child(tr(locale, "settings.accounts.open", "Abrir"))
                                .on_click(cx.listener(move |this, _, _, _| {
                                    this.emit_intent(SettingsIntent::SwitchOrganizationRequested(
                                        tenant_id.clone(),
                                    ));
                                })),
                        )
                    })
            })
            .collect::<Vec<_>>();

        let content = div()
            .id("settings-accounts-content")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_menus_outside))
            .child(
                div()
                    .w_full()
                    .max_w(px(1160.))
                    .mx_auto()
                    .px(px(26.))
                    .py(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(active_card)
                    .child(saved_accounts_card)
                    .when(show_organizations, |container| {
                        container.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .p(px(18.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgb(palette.border))
                                .bg(rgb(palette.section))
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text))
                                        .child(tr(locale, "top-bar.organizations", "Organizações")),
                                )
                                .children(org_rows),
                        )
                    }),
            );

        (header, content)
    }
}
