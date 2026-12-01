//! What a settings screen needs to know about Todoist sync: the shared status, whether a token
//! is stored and where, and the `[todoist]` settings. Shared by the CLI and the host tools.
//!
//! Nothing here returns a token. `source` names the place a token lives and never its value.

use std::path::Path;

use serde_json::{json, Value as Json};

use super::client;
use super::secret::{SecretStore, Source};
use super::status::{self, State, Status};
use crate::config::{Config, TodoistConfig};
use crate::error::{Result, ShardsError};

/// The token store for the loaded config. The `[todoist]` section is optional here: a token can
/// be saved before the section exists.
pub fn token_store(cfg: &Config, config_path: &Path) -> SecretStore {
    let section = cfg.todoist.clone().unwrap_or_default();
    client::token_store(&section, config_path, cfg.vault())
}

/// Whether a token is stored, and where. Never the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenInfo {
    pub present: bool,
    pub source: Source,
}

impl TokenInfo {
    fn of(store: &SecretStore) -> TokenInfo {
        let source = store.source();
        TokenInfo {
            present: source != Source::None,
            source,
        }
    }

    /// `{present, source}`.
    pub fn to_json(self) -> Json {
        json!({ "present": self.present, "source": self.source.as_str() })
    }
}

/// Where the token lives now.
pub fn token_info(cfg: &Config, config_path: &Path) -> TokenInfo {
    TokenInfo::of(&token_store(cfg, config_path))
}

/// Store a token (keychain first, then the owner-only file) and report where it landed. The
/// reply and every error leave the value out.
pub fn set_token(cfg: &Config, config_path: &Path, token: &str) -> Result<TokenInfo> {
    let store = token_store(cfg, config_path);
    store.set(token)?;
    Ok(TokenInfo::of(&store))
}

/// Remove the stored token (keychain and file) and report what is left. An environment or
/// `.env` token outlives a clear, and the reply says so.
pub fn clear_token(cfg: &Config, config_path: &Path) -> Result<TokenInfo> {
    let store = token_store(cfg, config_path);
    store.clear()?;
    Ok(TokenInfo::of(&store))
}

/// The status file as a reader sees it, with the stale-`running` rule applied. A corrupt or
/// unreadable file reads as an `error` state naming the fault, so a settings screen can still
/// show the token and fix it.
pub fn status_or_error(vault: &Path) -> Status {
    status::read(vault).unwrap_or_else(|e| Status {
        state: State::Error,
        last_error: Some(e.to_string()),
        ..Status::default()
    })
}

/// The status file fields, plus `token {present, source}` and
/// `config {configured, interval_secs, background, allow_list}`.
pub fn view(cfg: &Config, config_path: &Path) -> Result<Json> {
    let mut out = serde_json::to_value(status_or_error(cfg.vault()))
        .map_err(|e| ShardsError::validation(format!("todoist status: cannot encode: {e}")))?;
    let (configured, section) = match &cfg.todoist {
        Some(section) => (true, section.clone()),
        None => (false, TodoistConfig::default()),
    };
    if let Json::Object(map) = &mut out {
        map.insert("token".into(), token_info(cfg, config_path).to_json());
        map.insert(
            "config".into(),
            json!({
                "configured": configured,
                "interval_secs": section.interval_secs,
                "background": section.background,
                "allow_list": section.projects,
            }),
        );
    }
    Ok(out)
}
