//! `shards task …` (lifecycle verbs).

use serde_json::Value as Json;

use crate::cli::{out, TaskSub};
use crate::ctx::Ctx;
use crate::domain::claim_session::ClaimSession;
use crate::domain::recur::parse_filter_date;
pub use crate::domain::tasks::TASK_SORT_KEYS;
use crate::domain::tasks::{
    self, Availability, DueFilter, NewTask, Sel, TaskQuery, Terminal, UpdateTask,
};
use crate::domain::{deps, select::parse_csv, AppendOpts, Filter, SortKey};
use crate::error::{Result, ShardsError};
use crate::fm::Meta;
use crate::model::task::{Task, TASK_FIELDS};
use crate::render::entry;
use crate::timefmt::{parse_since, ts_wire};

/// Run one lifecycle `task` subcommand. `block`/`unblock`/`next` live in `task_dep`.
pub fn run(ctx: &mut Ctx, sub: TaskSub) -> Result<()> {
    let (json, quiet, owner) = match &sub {
        TaskSub::New { out, owner, .. } => (out.json, out.quiet, owner.clone()),
        // The global --owner is deliberately not folded into the reassignment --owner.
        TaskSub::Update { out, .. } => (out.json, out.quiet, None),
        TaskSub::Append { out, .. } => (out.json, out.quiet, None),
        TaskSub::SetBody { out, .. } => (out.json, out.quiet, None),
        TaskSub::Claim { out, .. } => (out.json, out.quiet, None),
        TaskSub::Release { out, .. } => (out.json, out.quiet, None),
        TaskSub::Finish { out, .. } => (out.json, out.quiet, None),
        TaskSub::Cancel { out, .. } => (out.json, out.quiet, None),
        TaskSub::Get { out, .. } => (out.json, out.quiet, None),
        TaskSub::List {
            out, owner, mine, ..
        } => {
            ctx.coalesce_mine(*mine);
            (out.json, out.quiet, owner.clone())
        }
        TaskSub::Delete { out, .. } => (out.json, out.quiet, None),
        TaskSub::Block { out, .. } => (out.json, out.quiet, None),
        TaskSub::Unblock { out, .. } => (out.json, out.quiet, None),
        TaskSub::Next { out, .. } => (out.json, out.quiet, None),
    };
    ctx.coalesce(json, quiet, owner);
    ctx.cfg()?;
    dispatch(ctx, sub)
}

fn dispatch(ctx: &Ctx, sub: TaskSub) -> Result<()> {
    match sub {
        TaskSub::New {
            title,
            priority,
            tags,
            body,
            project,
            blocks,
            blocked_by,
            due,
            deadline,
            recur,
            recur_from,
            parent,
            section,
            order,
            ..
        } => new(
            ctx,
            &title,
            NewTask {
                priority,
                tags: tags.as_deref().map(parse_csv).unwrap_or_default(),
                // The coalesce pass above folded the local `--owner` into the global one;
                // reading the raw arg here would drop `shards --owner bob task new T`.
                owner: ctx.g.owner.clone(),
                body: body.unwrap_or_default(),
                project,
                blocks: blocks.as_deref().map(parse_csv).unwrap_or_default(),
                blocked_by: blocked_by.as_deref().map(parse_csv).unwrap_or_default(),
                due,
                deadline,
                recur,
                recur_from,
                parent,
                section,
                order: order
                    .as_deref()
                    .map(tasks::parse_order)
                    .transpose()?
                    .flatten(),
            },
        ),
        TaskSub::Update {
            task_id,
            priority,
            tags,
            title,
            project,
            owner,
            blocks,
            blocked_by,
            status,
            due,
            deadline,
            recur,
            recur_from,
            parent,
            section,
            order,
            ..
        } => update(
            ctx,
            &task_id,
            UpdateTask {
                priority,
                tags,
                title,
                project,
                owner,
                blocks: blocks.as_deref().map(parse_csv),
                blocked_by: blocked_by.as_deref().map(parse_csv),
                status,
                due,
                deadline,
                recur,
                recur_from,
                parent,
                section,
                order: order.as_deref().map(tasks::parse_order).transpose()?,
            },
        ),
        TaskSub::Append {
            task_id,
            text,
            section,
            timestamp,
            ..
        } => append(ctx, &task_id, &text, section, timestamp),
        TaskSub::SetBody {
            task_id,
            text,
            expect_sha256,
            ..
        } => set_body(ctx, &task_id, &text, expect_sha256.as_deref()),
        TaskSub::Claim {
            task_id,
            strict,
            no_strict,
            takeover,
            harness,
            session,
            label,
            ..
        } => {
            let who = ClaimSession::from_args(
                harness.as_deref(),
                session.as_deref(),
                label.as_deref(),
                None,
            )?;
            claim(ctx, &task_id, strict, no_strict, takeover, who.as_ref())
        }
        TaskSub::Release {
            task_id,
            force,
            takeover,
            harness,
            session,
            note,
            ..
        } => {
            let who = ClaimSession::from_args(harness.as_deref(), session.as_deref(), None, None)?;
            release(
                ctx,
                &task_id,
                force,
                takeover,
                note.as_deref(),
                who.as_ref(),
            )
        }
        TaskSub::Finish {
            task_id,
            outcome,
            expected_due,
            r#final,
            ..
        } => terminate(
            ctx,
            &task_id,
            Terminal::Finish,
            outcome.as_deref(),
            expected_due.as_deref(),
            r#final,
        ),
        TaskSub::Cancel {
            task_id, reason, ..
        } => terminate(
            ctx,
            &task_id,
            Terminal::Cancel,
            reason.as_deref(),
            None,
            false,
        ),
        TaskSub::Get {
            task_id,
            full,
            meta_only,
            ..
        } => get(ctx, &task_id, full, meta_only),
        TaskSub::List {
            status,
            // Folded into `ctx.g.owner` by the coalesce pass above.
            owner: _,
            tags,
            any_tag,
            project,
            since,
            stale,
            available,
            ready,
            blocked,
            due_before,
            due_after,
            overdue,
            has_due,
            parent,
            section,
            sort,
            limit,
            all,
            ..
        } => list(
            ctx,
            ListArgs {
                status,
                tags,
                any_tag,
                project,
                since,
                stale,
                available,
                ready,
                blocked,
                due_before,
                due_after,
                overdue,
                has_due,
                parent,
                section,
                sort,
                limit,
                all,
            },
        ),
        TaskSub::Delete { task_id, force, .. } => delete(ctx, &task_id, force),
        // `dispatch` in cli/mod.rs routes these three to `task_dep`; they cannot arrive here.
        TaskSub::Block { .. } | TaskSub::Unblock { .. } | TaskSub::Next { .. } => {
            Err(ShardsError::Validation("not a lifecycle verb".to_string()))
        }
    }
}

// ---------------------------------------------------------------------------------------
// mutations (class M)
// ---------------------------------------------------------------------------------------

fn new(ctx: &Ctx, title: &str, o: NewTask) -> Result<()> {
    let cfg = ctx.cfg()?;
    // Advisory only, before the create lock: a concurrent creator can race past it.
    if let Some(existing) = tasks::find_duplicate_title(cfg, title) {
        out::notice(
            ctx,
            &format!("task new: duplicate title, also used by {existing}"),
        );
    }
    let task = tasks::create(cfg, title, o)?;
    report(ctx, &task, "created", &[]);
    Ok(())
}

fn update(ctx: &Ctx, id: &str, o: UpdateTask) -> Result<()> {
    let task = tasks::update(ctx.cfg()?, id, o)?;
    report(ctx, &task, "updated", &[]);
    Ok(())
}

fn append(ctx: &Ctx, id: &str, text: &str, section: Option<String>, timestamp: bool) -> Result<()> {
    let opts = AppendOpts {
        section,
        timestamp,
        actor: ctx.actor().map(str::to_string),
    };
    let task = tasks::append(ctx.cfg()?, id, text, opts)?;
    report(ctx, &task, "appended", &[]);
    Ok(())
}

/// Replace the description, refusing when the file no longer holds the version the caller read.
fn set_body(ctx: &Ctx, id: &str, text: &str, expect_sha256: Option<&str>) -> Result<()> {
    let task = tasks::set_body_checked(ctx.cfg()?, id, text, expect_sha256)?;
    report(ctx, &task, "described", &[]);
    Ok(())
}

fn claim(
    ctx: &Ctx,
    id: &str,
    strict: bool,
    no_strict: bool,
    takeover: bool,
    session: Option<&ClaimSession>,
) -> Result<()> {
    let cfg = ctx.cfg()?;
    // `--no-strict` overrides `--strict`, and both override `[tasks].strict`.
    let strict = if no_strict {
        false
    } else {
        strict || cfg.tasks.strict
    };
    let claimer = identity(ctx)?;
    let (task, unsatisfied, tentative) =
        tasks::claim_session_confirmed(cfg, id, &claimer, strict, takeover, session)?;
    if !unsatisfied.is_empty() {
        out::notice(
            ctx,
            &format!("task {id} is blocked by {}", unsatisfied.join(", ")),
        );
    }
    let mut extra: Vec<(&str, Json)> = if unsatisfied.is_empty() {
        Vec::new()
    } else {
        vec![("blocked_by_unsatisfied", strings(&unsatisfied))]
    };
    if tentative {
        out::notice(ctx, TENTATIVE_NOTICE);
        extra.push(("claim", Json::String("tentative".into())));
    }
    report(ctx, &task, "claimed", &extra);
    Ok(())
}

fn release(
    ctx: &Ctx,
    id: &str,
    force: bool,
    takeover: bool,
    note: Option<&str>,
    session: Option<&ClaimSession>,
) -> Result<()> {
    let cfg = ctx.cfg()?;
    let releaser = identity(ctx)?;
    let mut task = tasks::release_with(cfg, id, &releaser, force, takeover, session)?;
    if let Some(text) = note {
        // A second call: always timestamped, always attributed to the releaser, and its
        // returned task is what gets reported.
        task = tasks::append(
            cfg,
            id,
            text,
            AppendOpts {
                section: None,
                timestamp: true,
                actor: Some(releaser),
            },
        )?;
    }
    report(ctx, &task, "released", &[]);
    Ok(())
}

fn terminate(
    ctx: &Ctx,
    id: &str,
    kind: Terminal,
    text: Option<&str>,
    expected_due: Option<&str>,
    final_: bool,
) -> Result<()> {
    let actor = ctx.actor().map(str::to_string);
    let done = tasks::terminate_with(
        ctx.cfg()?,
        id,
        kind,
        text,
        actor.as_deref(),
        expected_due,
        final_,
    )?;
    for warning in &done.warnings {
        out::notice(ctx, &format!("warning: {warning}"));
    }
    let (task, unblocked) = (done.task, done.unblocked);
    if !unblocked.is_empty() {
        out::notice(ctx, &format!("unblocked: {}", unblocked.join(", ")));
    }
    let mut extra: Vec<(&str, Json)> = if unblocked.is_empty() {
        Vec::new()
    } else {
        vec![("unblocked", strings(&unblocked))]
    };
    if let Some(next) = &done.next_due {
        out::notice(ctx, &format!("recurring: {id} is next due {next}"));
        if text.is_some_and(|t| !t.is_empty()) {
            out::notice(
                ctx,
                "outcome text is not recorded on a recurring finish; use task append",
            );
        }
        extra.push(("next_due", Json::String(next.clone())));
    }
    if !done.warnings.is_empty() {
        extra.push(("warnings", strings(&done.warnings)));
    }
    // Report what the task IS, not what this call asked for. `task finish` on an already
    // cancelled task is an idempotent no-op that writes nothing, but it printed `finished`
    // while the JSON on the same run said `"status": "cancelled"`.
    let verb = if task.status == kind.status() {
        kind.verb()
    } else {
        Terminal::verb_for(&task.status).unwrap_or_else(|| kind.verb())
    };
    report(ctx, &task, verb, &extra);
    Ok(())
}

fn delete(ctx: &Ctx, id: &str, force: bool) -> Result<()> {
    // The guard runs against the raw id — there is no pre-resolution on the task side.
    out::delete_guard(ctx, id, force)?;
    let (deleted, placed) = tasks::delete(ctx.cfg()?, id)?;
    if ctx.g.quiet {
        out::line(&deleted);
    } else if ctx.g.json {
        out::object(ctx, &out::deleted_payload(&deleted, &placed), |_| {
            String::new()
        });
    } else {
        out::line(&out::deleted_line(&deleted, &placed));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// reads (class L)
// ---------------------------------------------------------------------------------------

fn get(ctx: &Ctx, id: &str, full: bool, meta_only: bool) -> Result<()> {
    let cfg = ctx.cfg()?;
    let view = tasks::get(cfg, id)?;
    let ready = deps::readiness(&tasks::rows(cfg), id).ready;
    if ctx.g.json {
        let body = (!meta_only).then_some(view.body.as_str());
        let mut payload = entry(&view.item.meta, TASK_FIELDS.fields(), body, None);
        if let Some(object) = payload.as_object_mut() {
            // Both derived keys come after the record and the body, in the order a reader needs
            // them: readiness, then the token `task set-body --expect-sha256` takes back — the
            // hash of exactly the description this reply carries, so a caller never has to
            // reproduce it. JSON only: the plain-text reply is the preview, and a hash line would
            // push the body out of a `task get` a human reads.
            object.insert("ready".into(), Json::Bool(ready));
            if let Some(body) = body {
                object.insert("body_sha256".into(), Json::String(tasks::body_sha256(body)));
            }
        }
        out::object(ctx, &payload, |_| String::new());
        return Ok(());
    }
    if ctx.g.quiet {
        out::line(&view.item.id);
        return Ok(());
    }
    let mut payload = serde_json::json!({"fields": detail_fields(&view.item.meta), "ready": ready});
    if !meta_only {
        payload["body"] = Json::String(view.body);
    }
    out::record(
        ctx,
        payload,
        meta_only,
        full,
        super::presentation::DetailFormat::Task,
    );
    Ok(())
}

/// One `task list` invocation's flags, straight off the parsed enum.
struct ListArgs {
    status: Option<String>,
    tags: Option<String>,
    any_tag: bool,
    project: Option<String>,
    since: Option<String>,
    stale: Option<String>,
    available: bool,
    ready: bool,
    blocked: bool,
    due_before: Option<String>,
    due_after: Option<String>,
    overdue: bool,
    has_due: bool,
    parent: Option<String>,
    section: Option<String>,
    sort: Option<String>,
    limit: i64,
    /// `--all`: every matching task, whatever the default cap is.
    all: bool,
}

fn list(ctx: &Ctx, args: ListArgs) -> Result<()> {
    // `--limit 0` used to return an empty list with exit 0, which reads as "this vault has
    // no tasks". Zero cannot also mean unlimited, so it fails and names the one spelling
    // that does.
    if args.limit == 0 {
        return Err(ShardsError::Validation(
            "invalid limit: 0 (use --all to list every task)".to_string(),
        ));
    }
    let cfg = ctx.cfg()?;
    let availability = if args.ready {
        Availability::Ready
    } else if args.blocked {
        Availability::Blocked
    } else if args.available {
        Availability::Available
    } else {
        Availability::Any
    };
    // The `--sort` default is computed, not declared.
    let sort_name = match &args.sort {
        Some(value) => value.clone(),
        None if args.available || args.ready => "priority".to_string(),
        None => "updated".to_string(),
    };
    let sort = SortKey::parse(&sort_name, &TASK_SORT_KEYS)?;
    let statuses = match &args.status {
        Some(value) => tasks::parse_status_csv(value)?,
        None => None,
    };
    let filter = Filter {
        tags: args.tags.as_deref().map(parse_csv),
        any_tag: args.any_tag,
        // `ctx.coalesce` has already folded the local `--owner` into the global one; reading
        // the raw arg here would drop `shards --owner bob task list`.
        owner: ctx.g.owner.clone(),
        mine: ctx.g.mine,
        // `me` is the acting identity — `--owner` else `[core].agent` — never the config
        // agent alone, or `shards --owner bob --mine task list` would answer alice's rows.
        me: ctx.actor().map(str::to_string),
        cutoff: args.since.as_deref().map(parse_since).transpose()?,
        stale_cutoff: args.stale.as_deref().map(parse_since).transpose()?,
        sort,
        // `--all` lifts the cap; it is the one named spelling for complete enumeration.
        limit: if args.all { None } else { Some(args.limit) },
        extra: Vec::new(),
    }
    // The `--status` union is a membership set, which `Filter::extra` now expresses, so the
    // one select engine applies filter → sort → limit in that order with no second pass.
    .with_extra_any("status", statuses.as_deref())
    .with_extra("project", args.project.as_deref());
    // `--parent none` / `--section none` are predicates on the absence of the relation, not a
    // match on the literal word "none", so they travel in the task query, not `Filter::extra`.
    let query = TaskQuery {
        due: DueFilter {
            before: args
                .due_before
                .as_deref()
                .map(|v| parse_filter_date("--due-before", v))
                .transpose()?,
            after: args
                .due_after
                .as_deref()
                .map(|v| parse_filter_date("--due-after", v))
                .transpose()?,
            overdue: args.overdue,
            has_due: args.has_due,
        },
        parent: Sel::parse(args.parent.as_deref()),
        section: Sel::parse(args.section.as_deref()),
    };

    let (views, total) = tasks::list_with_counted(cfg, &filter, availability, &query)?;
    let entries: Vec<Json> = views
        .iter()
        .map(|v| {
            let mut entry = entry(&v.item.meta, TASK_FIELDS.fields(), None, None);
            // A stale claim is the fleet's stuck signal, so it rides on the row the operator
            // is already reading. The key appears only when true, so a fresh row keeps its
            // pre-change shape (the `blocked_by_unsatisfied` precedent).
            if tasks::claim_is_recoverable(&v.item) {
                if let Some(map) = entry.as_object_mut() {
                    map.insert("claim_recoverable".to_string(), Json::Bool(true));
                }
            }
            entry
        })
        .collect();
    // A silent cap is a wrong answer dressed as a complete one. Say how many matched and
    // name the flag that lifts the cap; `--quiet` keeps its usual suppression.
    let notice = (views.len() < total)
        .then(|| format!("showing {} of {} tasks — use --all", views.len(), total));
    out::capped_rows(
        ctx,
        "tasks",
        &entries,
        total,
        notice,
        super::presentation::RowFormat::Task,
    );
    Ok(())
}

/// The tab-separated human row:
/// `{id}\t{status}\t{claimed_by|-}\t{due|-}\t{priority|-}\t{title}`.
///
/// The two task-model-v2 columns sit in the order `task next` ranks by — `due` decides, then
/// `priority` breaks ties — and `title` stays last as the only free-text column. `task next`
/// renders through this one function, so the row never has two spellings.
///
/// A claim past [`crate::domain::tasks::CLAIM_STALE_WINDOW`] appends a seventh
/// `(stale claim: takeover available)` column; every other row keeps exactly six, so the
/// pinned format is unchanged for the work that is moving.
pub(crate) fn row(value: &Json) -> String {
    let field = |key: &str| value.get(key).and_then(Json::as_str).unwrap_or_default();
    let or_dash = |key: &str| match value.get(key).and_then(Json::as_str) {
        Some(text) if !text.is_empty() => text,
        _ => "-",
    };
    let mut line = format!(
        "{}\t{}\t{}\t{}\t{}\t{}",
        field("id"),
        field("status"),
        or_dash("claimed_by"),
        or_dash("due"),
        or_dash("priority"),
        field("title")
    );
    if value.get("claim_recoverable").and_then(Json::as_bool) == Some(true) {
        line.push_str("\t(stale claim: takeover available)");
    }
    line
}

/// The 14-line meta block, in the pinned order.
pub fn meta_lines(meta: &Meta) -> Vec<String> {
    field_lines(&detail_fields(meta))
}

fn field_lines(fields: &serde_json::Map<String, Json>) -> Vec<String> {
    fields
        .iter()
        .map(|(key, value)| {
            let shown = match value {
                Json::String(s) => s.clone(),
                Json::Null => String::new(),
                Json::Array(values)
                    if matches!(key.as_str(), "tags" | "blocks" | "blocked_by" | "related") =>
                {
                    values
                        .iter()
                        .filter_map(Json::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                }
                other => other.to_string(),
            };
            format!("{key}: {shown}")
        })
        .collect()
}

pub(super) fn detail_block(value: &Json) -> String {
    let mut lines = value
        .get("fields")
        .and_then(Json::as_object)
        .map(field_lines)
        .unwrap_or_default();
    lines.push(format!("ready: {}", value["ready"]));
    lines.join("\n")
}

// Preserve the original YAML scalar interpretation for historical task files.
fn detail_fields(meta: &Meta) -> serde_json::Map<String, Json> {
    let text = |key: &str| -> String {
        meta.get(key)
            .and_then(|v| match v {
                crate::fm::Value::Str(s) => Some(s.clone()),
                crate::fm::Value::Ts(ts) => Some(ts_wire(&ts.value, true)),
                _ => None,
            })
            .unwrap_or_default()
    };
    let mut fields = serde_json::Map::new();
    for key in [
        "id",
        "type",
        "title",
        "status",
        "priority",
        "owner",
        "claimed_by",
        "project",
        "tags",
        "blocks",
        "blocked_by",
        "created",
        "updated",
        "related",
    ] {
        let value = match key {
            "tags" | "blocks" | "blocked_by" | "related" => {
                Json::from(crate::model::common::meta_strings(meta, key))
            }
            _ => Json::String(text(key)),
        };
        fields.insert(key.to_owned(), value);
    }
    // task-model-v2 lines appear only when the key is present, so a v1 task prints the same
    // fourteen lines it always did.
    for key in crate::model::task::TASK_FIELDS
        .fields()
        .iter()
        .skip(crate::model::task::TASK_V1_FIELD_COUNT)
    {
        if let Some(value) = meta.get(*key) {
            fields.insert((*key).to_owned(), crate::render::field_to_json(key, value));
        }
    }
    fields
}

// ---------------------------------------------------------------------------------------
// shared bits
// ---------------------------------------------------------------------------------------

/// The class-M report: `{verb} {id}` / `{"id","status",<extra>,"updated"}` / the bare id.
fn report(ctx: &Ctx, task: &Task, verb: &str, extra: &[(&str, Json)]) {
    let mut fields: Vec<(&str, Json)> = vec![("status", Json::String(task.status.clone()))];
    fields.extend(extra.iter().cloned());
    let updated = task.updated.unwrap_or_else(crate::timefmt::now_utc);
    out::mutation(ctx, &task.id, verb, &fields, updated);
}

/// Said beside a claim the hub has not confirmed.
pub(super) const TENTATIVE_NOTICE: &str =
    "claim is tentative: the hub did not answer; the next sync settles it";

/// Who is acting: the global `--owner`, else `[core].agent`.
pub fn identity(ctx: &Ctx) -> Result<String> {
    ctx.actor()
        .filter(|a| !a.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            ShardsError::Validation(
                "no agent identity: set [core].agent or pass --owner".to_string(),
            )
        })
}

/// A JSON array of strings.
pub fn strings(items: &[String]) -> Json {
    Json::Array(items.iter().map(|s| Json::String(s.clone())).collect())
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
    use crate::fm::parse_meta;

    #[test]
    fn the_meta_block_is_the_pinned_fourteen_lines() {
        let meta = parse_meta(
            "id: t-1\ntype: task\ntitle: T\ntags:\n  - a\n  - b\nowner: alice\n\
             created: 2026-01-01T00:00:00Z\nupdated: 2026-01-02T00:00:00Z\nrelated: []\n\
             status: claimed\npriority: high\nclaimed_by: bob\nproject: n-P\n\
             blocks:\n  - t-2\nblocked_by: []\n",
        )
        .unwrap();
        let lines = meta_lines(&meta);
        assert_eq!(lines.len(), 14);
        assert_eq!(
            lines,
            [
                "id: t-1",
                "type: task",
                "title: T",
                "status: claimed",
                "priority: high",
                "owner: alice",
                "claimed_by: bob",
                "project: n-P",
                "tags: a, b",
                "blocks: t-2",
                "blocked_by: ",
                "created: 2026-01-01T00:00:00Z",
                "updated: 2026-01-02T00:00:00Z",
                "related: ",
            ]
        );
    }

    #[test]
    fn a_null_optional_renders_as_an_empty_value() {
        let meta = parse_meta(
            "id: t-1\ntype: task\ntitle: T\nstatus: open\npriority: null\n\
             claimed_by: null\nproject: null\n",
        )
        .unwrap();
        let lines = meta_lines(&meta);
        assert_eq!(lines[4], "priority: ");
        assert_eq!(lines[6], "claimed_by: ");
        assert_eq!(lines[7], "project: ");
    }

    #[test]
    fn the_row_is_tab_separated_with_a_dash_for_every_absent_value() {
        let held = serde_json::json!({
            "id": "t-held", "status": "claimed", "claimed_by": "agent-a",
            "due": "2026-03-04", "priority": "high", "title": "Held Task"
        });
        assert_eq!(
            row(&held).split('\t').collect::<Vec<_>>(),
            [
                "t-held",
                "claimed",
                "agent-a",
                "2026-03-04",
                "high",
                "Held Task"
            ]
        );
        let open = serde_json::json!({
            "id": "t-open", "status": "open", "claimed_by": Json::Null,
            "due": Json::Null, "priority": Json::Null, "title": "Open Task"
        });
        assert_eq!(
            row(&open).split('\t').collect::<Vec<_>>(),
            ["t-open", "open", "-", "-", "-", "Open Task"]
        );
    }

    #[test]
    fn the_sort_keys_are_the_six_tasks_document() {
        let err = SortKey::parse("bogus", &TASK_SORT_KEYS).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid sort field: 'bogus' (use updated, created, title, priority, due, order)"
        );
    }

    #[test]
    fn strings_renders_a_json_array() {
        assert_eq!(
            strings(&["a".to_string(), "b".to_string()]),
            serde_json::json!(["a", "b"])
        );
        assert_eq!(strings(&[]), serde_json::json!([]));
    }
}
