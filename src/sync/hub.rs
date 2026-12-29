//! Applying a laptop's changes to the hub's vault.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use crate::config::Config;
use crate::domain::tasks::{
    conflicts_dir, folder, lock_entity, move_if_needed, persist, root, validated,
};
use crate::error::{Result, ShardsError};
use crate::fm::{dump_doc, Doc, Value};
use crate::ids::{generate_id, sha256_hex};
use crate::model::common::{meta_str, meta_time};
use crate::model::task::is_terminal;
use crate::storage::{atomic_write, create_lock, hold, safe_resolve};
use crate::sync::merge::{incoming_doc, merge, normalize, Side};
use crate::sync::record::{self, Key};
use crate::sync::{Change, Outcome, Verdict};
use crate::timefmt::{iso_z, now_utc, parse_since};

/// Merge each change into the vault. A bad change is reported in its own outcome. The whole call
/// fails for a vault without a tasks space, and for a lock or I/O error: the machine failed there,
/// so no verdict about the change would hold.
///
/// A task lives at `open/<id>.md` or `done/<id>.md`, so no change ever scans the vault.
pub fn apply(cfg: &Config, changes: &[Change]) -> Result<Vec<Outcome>> {
    root(cfg)?;
    changes
        .iter()
        .map(|change| {
            let verdict = match apply_one(cfg, change) {
                Ok(verdict) => verdict,
                Err(error) if fails_the_call(&error) => return Err(error),
                Err(error) => Verdict::Invalid {
                    message: error.to_string(),
                },
            };
            Ok(Outcome {
                key: change.key.clone(),
                verdict,
            })
        })
        .collect()
}

/// Bad data and a bad name belong to one change. Failing the batch for them would block every
/// later batch from the same laptop.
fn fails_the_call(error: &ShardsError) -> bool {
    use std::io::ErrorKind::{InvalidData, InvalidFilename};
    match error.inner() {
        ShardsError::Lock(_) => true,
        ShardsError::Io(io) => !matches!(io.kind(), InvalidData | InvalidFilename),
        _ => false,
    }
}

fn invalid(message: &str) -> ShardsError {
    ShardsError::Validation(message.to_string())
}

fn apply_one(cfg: &Config, change: &Change) -> Result<Verdict> {
    match Key::parse(&change.key) {
        Some(Key::Task(id)) => match &change.text {
            Some(text) => store(cfg, &id, change, text),
            None => delete(cfg, &id, change.base.as_deref()),
        },
        Some(Key::Conflict(name)) if change.text.is_none() => {
            let path = safe_resolve(&cfg.spaces, &conflicts_dir(cfg)?.join(name))?;
            remove(&path)?;
            Ok(Verdict::Accepted)
        }
        Some(Key::Conflict(_)) => Err(invalid("a kept version can only be deleted")),
        _ => Err(invalid("not a key a device can change")),
    }
}

fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Both places a task file can be, `open/` first as id resolution reads them.
fn places(cfg: &Config, id: &str) -> Result<[PathBuf; 2]> {
    let at = |sub: &str| -> Result<PathBuf> {
        safe_resolve(&cfg.spaces, &folder(cfg, sub)?.join(format!("{id}.md")))
    };
    Ok([at("open")?, at("done")?])
}

/// The file holding `id` and its text. An unreadable file is an error, never "absent".
fn current(cfg: &Config, id: &str) -> Result<Option<(PathBuf, String)>> {
    match places(cfg, id)?.into_iter().find(|p| p.exists()) {
        Some(path) => {
            let text = std::fs::read_to_string(&path)?;
            Ok(Some((path, text)))
        }
        None => Ok(None),
    }
}

fn delete(cfg: &Config, id: &str, base: Option<&str>) -> Result<Verdict> {
    let _guard = lock_entity(cfg, id)?;
    let Some((_, text)) = current(cfg, id)? else {
        return Ok(Verdict::Accepted);
    };
    // The edit wins over a delete of an older text.
    if !base.is_some_and(|base| record::same(base, &text)) {
        return Ok(Verdict::Merged);
    }
    for path in places(cfg, id)? {
        remove(&path)?;
    }
    Ok(Verdict::Accepted)
}

/// `<tasks>/.conflicts/<id>.<hash>.md`: named by content, so a retry writes the same file.
fn keep(cfg: &Config, id: &str, text: &str) -> Result<()> {
    let hash: String = sha256_hex(text.as_bytes()).chars().take(12).collect();
    let path = safe_resolve(
        &cfg.spaces,
        &conflicts_dir(cfg)?.join(format!("{id}.{hash}.md")),
    )?;
    if path.exists() {
        return Ok(());
    }
    atomic_write(&path, text)
}

fn created(text: &str) -> Option<DateTime<Utc>> {
    meta_time(&record::parse(text)?.meta, "created")
}

/// The same task under another id, in the frontmatter and on the managed line.
fn renamed(doc: &Doc, to: &str) -> String {
    let from = meta_str(&doc.meta, "id").unwrap_or_default();
    let (line, rest) = crate::domain::taskline::split(&doc.body, from);
    let extra = line.map(|l| l.extra).unwrap_or_default();
    let mut out = Doc::new(doc.meta.clone(), rest);
    out.meta.insert("id".into(), Value::str(to));
    if let Some(line) = crate::domain::taskline::render(&out.meta, &extra) {
        out.meta.insert(
            "line_digest".into(),
            Value::str(crate::domain::taskline::digest(&line)),
        );
        out.body = crate::domain::taskline::with_line(rest, to, &line);
    }
    dump_doc(&out)
}

fn store(cfg: &Config, id: &str, change: &Change, text: &str) -> Result<Verdict> {
    let edited = parse_since(&change.edited)?.min(now_utc());
    let base = change.base.as_deref();
    let before = base.and_then(|base| normalize(base, edited, cfg.zone()));
    let doc = incoming_doc(text, before.as_ref(), edited, cfg.zone())
        .ok_or_else(|| invalid("unreadable task"))?;
    if meta_str(&doc.meta, "id") != Some(id) {
        return Err(invalid("the frontmatter id differs from the key"));
    }
    let task = validated(&doc.meta, id).map_err(|_| invalid("not a valid task"))?;

    let guard = lock_entity(cfg, id)?;
    let existing = current(cfg, id)?;
    if let Some((_, hub)) = &existing {
        let theirs = created(hub);
        // Two different tasks were given one id. `created` never changes, so this is not an edit.
        if theirs.is_some() && theirs != task.created && base.and_then(created) != task.created {
            drop(guard);
            return rename(cfg, change, &doc, edited);
        }
    } else if let (Some(last), Some(base)) = (&change.deleted, base) {
        // Without a base the task is new or brought back, even with the deleted bytes.
        if record::same(text, last) || record::same(text, base) {
            return Ok(Verdict::Merged);
        }
    }

    let Some((path, hub)) = existing else {
        let _create = hold(&create_lock(root(cfg)?))?;
        write(cfg, id, None, &doc)?;
        return stored_as(cfg, id, text);
    };
    if record::same(&hub, text) {
        return Ok(Verdict::Accepted);
    }
    let merged = merge(base, &hub, text, edited, cfg.zone())
        .ok_or_else(|| invalid("the hub's copy of this task is unreadable"))?;
    // The losing version is stored first: a failure after this leaves an extra copy, never a
    // lost one.
    match merged.keep {
        Some(Side::Hub) => keep(cfg, id, &hub)?,
        Some(Side::Incoming) => keep(cfg, id, text)?,
        None => {}
    }
    if !record::same(&hub, &dump_doc(&merged.doc)) {
        write(cfg, id, Some(&path), &merged.doc)?;
    }
    if let Some(holder) = merged.claim_lost {
        Ok(Verdict::ClaimLost { holder })
    } else if merged.keep.is_some() {
        Ok(Verdict::Conflict)
    } else {
        stored_as(cfg, id, text)
    }
}

/// `Accepted` only when the file now holds what was sent. Any other verdict makes the hub send
/// its text back, so this is read from the file and not from what the merge meant to write.
fn stored_as(cfg: &Config, id: &str, sent: &str) -> Result<Verdict> {
    let same = current(cfg, id)?.is_some_and(|(_, stored)| record::same(&stored, sent));
    Ok(if same {
        Verdict::Accepted
    } else {
        Verdict::Merged
    })
}

/// Store the incoming task under a new id derived from what identifies it, so that sending it
/// again finds the same file.
fn rename(cfg: &Config, change: &Change, doc: &Doc, edited: DateTime<Utc>) -> Result<Verdict> {
    let old = meta_str(&doc.meta, "id").unwrap_or_default();
    let task = validated(&doc.meta, old)?;
    let stamp = task
        .created
        .map(|at| iso_z(&at))
        .ok_or_else(|| invalid("not a valid task"))?;
    // Only what never changes goes in: a retry after a title edit must find the same task.
    let id = generate_id(
        "t-",
        &stamp,
        old,
        cfg.sync.device.as_deref(),
        &|candidate| match current(cfg, candidate) {
            Ok(Some((_, text))) => created(&text) != task.created,
            Ok(None) => false,
            Err(_) => true,
        },
    );
    let text = renamed(doc, &id);
    let base = change
        .base
        .as_deref()
        .filter(|base| created(base) == task.created)
        .and_then(|base| normalize(base, edited, cfg.zone()))
        .map(|base| renamed(&base, &id));
    let next = Change {
        key: id.clone(),
        base,
        text: None,
        edited: change.edited.clone(),
        deleted: None,
    };
    match store(cfg, &id, &next, &text)? {
        Verdict::Invalid { message } => Ok(Verdict::Invalid { message }),
        _ => Ok(Verdict::Renamed { id }),
    }
}

/// Write through the one task writer, then file the task by its status.
fn write(cfg: &Config, id: &str, path: Option<&Path>, doc: &Doc) -> Result<()> {
    let [open, done] = places(cfg, id)?;
    let terminal = meta_str(&doc.meta, "status").is_some_and(is_terminal);
    let (dest, other) = if terminal { (done, open) } else { (open, done) };
    let path = path.unwrap_or(&dest);
    persist(cfg, path, doc, meta_str(&doc.meta, "updated_by"))?;
    move_if_needed(path, &dest)?;
    // A crash between an earlier write and its move can have left a second file.
    remove(&other)
}
