//! Task sync between this vault and its hub.
//!
//! Records travel as whole Markdown documents, keyed by frontmatter id. The hub orders revisions
//! and does every merge ([`hub`]); a laptop only sends what changed since its base and writes
//! what the hub answers. See `docs/superpowers/specs/2026-12-22-shards-hub-design.md`, "Sync".

#[cfg(not(target_family = "wasm"))]
pub(crate) mod claim;
#[cfg(not(target_family = "wasm"))]
pub mod client;
pub mod hub;
#[cfg(not(target_family = "wasm"))]
pub mod link;
pub mod merge;
#[cfg(not(target_family = "wasm"))]
pub mod pass;
pub mod record;
#[cfg(not(target_family = "wasm"))]
pub mod state;

use serde::{Deserialize, Serialize};

/// Too many missing files to be deletions a person made: more than 5, and more than a fifth of
/// `total`. An unmounted or half-synced folder looks like this.
pub fn too_many_missing(missing: usize, total: usize) -> bool {
    const HELD_ABOVE: usize = 5;
    missing > HELD_ABOVE && missing * HELD_ABOVE > total
}

/// One changed record, as a laptop sends it and the hub merges it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub key: String,
    /// The text this edit started from; `None` when the sender never had the record.
    pub base: Option<String>,
    /// The new text; `None` is a delete.
    pub text: Option<String>,
    /// When the edit was made, RFC 3339. The hub never accepts a time later than its own.
    pub edited: String,
    /// Set by the hub, never by a laptop: the last text of a record the hub has deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted: Option<String>,
}

/// What the hub did with one [`Change`]. The resulting text arrives as a record, not here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Verdict {
    /// Stored as sent, or already there.
    Accepted,
    /// Combined with a hub change; nothing was lost.
    Merged,
    /// Combined, and a losing version was kept under `.conflicts/`.
    Conflict,
    /// The id belonged to a different task, so this one was stored under `id`.
    Renamed { id: String },
    /// Another agent claimed the task first.
    ClaimLost { holder: String },
    /// Not a valid record. Nothing was stored.
    Invalid { message: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub key: String,
    #[serde(flatten)]
    pub verdict: Verdict,
}

/// One current record from the hub, newer than the sender's cursor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub key: String,
    pub rev: u64,
    /// `None` when the record was deleted.
    pub text: Option<String>,
}
