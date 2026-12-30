//! The checks on what a laptop sends, before any of it reaches the vault.

use std::collections::BTreeMap;

use chrono::DateTime;
use serde::de::{Error, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{value::RawValue, Map, Value};
use shards::sync::record::Key;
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

// Borrow field spans so the envelope has a fixed schema and each field can
// retain its protocol-specific error. Even nullable fields must be present.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    #[serde(borrow)]
    since: &'a RawValue,
    #[serde(borrow)]
    epoch: &'a RawValue,
    #[serde(borrow)]
    request: &'a RawValue,
    #[serde(borrow)]
    changes: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item<'a> {
    #[serde(borrow)]
    key: &'a RawValue,
    #[serde(borrow)]
    base: &'a RawValue,
    #[serde(borrow)]
    text: &'a RawValue,
    #[serde(borrow)]
    edited: &'a RawValue,
}

// Serde also accepts positional arrays for structs. Sync requires named fields.
fn object<'a, T: Deserialize<'a>>(input: &'a str) -> Option<T> {
    if !input.trim_start().starts_with('{') {
        return None;
    }
    let mut decoder = serde_json::Deserializer::from_str(input);
    let value = T::deserialize(&mut decoder).ok()?;
    decoder.end().ok()?;
    Some(value)
}

struct Batch;

impl<'de> Visitor<'de> for Batch {
    type Value = Vec<&'de RawValue>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a list of at most 200 changes")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            if items.len() == MAX_CHANGES {
                return Err(A::Error::invalid_length(MAX_CHANGES + 1, &self));
            }
            items.push(item);
        }
        Ok(items)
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

fn change(value: &RawValue) -> Result<Change, &'static str> {
    let item: Item = object(value.get()).ok_or("a change must be {key, base, text, edited}")?;
    let invalid = "key must be text, base and text must be text or null";
    let key = serde_json::from_str::<String>(item.key.get()).map_err(|_| invalid)?;
    let base = serde_json::from_str::<Option<String>>(item.base.get()).map_err(|_| invalid)?;
    let text = serde_json::from_str::<Option<String>>(item.text.get()).map_err(|_| invalid)?;
    let edited = serde_json::from_str::<String>(item.edited.get())
        .ok()
        .filter(|edited| rfc3339(edited))
        .ok_or("edited must be an RFC 3339 time")?;
    Ok(Change {
        key,
        base,
        text,
        edited,
        deleted: None,
    })
}

pub(super) fn request(body: &[u8]) -> Result<Request, &'static str> {
    use serde::Deserializer;
    let fields: Envelope = std::str::from_utf8(body)
        .ok()
        .and_then(object)
        .ok_or("the body must be {since, epoch, request, changes}")?;
    let invalid = "epoch and request must be text or null";
    let epoch = serde_json::from_str::<Option<String>>(fields.epoch.get()).map_err(|_| invalid)?;
    let request =
        serde_json::from_str::<Option<String>>(fields.request.get()).map_err(|_| invalid)?;
    let since = serde_json::from_str::<u64>(fields.since.get())
        .ok()
        .filter(|since| *since <= MAX_SINCE)
        .ok_or("since must be a revision number")?;
    let changes = serde_json::Deserializer::from_str(fields.changes.get())
        .deserialize_seq(Batch)
        .map_err(|_| "changes must be a list of at most 200")?;
    let id_fits = match &request {
        Some(request) => !changes.is_empty() && id(request),
        None => changes.is_empty(),
    };
    if !id_fits {
        return Err("request must be an id when there are changes, else null");
    }
    let changes = changes.into_iter().map(change).collect::<Result<_, _>>()?;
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
    exactly(&body, &["key"])?;
    Some(body.get("key")?.as_str()?.to_string())
}

/// A file stem under `.shards/todoist/`, which may name the `deleted` folder.
fn stem(stem: &str) -> bool {
    matches!(
        Key::parse(&format!("todoist/{stem}")),
        Some(Key::Todoist(_))
    )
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
