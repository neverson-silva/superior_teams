//! Multi-account shell coordination for [`AppRoot`].
//!
//! Keeps disk/IPC/process operations off the GPUI thread via `background_executor`
//! and publishes resolved snapshots to `AccountMenuView`, `SettingsPageView`,
//! main window title, and the native tray tooltip.

use super::*;
use crate::application::account_manager::{
    AccountLaunchOutcome, AccountRecordOutcome, AccountRemovalError,
};
use crate::domain::account::{AccountKind, format_instance_window_title};
use crate::infrastructure::local::account_registry::local_account_manager;
use crate::ui::settings::AccountsSettingsState;

impl AppRoot {
    pub(super) fn apply_instance_window_title(&mut self, title: String, cx: &mut Context<Self>) {
        if self.last_window_title == title {
            return;
        }
        self.last_window_title.clone_from(&title);
        if let Some(tray) = self.native_tray.as_ref() {
            tray.set_tooltip(&title);
        }
        if let Some(window) = self.main_window {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| {
                    window.set_window_title(&title);
                });
            });
        }
    }

    pub(super) fn push_accounts_state_to_views(&mut self, cx: &mut Context<Self>) {
        let active_profile_id = crate::infrastructure::local::instance_profile().to_owned();
        let active_account_kind = crate::infrastructure::local::instance_account_kind();
        let capabilities = active_account_kind.capabilities();
        let active_tenant_id = crate::infrastructure::local::instance_tenant().map(str::to_owned);
        let profiles = self.account_profiles.clone();
        let organizations = serde_json::from_str::<Vec<crate::domain::teams::Organization>>(
            &self.last_organizations_json,
        )
        .unwrap_or_default();
        let signed_in = self.backend.rust().auth_state == AUTHENTICATED;
        let current_profile: serde_json::Value =
            serde_json::from_str(&self.last_profile_json).unwrap_or(serde_json::Value::Null);
        let display_name = current_profile
            .get("displayName")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let email = current_profile
            .get("mail")
            .and_then(serde_json::Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                current_profile
                    .get("userPrincipalName")
                    .and_then(serde_json::Value::as_str)
                    .filter(|v| !v.trim().is_empty())
            })
            .unwrap_or_default()
            .to_owned();

        self.account_menu.update(cx, |view, cx| {
            view.set_account_profiles(
                profiles.clone(),
                active_profile_id.clone(),
                capabilities,
                cx,
            );
        });
        let (feedback, feedback_is_error) = (
            self.accounts_settings_feedback.clone(),
            self.accounts_settings_feedback_is_error,
        );
        self.settings.update(cx, |view, cx| {
            view.set_accounts_state(
                AccountsSettingsState {
                    active_profile_id,
                    active_account_kind,
                    active_capabilities: capabilities,
                    active_tenant_id,
                    authenticated: signed_in,
                    display_name,
                    email,
                    profiles,
                    organizations,
                    feedback,
                    feedback_is_error,
                },
                cx,
            );
        });
    }

    pub(super) fn refresh_account_profiles(&mut self, cx: &mut Context<Self>) {
        let active_profile = crate::infrastructure::local::instance_profile().to_owned();
        let active_kind = crate::infrastructure::local::instance_account_kind();
        cx.spawn(async move |root, cx| {
            let profiles = cx
                .background_executor()
                .spawn(async move {
                    local_account_manager().list_profiles(&active_profile, active_kind)
                })
                .await;
            let _ = root.update(cx, |root, cx| {
                root.account_profiles = profiles;
                root.push_accounts_state_to_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn sync_authenticated_account_record(
        &mut self,
        account_id: String,
        display_name: String,
        email: String,
        organizations: &[crate::domain::teams::Organization],
        cx: &mut Context<Self>,
    ) {
        let active_tenant = crate::infrastructure::local::instance_tenant();
        let active_org_name = active_tenant.and_then(|tenant| {
            organizations
                .iter()
                .find(|org| org.id == tenant)
                .map(|org| org.name.as_str())
        });
        let title = format_instance_window_title(
            (!display_name.trim().is_empty()).then_some(display_name.as_str()),
            (!email.trim().is_empty()).then_some(email.as_str()),
            active_org_name,
        );
        self.apply_instance_window_title(title, cx);

        let home_tenant_id = organizations
            .iter()
            .find(|org| !org.guest)
            .map(|org| org.id.clone());
        let registry_key = format!(
            "{}|{}|{}|{}",
            account_id,
            display_name,
            email,
            home_tenant_id.as_deref().unwrap_or_default()
        );
        if account_id.trim().is_empty() || self.last_synced_account_registry_key == registry_key {
            return;
        }
        self.last_synced_account_registry_key = registry_key;

        let active_profile = crate::infrastructure::local::instance_profile().to_owned();
        let active_kind = crate::infrastructure::local::instance_account_kind();
        let display_name = (!display_name.trim().is_empty()).then_some(display_name);
        let email = (!email.trim().is_empty()).then_some(email);

        cx.spawn(async move |root, cx| {
            let (outcome, profiles) = cx
                .background_executor()
                .spawn(async move {
                    let manager = local_account_manager();
                    let outcome = manager.sync_authenticated_account(
                        &active_profile,
                        active_kind,
                        &account_id,
                        display_name,
                        email,
                        home_tenant_id,
                    );
                    let profiles = manager.list_profiles(&active_profile, active_kind);
                    (outcome, profiles)
                })
                .await;
            let _ = root.update(cx, |root, cx| {
                root.account_profiles = profiles;
                if let Ok(AccountRecordOutcome::DuplicateExisting { .. }) = outcome {
                    let notice = tr(
                        root.locale,
                        "settings.accounts.duplicateNotice",
                        "Esta conta já está conectada em outro perfil salvo.",
                    )
                    .to_string();
                    root.service_notice = Some(notice);
                }
                root.push_accounts_state_to_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn mark_active_account_signed_out(&mut self, cx: &mut Context<Self>) {
        self.last_synced_account_registry_key.clear();
        self.apply_instance_window_title("Superior Teams".to_owned(), cx);
        let active_profile = crate::infrastructure::local::instance_profile().to_owned();
        let active_kind = crate::infrastructure::local::instance_account_kind();
        cx.spawn(async move |root, cx| {
            let profiles = cx
                .background_executor()
                .spawn(async move {
                    let manager = local_account_manager();
                    let _ = manager.mark_signed_out(&active_profile);
                    manager.list_profiles(&active_profile, active_kind)
                })
                .await;
            let _ = root.update(cx, |root, cx| {
                root.account_profiles = profiles;
                root.push_accounts_state_to_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn connect_another_account(&mut self, kind: AccountKind, cx: &mut Context<Self>) {
        self.set_account_profile_open(false, cx);
        self.accounts_settings_feedback.clear();
        self.accounts_settings_feedback_is_error = false;
        let active_profile = crate::infrastructure::local::instance_profile().to_owned();
        let active_kind = crate::infrastructure::local::instance_account_kind();
        cx.spawn(async move |root, cx| {
            let (result, profiles) = cx
                .background_executor()
                .spawn(async move {
                    let manager = local_account_manager();
                    let result = manager.connect_another_account(kind);
                    let profiles = manager.list_profiles(&active_profile, active_kind);
                    (result, profiles)
                })
                .await;
            let _ = root.update(cx, |root, cx| {
                root.account_profiles = profiles;
                if let Err(error) = result {
                    eprintln!("[accounts] could not start separate account instance: {error}");
                    let message = tr(
                        root.locale,
                        "app.errors.openAccountInstance",
                        "Não foi possível abrir outra instância do Superior Teams.",
                    )
                    .to_string();
                    root.service_notice = Some(message.clone());
                    root.accounts_settings_feedback = message;
                    root.accounts_settings_feedback_is_error = true;
                }
                root.push_accounts_state_to_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn open_or_focus_account(&mut self, profile_id: String, cx: &mut Context<Self>) {
        self.set_account_profile_open(false, cx);
        self.accounts_settings_feedback.clear();
        self.accounts_settings_feedback_is_error = false;
        let active_profile = crate::infrastructure::local::instance_profile().to_owned();
        let active_kind = crate::infrastructure::local::instance_account_kind();
        cx.spawn(async move |root, cx| {
            let (result, profiles) = cx
                .background_executor()
                .spawn(async move {
                    let manager = local_account_manager();
                    let result = manager.open_or_focus_account(&profile_id);
                    let profiles = manager.list_profiles(&active_profile, active_kind);
                    (result, profiles)
                })
                .await;
            let _ = root.update(cx, |root, cx| {
                root.account_profiles = profiles;
                if let Err(error) = result {
                    eprintln!("[accounts] could not open account instance: {error}");
                    let message = tr(
                        root.locale,
                        "app.errors.openAccountInstance",
                        "Não foi possível abrir outra instância do Superior Teams.",
                    )
                    .to_string();
                    root.service_notice = Some(message.clone());
                    root.accounts_settings_feedback = message;
                    root.accounts_settings_feedback_is_error = true;
                }
                root.push_accounts_state_to_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn open_or_focus_organization(&mut self, tenant_id: String, cx: &mut Context<Self>) {
        self.set_account_profile_open(false, cx);
        let active_profile = crate::infrastructure::local::instance_profile().to_owned();
        let active_kind = crate::infrastructure::local::instance_account_kind();
        cx.spawn(async move |root, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    local_account_manager().open_or_focus_organization(
                        &active_profile,
                        active_kind,
                        &tenant_id,
                    )
                })
                .await;
            let _ = root.update(cx, |root, cx| match result {
                Ok(AccountLaunchOutcome::FocusedExisting)
                | Ok(AccountLaunchOutcome::SpawnedNew { .. }) => {
                    root.minimize_main_window(cx);
                }
                Err(error) => {
                    eprintln!("[accounts] could not open selected organization: {error}");
                    let message = tr(
                        root.locale,
                        "app.errors.openOrganization",
                        "Não foi possível abrir esta organização do Teams.",
                    )
                    .to_string();
                    root.service_notice = Some(message.clone());
                    root.accounts_settings_feedback = message;
                    root.accounts_settings_feedback_is_error = true;
                    root.push_accounts_state_to_views(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn remove_saved_account(&mut self, profile_id: String, cx: &mut Context<Self>) {
        let active_profile = crate::infrastructure::local::instance_profile().to_owned();
        cx.spawn(async move |root, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    local_account_manager().remove_account(&profile_id, &active_profile)
                })
                .await;
            let _ = root.update(cx, |root, cx| {
                match result {
                    Ok(profiles) => {
                        root.account_profiles = profiles;
                        root.accounts_settings_feedback = tr(
                            root.locale,
                            "settings.accounts.removed",
                            "Conta removida deste dispositivo.",
                        )
                        .to_string();
                        root.accounts_settings_feedback_is_error = false;
                    }
                    Err(error) => {
                        let message = match error {
                            AccountRemovalError::ActiveProfile => tr(
                                root.locale,
                                "settings.accounts.removeActiveError",
                                "Use Sair para desconectar a conta aberta nesta janela.",
                            )
                            .to_string(),
                            AccountRemovalError::InstanceRunning => tr(
                                root.locale,
                                "settings.accounts.removeRunningError",
                                "Feche a janela dessa conta antes de removê-la.",
                            )
                            .to_string(),
                            AccountRemovalError::NotFound => tr(
                                root.locale,
                                "settings.accounts.removeNotFound",
                                "A conta selecionada já foi removida.",
                            )
                            .to_string(),
                            AccountRemovalError::Storage(detail) => {
                                eprintln!("[accounts] could not remove saved account: {detail}");
                                tr(
                                    root.locale,
                                    "settings.accounts.removeFailed",
                                    "Não foi possível remover a conta selecionada.",
                                )
                                .to_string()
                            }
                        };
                        root.service_notice = Some(message.clone());
                        root.accounts_settings_feedback = message;
                        root.accounts_settings_feedback_is_error = true;
                    }
                }
                root.push_accounts_state_to_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn open_accounts_settings_page(&mut self, cx: &mut Context<Self>) {
        self.set_account_profile_open(false, cx);
        self.page = NavigationTarget::Settings;
        self.search_results_visible = false;
        self.rail
            .update(cx, |view, cx| view.set_page(NavigationTarget::Settings, cx));
        self.settings
            .update(cx, |view, cx| view.open_accounts_section(cx));
        self.refresh_account_profiles(cx);
        cx.notify();
    }
}
