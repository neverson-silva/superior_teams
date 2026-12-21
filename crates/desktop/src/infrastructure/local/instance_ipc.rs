//! Per-(profile, tenant) single-instance IPC adapter.
//!
//! Ensures clicking an already-open account or organization brings its existing
//! window to the foreground instead of spawning a second process that would
//! contend for the RocksDB lock.

use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::domain::account::instance_key;

const IPC_TIMEOUT: Duration = Duration::from_millis(250);

pub(crate) enum InstanceBindOutcome {
    Bound(InstanceIpcGuard),
    AlreadyRunning,
}

pub(crate) struct InstanceIpcGuard {
    shutdown: Arc<AtomicBool>,
    endpoint_path: PathBuf,
    #[cfg(windows)]
    port: u16,
    #[cfg(windows)]
    nonce: String,
}

impl Drop for InstanceIpcGuard {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        // Unblock the blocking accept loop with a quick local poke so the
        // listener thread exits cleanly.
        #[cfg(unix)]
        {
            let _ = std::os::unix::net::UnixStream::connect(&self.endpoint_path);
        }
        #[cfg(windows)]
        {
            let _ = std::net::TcpStream::connect(("127.0.0.1", self.port));
            let _ = &self.nonce;
        }
        let _ = std::fs::remove_file(&self.endpoint_path);
    }
}

fn hashed_key(profile_id: &str, tenant_id: Option<&str>) -> String {
    let key = instance_key(profile_id, tenant_id);
    let digest = Sha256::digest(key.as_bytes());
    let mut hex = String::with_capacity(20);
    for byte in &digest[..10] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn ipc_endpoint_path(profile_id: &str, tenant_id: Option<&str>) -> PathBuf {
    let hash = hashed_key(profile_id, tenant_id);
    #[cfg(unix)]
    {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let user_tag = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_else(|_| "user".to_owned());
        let user_hash = {
            let digest = Sha256::digest(user_tag.as_bytes());
            format!(
                "{:02x}{:02x}{:02x}{:02x}",
                digest[0], digest[1], digest[2], digest[3]
            )
        };
        base.join(format!("st-ipc-{user_hash}-{hash}.sock"))
    }
    #[cfg(windows)]
    {
        let base = super::shared_config_dir()
            .map(|dir| dir.join("instances"))
            .unwrap_or_else(std::env::temp_dir);
        base.join(format!("st-ipc-{hash}.port"))
    }
}

pub(crate) fn is_instance_running(profile_id: &str, tenant_id: Option<&str>) -> bool {
    send_command(profile_id, tenant_id, "ping")
}

pub(crate) fn try_activate_instance(profile_id: &str, tenant_id: Option<&str>) -> bool {
    send_command(profile_id, tenant_id, "activate")
}

#[cfg(unix)]
fn send_command(profile_id: &str, tenant_id: Option<&str>, command: &str) -> bool {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    let path = ipc_endpoint_path(profile_id, tenant_id);
    let Ok(mut stream) = UnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
    if stream.write_all(format!("{command}\n").as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut ack = [0_u8; 8];
    stream.read(&mut ack).is_ok_and(|count| count > 0)
}

#[cfg(windows)]
fn send_command(profile_id: &str, tenant_id: Option<&str>, command: &str) -> bool {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};

    let path = ipc_endpoint_path(profile_id, tenant_id);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Some((port_str, nonce)) = raw.trim().split_once(':') else {
        return false;
    };
    let Ok(port) = port_str.parse::<u16>() else {
        return false;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, IPC_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
    if stream
        .write_all(format!("{nonce} {command}\n").as_bytes())
        .is_err()
    {
        return false;
    }
    let _ = stream.flush();
    let mut ack = [0_u8; 8];
    stream.read(&mut ack).is_ok_and(|count| count > 0)
}

#[cfg(unix)]
pub(crate) fn bind_instance_listener(
    profile_id: &str,
    tenant_id: Option<&str>,
    on_activate: impl Fn() + Send + Sync + 'static,
) -> Result<InstanceBindOutcome, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    let path = ipc_endpoint_path(profile_id, tenant_id);
    if path.exists() {
        if try_activate_instance(profile_id, tenant_id) {
            return Ok(InstanceBindOutcome::AlreadyRunning);
        }
        let _ = std::fs::remove_file(&path);
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let listener = UnixListener::bind(&path)
        .map_err(|error| format!("não foi possível iniciar o IPC da instância: {error}"))?;
    let shutdown = Arc::new(AtomicBool::new(false));
    let worker_shutdown = Arc::clone(&shutdown);
    let on_activate = Arc::new(on_activate);
    let _ = std::thread::Builder::new()
        .name("superior-teams-instance-ipc".to_owned())
        .spawn(move || {
            for incoming in listener.incoming() {
                if worker_shutdown.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
                let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut line).is_ok() {
                    let command = line.trim();
                    if command == "activate" {
                        on_activate();
                    }
                    let _ = stream.write_all(b"ok\n");
                }
            }
        });
    Ok(InstanceBindOutcome::Bound(InstanceIpcGuard {
        shutdown,
        endpoint_path: path,
    }))
}

#[cfg(windows)]
pub(crate) fn bind_instance_listener(
    profile_id: &str,
    tenant_id: Option<&str>,
    on_activate: impl Fn() + Send + Sync + 'static,
) -> Result<InstanceBindOutcome, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let path = ipc_endpoint_path(profile_id, tenant_id);
    if path.exists() {
        if try_activate_instance(profile_id, tenant_id) {
            return Ok(InstanceBindOutcome::AlreadyRunning);
        }
        let _ = std::fs::remove_file(&path);
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("não foi possível iniciar o IPC da instância: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("porta IPC indisponível: {error}"))?
        .port();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    std::fs::write(&path, format!("{port}:{nonce}"))
        .map_err(|error| format!("não foi possível gravar o marcador IPC: {error}"))?;

    let shutdown = Arc::new(AtomicBool::new(false));
    let worker_shutdown = Arc::clone(&shutdown);
    let expected_nonce = nonce.clone();
    let on_activate = Arc::new(on_activate);
    let _ = std::thread::Builder::new()
        .name("superior-teams-instance-ipc".to_owned())
        .spawn(move || {
            for incoming in listener.incoming() {
                if worker_shutdown.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
                let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut line).is_ok() {
                    if let Some((token, command)) = line.trim().split_once(' ')
                        && token == expected_nonce
                    {
                        if command == "activate" {
                            on_activate();
                        }
                        let _ = stream.write_all(b"ok\n");
                    }
                }
            }
        });
    Ok(InstanceBindOutcome::Bound(InstanceIpcGuard {
        shutdown,
        endpoint_path: path,
        port,
        nonce,
    }))
}
