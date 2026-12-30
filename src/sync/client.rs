//! Blocking calls to the hub: the sync routes (device token) and the admin routes.
//!
//! An error names the method, path and status only. Response bodies are never printed, so a hub
//! that echoes a credential cannot leak it.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::{Change, Outcome, Record};
use crate::error::{Result, ShardsError};

/// The envelope `kind` when no reply came: offline, asleep or refused.
pub const KIND_UNREACHABLE: &str = "hub_unreachable";
/// The envelope `kind` when the hub answered with a failure.
pub const KIND_HUB: &str = "hub_error";
/// The envelope `kind` when the hub is not the one the bases describe, or has lost data. The pass
/// forgets them and starts again.
pub const KIND_RESET: &str = "hub_reset";
/// The envelope `kind` when the hub says it stored nothing of a request: it is wrong, too large,
/// the storage is full, or the hub failed before it stored anything.
pub const KIND_REFUSED: &str = "hub_refused";
/// The default time one call may take.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REPLY_BYTES: u64 = 64 * 1024 * 1024;
const TODOIST_CREDENTIAL_PATH: &str = "/admin/todoist/credential";

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialSource {
    Deployment,
    Managed,
    None,
}

#[derive(Deserialize, Serialize)]
pub struct TodoistCredential {
    pub present: bool,
    pub source: CredentialSource,
    pub writable: bool,
}

/// The body of `POST /sync`. Saved while it is in flight, so that a lost reply is asked again.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SyncRequest {
    pub since: u64,
    /// `None` on the first request to a hub.
    pub epoch: Option<String>,
    /// `None` without changes. The hub answers a repeated id without applying anything.
    pub request: Option<String>,
    pub changes: Vec<Change>,
}

#[derive(Debug, Deserialize)]
pub struct SyncReply {
    pub rev: u64,
    pub epoch: String,
    #[serde(default)]
    pub results: Vec<Outcome>,
    #[serde(default)]
    pub records: Vec<Record>,
    #[serde(default)]
    pub more: bool,
}

/// One hub, one credential: a device token for `/sync`, the admin secret for `/admin`.
pub struct Client {
    agent: ureq::Agent,
    base: String,
    bearer: String,
    memories: bool,
}

impl Client {
    /// Probe the public storage health endpoint without attaching any credential.
    pub fn healthy(hub: &str, timeout: Duration) -> bool {
        let client = Self::new(hub, "", timeout);
        client
            .agent
            .get(format!("{}/health", client.base))
            .call()
            .ok()
            .is_some_and(|response| response.status().is_success())
    }

    pub fn new(hub: &str, secret: &str, timeout: Duration) -> Client {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            // The credential is for the configured hub and nowhere it points to.
            .max_redirects(0)
            .build();
        Client {
            agent: config.into(),
            memories: false,
            base: hub.trim_end_matches('/').to_string(),
            bearer: format!("Bearer {secret}"),
        }
    }

    /// One request. `Ok` carries any HTTP status; the caller decides which ones it accepts.
    fn send(&self, method: &str, path: &str, body: Option<&str>) -> Result<(u16, String)> {
        let url = format!("{}{path}", self.base);
        let auth = self.bearer.as_str();
        let response = match (method, body) {
            ("GET", _) => self.agent.get(&url).header("Authorization", auth).call(),
            ("DELETE", _) => self.agent.delete(&url).header("Authorization", auth).call(),
            ("PUT", body) => self
                .agent
                .put(&url)
                .header("Authorization", auth)
                .header("Content-Type", "application/json")
                .send(body.unwrap_or_default()),
            (_, body) => self
                .agent
                .post(&url)
                .header("Authorization", auth)
                .header("Content-Type", "application/json")
                .send(body.unwrap_or_default()),
        };
        let unreachable = || {
            ShardsError::kinded(
                KIND_UNREACHABLE,
                format!("sync: {method} {path} failed: no reply from the hub"),
            )
        };
        let mut response = response.map_err(|_| unreachable())?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_REPLY_BYTES)
            .read_to_string()
            .map_err(|_| unreachable())?;
        Ok((status, text))
    }

    fn call(&self, method: &str, path: &str, body: Option<&Json>) -> Result<String> {
        let body = body.map(Json::to_string);
        let (status, text) = self.send(method, path, body.as_deref())?;
        if !(200..300).contains(&status) {
            return Err(failed(method, path, status));
        }
        Ok(text)
    }

    fn read<T: DeserializeOwned>(method: &str, path: &str, text: &str) -> Result<T> {
        serde_json::from_str(text).map_err(|_| {
            ShardsError::kinded(KIND_HUB, format!("sync: {method} {path} returned bad data"))
        })
    }

    pub fn sync(&self, request: &SyncRequest) -> Result<SyncReply> {
        self.exchange("/sync", request)
    }

    pub fn with_memories(mut self, enabled: bool) -> Self {
        self.memories = enabled;
        self
    }

    pub fn memories_enabled(&self) -> bool {
        self.memories
    }

    /// Probe before uploading any private data, including a pending retry.
    pub fn check_memory_sync(&self) -> Result<()> {
        if self.memories {
            let (status, body) = self.send("GET", "/sync/memories", None)?;
            if status == 200
                && serde_json::from_str::<Json>(&body)
                    .ok()
                    .is_some_and(|v| v["memory_sync"] == 1)
            {
                return Ok(());
            }
        }
        Err(ShardsError::validation(
            "sync: memory replication requires a compatible hub and a memory-enabled device token",
        ))
    }

    /// One device-side exchange on the authenticated live link.
    pub fn check_forwarding(&self) -> Result<()> {
        let reply = self.call("GET", "/sync/forward", None)?;
        if serde_json::from_str::<Json>(&reply).is_ok_and(|r| r["forwarding"] == 1) {
            Ok(())
        } else {
            Err(ShardsError::validation(
                "sync: forwarding requires a compatible hub and forwarding-enabled device token",
            ))
        }
    }

    pub fn forward(&self, message: &Json) -> Result<Json> {
        let path = "/sync/forward";
        Self::read("POST", path, &self.call("POST", path, Some(message))?)
    }

    pub fn sync_memories(&self, request: &SyncRequest) -> Result<SyncReply> {
        if !self.memories {
            return Err(ShardsError::validation(
                "sync: memory replication is disabled",
            ));
        }
        self.exchange("/sync/memories", request)
    }

    fn exchange(&self, path: &str, request: &SyncRequest) -> Result<SyncReply> {
        let body = serde_json::to_string(request)
            .map_err(|e| ShardsError::validation(format!("sync: cannot encode changes: {e}")))?;
        let (status, text) = self.send("POST", path, Some(&body))?;
        let kind = || {
            let body: Json = serde_json::from_str(&text).ok()?;
            Some(body.get("kind")?.as_str()?.to_string())
        };
        if status == 409 && matches!(kind().as_deref(), Some("other_hub" | "cursor_ahead")) {
            return Err(ShardsError::kinded(
                KIND_RESET,
                "sync: the hub is not the one this laptop synced with",
            ));
        }
        if status == 507 {
            return Err(ShardsError::kinded(
                KIND_REFUSED,
                "sync: the hub's storage is full; delete tasks you no longer need",
            ));
        }
        // A failure without this mark may have stored the change, so the request is kept.
        let nothing_stored = status >= 500 && kind().as_deref() == Some("nothing_stored");
        if matches!(status, 400 | 413) || nothing_stored {
            let error = failed("POST", path, status);
            return Err(ShardsError::kinded(KIND_REFUSED, error.to_string()));
        }
        if !(200..300).contains(&status) {
            return Err(failed("POST", path, status));
        }
        Self::read("POST", path, &text)
    }

    /// Whether the hub accepts this device token. An unreachable hub is an error, not a "no".
    pub fn token_works(&self) -> Result<bool> {
        let body = serde_json::to_string(&SyncRequest::default())
            .map_err(|e| ShardsError::validation(format!("sync: cannot encode a request: {e}")))?;
        match self.send("POST", "/sync", Some(&body))?.0 {
            200..=299 => Ok(true),
            401 | 403 => Ok(false),
            status => Err(failed("POST", "/sync", status)),
        }
    }

    /// Store a deleted record's last text again. `false` when the hub has none.
    pub fn restore(&self, key: &str) -> Result<bool> {
        let body = json!({ "key": key }).to_string();
        match self.send("POST", "/sync/restore", Some(&body))?.0 {
            200..=299 => Ok(true),
            404 => Ok(false),
            status => Err(failed("POST", "/sync/restore", status)),
        }
    }

    /// Upload the Todoist bases. `false` when the hub refuses because Todoist is already on.
    pub fn put_todoist_files(&self, files: &BTreeMap<String, String>) -> Result<bool> {
        let body = json!({ "files": files }).to_string();
        match self.send("PUT", "/sync/todoist/files", Some(&body))?.0 {
            200..=299 => Ok(true),
            409 => Ok(false),
            status => Err(failed("PUT", "/sync/todoist/files", status)),
        }
    }

    /// `false` when another device turned Todoist on, so only that one may change it.
    pub fn put_todoist(&self, enabled: bool, projects: &[String], interval: u64) -> Result<bool> {
        let body = json!({ "enabled": enabled, "projects": projects, "interval_secs": interval });
        match self
            .send("PUT", "/sync/todoist", Some(&body.to_string()))?
            .0
        {
            200..=299 => Ok(true),
            409 => Ok(false),
            status => Err(failed("PUT", "/sync/todoist", status)),
        }
    }

    pub fn run_todoist(&self) -> Result<()> {
        match self.send("POST", "/sync/todoist/run", None)?.0 {
            200..=299 => Ok(()),
            409 => Err(ShardsError::validation(
                "sync: Todoist is off on the hub; run `shards sync setup --hub URL` to turn it on",
            )),
            status => Err(failed("POST", "/sync/todoist/run", status)),
        }
    }

    /// The vault's settings, or `null` on a hub that was never set up.
    pub fn get_vault(&self) -> Result<Json> {
        let text = self.call("GET", "/admin/vault", None)?;
        Self::read("GET", "/admin/vault", &text)
    }

    pub fn put_vault(&self, owner: &str, timezone: &str, members: &[String]) -> Result<()> {
        let body = json!({ "owner": owner, "timezone": timezone, "members": members });
        self.call("PUT", "/admin/vault", Some(&body)).map(drop)
    }

    /// Create a token. The reply carries the secret once, in `token`.
    pub fn create_token(&self, request: &Json) -> Result<Json> {
        const PATH: &str = "/admin/tokens";
        let body = request.to_string();
        let (status, text) = self
            .send("POST", PATH, Some(&body))
            .map_err(|_| unknown_token_outcome())?;
        if status >= 500 {
            return Err(unknown_token_outcome());
        }
        if !(200..300).contains(&status) {
            return Err(failed("POST", PATH, status));
        }
        let reply: Json = Self::read("POST", PATH, &text).map_err(|_| unknown_token_outcome())?;
        if reply
            .get("token")
            .and_then(Json::as_str)
            .is_none_or(|token| token.trim().is_empty())
        {
            return Err(unknown_token_outcome());
        }
        Ok(reply)
    }

    pub fn list_tokens(&self) -> Result<Vec<Json>> {
        let text = self.call("GET", "/admin/tokens", None)?;
        Self::read("GET", "/admin/tokens", &text)
    }

    pub fn todoist_credential(&self) -> Result<TodoistCredential> {
        let text = self.call("GET", TODOIST_CREDENTIAL_PATH, None)?;
        Self::read("GET", TODOIST_CREDENTIAL_PATH, &text)
    }

    pub fn set_todoist_credential(
        &self,
        token: &str,
        override_deployment: bool,
    ) -> Result<TodoistCredential> {
        let body = json!({ "token": token, "override_deployment": override_deployment });
        let unknown = || {
            ShardsError::OutcomeUnknown(
            "The server may have saved the Todoist token. Check its credential status before trying again.".into(),
        )
        };
        let (status, text) = self
            .send("PUT", TODOIST_CREDENTIAL_PATH, Some(&body.to_string()))
            .map_err(|_| unknown())?;
        if status == 409 {
            return Err(ShardsError::kinded(
                "todoist_credential_conflict",
                "The server could not replace its Todoist credential. Refresh its credential status before trying again.",
            ));
        }
        if status >= 500 {
            return Err(unknown());
        }
        if !(200..300).contains(&status) {
            return Err(failed("PUT", TODOIST_CREDENTIAL_PATH, status));
        }
        Self::read("PUT", TODOIST_CREDENTIAL_PATH, &text).map_err(|_| unknown())
    }

    pub fn revoke_token(&self, id: &str) -> Result<()> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(ShardsError::validation("sync: not a token id"));
        }
        let path = format!("/admin/tokens/{id}");
        let unknown = || {
            ShardsError::OutcomeUnknown(
            "The server may have revoked the token. Refresh the token list before trying again.".into(),
        )
        };
        match self.send("DELETE", &path, None).map_err(|_| unknown())?.0 {
            200..=299 => Ok(()),
            500..=599 => Err(unknown()),
            status => Err(failed("DELETE", &path, status)),
        }
    }
}

pub(crate) fn unknown_token_outcome() -> ShardsError {
    ShardsError::OutcomeUnknown(
        "The server may have created a token, but the result is unavailable. Refresh the token list before trying again.".into(),
    )
}

fn failed(method: &str, path: &str, status: u16) -> ShardsError {
    let hint = if status == 401 && path.starts_with("/sync") {
        ": the hub no longer accepts this device token; run `shards sync setup --hub URL` again"
    } else {
        ""
    };
    ShardsError::kinded(
        KIND_HUB,
        format!("sync: {method} {path} returned HTTP {status}{hint}"),
    )
}
