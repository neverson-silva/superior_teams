//! Application service and outbound ports for multi-account profile management.
//!
//! Pure coordination layer: depends only on [`crate::domain::account`] and
//! outbound trait ports so profile persistence, process launching, IPC focusing,
//! and local storage cleanup stay decoupled in `infrastructure`.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::domain::account::{
    AccountKind, AccountProfileRecord, DEFAULT_PROFILE_ID, find_duplicate_profile,
    normalize_profile_id, normalize_tenant_id, sort_profiles_for_display,
};

/// Outbound port for persisting the shared local catalog of account profiles.
pub trait AccountRegistryPort: Send + Sync {
    fn load_profiles(&self) -> Result<Vec<AccountProfileRecord>, String>;
    fn save_profiles(&self, profiles: &[AccountProfileRecord]) -> Result<(), String>;
}

/// Outbound port for focusing or launching isolated per-profile app instances.
pub trait AccountLauncherPort: Send + Sync {
    fn focus_running(&self, profile_id: &str, tenant_id: Option<&str>) -> bool;
    fn is_running(&self, profile_id: &str, tenant_id: Option<&str>) -> bool;
    fn spawn_instance(
        &self,
        profile_id: &str,
        account_kind: AccountKind,
        tenant_id: Option<&str>,
    ) -> Result<(), String>;
}

/// Outbound port for purging credentials, autostart entries, and local files of a profile.
pub trait AccountCleanupPort: Send + Sync {
    fn purge_profile(&self, profile_id: &str) -> Result<(), String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountLaunchOutcome {
    FocusedExisting,
    SpawnedNew { profile_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountRecordOutcome {
    Saved,
    DuplicateExisting { existing_profile_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountRemovalError {
    ActiveProfile,
    InstanceRunning,
    NotFound,
    Storage(String),
}

pub struct AccountManager<R, L, C> {
    registry: R,
    launcher: L,
    cleanup: C,
}

impl<R, L, C> AccountManager<R, L, C>
where
    R: AccountRegistryPort,
    L: AccountLauncherPort,
    C: AccountCleanupPort,
{
    pub fn new(registry: R, launcher: L, cleanup: C) -> Self {
        Self {
            registry,
            launcher,
            cleanup,
        }
    }

    pub fn saved_account_kind(&self, profile_id: &str) -> Option<AccountKind> {
        let profile_id = normalize_profile_id(Some(profile_id));
        self.registry
            .load_profiles()
            .ok()?
            .into_iter()
            .find(|record| record.profile_id == profile_id)
            .map(|record| record.account_kind)
    }

    /// Loads registered profiles, prunes abandoned pending logins that are no
    /// longer running, ensures the active profile is represented, and returns
    /// them ordered for display.
    pub fn list_profiles(
        &self,
        active_profile_id: &str,
        active_kind: AccountKind,
    ) -> Vec<AccountProfileRecord> {
        let active_profile_id = normalize_profile_id(Some(active_profile_id));
        let mut profiles = self.registry.load_profiles().unwrap_or_default();
        let mut changed = false;

        let mut abandoned = Vec::new();
        profiles.retain(|record| {
            let stale_pending = record.pending_login
                && record.profile_id != active_profile_id
                && record.profile_id != DEFAULT_PROFILE_ID
                && !self.launcher.is_running(&record.profile_id, None);
            if stale_pending {
                abandoned.push(record.profile_id.clone());
                changed = true;
                false
            } else {
                true
            }
        });

        for profile_id in abandoned {
            let _ = self.cleanup.purge_profile(&profile_id);
        }

        if !profiles
            .iter()
            .any(|record| record.profile_id == active_profile_id)
        {
            let now = now_epoch_secs();
            let entry = if active_profile_id == DEFAULT_PROFILE_ID {
                AccountProfileRecord::new_default(active_kind, now)
            } else {
                AccountProfileRecord::new_pending(active_profile_id.clone(), active_kind, now)
            };
            profiles.push(entry);
            changed = true;
        }

        if changed {
            let _ = self.registry.save_profiles(&profiles);
        }

        sort_profiles_for_display(&mut profiles, &active_profile_id);
        profiles
    }

    pub fn sync_authenticated_account(
        &self,
        profile_id: &str,
        account_kind: AccountKind,
        account_id: &str,
        display_name: Option<String>,
        email: Option<String>,
        home_tenant_id: Option<String>,
    ) -> Result<AccountRecordOutcome, String> {
        let profile_id = normalize_profile_id(Some(profile_id));
        let account_id = account_id.trim().to_owned();
        if account_id.is_empty() {
            return Ok(AccountRecordOutcome::Saved);
        }
        let mut profiles = self.registry.load_profiles().unwrap_or_default();
        let duplicate_id =
            find_duplicate_profile(&profiles, &profile_id, &account_id, account_kind)
                .map(|record| record.profile_id.clone());

        let now = now_epoch_secs();
        let display_name = display_name
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty());
        let email = email.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let home_tenant_id = normalize_tenant_id(home_tenant_id.as_deref());

        if let Some(existing) = profiles
            .iter_mut()
            .find(|record| record.profile_id == profile_id)
        {
            existing.account_kind = account_kind;
            existing.account_id = Some(account_id);
            if display_name.is_some() {
                existing.display_name = display_name;
            }
            if email.is_some() {
                existing.email = email;
            }
            if home_tenant_id.is_some() {
                existing.home_tenant_id = home_tenant_id;
            }
            existing.last_used_at = now;
            existing.pending_login = false;
        } else {
            profiles.push(AccountProfileRecord {
                profile_id,
                account_kind,
                account_id: Some(account_id),
                display_name,
                email,
                home_tenant_id,
                last_used_at: now,
                pending_login: false,
            });
        }

        self.registry.save_profiles(&profiles)?;
        Ok(match duplicate_id {
            Some(existing_profile_id) => AccountRecordOutcome::DuplicateExisting {
                existing_profile_id,
            },
            None => AccountRecordOutcome::Saved,
        })
    }

    pub fn mark_signed_out(&self, profile_id: &str) -> Result<(), String> {
        let profile_id = normalize_profile_id(Some(profile_id));
        let mut profiles = self.registry.load_profiles().unwrap_or_default();
        if let Some(existing) = profiles
            .iter_mut()
            .find(|record| record.profile_id == profile_id)
        {
            existing.account_id = None;
            existing.display_name = None;
            existing.email = None;
            existing.home_tenant_id = None;
            existing.pending_login = profile_id != DEFAULT_PROFILE_ID;
            self.registry.save_profiles(&profiles)?;
        }
        Ok(())
    }

    pub fn connect_another_account(
        &self,
        account_kind: AccountKind,
    ) -> Result<AccountLaunchOutcome, String> {
        let profile_id = format!("account-{}", uuid::Uuid::new_v4().simple());
        let mut profiles = self.registry.load_profiles().unwrap_or_default();
        profiles.push(AccountProfileRecord::new_pending(
            profile_id.clone(),
            account_kind,
            now_epoch_secs(),
        ));
        self.registry.save_profiles(&profiles)?;

        if let Err(error) = self
            .launcher
            .spawn_instance(&profile_id, account_kind, None)
        {
            profiles.retain(|record| record.profile_id != profile_id);
            let _ = self.registry.save_profiles(&profiles);
            return Err(error);
        }

        Ok(AccountLaunchOutcome::SpawnedNew { profile_id })
    }

    pub fn open_or_focus_account(&self, profile_id: &str) -> Result<AccountLaunchOutcome, String> {
        let profile_id = normalize_profile_id(Some(profile_id));
        if self.launcher.focus_running(&profile_id, None) {
            return Ok(AccountLaunchOutcome::FocusedExisting);
        }
        let kind = self
            .saved_account_kind(&profile_id)
            .unwrap_or(AccountKind::WorkOrSchool);
        self.launcher.spawn_instance(&profile_id, kind, None)?;
        Ok(AccountLaunchOutcome::SpawnedNew { profile_id })
    }

    pub fn open_or_focus_organization(
        &self,
        profile_id: &str,
        account_kind: AccountKind,
        tenant_id: &str,
    ) -> Result<AccountLaunchOutcome, String> {
        let profile_id = normalize_profile_id(Some(profile_id));
        let Some(tenant_id) = normalize_tenant_id(Some(tenant_id)) else {
            return Err("Identificador da organização inválido.".to_owned());
        };
        if self.launcher.focus_running(&profile_id, Some(&tenant_id)) {
            return Ok(AccountLaunchOutcome::FocusedExisting);
        }
        self.launcher
            .spawn_instance(&profile_id, account_kind, Some(&tenant_id))?;
        Ok(AccountLaunchOutcome::SpawnedNew { profile_id })
    }

    pub fn remove_account(
        &self,
        profile_id: &str,
        active_profile_id: &str,
    ) -> Result<Vec<AccountProfileRecord>, AccountRemovalError> {
        let profile_id = normalize_profile_id(Some(profile_id));
        let active_profile_id = normalize_profile_id(Some(active_profile_id));
        if profile_id == active_profile_id {
            return Err(AccountRemovalError::ActiveProfile);
        }
        if self.launcher.is_running(&profile_id, None) {
            return Err(AccountRemovalError::InstanceRunning);
        }
        let mut profiles = self
            .registry
            .load_profiles()
            .map_err(AccountRemovalError::Storage)?;
        let before = profiles.len();
        profiles.retain(|record| record.profile_id != profile_id);
        if profiles.len() == before {
            return Err(AccountRemovalError::NotFound);
        }
        self.cleanup
            .purge_profile(&profile_id)
            .map_err(AccountRemovalError::Storage)?;
        self.registry
            .save_profiles(&profiles)
            .map_err(AccountRemovalError::Storage)?;
        sort_profiles_for_display(&mut profiles, &active_profile_id);
        Ok(profiles)
    }

    /// Cleans up a newly spawned secondary profile if its window exits before
    /// the user finishes authenticating.
    pub fn cleanup_pending_profile_on_exit(&self, profile_id: &str) {
        let profile_id = normalize_profile_id(Some(profile_id));
        if profile_id == DEFAULT_PROFILE_ID {
            return;
        }
        let Ok(mut profiles) = self.registry.load_profiles() else {
            return;
        };
        let is_pending = profiles
            .iter()
            .any(|record| record.profile_id == profile_id && record.pending_login);
        if !is_pending {
            return;
        }
        profiles.retain(|record| record.profile_id != profile_id);
        let _ = self.registry.save_profiles(&profiles);
        let _ = self.cleanup.purge_profile(&profile_id);
    }
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct MemoryRegistry(Arc<Mutex<Vec<AccountProfileRecord>>>);

    impl AccountRegistryPort for MemoryRegistry {
        fn load_profiles(&self) -> Result<Vec<AccountProfileRecord>, String> {
            Ok(self.0.lock().expect("registry lock").clone())
        }

        fn save_profiles(&self, profiles: &[AccountProfileRecord]) -> Result<(), String> {
            *self.0.lock().expect("registry lock") = profiles.to_vec();
            Ok(())
        }
    }

    #[derive(Clone, Default)]
    struct FakeLauncher {
        running: Arc<Mutex<Vec<(String, Option<String>)>>>,
        spawned: Arc<Mutex<Vec<(String, AccountKind, Option<String>)>>>,
    }

    impl AccountLauncherPort for FakeLauncher {
        fn focus_running(&self, profile_id: &str, tenant_id: Option<&str>) -> bool {
            self.is_running(profile_id, tenant_id)
        }

        fn is_running(&self, profile_id: &str, tenant_id: Option<&str>) -> bool {
            self.running
                .lock()
                .expect("running lock")
                .iter()
                .any(|(p, t)| p == profile_id && t.as_deref() == tenant_id)
        }

        fn spawn_instance(
            &self,
            profile_id: &str,
            account_kind: AccountKind,
            tenant_id: Option<&str>,
        ) -> Result<(), String> {
            self.spawned.lock().expect("spawned lock").push((
                profile_id.to_owned(),
                account_kind,
                tenant_id.map(str::to_owned),
            ));
            Ok(())
        }
    }

    #[derive(Clone, Default)]
    struct FakeCleanup(Arc<Mutex<Vec<String>>>);

    impl AccountCleanupPort for FakeCleanup {
        fn purge_profile(&self, profile_id: &str) -> Result<(), String> {
            self.0
                .lock()
                .expect("cleanup lock")
                .push(profile_id.to_owned());
            Ok(())
        }
    }

    #[test]
    fn focuses_running_instance_before_spawning_duplicate() {
        let registry = MemoryRegistry::default();
        let launcher = FakeLauncher::default();
        launcher
            .running
            .lock()
            .unwrap()
            .push(("account-abc".into(), None));
        let manager = AccountManager::new(registry, launcher.clone(), FakeCleanup::default());

        let outcome = manager.open_or_focus_account("account-abc").unwrap();
        assert_eq!(outcome, AccountLaunchOutcome::FocusedExisting);
        assert!(launcher.spawned.lock().unwrap().is_empty());
    }

    #[test]
    fn prunes_abandoned_pending_profiles_not_running() {
        let registry = MemoryRegistry::default();
        registry
            .save_profiles(&[
                AccountProfileRecord::new_default(AccountKind::WorkOrSchool, 10),
                AccountProfileRecord::new_pending(
                    "account-stale".into(),
                    AccountKind::WorkOrSchool,
                    20,
                ),
            ])
            .unwrap();
        let cleanup = FakeCleanup::default();
        let manager = AccountManager::new(registry, FakeLauncher::default(), cleanup.clone());

        let listed = manager.list_profiles("default", AccountKind::WorkOrSchool);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].profile_id, "default");
        assert_eq!(cleanup.0.lock().unwrap().as_slice(), ["account-stale"]);
    }

    #[test]
    fn refuses_removing_active_or_running_profiles() {
        let registry = MemoryRegistry::default();
        registry
            .save_profiles(&[
                AccountProfileRecord::new_default(AccountKind::WorkOrSchool, 10),
                AccountProfileRecord {
                    profile_id: "account-2".into(),
                    account_kind: AccountKind::WorkOrSchool,
                    account_id: Some("u2".into()),
                    display_name: Some("Bob".into()),
                    email: Some("bob@contoso.com".into()),
                    home_tenant_id: None,
                    last_used_at: 20,
                    pending_login: false,
                },
            ])
            .unwrap();
        let launcher = FakeLauncher::default();
        launcher
            .running
            .lock()
            .unwrap()
            .push(("account-2".into(), None));
        let cleanup = FakeCleanup::default();
        let manager = AccountManager::new(registry, launcher.clone(), cleanup.clone());

        assert_eq!(
            manager.remove_account("default", "default"),
            Err(AccountRemovalError::ActiveProfile)
        );
        assert_eq!(
            manager.remove_account("account-2", "default"),
            Err(AccountRemovalError::InstanceRunning)
        );

        launcher.running.lock().unwrap().clear();
        let remaining = manager.remove_account("account-2", "default").unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(cleanup.0.lock().unwrap().as_slice(), ["account-2"]);
    }
}
