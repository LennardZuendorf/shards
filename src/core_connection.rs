//! Resolve and authenticate the local daemon endpoint for a configured vault.

use std::path::{Path, PathBuf};

use serde_json::Value as Json;

use crate::core_client::{vault_digest, CoreClient, CoreClientError};
use crate::core_spawn::{ensure_core, CoreSpawnError};
use crate::error::{exit_code_for_kind, Result, ShardsError};

/// The env var pinning an explicit core endpoint, e.g. `http://127.0.0.1:7878`.
pub const ENV_URL: &str = "SHARDS_HOST_URL";
/// The legacy env var naming the host token file for [`ENV_URL`].
pub const ENV_TOKEN_FILE: &str = "SHARDS_HOST_TOKEN_FILE";
/// The bearer token for [`ENV_URL`], given directly.
pub const ENV_CORE_TOKEN: &str = "SHARDS_CORE_TOKEN";
/// The file holding the bearer token for [`ENV_URL`].
pub const ENV_CORE_TOKEN_FILE: &str = "SHARDS_CORE_TOKEN_FILE";
/// Legacy daemon selection variable. `off` refuses vault operations.
pub const ENV_CORE: &str = "SHARDS_CORE";

/// The resident core this process was told to use, if any.
pub fn url() -> Option<String> {
    std::env::var(ENV_URL)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Connect to a pinned endpoint, or demand-start and validate the daemon for this vault.
pub fn connect(vault: &Path, config: &Path) -> Result<CoreClient> {
    if std::env::var(ENV_CORE).is_ok_and(|value| value.trim().eq_ignore_ascii_case("off")) {
        return Err(ShardsError::CoreUnavailable(
            "SHARDS_CORE=off disables the daemon; unset it to access the vault".into(),
        ));
    }
    let Some(url) = url() else {
        return ensure_core(vault, Some(config))
            .map(|handle| handle.client().clone())
            .map_err(spawn_error);
    };
    let (host, port) = parse_url(&url).ok_or_else(|| {
        ShardsError::Validation(format!(
            "invalid {ENV_URL}: expected http://127.0.0.1:<port>"
        ))
    })?;
    let token = std::env::var(ENV_CORE_TOKEN)
        .ok()
        .filter(|v| !v.trim().is_empty());
    let client = CoreClient::loopback(
        &host,
        port,
        token,
        token_path(port),
        vault_digest(vault).map_err(client_error)?,
    );
    client
        .health_for_binding(config, vault)
        .map_err(client_error)?;
    Ok(client)
}

/// A core-side failure as the CLI reports it. Only a core-rendered envelope keeps its own kind
/// and code; every transport failure is an environment error, exit 1.
pub fn client_error(error: CoreClientError) -> ShardsError {
    match error {
        CoreClientError::Refused { envelope, code, .. } => {
            let kind = envelope
                .get("kind")
                .and_then(Json::as_str)
                .unwrap_or("error")
                .to_string();
            let message = envelope
                .get("message")
                .and_then(Json::as_str)
                .unwrap_or("the resident core refused the call")
                .to_string();
            ShardsError::Remote {
                message,
                code: code.unwrap_or_else(|| exit_code_for_kind(&kind)),
                envelope,
            }
        }
        CoreClientError::VersionMismatch {
            core_version,
            core_protocol,
            client_version,
            client_protocol,
        } => {
            let kind = if core_protocol == client_protocol {
                "core_version_mismatch"
            } else {
                "protocol_mismatch"
            };
            let next_action = "finish active work, run shards daemon stop, then shards daemon start from the intended installation";
            let message = format!("daemon {core_version} (protocol {core_protocol}) and client {client_version} (protocol {client_protocol}) are incompatible");
            ShardsError::Remote {
                envelope: serde_json::json!({
                    "kind": kind, "message": message, "code": 1, "next_action": next_action,
                    "core_protocol": core_protocol, "client_protocol": client_protocol,
                    "core_version": core_version, "client_version": client_version,
                }),
                message: format!("{message}; {next_action}"),
                code: 1,
            }
        }
        CoreClientError::Timeout { deadline } => ShardsError::CoreTimeout(format!(
            "resident core did not answer within {} ms; stop it with `shards daemon stop`, \
             then retry",
            deadline.as_millis()
        )),
        other => ShardsError::CoreUnavailable(other.to_string()),
    }
}

pub fn spawn_error(error: CoreSpawnError) -> ShardsError {
    match error {
        CoreSpawnError::Core(error) => client_error(error),
        other => ShardsError::CoreSpawn(other.to_string()),
    }
}

/// Parse `http://<loopback>:<port>`, rejecting anything that would leak the token off-box.
pub(crate) fn parse_url(url: &str) -> Option<(String, u16)> {
    let rest = url.trim().trim_end_matches('/').strip_prefix("http://")?;
    let (host, port) = rest.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    if port == 0 {
        return None;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host {
        "localhost" | "127.0.0.1" | "::1" => Some((host.to_string(), port)),
        _ => None,
    }
}

/// The token file for a pinned endpoint: `$SHARDS_CORE_TOKEN_FILE`, else the legacy
/// `$SHARDS_HOST_TOKEN_FILE`, else `~/.shards/run/host-<port>.token`.
fn token_path(port: u16) -> PathBuf {
    for var in [ENV_CORE_TOKEN_FILE, ENV_TOKEN_FILE] {
        if let Ok(path) = std::env::var(var) {
            if !path.trim().is_empty() {
                return PathBuf::from(path);
            }
        }
    }
    dirs::home_dir()
        .unwrap_or_default()
        .join(".shards")
        .join("run")
        .join(format!("host-{port}.token"))
}
