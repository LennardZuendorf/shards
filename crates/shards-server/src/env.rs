//! The server's configuration, read from environment variables. An empty value counts as unset.

use std::path::PathBuf;
use std::str::FromStr;

const TODOIST_API: &str = "https://api.todoist.com";

/// No `Debug`: this holds secrets.
pub struct Env {
    /// `None` when unset or unusable; the admin routes then answer 503.
    pub admin_secret: Option<String>,
    /// `ADMIN_SECRET` was set, but `serve` cannot use it and must say so.
    pub admin_secret_unusable: bool,
    pub todoist_token: Option<String>,
    pub todoist_credential_key: Option<[u8; 32]>,
    pub todoist_url: String,
    pub port: u16,
    pub data: PathBuf,
    pub max_vault_bytes: u64,
}

impl Env {
    pub fn read(var: impl Fn(&str) -> Option<String>) -> Result<Env, String> {
        let var = |name: &str| var(name).filter(|value| !value.is_empty());
        let set = secret(&var, "ADMIN_SECRET")?;
        let was_set = set.is_some();
        let admin_secret = set.filter(|secret| {
            (32..=512).contains(&secret.len()) && secret.bytes().all(|b| b.is_ascii_graphic())
        });
        let max_vault_mb: u64 = number(&var, "SHARDS_MAX_VAULT_MB", 1024)?;
        Ok(Env {
            admin_secret_unusable: was_set && admin_secret.is_none(),
            admin_secret,
            todoist_token: secret(&var, "TODOIST_TOKEN")?,
            todoist_credential_key: var("SHARDS_TODOIST_CREDENTIAL_KEY")
                .map(|value| credential_key(&value))
                .transpose()?,
            todoist_url: todoist_url(var("TODOIST_URL"))?,
            port: number(&var, "PORT", 8080)?,
            data: var("SHARDS_DATA_DIR")
                .unwrap_or_else(|| "/data".into())
                .into(),
            max_vault_bytes: max_vault_mb
                .checked_mul(1024 * 1024)
                .ok_or("SHARDS_MAX_VAULT_MB is too large")?,
        })
    }
}

fn credential_key(value: &str) -> Result<[u8; 32], String> {
    let invalid = || "SHARDS_TODOIST_CREDENTIAL_KEY must be 64 hexadecimal characters".to_string();
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let mut key = [0; 32];
    for (byte, encoded) in key.iter_mut().zip(value.as_bytes().chunks_exact(2)) {
        let pair = std::str::from_utf8(encoded).map_err(|_| invalid())?;
        *byte = u8::from_str_radix(pair, 16).map_err(|_| invalid())?;
    }
    Ok(key)
}

/// `NAME`, or the content of the file that `NAME_FILE` points to (a Docker secret).
fn secret(var: &impl Fn(&str) -> Option<String>, name: &str) -> Result<Option<String>, String> {
    let file = format!("{name}_FILE");
    match (var(name), var(&file)) {
        (Some(_), Some(_)) => Err(format!("set only one of {name} and {file}")),
        (value, None) => Ok(value),
        (None, Some(path)) => {
            let text = std::fs::read_to_string(&path)
                .map_err(|error| format!("{file}: cannot read {path}: {error}"))?;
            let text = text.trim_end_matches(['\r', '\n']);
            Ok((!text.is_empty()).then(|| text.to_string()))
        }
    }
}

fn number<T: FromStr>(
    var: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: T,
) -> Result<T, String> {
    var(name).map_or(Ok(default), |value| {
        value
            .parse()
            .map_err(|_| format!("{name} is not a valid number: \"{value}\""))
    })
}

/// The override exists for tests. The Todoist token is sent to it, so it must be loopback.
fn todoist_url(value: Option<String>) -> Result<String, String> {
    let Some(url) = value else {
        return Ok(TODOIST_API.into());
    };
    let url = url.trim().trim_end_matches('/');
    // `hub_url` accepts plain http for loopback hosts only, so it doubles as the loopback check.
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"));
    match rest.map(|rest| shards::config::hub_url(&format!("http://{rest}"))) {
        Some(Ok(_)) => Ok(url.to_string()),
        _ => Err("TODOIST_URL accepts a loopback address only".into()),
    }
}
