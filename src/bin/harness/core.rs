//! The harness is the resident core's strict consumer. In auto mode a hook in an enrolled
//! project must reach the vault's core, spawning it when absent; when it cannot, the hook fails
//! naming the socket, the core pid and the fix. It never runs linked in auto mode: a second
//! writer under a receipt is a correctness bug, not a fallback. `SHARDS_CORE=off` is the
//! operator's explicit linked mode and is honoured as written.
use serde_json::Value;
use shards::{
    cli::{forward, out},
    config::Config,
    core_client::CoreClient,
    core_spawn::{core_pid, ensure_core},
    ShardsError,
};
use std::path::{Path, PathBuf};

/// Why no core serves the vault: the `core_unavailable` envelope and its one-line reason.
pub struct Unavailable {
    pub envelope: Value,
    pub reason: String,
}

/// `Ok` when the hook may run: linked mode, or a core answered for the vault.
pub fn require(config: &Config, config_path: &Path) -> Result<(), Unavailable> {
    if forward::core_off() {
        return Ok(());
    }
    let vault = config.vault();
    let failure = match forward::pinned(vault) {
        Err(error) => Some((socket(vault), error.to_string())),
        Ok(Some(client)) => client
            .health()
            .err()
            .map(|error| (client.endpoint().to_path_buf(), error.to_string())),
        Ok(None) => ensure_core(vault, Some(config_path))
            .err()
            .map(|error| (socket(vault), error.to_string())),
    };
    match failure {
        None => Ok(()),
        Some((socket, why)) => Err(unavailable(vault, &socket, core_pid(vault), &why)),
    }
}

fn socket(vault: &Path) -> PathBuf {
    CoreClient::new(vault)
        .map(|client| client.endpoint().to_path_buf())
        .unwrap_or_default()
}

fn unavailable(vault: &Path, socket: &Path, pid: Option<u32>, why: &str) -> Unavailable {
    let pid_text = pid.map_or_else(
        || "no core pid".to_string(),
        |pid| format!("core pid {pid}"),
    );
    let reason = format!(
        "Shards harness: no resident core serves vault {} ({why}); socket {}, {pid_text}. Run \
         `shards core start`, or install `shards-host` beside `shards`, then retry. The hook \
         never runs in-process while the core is unreachable.",
        vault.display(),
        socket.display()
    );
    let mut envelope = out::error_envelope(&ShardsError::CoreUnavailable(reason.clone()));
    if let Some(map) = envelope.as_object_mut() {
        map.insert("socket".into(), Value::String(socket.display().to_string()));
        if let Some(pid) = pid {
            map.insert("pid".into(), Value::from(pid));
        }
    }
    Unavailable { envelope, reason }
}
