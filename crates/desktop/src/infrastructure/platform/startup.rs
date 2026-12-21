//! OS login-item integration for the optional start-at-login preference.

use std::{path::PathBuf, process::Command};

/// Register or remove this app instance from the current user's login items.
/// The optional background flag is only used by the OS launcher.
pub(crate) fn set_auto_start(enabled: bool, start_in_background: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        return macos::set(enabled, start_in_background);
    }
    #[cfg(target_os = "linux")]
    {
        return linux::set(enabled, start_in_background);
    }
    #[cfg(target_os = "windows")]
    {
        return windows::set(enabled, start_in_background);
    }
    #[allow(unreachable_code)]
    Err("A inicialização automática não é suportada neste sistema.".to_owned())
}

pub(crate) fn remove_auto_start_for_profile(profile_id: &str) -> Result<(), String> {
    let identity = startup_identity_for(profile_id, None);
    #[cfg(target_os = "macos")]
    {
        return macos::remove_for_identity(&identity);
    }
    #[cfg(target_os = "linux")]
    {
        return linux::remove_for_identity(&identity);
    }
    #[cfg(target_os = "windows")]
    {
        return windows::remove_for_identity(&identity);
    }
    #[allow(unreachable_code)]
    Ok(())
}

fn startup_identity_for(profile: &str, tenant: Option<&str>) -> String {
    let mut value = format!("superior-teams-{profile}");
    if let Some(tenant) = tenant {
        value.push('-');
        value.push_str(tenant);
    }
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

fn startup_identity() -> String {
    startup_identity_for(
        crate::infrastructure::local::instance_profile(),
        crate::infrastructure::local::instance_tenant(),
    )
}

fn launch_arguments(start_in_background: bool) -> Vec<String> {
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    let mut result = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].to_string_lossy();
        if matches!(option.as_ref(), "--profile" | "--tenant" | "--account-kind") {
            if let Some(value) = arguments.get(index + 1) {
                result.push(option.into_owned());
                result.push(value.to_string_lossy().into_owned());
                index += 2;
                continue;
            }
        }
        index += 1;
    }
    if start_in_background {
        result.push("--background".to_owned());
    }
    result
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn desktop_exec_arg(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`")
        // Desktop Entry Exec strings interpret percent sequences as field
        // codes. A literal percent must be doubled.
        .replace('%', "%%");
    format!("\"{escaped}\"")
}

fn windows_command_arg(value: &str) -> String {
    let mut result = String::from("\"");
    let mut backslashes = 0;
    for character in value.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                result.push_str(&"\\".repeat(backslashes * 2 + 1));
                result.push('"');
                backslashes = 0;
            }
            _ => {
                result.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                result.push(character);
            }
        }
    }
    result.push_str(&"\\".repeat(backslashes * 2));
    result.push('"');
    result
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    fn launch_agent_path_for(identity: &str) -> Result<PathBuf, String> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "O diretório pessoal não está disponível.".to_owned())?;
        Ok(home
            .join("Library")
            .join("LaunchAgents")
            .join(format!("com.superiorteams.{identity}.plist")))
    }

    fn launch_agent_path() -> Result<PathBuf, String> {
        launch_agent_path_for(&super::startup_identity())
    }

    pub(super) fn remove_for_identity(identity: &str) -> Result<(), String> {
        let path = launch_agent_path_for(identity)?;
        if let Ok(domain) = gui_domain() {
            let service_target = format!("{domain}/com.superiorteams.{identity}");
            let _ = Command::new("launchctl")
                .args(["disable", &service_target])
                .output();
        }
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!(
                "Não foi possível remover o item de início: {error}"
            )),
        }
    }

    fn gui_domain() -> Result<String, String> {
        let uid = Command::new("id")
            .arg("-u")
            .output()
            .map_err(|error| format!("Não foi possível obter o UID do usuário: {error}"))?;
        if !uid.status.success() {
            return Err("Não foi possível obter o UID do usuário.".to_owned());
        }
        Ok(format!(
            "gui/{}",
            String::from_utf8_lossy(&uid.stdout).trim()
        ))
    }

    pub(super) fn set(enabled: bool, start_in_background: bool) -> Result<(), String> {
        let path = launch_agent_path()?;
        let domain = gui_domain()?;
        let service_target = format!("{domain}/com.superiorteams.{}", super::startup_identity());
        if !enabled {
            // Disable future login launches without booting out the current
            // process. The app may itself have been started by this agent.
            let output = Command::new("launchctl")
                .args(["disable", &service_target])
                .output()
                .map_err(|error| format!("Não foi possível desativar o item de início: {error}"))?;
            if !output.status.success() {
                return Err(format!(
                    "launchctl não desativou o item de início: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            match std::fs::remove_file(&path) {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => {
                    return Err(format!(
                        "Não foi possível remover o item de início: {error}"
                    ));
                }
            }
        }

        let executable = std::env::current_exe()
            .map_err(|error| format!("Não foi possível localizar o executável: {error}"))?;
        let mut arguments = vec![executable.to_string_lossy().into_owned()];
        arguments.extend(super::launch_arguments(start_in_background));
        let program_arguments = arguments
            .iter()
            .map(|argument| format!("<string>{}</string>", super::xml_escape(argument)))
            .collect::<String>();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>{}</string><key>ProgramArguments</key><array>{}</array><key>RunAtLoad</key><true/></dict></plist>\n",
            super::xml_escape(&format!("com.superiorteams.{}", super::startup_identity())),
            program_arguments,
        );
        let parent = path
            .parent()
            .ok_or_else(|| "O caminho do item de início é inválido.".to_owned())?;
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Não foi possível criar LaunchAgents: {error}"))?;
        std::fs::write(&path, plist)
            .map_err(|error| format!("Não foi possível gravar o item de início: {error}"))?;
        // `bootstrap` would immediately run a RunAtLoad agent and could
        // launch a second copy of the app. LoginAgents are loaded by macOS at
        // the next login; enable the service now and leave this process alone.
        let output = Command::new("launchctl")
            .args(["enable", &service_target])
            .output()
            .map_err(|error| format!("Não foi possível habilitar o item de início: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "launchctl não habilitou o item de início: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    fn autostart_path_for(identity: &str) -> Result<PathBuf, String> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .ok_or_else(|| "O diretório de configuração não está disponível.".to_owned())?;
        Ok(config.join("autostart").join(format!("{identity}.desktop")))
    }

    fn autostart_path() -> Result<PathBuf, String> {
        autostart_path_for(&super::startup_identity())
    }

    pub(super) fn remove_for_identity(identity: &str) -> Result<(), String> {
        let path = autostart_path_for(identity)?;
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!(
                "Não foi possível remover o item de início: {error}"
            )),
        }
    }

    pub(super) fn set(enabled: bool, start_in_background: bool) -> Result<(), String> {
        let path = autostart_path()?;
        if !enabled {
            match std::fs::remove_file(path) {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => {
                    return Err(format!(
                        "Não foi possível remover o item de início: {error}"
                    ));
                }
            }
        }
        let executable = std::env::current_exe()
            .map_err(|error| format!("Não foi possível localizar o executável: {error}"))?;
        let mut arguments = vec![executable.to_string_lossy().into_owned()];
        arguments.extend(super::launch_arguments(start_in_background));
        let exec = arguments
            .iter()
            .map(|argument| super::desktop_exec_arg(argument))
            .collect::<Vec<_>>()
            .join(" ");
        let contents = format!(
            "[Desktop Entry]\nType=Application\nName=Superior Teams\nComment=Colaboração e reuniões\nExec={exec}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
        );
        let parent = path
            .parent()
            .ok_or_else(|| "O caminho do item de início é inválido.".to_owned())?;
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Não foi possível criar a pasta autostart: {error}"))?;
        std::fs::write(path, contents)
            .map_err(|error| format!("Não foi possível gravar o item de início: {error}"))
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;

    pub(super) fn remove_for_identity(identity: &str) -> Result<(), String> {
        const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let output = Command::new("reg.exe")
            .args(["delete", RUN_KEY, "/v", identity, "/f"])
            .output()
            .map_err(|error| format!("Não foi possível remover o item de início: {error}"))?;
        if output.status.success()
            || String::from_utf8_lossy(&output.stderr).contains("unable to find")
        {
            return Ok(());
        }
        Err(format!(
            "O Registro não removeu o item de início: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }

    pub(super) fn set(enabled: bool, start_in_background: bool) -> Result<(), String> {
        const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let name = super::startup_identity();
        if !enabled {
            let output = Command::new("reg.exe")
                .args(["delete", RUN_KEY, "/v", &name, "/f"])
                .output()
                .map_err(|error| format!("Não foi possível remover o item de início: {error}"))?;
            if output.status.success()
                || String::from_utf8_lossy(&output.stderr).contains("unable to find")
            {
                return Ok(());
            }
            return Err(format!(
                "O Registro não removeu o item de início: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let executable = std::env::current_exe()
            .map_err(|error| format!("Não foi possível localizar o executável: {error}"))?;
        let mut arguments = vec![executable.to_string_lossy().into_owned()];
        arguments.extend(super::launch_arguments(start_in_background));
        let command = arguments
            .iter()
            .map(|argument| super::windows_command_arg(argument))
            .collect::<Vec<_>>()
            .join(" ");
        let output = Command::new("reg.exe")
            .args([
                "add", RUN_KEY, "/v", &name, "/t", "REG_SZ", "/d", &command, "/f",
            ])
            .output()
            .map_err(|error| format!("Não foi possível registrar o item de início: {error}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "O Registro não aceitou o item de início: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_file_values_are_escaped() {
        assert_eq!(xml_escape("a&<\"b"), "a&amp;&lt;&quot;b");
        assert_eq!(desktop_exec_arg("/tmp/a b\"c%f"), "\"/tmp/a b\\\"c%%f\"");
        assert_eq!(
            windows_command_arg("C:\\Apps\\a b.exe"),
            "\"C:\\Apps\\a b.exe\""
        );
    }

    #[test]
    fn identity_is_safe_for_file_and_registry_names() {
        let identity = startup_identity();
        assert!(
            identity
                .chars()
                .all(|value| value.is_ascii_alphanumeric() || value == '-')
        );
    }
}
