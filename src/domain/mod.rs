//! Domain logic, one module per space plus the shared selection primitives.

pub mod activity;
pub mod agents;
pub mod assets;
pub mod claim_session;
pub mod context;
pub mod deps;
pub mod lenses;
pub mod memories;
pub mod notes;
pub mod owner;
pub mod recur;
pub mod scratch;
pub mod select;
pub mod tags;
pub mod taskline;
pub mod tasks;
pub mod wikilinks;

/// Options shared by every `append` verb.
///
/// Foundation-owned (a deviation from ownership.md §2.2, which placed it in `domain::notes`)
/// so that the note, task, memory, scratch and asset agents cannot break each other.
#[derive(Clone, Debug, Default)]
pub struct AppendOpts {
    /// Append under `## {section}`, creating it at the end of the body when absent.
    pub section: Option<String>,
    /// Prefix the block with an attribution stamp.
    pub timestamp: bool,
    /// Who is running the command — never the entity's owner.
    pub actor: Option<String>,
}

pub use owner::{effective_owner, is_blank, validate_owner};
pub use select::{select, select_counted, Filter, FromMeta, SortKey, SortValue, Sortable};
pub use tags::{apply_tag_spec, TAG_SPEC_SEMANTICS};
pub use wikilinks::{backlinks_by_title, find_dangling, resolve_wikilinks, title_index};

use crate::config::Config;
use crate::error::{Result, ShardsError};
use crate::fm::{write_doc, Doc, Value};
use std::path::Path;

/// Refuse a blank `title` — the one message shape for every write path that sets one.
///
/// `title` is required frontmatter: a file carrying `title: ""` is one no list can name and
/// no surface can render, and `shards#39` found create paths that wrote exactly that. A
/// create has no clear, so a blank one loses the capture; an update has no clear either, so a
/// blank `--title` there would produce a state create refuses to produce (`tech-core.md` pins
/// the same refusal for the host's `set_meta`). The rule lives here so the note and memory
/// paths cannot word it differently.
pub fn reject_blank_title(title: &str) -> Result<()> {
    if title.trim().is_empty() {
        return Err(ShardsError::Validation(format!(
            "invalid title: '{title}' (needs a title)"
        )));
    }
    Ok(())
}

/// The baseline check of a note or memory body write, run under the entity lock.
///
/// Like `tasks::set_body_checked`: when `expected` no longer matches the body on disk, nothing
/// is written, the draft is kept under `<root>/.conflicts/` (dot-prefixed, so never walked) and
/// the refusal names who the vault says wrote last.
pub(crate) fn refuse_stale_body(
    cfg: &Config,
    root: &Path,
    id: &str,
    doc: &Doc,
    draft: &str,
    expected: Option<&str>,
) -> Result<()> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let current = tasks::body_sha256(&doc.body);
    if expected.trim().eq_ignore_ascii_case(&current) {
        return Ok(());
    }
    let dir = root.join(".conflicts");
    std::fs::create_dir_all(&dir)?;
    let stamp = crate::timefmt::iso_z(&crate::timefmt::now_utc()).replace(':', "-");
    let kept = tasks::free_archive_path(&dir, &format!("{id}.{stamp}"));
    let mut copy = doc.clone();
    copy.body = draft.to_string();
    write_doc(&cfg.spaces, &kept, &copy)?;
    let text = |key: &str| doc.meta.get(key).and_then(Value::as_scalar_text);
    Err(ShardsError::Conflict {
        target: id.to_string(),
        current_sha256: current,
        updated: text("updated"),
        holder: text("claimed_by").or_else(|| text("owner")),
        kept,
    })
}

/// [`tasks::body_sha256`] of the body a read of `doc` answers once it is written: the baseline
/// the next checked write passes.
pub(crate) fn sealed_body_sha256(doc: &Doc) -> String {
    tasks::body_sha256(&crate::fm::load::split_frontmatter(&crate::fm::dump_doc(doc)).1)
}
