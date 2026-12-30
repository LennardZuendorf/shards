//! Applying trusted device changes to the hub's memory replica.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::domain::select::FromMeta;
use crate::error::{Result, ShardsError};
use crate::fm::{emit_meta, Doc};
use crate::ids::sha256_hex;
use crate::model::common::{meta_str, meta_time};
use crate::model::memory::{Memory, DEFAULT_SCOPE, PRIVATE_SCOPE};
use crate::spaces::Space;
use crate::storage::atomic::{create_new, replace_unchanged};
use crate::storage::walk::MAX_FILE_BYTES;
use crate::storage::{entity_lock, hold, safe_resolve};
use crate::sync::memory_pass::{self, LocalFile, Scan};
use crate::sync::record::{self, Key};
use crate::sync::{Change, Outcome, Verdict};

/// Check a complete memory document against its wire key. Existing records can omit `type`,
/// as the memory reader allows. An explicit type must agree with the memory model.
pub fn validate(id: &str, text: &str) -> Result<()> {
    validated(id, text).map(|_| ())
}

fn invalid(message: &str) -> ShardsError {
    ShardsError::Validation(message.into())
}

fn validated(id: &str, text: &str) -> Result<Doc> {
    if !matches!(Key::parse(id), Some(Key::Memory(_))) {
        return Err(invalid("not a canonical memory key"));
    }
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(invalid("memory exceeds the readable size limit"));
    }
    let doc = record::parse(text).ok_or_else(|| invalid("unreadable memory frontmatter"))?;
    if meta_str(&doc.meta, "id") != Some(id) {
        return Err(invalid("the frontmatter id differs from the memory key"));
    }
    let memory = Memory::from_meta(&doc.meta).ok_or_else(|| invalid("not a valid memory"))?;
    match memory.scope.as_str() {
        DEFAULT_SCOPE => {}
        PRIVATE_SCOPE
            if memory
                .owner
                .as_deref()
                .is_some_and(|owner| !owner.trim().is_empty()) => {}
        _ => return Err(invalid("memory owner or visibility is ambiguous")),
    }
    Ok(doc)
}

fn parse(id: &str, text: &str) -> Result<Doc> {
    let mut doc = validated(id, text)?;
    // The usual reader trims for display. Sync also retains first-line code indents, line
    // endings and trailing spaces in Markdown.
    doc.body = raw_parts(text).map_or_else(String::new, |(_, body)| body.to_owned());
    Ok(doc)
}

fn raw_parts(text: &str) -> Option<(&str, &str)> {
    let mut lines = text.split_inclusive('\n');
    let mut header_len = lines.next()?.len();
    for line in lines {
        header_len += line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return text.split_at_checked(header_len);
        }
    }
    None
}

/// Merge each change into the hub's memory space. Bad data belongs to one change. Lock, stale
/// snapshot and I/O errors fail the batch so the caller can retry.
pub fn apply(cfg: &Config, changes: &[Change]) -> Result<Vec<Outcome>> {
    let root = cfg.root(Space::Memories)?;
    if std::fs::symlink_metadata(root).is_err_and(|error| error.kind() == ErrorKind::NotFound) {
        std::fs::create_dir_all(checked_path(cfg, root, root)?)?;
    }
    let scan = memory_pass::scan(cfg)?;
    if !scan.root_present {
        return Err(changed());
    }
    let mut keys = BTreeSet::new();
    changes
        .iter()
        .map(|change| {
            let verdict = if keys.insert(&change.key) {
                match apply_one(cfg, root, &scan, change) {
                    Ok(verdict) => verdict,
                    Err(error) if matches!(error.inner(), ShardsError::Validation(_)) => {
                        Verdict::Invalid {
                            message: error.to_string(),
                        }
                    }
                    Err(error) => return Err(error),
                }
            } else {
                Verdict::Invalid {
                    message: "duplicate change key".into(),
                }
            };
            Ok(Outcome {
                key: change.key.clone(),
                verdict,
            })
        })
        .collect()
}

fn apply_one(cfg: &Config, root: &Path, scan: &Scan, change: &Change) -> Result<Verdict> {
    if scan.blocked.contains(&change.key) {
        return Err(invalid("memory identity is quarantined"));
    }
    let existing = scan.files.get(&change.key);
    let id = match Key::parse(&change.key) {
        Some(Key::Memory(id)) => id,
        Some(Key::MemoryConflict(name)) => {
            return apply_copy(cfg, root, existing, change, &name);
        }
        _ => return Err(invalid("not a key a memory replica can change")),
    };
    let base_text = change.base.as_deref();
    let base = base_text.map(|text| parse(&id, text)).transpose()?;
    let _guard = hold(&checked_path(cfg, root, &entity_lock(root, &id)?)?)?;
    if let Some(file) = existing {
        let path = checked_path(cfg, root, &file.path)?;
        if std::fs::read_to_string(&path)? != file.text {
            return Err(changed());
        }
    }
    match (existing, change.text.as_deref()) {
        (Some(file), Some(text)) => {
            update(cfg, root, &id, file, text, base.as_ref().zip(base_text))
        }
        (Some(file), None) => delete(cfg, root, &id, file, base_text),
        (None, Some(text)) => insert(
            cfg,
            root,
            scan,
            &id,
            text,
            base_text,
            change.deleted.as_deref(),
        ),
        (None, None) if scan.unknown.is_empty() => Ok(Verdict::Accepted),
        (None, None) => Err(invalid("memory deletion is ambiguous")),
    }
}

fn apply_copy(
    cfg: &Config,
    root: &Path,
    existing: Option<&LocalFile>,
    change: &Change,
    name: &str,
) -> Result<Verdict> {
    let path = checked_path(cfg, root, &root.join(".conflicts").join(name))?;
    if let Some(text) = &change.text {
        memory_pass::validate_copy(name, text)?;
        if change.deleted.is_some() {
            return Ok(Verdict::Merged);
        }
        store_copy(root, &path, text)?;
    } else if let Some(file) = existing {
        if change.base.as_deref() != Some(file.text.as_str()) {
            return Ok(Verdict::Merged);
        }
        remove_unchanged(&path, &file.text)?;
    }
    Ok(Verdict::Accepted)
}

fn insert(
    cfg: &Config,
    root: &Path,
    scan: &Scan,
    id: &str,
    text: &str,
    base: Option<&str>,
    deleted: Option<&str>,
) -> Result<Verdict> {
    validate(id, text)?;
    if let Some(deleted) = deleted {
        if base == Some(text) || deleted == text {
            return Ok(Verdict::Merged);
        }
        keep(cfg, root, id, text)?;
        return Ok(Verdict::Conflict);
    }
    if base.is_some() {
        return Err(invalid("memory base has no current record or tombstone"));
    }
    let path = checked_path(cfg, root, &root.join(format!("{id}.md")))?;
    if scan.unknown.contains(&path) || !create_new(&path, text)? {
        return Err(changed());
    }
    Ok(Verdict::Accepted)
}

fn checked_path(cfg: &Config, root: &Path, candidate: &Path) -> Result<PathBuf> {
    let resolved = safe_resolve(&cfg.spaces, candidate)
        .map_err(|_| invalid("memory path escapes its space"))?;
    if resolved != candidate || !resolved.starts_with(root) {
        return Err(invalid("memory path escapes its approved location"));
    }
    Ok(resolved)
}

fn changed() -> ShardsError {
    std::io::Error::new(ErrorKind::WouldBlock, "memory changed during sync").into()
}

fn remove_unchanged(path: &Path, seen: &str) -> Result<()> {
    if std::fs::read_to_string(path)? != seen {
        return Err(changed());
    }
    std::fs::remove_file(path)?;
    Ok(())
}

fn delete(
    cfg: &Config,
    root: &Path,
    id: &str,
    file: &LocalFile,
    base: Option<&str>,
) -> Result<Verdict> {
    let base = base.ok_or_else(|| invalid("deleting a memory requires its tracked base"))?;
    let verdict = if base == file.text {
        Verdict::Accepted
    } else {
        keep(cfg, root, id, &file.text)?;
        Verdict::Conflict
    };
    // Write the recovery copy before removing the canonical record.
    remove_unchanged(&checked_path(cfg, root, &file.path)?, &file.text)?;
    Ok(verdict)
}

fn keep(cfg: &Config, root: &Path, id: &str, text: &str) -> Result<()> {
    let hash: String = sha256_hex(text.as_bytes()).chars().take(12).collect();
    let dir = checked_path(cfg, root, &root.join(".conflicts"))?;
    let path = checked_path(cfg, root, &dir.join(format!("{id}.{hash}.md")))?;
    store_copy(root, &path, text)
}

fn store_copy(root: &Path, path: &Path, text: &str) -> Result<()> {
    match std::fs::DirBuilder::new()
        .mode(0o700)
        .create(root.join(".conflicts"))
    {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    if create_new(path, text)? || std::fs::read_to_string(path)? == text {
        Ok(())
    } else {
        Err(changed())
    }
}

fn update(
    cfg: &Config,
    root: &Path,
    id: &str,
    file: &LocalFile,
    incoming_text: &str,
    base: Option<(&Doc, &str)>,
) -> Result<Verdict> {
    let hub_text = file.text.as_str();
    if hub_text == incoming_text {
        return Ok(Verdict::Accepted);
    }
    let incoming = parse(id, incoming_text)?;
    let hub = parse(id, hub_text)?;
    if base.is_some_and(|(_, text)| text == incoming_text) {
        return Ok(Verdict::Merged);
    }
    let merged;
    let (text, losing) = match base {
        Some((_, base_text)) if base_text == hub_text => (incoming_text, None),
        Some((base, base_text)) => match combine(base, &hub, &incoming) {
            Some((doc, conflict, prefer_hub)) => {
                let losing = conflict.then_some(if prefer_hub { incoming_text } else { hub_text });
                merged = render(
                    &doc,
                    base_text,
                    (&hub, hub_text),
                    (&incoming, incoming_text),
                );
                if parse(id, &merged)
                    .is_ok_and(|parsed| parsed.meta == doc.meta && parsed.body == doc.body)
                {
                    (merged.as_str(), losing)
                } else {
                    (hub_text, Some(incoming_text))
                }
            }
            None => (hub_text, Some(incoming_text)),
        },
        None => (hub_text, Some(incoming_text)),
    };
    // Keep originals before overwriting or dropping either side of the change.
    if let Some(losing) = losing {
        keep(cfg, root, id, losing)?;
    }
    if text != hub_text
        && !replace_unchanged(&checked_path(cfg, root, &file.path)?, text, Some(hub_text))?
    {
        return Err(changed());
    }
    Ok(if losing.is_some() {
        Verdict::Conflict
    } else if text == incoming_text {
        Verdict::Accepted
    } else {
        Verdict::Merged
    })
}

fn render(doc: &Doc, base_text: &str, hub: (&Doc, &str), incoming: (&Doc, &str)) -> String {
    let mut sides = [hub, incoming];
    let header = |text| raw_parts(text).map(|(header, _)| header);
    if header(base_text) == header(hub.1) {
        sides.reverse();
    }
    for (side, text) in sides {
        if doc.meta == side.meta {
            if let Some((header, _)) = raw_parts(text) {
                let gap = if header.ends_with('\n') || doc.body.is_empty() {
                    ""
                } else {
                    "\n"
                };
                return format!("{header}{gap}{}", doc.body);
            }
        }
    }
    format!("---\n{}---\n{}", emit_meta(&doc.meta), doc.body)
}

/// Merge only compatible ownership. On a scope clash the private side wins the entire
/// owner/scope unit, and its content also wins any overlapping edits. The losing full original
/// is kept in the replica-only conflict directory.
fn combine(base: &Doc, hub: &Doc, incoming: &Doc) -> Option<(Doc, bool, bool)> {
    if meta_str(&hub.meta, "owner") != meta_str(&incoming.meta, "owner") {
        return None;
    }
    let hub_scope = meta_str(&hub.meta, "scope").unwrap_or(DEFAULT_SCOPE);
    let incoming_scope = meta_str(&incoming.meta, "scope").unwrap_or(DEFAULT_SCOPE);
    let prefer_hub = match (hub_scope, incoming_scope) {
        (hub_scope, incoming_scope) if hub_scope == incoming_scope => true,
        (PRIVATE_SCOPE, DEFAULT_SCOPE) => true,
        (DEFAULT_SCOPE, PRIVATE_SCOPE) => false,
        _ => return None,
    };
    let preferred = if prefer_hub { hub } else { incoming };
    let mut conflict = hub_scope != incoming_scope;
    let mut doc = hub.clone();
    let keys = hub.meta.keys().chain(
        incoming
            .meta
            .keys()
            .filter(|key| !hub.meta.contains_key(*key)),
    );
    for key in keys {
        let hub_value = hub.meta.get(key);
        let incoming_value = incoming.meta.get(key);
        let value = match key.as_str() {
            "owner" | "scope" => preferred.meta.get(key),
            "updated" if meta_time(&incoming.meta, key) > meta_time(&hub.meta, key) => {
                incoming_value
            }
            "updated" => hub_value,
            _ if hub_value == incoming_value || incoming_value == base.meta.get(key) => hub_value,
            _ if hub_value == base.meta.get(key) => incoming_value,
            _ => {
                conflict = true;
                preferred.meta.get(key)
            }
        };
        match value {
            Some(value) => {
                doc.meta.insert(key.clone(), value.clone());
            }
            None => {
                doc.meta.shift_remove(key);
            }
        }
    }
    doc.body = match merge_body(&base.body, &hub.body, &incoming.body) {
        Some(body) => body,
        None => {
            conflict = true;
            preferred.body.clone()
        }
    };
    Some((doc, conflict, prefer_hub))
}

fn merge_body(base: &str, hub: &str, incoming: &str) -> Option<String> {
    if hub == incoming || incoming == base {
        return Some(hub.to_owned());
    }
    if hub == base {
        return Some(incoming.to_owned());
    }
    if base.is_empty() || base.ends_with('\n') {
        if let (Some(hub_tail), Some(incoming_tail)) =
            (hub.strip_prefix(base), incoming.strip_prefix(base))
        {
            // Independent appends meet at the same line boundary. Keep both in arrival order
            // and skip a tail already present from replaying an acknowledged change.
            if hub_tail.match_indices(incoming_tail).any(|(start, _)| {
                let before = hub_tail.get(..start).unwrap_or_default();
                let after = hub_tail
                    .get(start + incoming_tail.len()..)
                    .unwrap_or_default();
                (before.is_empty() || before.ends_with('\n'))
                    && (after.is_empty()
                        || incoming_tail.ends_with('\n')
                        || after.starts_with('\n'))
            }) {
                return Some(hub.to_owned());
            }
            let gap = if hub.ends_with('\n') { "" } else { "\n" };
            return Some(format!("{hub}{gap}{incoming_tail}"));
        }
    }
    let merged = diffy::merge(base, hub, incoming).ok()?;
    // Do not accept an alignment that adds an edit again if its request is replayed.
    (diffy::merge(base, &merged, incoming).ok()? == merged).then_some(merged)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::config::test_support::config_for;

    const BASE: &str = "---\nid: m-1\ntype: memory\ntitle: T\ncreated: 2026-01-02\nupdated: 2026-01-02\nowner: alice\nscope: shared\nextra: {nested: yes}\n---\n\nfirst\n\nmiddle\n\nlast\n";

    fn send(
        cfg: &Config,
        base: Option<&str>,
        text: Option<&str>,
        deleted: Option<&str>,
    ) -> Verdict {
        apply(
            cfg,
            &[Change {
                key: "m-1".into(),
                base: base.map(str::to_owned),
                text: text.map(str::to_owned),
                edited: "2026-01-02T00:00:00Z".into(),
                deleted: deleted.map(str::to_owned),
            }],
        )
        .unwrap()
        .pop()
        .unwrap()
        .verdict
    }

    fn copies(root: &Path) -> Vec<String> {
        std::fs::read_dir(root.join(".conflicts"))
            .unwrap()
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect()
    }

    #[test]
    fn validates_legacy_documents_without_admitting_ambiguous_visibility() {
        assert!(validate("m-1", BASE).is_ok());
        assert!(validate("m-1", &BASE.replace("type: memory\n", "")).is_ok());
        assert!(validate("m-1", &BASE.replace("memory", "note")).is_err());
        assert!(validate("m-2", BASE).is_err());
        assert!(validate("m-../escape", BASE).is_err());
        assert!(validate("m-1", &BASE.replace("scope: shared", "scope: team")).is_err());
        let private = BASE.replace("scope: shared", "scope: private");
        assert!(validate("m-1", &private).is_ok());
        assert!(validate("m-1", &private.replace("owner: alice\n", "")).is_err());
    }

    #[test]
    fn creates_exact_bytes_and_updates_a_moved_record_in_place() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config_for(temp.path());
        let root = cfg.root(Space::Memories).unwrap();
        let raw = BASE
            .replace("first\n", "    first  \n")
            .replace('\n', "\r\n");
        assert_eq!(send(&cfg, None, Some(&raw), None), Verdict::Accepted);
        let canonical = root.join("m-1.md");
        assert_eq!(std::fs::read_to_string(&canonical).unwrap(), raw);
        let moved = root.join("older/renamed.md");
        std::fs::create_dir(root.join("older")).unwrap();
        std::fs::rename(&canonical, &moved).unwrap();
        let new = raw.replace("last", "[[m-2]]");
        assert_eq!(send(&cfg, Some(&raw), Some(&new), None), Verdict::Accepted);
        assert_eq!(std::fs::read_to_string(moved).unwrap(), new);
        assert!(!canonical.exists());
    }

    #[test]
    fn combines_disjoint_metadata_and_body_edits() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config_for(temp.path());
        let root = cfg.root(Space::Memories).unwrap();
        let hub = BASE
            .replace("title: T", "title: Hub")
            .replace("first", "    hub first  ");
        let incoming = BASE
            .replace("extra: {nested: yes}", "extra: {nested: no}")
            .replace("last", "incoming last  ");
        assert_eq!(send(&cfg, None, Some(&hub), None), Verdict::Accepted);
        assert_eq!(
            send(&cfg, Some(BASE), Some(&incoming), None),
            Verdict::Merged
        );
        let merged = std::fs::read_to_string(root.join("m-1.md")).unwrap();
        let doc = parse("m-1", &merged).unwrap();
        assert_eq!(meta_str(&doc.meta, "title"), Some("Hub"));
        assert_eq!(
            doc.meta.get("extra"),
            record::parse(&incoming).unwrap().meta.get("extra")
        );
        assert_eq!(doc.body, "\n    hub first  \n\nmiddle\n\nincoming last  \n");
        assert_eq!(
            send(&cfg, Some(BASE), Some(&incoming), None),
            Verdict::Merged
        );
        assert_eq!(
            std::fs::read_to_string(root.join("m-1.md")).unwrap(),
            merged
        );
        assert!(!root.join(".conflicts").exists());
    }

    #[test]
    fn preserves_divergent_initial_and_concurrent_versions_once() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config_for(temp.path());
        let root = cfg.root(Space::Memories).unwrap();
        let hub = BASE.replace("middle", "hub middle");
        let incoming = BASE.replace("middle", "incoming middle");
        assert_eq!(send(&cfg, None, Some(&hub), None), Verdict::Accepted);
        assert_eq!(send(&cfg, None, Some(&hub), None), Verdict::Accepted);
        assert_eq!(send(&cfg, None, Some(&incoming), None), Verdict::Conflict);
        assert_eq!(
            send(&cfg, Some(BASE), Some(&incoming), None),
            Verdict::Conflict
        );
        assert_eq!(std::fs::read_to_string(root.join("m-1.md")).unwrap(), hub);
        assert_eq!(copies(root), vec![incoming]);
    }

    #[test]
    fn keeps_independent_appends_and_ignores_an_old_replay() {
        let base = "base\n";
        let a = merge_body(base, "base\na\n", "base\nb\n").unwrap();
        let b = merge_body(base, &a, "base\nc\n").unwrap();
        assert_eq!(b, "base\na\nb\nc\n");
        assert_eq!(
            merge_body(base, &b, "base\nb\n").as_deref(),
            Some(b.as_str())
        );
    }

    #[test]
    fn a_replica_can_carry_a_conflict_copy_across_a_fresh_link() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config_for(temp.path());
        let root = cfg.root(Space::Memories).unwrap();
        let hash: String = sha256_hex(BASE.as_bytes()).chars().take(12).collect();
        let mut change = Change {
            key: format!("memory-conflict/m-1.{hash}.md"),
            base: None,
            text: Some(BASE.into()),
            edited: "2026-01-02T00:00:00Z".into(),
            deleted: None,
        };
        let verdict = |change: &Change| {
            apply(&cfg, std::slice::from_ref(change))
                .unwrap()
                .pop()
                .unwrap()
                .verdict
        };
        assert_eq!(verdict(&change), Verdict::Accepted);
        assert_eq!(verdict(&change), Verdict::Accepted);
        change.text = Some(BASE.replace("middle", "tampered"));
        assert!(matches!(verdict(&change), Verdict::Invalid { .. }));
        assert_eq!(copies(root), vec![BASE]);
        assert!(!root.join("m-1.md").exists());
    }

    #[test]
    fn scope_stays_private_and_ambiguous_ownership_is_quarantined() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config_for(temp.path());
        let root = cfg.root(Space::Memories).unwrap();
        let private = BASE.replace("scope: shared", "scope: private");
        let hub = private.replace("first", "hub first");
        let incoming = BASE.replace("last", "incoming last");
        assert_eq!(send(&cfg, None, Some(&hub), None), Verdict::Accepted);
        assert_eq!(
            send(&cfg, Some(&private), Some(&incoming), None),
            Verdict::Conflict
        );
        let saved = std::fs::read_to_string(root.join("m-1.md")).unwrap();
        assert_eq!(saved, hub.replace("last", "incoming last"));
        let ambiguous = incoming.replace("owner: alice", "owner: bob");
        assert_eq!(
            send(&cfg, Some(&private), Some(&ambiguous), None),
            Verdict::Conflict
        );
        assert_eq!(std::fs::read_to_string(root.join("m-1.md")).unwrap(), saved);
        assert!(copies(root).contains(&incoming));
        assert!(copies(root).contains(&ambiguous));
    }

    #[test]
    fn delete_keeps_the_racing_edit_and_expired_fences_prevent_resurrection() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config_for(temp.path());
        let root = cfg.root(Space::Memories).unwrap();
        let hub = BASE.replace("first", "hub first");
        let incoming = BASE.replace("last", "incoming last");
        assert_eq!(send(&cfg, None, Some(&hub), None), Verdict::Accepted);
        assert_eq!(send(&cfg, Some(BASE), None, None), Verdict::Conflict);
        assert_eq!(send(&cfg, Some(BASE), None, Some(&hub)), Verdict::Accepted);
        assert_eq!(
            send(&cfg, Some(BASE), Some(BASE), Some("")),
            Verdict::Merged
        );
        assert_eq!(
            send(&cfg, Some(BASE), Some(&incoming), Some(&hub)),
            Verdict::Conflict
        );
        assert_eq!(
            send(&cfg, None, Some(&incoming), Some("")),
            Verdict::Conflict
        );
        assert!(!root.join("m-1.md").exists());
        let saved = copies(root);
        assert_eq!(saved.len(), 2);
        assert!(saved.contains(&hub));
        assert!(saved.contains(&incoming));
    }
}
