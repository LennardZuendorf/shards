//! Agent and device keys: what a new one may be, how one is found, and who its owner is to the
//! core. Only the SHA-256 of a secret is ever stored.

use std::collections::BTreeSet;
use std::fmt::Write;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use shards::mcp::remote::{Principal, RemoteMember};
use shards::ShardsError;

use crate::hub::{Grant, Kind};
use crate::vault::DEVICE;

const DAY_MS: i64 = 86_400_000;

/// A key that may be issued.
#[derive(Debug)]
pub struct NewToken {
    pub kind: Kind,
    pub name: String,
    pub scopes: Vec<String>,
    /// Milliseconds since 1970; `None` never expires.
    pub expires: Option<i64>,
}

/// Owner, time zone and members, as `PUT /admin/vault` stores them.
#[derive(Debug)]
pub struct Settings {
    pub owner: String,
    pub timezone: String,
    pub members: Vec<String>,
}

impl Kind {
    /// The kind in the database, and the field that names a key of this kind.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Agent => "agent",
            Kind::Device => "device",
        }
    }
}

/// 1 to 64 letters, digits, `.`, `_` and `-`, starting with a letter or digit.
fn short_name(name: &str) -> bool {
    let rest = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(rest)
}

/// Check the body of `POST /admin/tokens`. The error is the refusal the caller reads.
pub fn parse_new_token(body: &Value, now_ms: i64) -> Result<NewToken, String> {
    let empty = Map::new();
    let body = body.as_object().unwrap_or(&empty);
    let kind = match body.contains_key("device") {
        true => Kind::Device,
        false => Kind::Agent,
    };
    let field = kind.name();
    let known = |key: &str| {
        key == field || key == "days" || (kind == Kind::Agent && matches!(key, "spaces" | "access"))
    };
    if let Some(extra) = body.keys().find(|key| !known(key)) {
        return Err(format!("unknown field: {extra}"));
    }
    let example = match kind {
        Kind::Agent => "claude-cloud",
        Kind::Device => "laptop",
    };
    let name = body
        .get(field)
        .and_then(Value::as_str)
        .filter(|name| short_name(name))
        .ok_or_else(|| format!("{field} must be a short name such as {example}"))?;
    if kind == Kind::Device && name.eq_ignore_ascii_case(DEVICE) {
        return Err(format!(
            "{DEVICE} is the hub's own name; choose another device name"
        ));
    }
    let tasks = body.get("spaces").is_none_or(|spaces| {
        spaces
            .as_array()
            .is_some_and(|list| !list.is_empty() && list.iter().all(|space| space == "tasks"))
    });
    if !tasks {
        return Err("spaces must be a list of tasks".into());
    }
    let access = match body.get("access") {
        None => "write",
        Some(access) => access
            .as_str()
            .filter(|access| matches!(*access, "read" | "write"))
            .ok_or("access must be read or write")?,
    };
    let expires = match body.get("days") {
        Some(Value::Null) => None,
        days => {
            let days = days.map_or(Some(90.0), Value::as_f64);
            let days = days
                .filter(|days| days.fract() == 0.0 && (1.0..=3650.0).contains(days))
                .ok_or("days must be 1 to 3650, or null for no expiry")?;
            Some(now_ms + days as i64 * DAY_MS)
        }
    };
    let scopes = match kind {
        Kind::Agent => vec![format!("tasks:{access}")],
        Kind::Device => Vec::new(),
    };
    Ok(NewToken {
        kind,
        name: name.into(),
        scopes,
        expires,
    })
}

/// `N` bytes from the operating system. Without them no key is safe to hand out.
pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    if let Err(error) = getrandom::fill(&mut bytes) {
        eprintln!("shards-server: the system gives no random bytes: {error}");
        std::process::abort();
    }
    bytes
}

/// Base64url without padding.
fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let group = (0..3).fold(0u32, |group, i| {
            (group << 8) | u32::from(chunk.get(i).copied().unwrap_or(0))
        });
        for i in 0..=chunk.len() {
            let six = (group >> (18 - 6 * i)) & 63;
            text.extend(ALPHABET.get(six as usize).map(|&b| char::from(b)));
        }
    }
    text
}

/// `shards_` and 43 base64url characters of 32 random bytes.
pub fn new_secret() -> String {
    format!("shards_{}", base64url(&random::<32>()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a `String` cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// What the database keeps of a secret.
pub(crate) fn hash(secret: &str) -> String {
    hex(&Sha256::digest(secret))
}

/// The live key of this kind with this secret. A kind never passes for another. An error
/// says nothing about the key: the database could not answer.
pub fn lookup(
    c: &Connection,
    bearer: &str,
    kind: Kind,
    now_ms: i64,
) -> rusqlite::Result<Option<Grant>> {
    let sql = "SELECT id, agent, scopes FROM tokens WHERE hash = ?1 AND kind = ?2 \
               AND revoked IS NULL AND (expires IS NULL OR expires > ?3)";
    c.query_row(sql, params![hash(bearer), kind.name(), now_ms], |row| {
        let scopes: String = row.get(2)?;
        let scopes = serde_json::from_str(&scopes).map_err(unreadable)?;
        Ok(Grant {
            id: row.get(0)?,
            name: row.get(1)?,
            scopes,
        })
    })
    .optional()
}

/// Whether this device has a key that works.
pub(crate) fn device_connected(
    c: &Connection,
    device: &str,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM tokens WHERE kind = ?1 AND agent = ?2 \
               AND revoked IS NULL AND (expires IS NULL OR expires > ?3))";
    c.query_row(sql, params![Kind::Device.name(), device, now_ms], |row| {
        row.get(0)
    })
}

/// A stored value that is not the JSON it must be.
fn unreadable(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

/// The settings, once an owner and a time zone are set.
pub(crate) fn settings(c: &Connection) -> rusqlite::Result<Option<Settings>> {
    let get = |name: &str| -> rusqlite::Result<Option<String>> {
        c.query_row(
            "SELECT value FROM settings WHERE name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()
    };
    let set = |value: Option<String>| value.filter(|value| !value.is_empty());
    let (Some(owner), Some(timezone)) = (set(get("owner")?), set(get("timezone")?)) else {
        return Ok(None);
    };
    let members = match get("members")? {
        Some(json) => serde_json::from_str(&json).map_err(unreadable)?,
        None => Vec::new(),
    };
    Ok(Some(Settings {
        owner,
        timezone,
        members,
    }))
}

/// Every agent that ever had a key. A revoked one stays a member: its tasks still name it.
pub(crate) fn agents(c: &Connection) -> rusqlite::Result<Vec<String>> {
    c.prepare("SELECT DISTINCT agent FROM tokens WHERE kind = 'agent' ORDER BY agent")?
        .query_map([], |row| row.get(0))?
        .collect()
}

/// Keep the first of every name, in order.
pub(crate) fn unique(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    names
        .into_iter()
        .filter(|name| seen.insert(name.clone()))
        .collect()
}

/// `actor` in a vault of a human owner and the agents they sponsor.
pub(crate) fn declare(
    owner: &str,
    agents: &[String],
    actor: &str,
    scopes: &[String],
) -> shards::Result<Principal> {
    let human = RemoteMember {
        id: owner.into(),
        kind: "human".into(),
        sponsor: None,
    };
    let agents = agents.iter().map(|id| RemoteMember {
        id: id.clone(),
        kind: "agent".into(),
        sponsor: Some(owner.into()),
    });
    let members: Vec<RemoteMember> = std::iter::once(human).chain(agents).collect();
    Principal::new(actor, scopes, &members)
}

/// The core's view of a caller, from what is stored.
pub fn principal(c: &Connection, actor: &str, scopes: &[String]) -> shards::Result<Principal> {
    let unreadable = |_| ShardsError::validation("cannot read the hub database");
    let owner = settings(c).map_err(unreadable)?.map(|s| s.owner);
    let agents = agents(c).map_err(unreadable)?;
    declare(owner.as_deref().unwrap_or(""), &agents, actor, scopes)
}
