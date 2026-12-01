//! The Todoist REST client: token resolution, blocking GET, pagination, and 429 backoff.
//!
//! The token is read once and lives only in this struct. It is never formatted into an error,
//! a note or a file: every failure names the request path and the HTTP status, nothing else.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use super::secret::SecretStore;
use crate::config::TodoistConfig;
use crate::error::{Result, ShardsError};

/// How many times one request may be retried after a 429 before the pull fails.
pub const MAX_RETRIES: u32 = 3;
/// The longest server-supplied `Retry-After` the pull will honour.
const MAX_RETRY_AFTER_SECS: u64 = 30;

/// The `.env` files that may hold the token: one beside the config, then one in the vault root.
pub fn dotenv_candidates(config_path: &Path, vault: &Path) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = config_path.parent() {
        candidates.push(dir.join(".env"));
    }
    let vault_env = vault.join(".env");
    if !candidates.iter().any(|p| p == &vault_env) {
        candidates.push(vault_env);
    }
    candidates
}

/// The token store for this config: the configured variable, the keychain, the owner-only file,
/// then the legacy `.env` files.
pub fn token_store(cfg: &TodoistConfig, config_path: &Path, vault: &Path) -> SecretStore {
    SecretStore::standard(&cfg.token_env, dotenv_candidates(config_path, vault))
}

/// Read the token through the store. An empty value counts as unset, like every other Shards
/// environment variable. The error names the places searched, never a value.
pub fn resolve_token(cfg: &TodoistConfig, config_path: &Path, vault: &Path) -> Result<String> {
    if let Some(value) = token_store(cfg, config_path, vault).get() {
        return Ok(value);
    }
    let places = dotenv_candidates(config_path, vault)
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(ShardsError::kinded(
        super::KIND_NO_TOKEN,
        format!(
            "todoist: {} is not set (environment, keychain, ~/.shards/secrets/todoist, {places}); \
         run `shards todoist token set`",
            cfg.token_env
        ),
    ))
}

/// One `KEY=VALUE` line from a dotenv file, with optional `export` and matching quotes.
pub(crate) fn read_dotenv(path: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value)
            .trim()
            .to_string();
        if !value.is_empty() {
            return Some(value);
        }
    }
    None
}

/// Percent-encode a pagination cursor so a base64 value survives the query string.
pub fn encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        let plain = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if plain {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `/api/v1/tasks/<id><suffix>` with the id percent-encoded, so an id can never add a path
/// segment or a query.
fn task_path(id: &str, suffix: &str) -> String {
    format!("/api/v1/tasks/{}{suffix}", encode_component(id))
}

/// A blocking Todoist client scoped to one pull.
pub struct Client {
    agent: ureq::Agent,
    base: String,
    token: String,
    retries: Cell<u32>,
}

impl Client {
    pub fn new(base_url: &str, token: String) -> Client {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .build();
        Client {
            agent: config.into(),
            base: base_url.trim_end_matches('/').to_string(),
            token,
            retries: Cell::new(0),
        }
    }

    /// How many 429 retries this pull performed.
    pub fn retries(&self) -> u32 {
        self.retries.get()
    }

    /// One page of a list endpoint, following `next_cursor` (and the older `items` shape).
    pub fn get_all<T: DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let mut out: Vec<T> = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let request = match &cursor {
                Some(cursor) => {
                    let sep = if path.contains('?') { '&' } else { '?' };
                    format!("{path}{sep}cursor={}", encode_component(cursor))
                }
                None => path.to_string(),
            };
            let page = self.send("GET", &request, None, false)?;
            let (items, next) = split_page(page, path)?;
            for item in items {
                out.push(
                    serde_json::from_value(item).map_err(|_| {
                        invalid_shape("GET", path, "an item had an unexpected shape")
                    })?,
                );
            }
            match next {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        Ok(out)
    }

    /// One task by id: `None` only on HTTP 404, which is how Todoist reports a deleted task.
    /// Any other failure is an error, so an outage or a 5xx is never read as "deleted".
    pub fn get_task(&self, id: &str) -> Result<Option<super::model::TaskIn>> {
        let path = task_path(id, "");
        match self.send("GET", &path, None, true)? {
            Json::Null => Ok(None),
            body => serde_json::from_value(body)
                .map(Some)
                .map_err(|_| invalid_shape("GET", &path, "the task had an unexpected shape")),
        }
    }

    /// Update the given fields of one task.
    pub fn update_task(&self, id: &str, fields: &Json) -> Result<()> {
        self.post(&task_path(id, ""), fields)
    }

    /// Move a task to another project, section or parent. Todoist takes the destination in the
    /// body; the caller sends one destination field per call.
    pub fn move_task(&self, id: &str, destination: &Json) -> Result<()> {
        self.post(&task_path(id, "/move"), destination)
    }

    /// Complete a task (a recurring task moves to its next occurrence).
    pub fn close_task(&self, id: &str) -> Result<()> {
        self.post_empty(&task_path(id, "/close"))
    }

    /// Reopen a completed task.
    pub fn reopen_task(&self, id: &str) -> Result<()> {
        self.post_empty(&task_path(id, "/reopen"))
    }

    /// A POST whose success body is not used.
    fn post(&self, path: &str, body: &Json) -> Result<()> {
        self.send("POST", path, Some(body), false).map(|_| ())
    }

    /// A POST with an empty JSON object, for endpoints that take no fields.
    fn post_empty(&self, path: &str) -> Result<()> {
        self.post(path, &Json::Object(Default::default()))
    }

    /// Create a task and return its new Todoist id.
    pub fn create_task(&self, fields: &Json) -> Result<String> {
        let created = self.send("POST", "/api/v1/tasks", Some(fields), false)?;
        created
            .get("id")
            .and_then(|id| id.as_str().map(str::to_string))
            .filter(|id| !id.is_empty())
            .ok_or_else(|| invalid_shape("POST", "/api/v1/tasks", "the response had no task id"))
    }

    /// The only transport: bounded, reported retry on 429, redacted errors. `not_found_ok`
    /// turns an HTTP 404 into `Json::Null` instead of an error; an empty success body to a POST
    /// (close, reopen) also comes back as `null`.
    fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<&Json>,
        not_found_ok: bool,
    ) -> Result<Json> {
        let url = format!("{}{}", self.base, path);
        let payload = body.map(Json::to_string);
        let auth = format!("Bearer {}", self.token);
        let mut attempt: u32 = 0;
        loop {
            let response = match &payload {
                Some(text) => self
                    .agent
                    .post(&url)
                    .header("Authorization", &auth)
                    .header("Accept", "application/json")
                    .header("Content-Type", "application/json")
                    .send(text.as_str()),
                None => self
                    .agent
                    .get(&url)
                    .header("Authorization", &auth)
                    .header("Accept", "application/json")
                    .call(),
            };
            let mut response = match response {
                Ok(response) => response,
                Err(error) => {
                    return Err(ShardsError::Validation(format!(
                        "todoist: {method} {path} failed: {error}"
                    )))
                }
            };
            let status = response.status().as_u16();
            if status == 429 {
                if attempt >= MAX_RETRIES {
                    return Err(http_error(method, path, status));
                }
                let wait = retry_after(response.headers(), attempt);
                self.retries.set(self.retries.get() + 1);
                attempt += 1;
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
                continue;
            }
            if not_found_ok && status == 404 {
                return Ok(Json::Null);
            }
            if !(200..300).contains(&status) {
                return Err(http_error(method, path, status));
            }
            let text = response
                .body_mut()
                .read_to_string()
                .map_err(|_| invalid_shape(method, path, "the body was not readable"))?;
            if payload.is_some() && text.trim().is_empty() {
                return Ok(Json::Null);
            }
            return serde_json::from_str(&text)
                .map_err(|_| invalid_shape(method, path, "the body was not JSON"));
        }
    }
}

/// Honour `Retry-After` seconds, else back off 250 ms, 500 ms, 1 s.
fn retry_after(headers: &ureq::http::HeaderMap, attempt: u32) -> Duration {
    if let Some(seconds) = headers
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
    {
        return Duration::from_secs(seconds.min(MAX_RETRY_AFTER_SECS));
    }
    Duration::from_millis(250u64 << attempt.min(3))
}

fn split_page(page: Json, path: &str) -> Result<(Vec<Json>, Option<String>)> {
    match page {
        Json::Array(items) => Ok((items, None)),
        Json::Object(mut map) => {
            let items = map
                .remove("results")
                .or_else(|| map.remove("items"))
                .and_then(|value| value.as_array().cloned())
                .ok_or_else(|| invalid_shape("GET", path, "no results array"))?;
            let next = map
                .remove("next_cursor")
                .and_then(|value| value.as_str().map(str::to_string))
                .filter(|cursor| !cursor.is_empty());
            Ok((items, next))
        }
        _ => Err(invalid_shape("GET", path, "expected an array or an object")),
    }
}

fn http_error(method: &str, path: &str, status: u16) -> ShardsError {
    ShardsError::Validation(format!("todoist: {method} {path} returned HTTP {status}"))
}

fn invalid_shape(method: &str, path: &str, detail: &str) -> ShardsError {
    ShardsError::Validation(format!(
        "todoist: {method} {path} returned bad data: {detail}"
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_dotenv_line_is_read_with_quotes_and_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".env");
        std::fs::write(
            &path,
            "# comment\nOTHER=x\nexport TODOIST_API_TOKEN='secret-value'\n",
        )
        .unwrap();
        assert_eq!(
            read_dotenv(&path, "TODOIST_API_TOKEN").as_deref(),
            Some("secret-value")
        );
        assert_eq!(read_dotenv(&path, "MISSING"), None);
    }

    #[test]
    fn a_cursor_is_percent_encoded() {
        assert_eq!(encode_component("a+b/c="), "a%2Bb%2Fc%3D");
        assert_eq!(encode_component("abc-_.~"), "abc-_.~");
    }
}
