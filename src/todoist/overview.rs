//! What a settings screen needs to know about Todoist sync: the shared status, whether a token
//! is stored and where, and the `[todoist]` settings. Shared by the CLI and the host tools.
//!
//! Nothing here returns a token. `source` names the place a token lives and never its value.

use std::path::Path;

use serde_json::{json, Value as Json};

use super::client;
use super::secret::{SecretStore, Source};
use super::status::{self, State, Status};
use super::{sync as run_sync, SyncOptions, SyncOutcome, SyncReport};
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

/// The `[todoist]` settings a connect leaves the file with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectConfig {
    pub configured: bool,
    pub interval_secs: u64,
    pub background: bool,
    pub allow_list: Vec<String>,
}

/// The one sync a connect runs, or why it did not run. Never the token.
#[derive(Clone, Debug)]
pub struct FirstSync {
    /// Another sync held the lock; nothing was read, sent or written.
    pub busy: bool,
    pub report: Option<SyncReport>,
    /// A message only: no token, no config value.
    pub error: Option<String>,
}

/// What `connect` came to: where the token lives, the settings now in effect, and the first sync.
#[derive(Clone, Debug)]
pub struct ConnectOutcome {
    pub token: TokenInfo,
    pub config: ConnectConfig,
    pub first_sync: FirstSync,
}

impl ConnectOutcome {
    /// `{token: {present, source}, config: {configured, interval_secs, background, allow_list},
    /// first_sync: {busy, report, error}}`. The token value is never part of it.
    pub fn to_json(&self) -> Json {
        let report = match &self.first_sync.report {
            Some(report) => report.to_json(),
            None => Json::Null,
        };
        json!({
            "token": self.token.to_json(),
            "config": {
                "configured": self.config.configured,
                "interval_secs": self.config.interval_secs,
                "background": self.config.background,
                "allow_list": self.config.allow_list,
            },
            "first_sync": {
                "busy": self.first_sync.busy,
                "report": report,
                "error": self.first_sync.error,
            },
        })
    }
}

/// Connect Todoist from one pasted token: store it, make sure the `[todoist]` section exists with
/// background sync on, then run exactly one sync against the reloaded config.
///
/// Existing `[todoist]` values are never overwritten, and neither is the file's formatting: the
/// write goes through the same `toml_edit` path as `shards config set`. A failed first sync does
/// not roll the token back — the outcome carries the message instead, so the next run retries.
pub fn connect(cfg: &Config, config_path: &Path, token: &str) -> Result<ConnectOutcome> {
    let token = token.trim();
    if token.is_empty() {
        return Err(ShardsError::Validation(
            "todoist connect: the token is empty".to_string(),
        ));
    }
    // Store first: a store failure writes nothing else.
    let info = set_token(cfg, config_path, token)?;
    ensure_defaults(config_path)?;
    // The sync reads the section that was just written, not the copy loaded before it.
    let mut reloaded = crate::config::load_config(Some(config_path), Some(cfg.vault()))?;
    reloaded.trash_policy.clone_from(&cfg.trash_policy);
    reloaded.core.agent.clone_from(&cfg.core.agent);
    let (busy, report, error) = match run_sync(
        &reloaded,
        config_path,
        SyncOptions::new(status::Source::Connect, false),
    ) {
        Ok(SyncOutcome::Busy) => (true, None, None),
        Ok(SyncOutcome::Done(report)) => (false, Some(*report), None),
        Err(error) => (false, None, Some(error.to_string())),
    };
    let (configured, section) = match &reloaded.todoist {
        Some(section) => (true, section.clone()),
        None => (false, TodoistConfig::default()),
    };
    Ok(ConnectOutcome {
        token: info,
        config: ConnectConfig {
            configured,
            interval_secs: section.interval_secs,
            background: section.background,
            allow_list: section.projects,
        },
        first_sync: FirstSync {
            busy,
            report,
            error,
        },
    })
}

/// Add `background = true` and `interval_secs = 300` to `[todoist]`, creating the table when it is
/// absent. A key the owner already set is left untouched, and an unchanged file is not rewritten.
fn ensure_defaults(config_path: &Path) -> Result<()> {
    let text = std::fs::read_to_string(config_path)?;
    let mut doc = text.parse::<toml_edit::DocumentMut>().map_err(|e| {
        ShardsError::Validation(format!("invalid config at {}: {e}", config_path.display()))
    })?;
    let entry = doc
        .entry("todoist")
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()));
    let Some(section) = entry.as_table_like_mut() else {
        return Err(ShardsError::Validation(format!(
            "[todoist] is not a table in {}",
            config_path.display()
        )));
    };
    let mut changed = false;
    if !section.contains_key("background") {
        section.insert("background", toml_edit::Item::Value(true.into()));
        changed = true;
    }
    if !section.contains_key("interval_secs") {
        section.insert("interval_secs", toml_edit::Item::Value(300i64.into()));
        changed = true;
    }
    if changed {
        crate::storage::atomic_write(config_path, &doc.to_string())?;
    }
    Ok(())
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
    let linked = cfg.sync.hub.is_some();
    let mut report = status_or_error(cfg.vault());
    let hub_reported = report.source == Some(status::Source::Hub);
    let token = if linked {
        if !hub_reported {
            report = Status::default();
        }
        report.source = Some(status::Source::Hub);
        // Only the server can report its credential, after an admin check.
        TokenInfo {
            present: false,
            source: Source::None,
        }
    } else {
        if hub_reported {
            report = Status::default();
        }
        token_info(cfg, config_path)
    };
    let mut out = serde_json::to_value(report)
        .map_err(|e| ShardsError::validation(format!("todoist status: cannot encode: {e}")))?;
    let (configured, section) = match &cfg.todoist {
        Some(section) => (true, section.clone()),
        None => (false, TodoistConfig::default()),
    };
    if let Json::Object(map) = &mut out {
        map.insert("token".into(), token.to_json());
        if linked {
            map.insert("hub_reported".into(), json!(hub_reported));
        }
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
