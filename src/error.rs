//! The one error enum. `Display` is the exact stderr text; `code()` is the exit status.

use std::path::{Path, PathBuf};

/// The crate-wide result alias.
pub type Result<T> = std::result::Result<T, ShardsError>;

/// Assemble the three-line missing-config text (surface.md §9).
fn config_missing_text(path: &Path) -> String {
    format!(
        "shards: no config found at {}\n\
         run `shards init` to create one (honours $SHARDS_CONFIG_PATH), or point $SHARDS_CONFIG_PATH \
         at an existing config.\n\
         required: [core].vault_path (path to your Markdown vault folder); [core].agent, \
         [search], and [tasks] are optional and default.",
        path.display()
    )
}

/// Render the `ambiguous slug` detail suffix: `: n-a, n-b`, or empty when there are no ids.
fn slug_detail(ids: &[String]) -> String {
    if ids.is_empty() {
        String::new()
    } else {
        format!(": {}", ids.join(", "))
    }
}

/// The refusal text for [`ShardsError::Conflict`]: what changed, who, and where the draft is.
fn conflict_text(target: &str, updated: Option<&str>, holder: Option<&str>, kept: &Path) -> String {
    let by = holder.map(|h| format!(" by {h}")).unwrap_or_default();
    let at = updated
        .map(|u| format!(" (updated {u})"))
        .unwrap_or_default();
    let noun = match target.get(..2) {
        Some("n-") => "note",
        Some("m-") => "memory",
        _ => "task",
    };
    format!(
        "{noun} {target} changed on disk{by}{at} since it was read — the write was refused, the \
         file is unchanged, and the draft is kept at {}",
        kept.display()
    )
}

/// Every failure shards can report. One variant per exit-code-bearing situation.
#[derive(Debug, thiserror::Error)]
pub enum ShardsError {
    /// Anything the user can fix by changing the input. Exit 2.
    #[error("{0}")]
    Validation(String),
    /// A remote caller supplied a different acting identity. Local trust is unchanged.
    #[error("identity_mismatch")]
    IdentityMismatch,
    #[error("note not found: {0}")]
    NoteNotFound(String),
    #[error("task not found: {0}")]
    TaskNotFound(String),
    #[error("memory not found: {0}")]
    MemoryNotFound(String),
    #[error("asset not found: {0}")]
    AssetNotFound(String),
    #[error("scratch not found: {0}")]
    ScratchNotFound(String),
    #[error("seed not found: {0}")]
    SeedNotFound(String),
    /// The seed names a foreign file that exists but carries no shards id. Exit 3.
    #[error("seed is not shards-native (no shards id): {0}")]
    SeedForeign(String),
    #[error("project not found: {0}")]
    ProjectNotFound(String),
    /// A free-form "nothing matched" outcome (e.g. `task next` with no ready task). Exit 3.
    #[error("{0}")]
    Empty(String),
    #[error("ambiguous slug '{slug}'{}", slug_detail(ids))]
    AmbiguousSlug { slug: String, ids: Vec<String> },
    /// A claim held by a different identity. The `noun` names the entity's space in the
    /// human message (`note`/`task`) while the structured envelope keys stay byte-identical.
    #[error("{noun} {task_id} already claimed by {existing_owner}")]
    ClaimConflict {
        noun: &'static str,
        task_id: String,
        existing_owner: String,
    },
    /// A contended or unacquirable lock. Exit 4.
    #[error("{0}")]
    Lock(String),
    /// A refusal with its own envelope `kind`, so a consumer keys on the kind and never on the
    /// message (the Todoist `no_token` and `not_configured` cases). Exit 2: the user fixes it.
    #[error("{message}")]
    Kinded { kind: &'static str, message: String },
    /// A write refused because the entity changed on disk since the caller read it. Exit 4.
    ///
    /// The precondition the caller passed (see `tasks::body_sha256`) no longer matches, so
    /// writing would silently discard another writer's work: nothing is written, the draft is
    /// kept at `kept`, and the envelope names the sha the file has now and the best attribution
    /// the vault can offer for it. `docs/spec/features/desktop-app/plan.md` desktop-app/1 fixes
    /// this shape and the exit status.
    #[error(
        "{}",
        conflict_text(target, updated.as_deref(), holder.as_deref(), kept)
    )]
    Conflict {
        /// The task, note or memory whose body was refused.
        target: String,
        /// sha256 of the description the file holds now.
        current_sha256: String,
        /// The `updated` on the file now, when it carries one.
        updated: Option<String>,
        /// Who the vault says touched it last (`claimed_by`, else `owner`), when known.
        holder: Option<String>,
        /// The `.conflicts/` file holding the refused draft.
        kept: PathBuf,
    },
    /// A task file that exists but cannot be read as a task — a truncated or malformed save.
    /// Exit 3, like "not found", but a distinct kind: an unreadable file is never a deletion,
    /// and a sync or reconcile layer must not read it as one and propagate a removal.
    #[error("task file is not readable (left untouched): {path}")]
    Malformed { path: PathBuf },
    #[error("task {task_id} is blocked by {blockers}")]
    Blocked { task_id: String, blockers: String },
    #[error("{}", config_missing_text(path))]
    ConfigMissing { path: PathBuf },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// A declined delete prompt. Exit 1, matching Click's `Abort`.
    #[error("Aborted!")]
    Aborted,
    /// A wrapper carrying `candidates` for the `--json` error envelope. Delegates everything.
    #[error("{inner}")]
    WithCandidates {
        inner: Box<ShardsError>,
        candidates: Vec<String>,
    },
    /// A wrapper naming what a failed multi-file verb **already wrote**, and how to repair it.
    ///
    /// Without it a half-applied write reports only why the second half failed, which reads
    /// as "nothing happened" — the caller never learns that the first half committed.
    /// Delegates code, kind and candidates to `inner`, so the exit status is unchanged.
    #[error("{inner} ({detail})")]
    Partial {
        inner: Box<ShardsError>,
        detail: String,
    },
    /// No resident core answers for this vault. Exit 1, HTTP 503.
    #[error("{0}")]
    CoreUnavailable(String),
    /// A spawned core did not become ready inside the readiness budget. Exit 1, HTTP 503.
    #[error("{0}")]
    CoreSpawn(String),
    /// A **read** got no reply before its deadline. Exit 1, HTTP 503.
    #[error("{0}")]
    CoreTimeout(String),
    /// A **mutating** call overran its deadline: it may have landed. Exit 1, HTTP 504.
    #[error("{0}")]
    OutcomeUnknown(String),
    /// The core binary is a different version from the client. Not dispatched. Exit 1, HTTP 409.
    #[error(
        "core is version {core}, client is version {client}; stop the old core with \
         `shards daemon stop`, then run `shards daemon start` from the intended installation"
    )]
    CoreVersionMismatch { core: String, client: String },
    /// The core speaks a different wire protocol. Not dispatched. Exit 1, HTTP 409.
    #[error("core speaks protocol {core}, client {client}")]
    ProtocolMismatch { core: u32, client: u32 },
    /// A failure the resident core reported for a forwarded call, carried verbatim: the
    /// envelope it rendered with the linked CLI's own serializer, and the exit status it named.
    /// The client reproduces both instead of re-deriving them, so a forwarded failure prints
    /// the bytes and exits with the code the linked core would have.
    #[error("{message}")]
    Remote {
        message: String,
        code: i32,
        envelope: serde_json::Value,
    },
}

/// Every envelope `kind` a core or the linked CLI emits, so a [`ShardsError::Remote`] can
/// answer [`ShardsError::kind`] with a static token.
const REMOTE_KINDS: [&str; 35] = [
    "task_closed",
    "hub_unreachable",
    "hub_error",
    "hub_refused",
    "hub_reset",
    "identity_mismatch",
    "config_missing",
    "claim_conflict",
    "lock_conflict",
    "conflict",
    "malformed",
    "ambiguous_slug",
    "not_found",
    "validation",
    "blocked",
    "io_error",
    "error",
    "core_unavailable",
    "core_spawn",
    "core_timeout",
    "outcome_unknown",
    "core_version_mismatch",
    "protocol_mismatch",
    "todoist_no_token",
    "todoist_not_configured",
    "core_busy",
    "payload_too_large",
    "bad_request",
    "unauthorized",
    "forbidden",
    "scope_denied",
    "host_tool_refused",
    "unknown_tool",
    "rate_limited",
    "internal",
];

/// The exit status a core-reported `kind` maps to, for a reply that names no `code`.
///
/// It mirrors [`ShardsError::code`]: input errors 2, nothing found 3, conflicts 4, an
/// unsatisfied blocker 5, and every environment or transport failure 1. The two transport
/// refusals with no linked analogue keep the code the spec gives them: `payload_too_large` is
/// 2 (the caller fixes the input) and `core_busy` is 1.
pub fn exit_code_for_kind(kind: &str) -> i32 {
    match kind {
        "validation"
        | "identity_mismatch"
        | "ambiguous_slug"
        | "config_missing"
        | "todoist_no_token"
        | "todoist_not_configured"
        | "payload_too_large"
        | "scope_denied"
        | "unknown_tool"
        | "bad_request"
        | "task_closed"
        | "hub_unreachable"
        | "hub_error"
        | "hub_refused"
        | "hub_reset" => 2,
        "not_found" | "malformed" => 3,
        "claim_conflict" | "lock_conflict" | "conflict" => 4,
        "blocked" => 5,
        _ => 1,
    }
}

impl ShardsError {
    /// Build the missing-config error for a resolved path.
    pub fn config_missing(path: impl Into<PathBuf>) -> Self {
        ShardsError::ConfigMissing { path: path.into() }
    }

    /// Build an error that carries its own envelope `kind`.
    pub fn kinded(kind: &'static str, message: impl Into<String>) -> Self {
        ShardsError::Kinded {
            kind,
            message: message.into(),
        }
    }

    /// Build a validation error from anything stringy.
    pub fn validation(msg: impl Into<String>) -> Self {
        ShardsError::Validation(msg.into())
    }

    /// Attach up to five near-miss ids, surfaced as `candidates` in the JSON envelope.
    pub fn with_candidates(self, candidates: Vec<String>) -> Self {
        if candidates.is_empty() {
            return self;
        }
        match self {
            ShardsError::WithCandidates { inner, .. } => {
                ShardsError::WithCandidates { inner, candidates }
            }
            other => ShardsError::WithCandidates {
                inner: Box::new(other),
                candidates,
            },
        }
    }

    /// Name what this failure already wrote, and how to repair it. The exit status is
    /// unchanged: `code` and `kind` both read through to the wrapped error.
    pub fn partial(self, detail: impl Into<String>) -> Self {
        ShardsError::Partial {
            inner: Box::new(self),
            detail: detail.into(),
        }
    }

    /// The candidates attached by [`ShardsError::with_candidates`], if any.
    pub fn candidates(&self) -> &[String] {
        match self {
            ShardsError::WithCandidates { candidates, .. } => candidates,
            ShardsError::Partial { inner, .. } => inner.candidates(),
            _ => &[],
        }
    }

    /// Peel the `candidates` wrapper.
    pub fn inner(&self) -> &ShardsError {
        match self {
            ShardsError::WithCandidates { inner, .. } | ShardsError::Partial { inner, .. } => {
                inner.inner()
            }
            other => other,
        }
    }

    /// The process exit status for this failure.
    pub fn code(&self) -> i32 {
        match self.inner() {
            ShardsError::Io(_)
            | ShardsError::Aborted
            | ShardsError::CoreUnavailable(_)
            | ShardsError::CoreSpawn(_)
            | ShardsError::CoreTimeout(_)
            | ShardsError::OutcomeUnknown(_)
            | ShardsError::CoreVersionMismatch { .. }
            | ShardsError::ProtocolMismatch { .. } => 1,
            ShardsError::Remote { code, .. } => *code,
            ShardsError::IdentityMismatch
            | ShardsError::Validation(_)
            | ShardsError::Kinded { .. }
            | ShardsError::AmbiguousSlug { .. }
            | ShardsError::ConfigMissing { .. } => 2,
            ShardsError::NoteNotFound(_)
            | ShardsError::TaskNotFound(_)
            | ShardsError::MemoryNotFound(_)
            | ShardsError::AssetNotFound(_)
            | ShardsError::ScratchNotFound(_)
            | ShardsError::SeedNotFound(_)
            | ShardsError::SeedForeign(_)
            | ShardsError::ProjectNotFound(_)
            | ShardsError::Malformed { .. }
            | ShardsError::Empty(_) => 3,
            ShardsError::ClaimConflict { .. }
            | ShardsError::Lock(_)
            | ShardsError::Conflict { .. } => 4,
            ShardsError::Blocked { .. } => 5,
            // Both wrappers are unwrapped by `inner()` above; these arms exist only for
            // exhaustiveness.
            ShardsError::WithCandidates { .. } | ShardsError::Partial { .. } => 1,
        }
    }

    /// The `kind` token of the JSON error envelope.
    pub fn kind(&self) -> &'static str {
        match self.inner() {
            ShardsError::IdentityMismatch => "identity_mismatch",
            ShardsError::ConfigMissing { .. } => "config_missing",
            ShardsError::ClaimConflict { .. } => "claim_conflict",
            ShardsError::Lock(_) => "lock_conflict",
            ShardsError::Conflict { .. } => "conflict",
            ShardsError::Malformed { .. } => "malformed",
            ShardsError::AmbiguousSlug { .. } => "ambiguous_slug",
            ShardsError::NoteNotFound(_)
            | ShardsError::TaskNotFound(_)
            | ShardsError::MemoryNotFound(_)
            | ShardsError::AssetNotFound(_)
            | ShardsError::ScratchNotFound(_)
            | ShardsError::SeedNotFound(_)
            | ShardsError::SeedForeign(_)
            | ShardsError::ProjectNotFound(_)
            | ShardsError::Empty(_) => "not_found",
            ShardsError::Validation(_) => "validation",
            ShardsError::Kinded { kind, .. } => kind,
            ShardsError::Blocked { .. } => "blocked",
            ShardsError::Io(_) => "io_error",
            ShardsError::Aborted => "error",
            ShardsError::CoreUnavailable(_) => "core_unavailable",
            ShardsError::CoreSpawn(_) => "core_spawn",
            ShardsError::CoreTimeout(_) => "core_timeout",
            ShardsError::OutcomeUnknown(_) => "outcome_unknown",
            ShardsError::CoreVersionMismatch { .. } => "core_version_mismatch",
            ShardsError::ProtocolMismatch { .. } => "protocol_mismatch",
            ShardsError::Remote { envelope, .. } => envelope
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .and_then(|kind| REMOTE_KINDS.iter().find(|known| **known == kind))
                .copied()
                .unwrap_or("error"),
            ShardsError::WithCandidates { .. } | ShardsError::Partial { .. } => "error",
        }
    }

    /// The `next_action` line of the JSON error envelope (map/mcp.md §5.4, plus `blocked`).
    pub fn next_action(&self) -> &'static str {
        if let ShardsError::SeedForeign(_) = self.inner() {
            return "adopt it with `shards note adopt <path>`, or read it with `shards search` or \
                    `shards note get --foreign <stem-or-path>`; graph lenses walk shards-authored \
                    entities only";
        }
        match self.kind() {
            "config_missing" => "run `shards init` to create a config, then retry",
            "claim_conflict" => "pick a different task, wait, or ask the named agent to release it",
            "lock_conflict" => "retry shortly — another process is mid-write on this entity",
            "ambiguous_slug" => "retry using one of the listed ids instead of the slug",
            "not_found" => "check the id and retry, or list to find the right one",
            "conflict" => {
                "re-read the task and retry with the sha the envelope reports — or keep the draft \
                 at `kept` and overwrite deliberately"
            }
            "malformed" => {
                "fix the file in your editor, or delete it with `shards task delete`; nothing was \
                 deleted or moved"
            }
            "blocked" => "finish or cancel the blocking tasks, then retry",
            "todoist_no_token" => "save a token with `shards todoist token set`, then retry",
            "todoist_not_configured" => "add a [todoist] section to the config, then retry",
            "core_unavailable" => {
                "check `shards daemon status` and start it with `shards daemon start`"
            }
            "core_spawn" => {
                "check that shards-daemon is installed alongside shards, inspect the daemon log, then retry"
            }
            "core_timeout" => {
                "check `shards daemon status`; when active work has finished run `shards daemon stop`"
            }
            "outcome_unknown" => {
                "re-read the entity before retrying: the write may have landed, so never assume \
                 it was not written"
            }
            "core_version_mismatch" | "protocol_mismatch" => {
                "finish active work, run `shards daemon stop`, then `shards daemon start` from the intended installation"
            }
            "task_closed" => "pick another task",
            "hub_unreachable" => "local work is kept; try again later",
            "hub_error" => "local work is kept; see `shards sync status` and try again later",
            "hub_refused" => "see `shards sync status`",
            "hub_reset" => "run `shards sync --once` again",
            _ => "fix the input and retry",
        }
    }

    /// The structured envelope fields, in `_STRUCTURED_ATTRS` order.
    pub fn structured(&self) -> Vec<(&'static str, serde_json::Value)> {
        let mut out: Vec<(&'static str, serde_json::Value)> = Vec::new();
        match self.inner() {
            ShardsError::TaskNotFound(id) => out.push(("task_id", id.as_str().into())),
            ShardsError::ClaimConflict {
                noun: _,
                task_id,
                existing_owner,
            } => {
                out.push(("task_id", task_id.as_str().into()));
                out.push(("existing_owner", existing_owner.as_str().into()));
            }
            ShardsError::Blocked { task_id, .. } => out.push(("task_id", task_id.as_str().into())),
            ShardsError::NoteNotFound(t)
            | ShardsError::MemoryNotFound(t)
            | ShardsError::AssetNotFound(t)
            | ShardsError::ScratchNotFound(t) => out.push(("id_or_slug", t.as_str().into())),
            ShardsError::AmbiguousSlug { slug, ids } => {
                out.push(("slug", slug.as_str().into()));
                out.push(("ids", ids.clone().into()));
            }
            ShardsError::SeedNotFound(id) | ShardsError::SeedForeign(id) => {
                out.push(("seed_id", id.as_str().into()))
            }
            ShardsError::ProjectNotFound(id) => out.push(("project_id", id.as_str().into())),
            ShardsError::ConfigMissing { path } => {
                out.push(("cfg_path", path.display().to_string().into()));
            }
            // A refusal carries everything a caller needs to act: what it collided with, who
            // the vault says wrote last, and where the refused draft is.
            ShardsError::Conflict {
                target,
                current_sha256,
                updated,
                holder,
                kept,
            } => {
                out.push(("target", target.as_str().into()));
                out.push(("current_sha256", current_sha256.as_str().into()));
                if let Some(updated) = updated {
                    out.push(("updated", updated.as_str().into()));
                }
                if let Some(holder) = holder {
                    out.push(("holder", holder.as_str().into()));
                }
                out.push(("kept", kept.display().to_string().into()));
            }
            ShardsError::Malformed { path } => {
                out.push(("path", path.display().to_string().into()));
            }
            ShardsError::CoreVersionMismatch { core, client } => {
                out.push(("core_version", core.as_str().into()));
                out.push(("client_version", client.as_str().into()));
            }
            ShardsError::ProtocolMismatch { core, client } => {
                out.push(("core_protocol", (*core).into()));
                out.push(("client_protocol", (*client).into()));
            }
            _ => {}
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn hub_failures_and_a_closed_task_are_known_kinds_with_their_own_advice() {
        for kind in [
            "task_closed",
            "hub_unreachable",
            "hub_error",
            "hub_refused",
            "hub_reset",
        ] {
            let forwarded = ShardsError::Remote {
                message: "m".into(),
                code: 2,
                envelope: serde_json::json!({ "kind": kind }),
            };
            assert_eq!(forwarded.kind(), kind);
            assert_eq!(exit_code_for_kind(kind), 2, "{kind}");
            assert_ne!(forwarded.next_action(), "fix the input and retry", "{kind}");
        }
    }

    #[test]
    fn display_strings_are_exact() {
        assert_eq!(
            ShardsError::NoteNotFound("japan".into()).to_string(),
            "note not found: japan"
        );
        assert_eq!(
            ShardsError::TaskNotFound("t-x".into()).to_string(),
            "task not found: t-x"
        );
        assert_eq!(
            ShardsError::MemoryNotFound("m".into()).to_string(),
            "memory not found: m"
        );
        assert_eq!(
            ShardsError::AssetNotFound("a".into()).to_string(),
            "asset not found: a"
        );
        assert_eq!(
            ShardsError::ScratchNotFound("s".into()).to_string(),
            "scratch not found: s"
        );
        assert_eq!(
            ShardsError::SeedNotFound("n-1".into()).to_string(),
            "seed not found: n-1"
        );
        assert_eq!(
            ShardsError::SeedForeign("n-1".into()).to_string(),
            "seed is not shards-native (no shards id): n-1"
        );
        assert_eq!(
            ShardsError::ProjectNotFound("n-1".into()).to_string(),
            "project not found: n-1"
        );
        assert_eq!(
            ShardsError::ClaimConflict {
                noun: "task",
                task_id: "t-1".into(),
                existing_owner: "bob".into()
            }
            .to_string(),
            "task t-1 already claimed by bob"
        );
        assert_eq!(
            ShardsError::Blocked {
                task_id: "t-x".into(),
                blockers: "t-a, t-b".into()
            }
            .to_string(),
            "task t-x is blocked by t-a, t-b"
        );
    }

    #[test]
    fn a_kinded_error_carries_its_own_kind_and_exits_2() {
        let err = ShardsError::kinded("todoist_no_token", "todoist: no token");
        assert_eq!(err.to_string(), "todoist: no token");
        assert_eq!(err.kind(), "todoist_no_token");
        assert_eq!(err.code(), 2);
        assert!(err.next_action().contains("shards todoist token set"));
        let other = ShardsError::kinded("todoist_not_configured", "x");
        assert!(other.next_action().contains("[todoist]"));
        // The partial wrapper reads through to the kind, like every other variant.
        assert_eq!(err.partial("detail").kind(), "todoist_no_token");
    }

    #[test]
    fn the_foreign_seed_error_is_a_not_found_with_a_pointed_next_action() {
        let err = ShardsError::SeedForeign("ndc-rollout-status".into());
        assert_eq!(err.code(), 3);
        assert_eq!(err.kind(), "not_found");
        assert_eq!(
            err.structured(),
            vec![("seed_id", serde_json::json!("ndc-rollout-status"))]
        );
        assert!(err.next_action().contains("foreign"));
        // `note get --foreign` matches a file stem or path, not a slug; adopt is the way in.
        assert!(!err.next_action().contains("<slug>"));
        assert!(err.next_action().contains("shards note adopt <path>"));
    }

    #[test]
    fn ambiguous_slug_omits_empty_detail() {
        let with = ShardsError::AmbiguousSlug {
            slug: "x".into(),
            ids: vec!["n-a".into(), "n-b".into()],
        };
        assert_eq!(with.to_string(), "ambiguous slug 'x': n-a, n-b");
        let without = ShardsError::AmbiguousSlug {
            slug: "x".into(),
            ids: vec![],
        };
        assert_eq!(without.to_string(), "ambiguous slug 'x'");
    }

    #[test]
    fn config_missing_is_three_lines() {
        let e = ShardsError::config_missing("/tmp/c.toml");
        let text = e.to_string();
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "shards: no config found at /tmp/c.toml");
        assert_eq!(
            lines[1],
            "run `shards init` to create one (honours $SHARDS_CONFIG_PATH), or point $SHARDS_CONFIG_PATH at an existing config."
        );
        assert_eq!(
            lines[2],
            "required: [core].vault_path (path to your Markdown vault folder); [core].agent, [search], and [tasks] are optional and default."
        );
        assert_eq!(e.code(), 2);
        assert_eq!(e.kind(), "config_missing");
    }

    #[test]
    fn codes_match_the_matrix() {
        assert_eq!(ShardsError::Validation("x".into()).code(), 2);
        assert_eq!(ShardsError::NoteNotFound("x".into()).code(), 3);
        assert_eq!(ShardsError::Lock("lock is held: /x".into()).code(), 4);
        assert_eq!(
            ShardsError::ClaimConflict {
                noun: "task",
                task_id: "t".into(),
                existing_owner: "o".into()
            }
            .code(),
            4
        );
        assert_eq!(
            ShardsError::Blocked {
                task_id: "t".into(),
                blockers: "b".into()
            }
            .code(),
            5
        );
        assert_eq!(ShardsError::Io(std::io::Error::other("boom")).code(), 1);
    }

    #[test]
    fn core_service_kinds_exit_1_and_name_their_way_out() {
        let cases = [
            (
                ShardsError::CoreUnavailable("no core".into()),
                "core_unavailable",
            ),
            (ShardsError::CoreSpawn("spawn".into()), "core_spawn"),
            (ShardsError::CoreTimeout("slow".into()), "core_timeout"),
            (
                ShardsError::OutcomeUnknown("late".into()),
                "outcome_unknown",
            ),
            (
                ShardsError::CoreVersionMismatch {
                    core: "0.3.0".into(),
                    client: "0.4.0".into(),
                },
                "core_version_mismatch",
            ),
            (
                ShardsError::ProtocolMismatch { core: 1, client: 2 },
                "protocol_mismatch",
            ),
        ];
        for (err, kind) in cases {
            assert_eq!(err.code(), 1, "{kind}");
            assert_eq!(err.kind(), kind);
            assert_ne!(err.next_action(), "fix the input and retry", "{kind}");
        }
        let unavailable = ShardsError::CoreUnavailable("x".into());
        assert!(unavailable.next_action().contains("shards daemon start"));
        assert!(unavailable.next_action().contains("shards daemon status"));
        assert!(ShardsError::OutcomeUnknown("x".into())
            .next_action()
            .contains("may have landed"));

        let version = ShardsError::CoreVersionMismatch {
            core: "0.3.0".into(),
            client: "0.4.0".into(),
        };
        let text = version.to_string();
        assert!(
            text.contains("0.3.0") && text.contains("0.4.0") && text.contains("shards daemon stop"),
            "{text}"
        );
        assert_eq!(
            version.structured(),
            vec![
                ("core_version", serde_json::json!("0.3.0")),
                ("client_version", serde_json::json!("0.4.0")),
            ]
        );
        let protocol = ShardsError::ProtocolMismatch { core: 1, client: 2 };
        assert_eq!(protocol.to_string(), "core speaks protocol 1, client 2");
        assert_eq!(
            protocol.structured(),
            vec![
                ("core_protocol", serde_json::json!(1)),
                ("client_protocol", serde_json::json!(2)),
            ]
        );
    }

    #[test]
    fn candidates_wrapper_is_transparent() {
        let e = ShardsError::NoteNotFound("japan".into()).with_candidates(vec!["n-A".into()]);
        assert_eq!(e.to_string(), "note not found: japan");
        assert_eq!(e.code(), 3);
        assert_eq!(e.kind(), "not_found");
        assert_eq!(e.candidates(), ["n-A".to_string()]);
        assert_eq!(e.structured()[0].0, "id_or_slug");
    }

    #[test]
    fn next_action_never_reads_as_authorization() {
        for e in [
            ShardsError::Validation("x".into()),
            ShardsError::NoteNotFound("x".into()),
            ShardsError::Lock("x".into()),
            ShardsError::Blocked {
                task_id: "t".into(),
                blockers: "b".into(),
            },
            ShardsError::config_missing("/x"),
        ] {
            let a = e.next_action().to_lowercase();
            for banned in ["not authorized", "denied", "permission", "forbidden"] {
                assert!(!a.contains(banned), "{a} contains {banned}");
            }
        }
    }
}
