//! Infrastructure adapters for [`crate::application::account_manager::AccountManager`].
//!
//! - [`FileAccountRegistryAdapter`]: atomic JSON registry stored in the shared
//!   configuration directory (`accounts.json`, schema version 1).
//! - [`ProcessAccountLauncherAdapter`]: focuses running instances via local IPC
//!   or spawns isolated processes with `--profile`, `--account-kind`, and `--tenant`.
//! - [`LocalAccountCleanupAdapter`]: purges OS keyring credentials, autostart
//!   items, RocksDB/cache directories, and preferences for removed secondary profiles.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::application::account_manager::{
    AccountCleanupPort, AccountLauncherPort, AccountManager, AccountRegistryPort,
};
use crate::domain::account::{
    AccountKind, AccountProfileRecord, DEFAULT_PROFILE_ID, normalize_profile_id,
    normalize_tenant_id,
};

const REGISTRY_SCHEMA_VERSION: u32 = 1;
const REGISTRY_FILENAME: &str = "accounts.json";

pub(crate) type LocalAccountManager = AccountManager<
    FileAccountRegistryAdapter,
    ProcessAccountLauncherAdapter,
    LocalAccountCleanupAdapter,
>;

pub(crate) fn local_account_manager() -> LocalAccountManager {
    AccountManager::new(
        FileAccountRegistryAdapter::default(),
        ProcessAccountLauncherAdapter,
        LocalAccountCleanupAdapter,
    )
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountRegistryDocument {
    #[serde(default = "default_schema_version")]
    version: u32,
    #[serde(default)]
    profiles: Vec<AccountProfileRecord>,
}

fn default_schema_version() -> u32 {
    REGISTRY_SCHEMA_VERSION
}

#[derive(Clone, Default)]
pub(crate) struct FileAccountRegistryAdapter {
    path_override: Option<PathBuf>,
}

impl FileAccountRegistryAdapter {
    fn registry_path(&self) -> Result<PathBuf, String> {
        if let Some(path) = &self.path_override {
            return Ok(path.clone());
        }
        super::shared_config_dir()
            .map(|dir| dir.join(REGISTRY_FILENAME))
            .ok_or_else(|| "O diretório de configuração compartilhado não está disponível.".into())
    }
}

impl AccountRegistryPort for FileAccountRegistryAdapter {
    fn load_profiles(&self) -> Result<Vec<AccountProfileRecord>, String> {
        let path = self.registry_path()?;
        match std::fs::read_to_string(&path) {
            Ok(contents) => {
                let document: AccountRegistryDocument = serde_json::from_str(&contents)
                    .map_err(|error| format!("Não foi possível ler accounts.json: {error}"))?;
                Ok(document.profiles)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(format!("Não foi possível abrir accounts.json: {error}")),
        }
    }

    fn save_profiles(&self, profiles: &[AccountProfileRecord]) -> Result<(), String> {
        let path = self.registry_path()?;
        let parent = path
            .parent()
            .ok_or_else(|| "Caminho inválido para o registro de contas.".to_owned())?;
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Não foi possível criar diretório de contas: {error}"))?;
        let document = AccountRegistryDocument {
            version: REGISTRY_SCHEMA_VERSION,
            profiles: profiles.to_vec(),
        };
        let bytes = serde_json::to_vec_pretty(&document).map_err(|error| {
            format!("Não foi possível serializar o registro de contas: {error}")
        })?;
        let temp_path = parent.join(format!(
            "{REGISTRY_FILENAME}.tmp-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&temp_path, bytes)
            .map_err(|error| format!("Não foi possível gravar o registro temporário: {error}"))?;
        if let Err(error) = std::fs::rename(&temp_path, &path) {
            // On Windows, rename fails if the destination already exists.
            #[cfg(windows)]
            {
                let _ = std::fs::remove_file(&path);
                if std::fs::rename(&temp_path, &path).is_ok() {
                    return Ok(());
                }
            }
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!(
                "Não foi possível atualizar o registro de contas: {error}"
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct ProcessAccountLauncherAdapter;

impl AccountLauncherPort for ProcessAccountLauncherAdapter {
    fn focus_running(&self, profile_id: &str, tenant_id: Option<&str>) -> bool {
        super::instance_ipc::try_activate_instance(profile_id, tenant_id)
    }

    fn is_running(&self, profile_id: &str, tenant_id: Option<&str>) -> bool {
        super::instance_ipc::is_instance_running(profile_id, tenant_id)
    }

    fn spawn_instance(
        &self,
        profile_id: &str,
        account_kind: AccountKind,
        tenant_id: Option<&str>,
    ) -> Result<(), String> {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let profile = normalize_profile_id(Some(profile_id));
        let mut command = std::process::Command::new(executable);
        if profile != DEFAULT_PROFILE_ID {
            command.arg("--profile").arg(&profile);
        }
        command
            .arg("--account-kind")
            .arg(account_kind.as_cli_value());
        if let Some(tenant) = normalize_tenant_id(tenant_id) {
            command.arg("--tenant").arg(tenant);
        }
        command
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct LocalAccountCleanupAdapter;

impl AccountCleanupPort for LocalAccountCleanupAdapter {
    fn purge_profile(&self, profile_id: &str) -> Result<(), String> {
        let profile = normalize_profile_id(Some(profile_id));
        if profile == DEFAULT_PROFILE_ID {
            return Err("O perfil principal não pode ser removido desta forma.".to_owned());
        }
        crate::auth::delete_profile_credentials(&profile, None)?;
        let _ = crate::infrastructure::platform::startup::remove_auto_start_for_profile(&profile);

        if let Some(dirs) = super::app_dirs_for(&profile, None) {
            for candidate in [dirs.data_local_dir(), dirs.cache_dir(), dirs.config_dir()] {
                if candidate.exists() {
                    let _ = std::fs::remove_dir_all(candidate);
                }
            }
        }
        if let Some(prefs_dir) = super::preferences_dir_for(&profile, None)
            && prefs_dir.exists()
        {
            let _ = std::fs::remove_dir_all(prefs_dir);
        }
        Ok(())
    }
}
