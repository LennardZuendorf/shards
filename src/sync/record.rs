//! Record keys, and when two texts are the same record.

use crate::fm::{doc::dump_doc, load::parse_meta, load::split_frontmatter, Doc, Meta};

/// What a record key names. Keys come from the network: anything else is refused, so a key can
/// never become a path outside its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// `t-XXXX`: a task, wherever its status files it.
    Task(String),
    Memory(String),
    MemoryConflict(String),
    /// `conflict/<name>.md`: a kept version in `<tasks>/.conflicts/`.
    Conflict(String),
    /// `todoist/<stem>` or `todoist/deleted/<stem>`: a file in `.shards/todoist/`. The hub writes
    /// these, laptops mirror them.
    Todoist(String),
}

impl Key {
    pub fn parse(key: &str) -> Option<Key> {
        if let Some(body) = key.strip_prefix("m-") {
            return (safe_name(body) && body.len() <= 180 && !body.contains('.'))
                .then(|| Key::Memory(key.into()));
        }
        if let Some(name) = key.strip_prefix("memory-conflict/") {
            return (safe_name(name) && name.starts_with("m-") && name.ends_with(".md"))
                .then(|| Key::MemoryConflict(name.into()));
        }
        if let Some(name) = key.strip_prefix("conflict/") {
            return (safe_name(name) && name.ends_with(".md")).then(|| Key::Conflict(name.into()));
        }
        if let Some(stem) = key.strip_prefix("todoist/") {
            let name = stem.strip_prefix("deleted/").unwrap_or(stem);
            return safe_name(name).then(|| Key::Todoist(stem.into()));
        }
        let body = key.strip_prefix("t-")?;
        (safe_name(body) && !body.contains('.')).then(|| Key::Task(key.into()))
    }
}

/// One plain file name: no separator, no leading dot, nothing a shell or filesystem treats
/// specially.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Parse a document that arrived as text. `None` when it has no readable frontmatter.
pub fn parse(text: &str) -> Option<Doc> {
    let (yaml, body) = split_frontmatter(text);
    let meta: Meta = parse_meta(&yaml?)?;
    Some(Doc::new(meta, body))
}

/// Whether two texts hold the same record. A formatting difference is not a change, so syncing
/// never rewrites a file a person is editing only to reformat it.
pub fn same(a: &str, b: &str) -> bool {
    a == b
        || match (parse(a), parse(b)) {
            (Some(a), Some(b)) => dump_doc(&a) == dump_doc(&b),
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_never_names_a_path_outside_its_folder() {
        assert_eq!(Key::parse("t-7KQ2"), Some(Key::Task("t-7KQ2".into())));
        assert_eq!(
            Key::parse("conflict/t-7KQ2.2026-12-23T10-00-00Z.md"),
            Some(Key::Conflict("t-7KQ2.2026-12-23T10-00-00Z.md".into()))
        );
        assert_eq!(
            Key::parse("todoist/status"),
            Some(Key::Todoist("status".into()))
        );
        assert_eq!(
            Key::parse("todoist/deleted/123"),
            Some(Key::Todoist("deleted/123".into()))
        );
        for bad in [
            "",
            "t-",
            "n-7KQ2",
            "t-../x",
            "t-a.md",
            "conflict/../x.md",
            "conflict/a/b.md",
            "conflict/.md",
            "conflict/x",
            "todoist/../../x",
            "todoist/",
            "todoist/.x",
            "todoist/deleted/",
            "todoist/deleted/../x",
            "todoist/other/x",
        ] {
            assert_eq!(Key::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn formatting_is_not_a_change() {
        let a = "---\nid: t-1\ntags: [a, b]\n---\n\nbody\n";
        assert!(same(a, "---\nid: t-1\ntags:\n  - a\n  - b\n---\nbody\n\n"));
        assert!(!same(a, "---\nid: t-1\ntags: [a]\n---\n\nbody\n"));
        assert!(!same("junk", "other junk"));
    }
}
