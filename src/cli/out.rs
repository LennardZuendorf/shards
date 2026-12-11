//! Every byte shards prints goes through here: payloads, notices, prompts and errors.

use std::cell::RefCell;
use std::io::{BufRead, Write};

use chrono::{DateTime, Utc};
use serde_json::{Map, Value as Json};

use super::presentation::{Block, DetailFormat, RowFormat};
use crate::ctx::Ctx;
use crate::error::{Result, ShardsError};
use crate::storage::lock::LOCK_RETRY_AFTER_MS;
use crate::storage::trash::Placed;
use crate::timefmt::iso_z;

/// One compact JSON line, newline-terminated (overrides.md O3).
pub fn json_line(value: &Json) -> String {
    format!(
        "{}\n",
        serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
    )
}

thread_local! {
    /// Set only inside [`capture`]: the resident core runs a forwarded verb on a worker thread
    /// and sends what it printed back to the client, which prints it.
    static CAPTURE: RefCell<Option<Captured>> = const { RefCell::new(None) };
}

/// What one verb printed while [`capture`] was active.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Captured {
    pub stdout: String,
    pub stderr: String,
    pub(super) presentation: Option<Vec<Block>>,
}

/// Restores the previous capture state even when the verb unwinds, so a pooled worker thread
/// never keeps capturing into a buffer nobody reads.
struct CaptureGuard {
    previous: Option<Option<Captured>>,
}

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            CAPTURE.with(|cell| {
                cell.replace(previous);
            });
        }
    }
}

/// Run `f` with every byte this module would print collected instead, and return both.
pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Captured) {
    capture_with(Captured::default(), f)
}

pub(super) fn capture_cli<T>(human: bool, f: impl FnOnce() -> T) -> (T, Captured) {
    capture_with(
        Captured {
            presentation: human.then(Vec::new),
            ..Captured::default()
        },
        f,
    )
}

fn capture_with<T>(initial: Captured, f: impl FnOnce() -> T) -> (T, Captured) {
    let previous = CAPTURE.with(|cell| cell.replace(Some(initial)));
    let mut guard = CaptureGuard {
        previous: Some(previous),
    };
    let value = f();
    let captured = CAPTURE
        .with(|cell| cell.replace(guard.previous.take().unwrap_or_default()))
        .unwrap_or_default();
    (value, captured)
}

fn block(make: impl FnOnce() -> Block) -> bool {
    CAPTURE.with(|cell| {
        let mut current = cell.borrow_mut();
        let Some(blocks) = current
            .as_mut()
            .and_then(|capture| capture.presentation.as_mut())
        else {
            return false;
        };
        blocks.push(make());
        true
    })
}

/// Append to the active capture; `false` when nothing is capturing.
fn captured(text: &str, stderr: bool) -> bool {
    if block(|| Block::Text {
        text: text.into(),
        stderr,
    }) {
        return true;
    }
    CAPTURE.with(|cell| match cell.borrow_mut().as_mut() {
        Some(capture) if stderr => {
            capture.stderr.push_str(text);
            true
        }
        Some(capture) => {
            capture.stdout.push_str(text);
            true
        }
        None => false,
    })
}

/// Write bytes the resident core rendered, verbatim: stderr first, as the linked verb's notices
/// precede its payload.
pub fn emit_rendered(stdout: &str, stderr: &str) {
    if !stderr.is_empty() {
        err(stderr);
    }
    out(stdout);
}

fn out(text: &str) {
    if captured(text, false) {
        return;
    }
    let stdout = std::io::stdout();
    let mut handle = stdout.lock();
    let _ = handle.write_all(text.as_bytes());
}

fn err(text: &str) {
    if captured(text, true) {
        return;
    }
    let stderr = std::io::stderr();
    let mut handle = stderr.lock();
    let _ = handle.write_all(text.as_bytes());
}

/// Print a line to stdout.
pub fn line(text: &str) {
    out(&format!("{text}\n"));
}

/// Print one line to stderr that no flag suppresses.
///
/// For a usage error *about* the flags themselves (`--json` with nothing to apply it to): the
/// caller asked for machine output and did not get it, so the message is the human one, in the
/// same shape clap's own usage errors print.
pub fn err_line(text: &str) {
    err(&format!("{text}\n"));
}

/// The `trash` object in every delete payload: where the file went, and whether the platform
/// Trash (as opposed to the vault's own `.shards/trash/`) took it.
pub fn trash_json(placed: &Placed) -> Json {
    let mut obj = Map::new();
    obj.insert(
        "path".to_string(),
        Json::String(placed.location().display().to_string()),
    );
    obj.insert("system".to_string(), Json::Bool(placed.is_system()));
    Json::Object(obj)
}

/// The payload every delete renders — CLI and MCP share one shape:
/// `{"id", "deleted": true, "trash": {"path", "system"}}`.
pub fn deleted_payload(id: &str, placed: &Placed) -> Json {
    let mut payload = Map::new();
    payload.insert("id".to_string(), Json::String(id.to_string()));
    payload.insert("deleted".to_string(), Json::Bool(true));
    payload.insert("trash".to_string(), trash_json(placed));
    Json::Object(payload)
}

/// The human line for a delete: `deleted <id> (<where it went>)`.
pub fn deleted_line(id: &str, placed: &Placed) -> String {
    format!("deleted {id} ({})", placed.describe())
}

/// Class M — a mutation report. `--quiet` beats `--json`.
///
/// The JSON key order is `id`, then `fields` in order, then `updated`.
pub fn mutation(ctx: &Ctx, id: &str, verb: &str, fields: &[(&str, Json)], updated: DateTime<Utc>) {
    if ctx.g.quiet {
        line(id);
        return;
    }
    if ctx.g.json {
        let mut payload = Map::new();
        payload.insert("id".to_string(), Json::String(id.to_string()));
        for (key, value) in fields {
            payload.insert((*key).to_string(), value.clone());
        }
        payload.insert("updated".to_string(), Json::String(iso_z(&updated)));
        out(&json_line(&Json::Object(payload)));
        return;
    }
    if !block(|| Block::Mutation {
        verb: verb.into(),
        id: id.into(),
    }) {
        line(&format!("{verb} {}", ctx.style().dim(id)));
    }
}

/// Class M for the name-addressed spaces: the same precedence with a `name` key.
pub fn mutation_named(ctx: &Ctx, name: &str, verb: &str, fields: &[(&str, Json)]) {
    if ctx.g.quiet {
        line(name);
        return;
    }
    if ctx.g.json {
        let mut payload = Map::new();
        payload.insert("name".to_string(), Json::String(name.to_string()));
        for (key, value) in fields {
            payload.insert((*key).to_string(), value.clone());
        }
        out(&json_line(&Json::Object(payload)));
        return;
    }
    if !block(|| Block::Mutation {
        verb: verb.into(),
        id: name.into(),
    }) {
        line(&format!("{verb} {}", ctx.style().dim(name)));
    }
}

/// Class L — a row listing. `--json` beats `--quiet`.
pub(super) fn rows(ctx: &Ctx, entries: &[Json], format: RowFormat) {
    if ctx.g.json {
        out(&json_line(&Json::Array(entries.to_vec())));
        return;
    }
    if ctx.g.quiet {
        for entry in entries {
            let id = entry.get("id").and_then(Json::as_str).unwrap_or("");
            line(id);
        }
        return;
    }
    if block(|| Block::Table {
        entries: entries.to_vec(),
        format,
        key: None,
        total: entries.len(),
    }) {
        return;
    }
    let rendered: Vec<String> = entries.iter().map(|entry| format.render(entry)).collect();
    for text in ctx.style().table(&rendered, &[]) {
        line(&text);
    }
}

/// Class L — a single object. `--json` beats every other rendering.
pub fn object(ctx: &Ctx, value: &Json, render: impl Fn(&Json) -> String) {
    if ctx.g.json {
        out(&json_line(value));
        return;
    }
    line(&render(value));
}

/// Render on the terminal, transferring just the value when a daemon serves the request.
pub(super) fn detail(ctx: &Ctx, value: Json, format: DetailFormat) {
    if ctx.g.json {
        out(&json_line(&value));
        return;
    }
    let frame = Block::Detail { value, format };
    let local = CAPTURE.with(|cell| {
        let mut current = cell.borrow_mut();
        if let Some(blocks) = current
            .as_mut()
            .and_then(|capture| capture.presentation.as_mut())
        {
            blocks.push(frame);
            None
        } else {
            Some(frame)
        }
    });
    if let Some(frame) = local {
        frame.render(ctx);
    }
}

/// A human preview only needs its visible body. JSON preserves the complete original.
pub(super) fn record(
    ctx: &Ctx,
    mut entry: Json,
    meta_only: bool,
    full: bool,
    format: DetailFormat,
) {
    if !ctx.g.json {
        if let Some(fields) = entry.as_object_mut() {
            if meta_only {
                fields.remove("body");
            } else if !full {
                if let Some(Json::String(body)) = fields.get_mut("body") {
                    *body = crate::text::preview(body, false);
                }
            }
        }
    }
    detail(ctx, entry, format);
}

/// Class L — a row listing that knows it may be capped.
///
/// `--json` always renders `{"<key>": [...], "total": n}`, so a complete and a truncated
/// result keep one shape and the true match count survives a cap. A truncated human or
/// quiet listing writes `notice` to stderr first; `--quiet` suppresses it as usual.
pub(super) fn capped_rows(
    ctx: &Ctx,
    key: &str,
    entries: &[Json],
    total: usize,
    notice: Option<String>,
    format: RowFormat,
) {
    if let Some(text) = notice {
        self::notice(ctx, &text);
    }
    if ctx.g.json {
        let mut payload = Map::new();
        payload.insert(key.to_string(), Json::Array(entries.to_vec()));
        payload.insert("total".to_string(), Json::from(total));
        out(&json_line(&Json::Object(payload)));
        return;
    }
    if ctx.g.quiet {
        for entry in entries {
            let id = entry.get("id").and_then(Json::as_str).unwrap_or("");
            line(id);
        }
        return;
    }
    if block(|| Block::Table {
        entries: entries.to_vec(),
        format,
        key: Some(key.to_owned()),
        total,
    }) {
        return;
    }
    let style = ctx.style();
    let rendered: Vec<String> = entries.iter().map(|entry| format.render(entry)).collect();
    // Task rows carry the actor (`claimed_by`) in the third column.
    let bold: &[usize] = if key == "tasks" { &[2] } else { &[] };
    for text in style.table(&rendered, bold) {
        line(&text);
    }
    if style.enabled {
        line(&style.footer(&footer_parts(key, entries, total)));
    }
}

/// The footer facts for a capped listing, from data the rows already carry.
pub(super) fn footer_parts(key: &str, entries: &[Json], total: usize) -> Vec<String> {
    let shown = entries.len();
    let count = if total > shown {
        format!("{shown} of {total} {key}")
    } else {
        format!("{shown} {key}")
    };
    let mut parts = vec![count];
    if key == "tasks" {
        let claimed = entries
            .iter()
            .filter(|e| {
                e.get("claimed_by")
                    .and_then(Json::as_str)
                    .is_some_and(|s| !s.is_empty())
            })
            .count();
        parts.push(format!("{claimed} claimed"));
    }
    parts
}

/// An infrastructure notice on stderr. Suppressed by `--quiet`, never inside a payload.
pub fn notice(ctx: &Ctx, text: &str) {
    if ctx.g.quiet {
        return;
    }
    if !block(|| Block::Notice { text: text.into() }) {
        err(&format!("{}\n", ctx.style_err().dim(text)));
    }
}

/// The delete decision table (surface.md §10).
pub fn delete_guard(ctx: &Ctx, id: &str, force: bool) -> Result<()> {
    if force {
        return Ok(());
    }
    match &ctx.delete_approval {
        crate::ctx::DeleteApproval::Confirmed(confirmed) if confirmed == id => return Ok(()),
        crate::ctx::DeleteApproval::AskClient | crate::ctx::DeleteApproval::Confirmed(_)
            if !ctx.is_machine() =>
        {
            return Err(ShardsError::Remote {
                code: 2,
                message: "confirmation required".into(),
                envelope: serde_json::json!({"kind":"confirmation_required","target":id,"message":"confirmation required"}),
            });
        }
        _ => {}
    }
    if ctx.is_machine() || !ctx.tty {
        return Err(ShardsError::Validation(
            "refusing to delete on a non-interactive path; pass --force to confirm".to_string(),
        ));
    }
    out(&format!("Delete {id}? [y/N]: "));
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let stdin = std::io::stdin();
    let read = stdin.lock().read_line(&mut answer);
    match read {
        Ok(_) if answer.trim().eq_ignore_ascii_case("y") => Ok(()),
        _ => Err(ShardsError::Aborted),
    }
}

/// The JSON error envelope: `kind`, `message`, `next_action`, structured fields, then the
/// two additions.
pub fn error_envelope(e: &ShardsError) -> Json {
    // A core-reported failure is already this envelope, rendered by this function in the core.
    if let ShardsError::Remote { envelope, .. } = e {
        return envelope.clone();
    }
    let mut payload = Map::new();
    payload.insert("kind".to_string(), Json::String(e.kind().to_string()));
    payload.insert("message".to_string(), Json::String(e.to_string()));
    payload.insert(
        "next_action".to_string(),
        Json::String(e.next_action().to_string()),
    );
    for (key, value) in e.structured() {
        payload.insert(key.to_string(), value);
    }
    let candidates = e.candidates();
    if !candidates.is_empty() {
        payload.insert(
            "candidates".to_string(),
            Json::Array(candidates.iter().map(|c| Json::String(c.clone())).collect()),
        );
    }
    if e.kind() == "lock_conflict" {
        payload.insert(
            "retry_after_ms".to_string(),
            Json::from(LOCK_RETRY_AFTER_MS),
        );
    }
    Json::Object(payload)
}

/// Report a failure: plain text on stderr, or the JSON envelope under `--json`.
pub fn render_error(ctx: &Ctx, e: &ShardsError) {
    if ctx.g.json {
        err(&json_line(&error_envelope(e)));
    } else {
        err(&error_text(&ctx.style_err(), e));
    }
}

/// The human error: `message`, styled with the `kind` in carnelian and a dim `next  …` line.
/// Unstyled it is exactly the message line, as before.
pub fn error_text(style: &crate::cli::style::Style, e: &ShardsError) -> String {
    if !style.enabled {
        return format!("{e}\n");
    }
    let first = e.to_string().lines().collect::<Vec<_>>().join(" ");
    format!(
        "{}  {first}\n{}\n",
        style.carnelian(e.kind()),
        style.dim(&format!("next  {}", e.next_action()))
    )
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use crate::cli::globals::GlobalOpts;
    use crate::config::test_support::config_for;

    fn ctx(json: bool, quiet: bool) -> Ctx {
        let dir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
        let g = GlobalOpts {
            json,
            quiet,
            ..GlobalOpts::default()
        };
        Ctx::with_config(g, config_for(dir.path()), false)
    }

    #[test]
    fn capture_collects_both_streams_and_restores_on_return() {
        let ((), captured) = capture(|| {
            line("{\"a\":1}");
            notice(&ctx(true, false), "a notice");
        });
        assert_eq!(captured.stdout, "{\"a\":1}\n");
        assert_eq!(captured.stderr, "a notice\n");
        // Nested captures do not leak into the outer one.
        let (inner, outer) = capture(|| {
            let ((), inner) = capture(|| line("inner"));
            line("outer");
            inner
        });
        assert_eq!(inner.stdout, "inner\n");
        assert_eq!(outer.stdout, "outer\n");
        assert!(CAPTURE.with(|cell| cell.borrow().is_none()));
    }

    #[test]
    fn a_remote_failure_renders_its_envelope_verbatim() {
        let envelope = serde_json::json!({"kind": "not_found", "message": "task not found: t-x",
            "next_action": "n", "task_id": "t-x"});
        let e = ShardsError::Remote {
            message: "task not found: t-x".into(),
            code: 3,
            envelope: envelope.clone(),
        };
        assert_eq!(error_envelope(&e), envelope);
        assert_eq!(e.code(), 3);
        assert_eq!(e.kind(), "not_found");
    }

    #[test]
    fn json_line_is_compact_and_terminated() {
        let value = serde_json::json!({"a": 1, "b": [1, 2]});
        assert_eq!(json_line(&value), "{\"a\":1,\"b\":[1,2]}\n");
    }

    #[test]
    fn json_preserves_insertion_order() {
        let mut map = Map::new();
        map.insert("z".into(), Json::from(1));
        map.insert("a".into(), Json::from(2));
        assert_eq!(json_line(&Json::Object(map)), "{\"z\":1,\"a\":2}\n");
    }

    #[test]
    fn the_delete_guard_refuses_machine_paths() {
        let err = delete_guard(&ctx(true, false), "n-1", false).unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(
            err.to_string(),
            "refusing to delete on a non-interactive path; pass --force to confirm"
        );
        assert!(delete_guard(&ctx(true, false), "n-1", true).is_ok());
        // No tty and no machine flags is still a refusal.
        let err = delete_guard(&ctx(false, false), "n-1", false).unwrap_err();
        assert_eq!(err.code(), 2);
    }

    #[test]
    fn the_envelope_has_the_documented_key_order() {
        let e =
            ShardsError::NoteNotFound("japan-visa".into()).with_candidates(vec!["n-CFCC".into()]);
        let payload = error_envelope(&e);
        let keys: Vec<&str> = payload
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["kind", "message", "next_action", "id_or_slug", "candidates"]
        );
        assert_eq!(
            payload["message"],
            Json::String("note not found: japan-visa".into())
        );
    }

    #[test]
    fn a_lock_conflict_carries_retry_after_ms() {
        let payload = error_envelope(&ShardsError::Lock("lock is held: /x".into()));
        assert_eq!(payload["kind"], Json::String("lock_conflict".into()));
        assert_eq!(payload["retry_after_ms"], Json::from(LOCK_RETRY_AFTER_MS));
    }

    #[test]
    fn a_styled_error_is_two_lines_and_a_plain_one_is_unchanged() {
        use crate::cli::style::{Depth, Style};
        let e = ShardsError::TaskNotFound("t-1".into());
        assert_eq!(error_text(&Style::PLAIN, &e), "task not found: t-1\n");
        let style = Style {
            enabled: true,
            depth: Depth::Ansi256,
        };
        let text = error_text(&style, &e);
        assert_eq!(text.lines().count(), 2);
        assert!(text.starts_with("\x1b[38;5;202mnot_found\x1b[0m  task not found: t-1\n"));
        assert!(text.contains("\x1b[2mnext  check the id"));
        assert!(!text.contains("\x1b[4"), "no background");
    }

    #[test]
    fn the_task_footer_counts_claimed_rows() {
        let entries = vec![
            serde_json::json!({"id": "t-1", "claimed_by": "bob"}),
            serde_json::json!({"id": "t-2"}),
        ];
        assert_eq!(footer_parts("tasks", &entries, 2), ["2 tasks", "1 claimed"]);
        assert_eq!(footer_parts("tasks", &entries, 9)[0], "2 of 9 tasks");
    }

    #[test]
    fn config_missing_carries_cfg_path() {
        let payload = error_envelope(&ShardsError::config_missing("/tmp/c.toml"));
        assert_eq!(payload["kind"], Json::String("config_missing".into()));
        assert_eq!(payload["cfg_path"], Json::String("/tmp/c.toml".into()));
        assert!(payload["next_action"]
            .as_str()
            .unwrap()
            .contains("shards init"));
    }
}
