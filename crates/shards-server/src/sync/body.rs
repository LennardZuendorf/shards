//! The checks on what a laptop sends, before any of it reaches the vault.

use std::collections::BTreeMap;

use chrono::DateTime;
use serde_json::{Map, Value};
use shards::sync::Change;

const MAX_CHANGES: usize = 200;
/// The largest revision a JSON number carries exactly.
const MAX_SINCE: u64 = (1 << 53) - 1;

/// A checked `POST /sync` body.
pub(super) struct Request {
    pub since: u64,
    pub epoch: Option<String>,
    /// Set exactly when there are changes.
    pub request: Option<String>,
    pub changes: Vec<Change>,
}

fn exactly<'a>(value: &'a Value, names: &[&str]) -> Option<&'a Map<String, Value>> {
    let object = value.as_object()?;
    (object.len() == names.len() && names.iter().all(|name| object.contains_key(*name)))
        .then_some(object)
}

/// Text or null. `None` for anything else.
fn optional(value: Option<&Value>) -> Option<Option<String>> {
    match value? {
        Value::Null => Some(None),
        Value::String(text) => Some(Some(text.clone())),
        _ => None,
    }
}

fn id(text: &str) -> bool {
    let part = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    (1..=100).contains(&text.len()) && text.bytes().all(part)
}

/// `YYYY-MM-DDThh:mm:ss`, an optional fraction, then `Z` or an offset.
fn rfc3339(text: &str) -> bool {
    text.as_bytes().get(10) == Some(&b'T')
        && !text.contains('z')
        && DateTime::parse_from_rfc3339(text).is_ok()
}

fn change(value: &Value) -> Result<Change, &'static str> {
    let fields = exactly(value, &["key", "base", "text", "edited"])
        .ok_or("a change must be {key, base, text, edited}")?;
    let key = fields.get("key").and_then(Value::as_str);
    let (Some(key), Some(base), Some(text)) = (
        key,
        optional(fields.get("base")),
        optional(fields.get("text")),
    ) else {
        return Err("key must be text, base and text must be text or null");
    };
    let edited = fields.get("edited").and_then(Value::as_str);
    let edited = edited
        .filter(|edited| rfc3339(edited))
        .ok_or("edited must be an RFC 3339 time")?;
    Ok(Change {
        key: key.to_string(),
        base,
        text,
        edited: edited.to_string(),
        deleted: None,
    })
}

pub(super) fn request(body: &[u8]) -> Result<Request, &'static str> {
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let fields = exactly(&body, &["since", "epoch", "request", "changes"])
        .ok_or("the body must be {since, epoch, request, changes}")?;
    let (Some(epoch), Some(request)) = (
        optional(fields.get("epoch")),
        optional(fields.get("request")),
    ) else {
        return Err("epoch and request must be text or null");
    };
    let since = fields.get("since").and_then(Value::as_u64);
    let since = since
        .filter(|since| *since <= MAX_SINCE)
        .ok_or("since must be a revision number")?;
    let changes = fields.get("changes").and_then(Value::as_array);
    let changes = changes
        .filter(|changes| changes.len() <= MAX_CHANGES)
        .ok_or("changes must be a list of at most 200")?;
    let id_fits = match &request {
        Some(request) => !changes.is_empty() && id(request),
        None => changes.is_empty(),
    };
    if !id_fits {
        return Err("request must be an id when there are changes, else null");
    }
    let changes = changes.iter().map(change).collect::<Result<_, _>>()?;
    Ok(Request {
        since,
        epoch,
        request,
        changes,
    })
}

/// The key of `{key}`.
pub(super) fn key(body: &[u8]) -> Option<String> {
    let body: Value = serde_json::from_slice(body).ok()?;
    Some(body.get("key")?.as_str()?.to_string())
}

/// A file stem under `.shards/todoist/`, which may name the `deleted` folder.
fn stem(stem: &str) -> bool {
    let name = stem.strip_prefix("deleted/").unwrap_or(stem);
    let part = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    (1..=200).contains(&name.len()) && !name.starts_with('.') && name.bytes().all(part)
}

/// The files of `{files: {stem: text}}`, all checked before any is written.
pub(super) fn files(body: &[u8]) -> Result<BTreeMap<String, String>, &'static str> {
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let files = exactly(&body, &["files"])
        .and_then(|fields| fields.get("files")?.as_object())
        .ok_or("the body must be {files: {stem: text}}")?;
    files
        .iter()
        .map(|(name, text)| {
            if !stem(name) {
                return Err("a file stem must be a plain file name");
            }
            let text = text.as_str().ok_or("a file must be text")?;
            Ok((name.clone(), text.to_string()))
        })
        .collect()
}
