//! `shards todoist pull | projects | sync`.

use crate::cli::out;
use crate::cli::TodoistSub;
use std::path::PathBuf;

use crate::config::{self, Config};
use crate::ctx::Ctx;
use crate::error::Result;
use crate::todoist::{self, planned_verb, Action, Report};

/// `shards todoist …`.
pub fn run(ctx: &mut Ctx, sub: TodoistSub) -> Result<()> {
    match sub {
        TodoistSub::Pull {
            dry_run,
            out: flags,
        } => pull(ctx, dry_run, flags),
        TodoistSub::Projects { out: flags } => projects(ctx, flags),
        TodoistSub::Sync {
            dry_run,
            out: flags,
        } => sync(ctx, dry_run, flags),
    }
}

/// Apply the output flags, then locate the config file and load the config.
fn setup(ctx: &mut Ctx, flags: &crate::cli::OutFlags) -> Result<(PathBuf, Config)> {
    ctx.coalesce(flags.json, flags.quiet, None);
    let config_path = config::resolve_config_path(ctx.g.config.as_deref());
    Ok((config_path, ctx.cfg()?.clone()))
}

fn projects(ctx: &mut Ctx, flags: crate::cli::OutFlags) -> Result<()> {
    let (config_path, cfg) = setup(ctx, &flags)?;
    let rows = todoist::projects(&cfg, &config_path)?;
    if ctx.g.json {
        let projects: Vec<_> = rows
            .iter()
            .map(|row| {
                serde_json::json!({
                    "id": row.id,
                    "name": row.name,
                    "pushed": row.pushed,
                    "parent_id": row.parent_id,
                })
            })
            .collect();
        out::line(&out::json_line(
            &serde_json::json!({ "projects": projects }),
        ));
        return Ok(());
    }
    for row in &rows {
        out::line(&format!(
            "{} pushed={} (id {})",
            row.name, row.pushed, row.id
        ));
    }
    Ok(())
}

fn pull(ctx: &mut Ctx, dry_run: bool, flags: crate::cli::OutFlags) -> Result<()> {
    let (config_path, cfg) = setup(ctx, &flags)?;
    let report = todoist::pull(&cfg, &config_path, dry_run)?;
    if ctx.g.json {
        out::line(&out::json_line(&report.to_json()));
        return Ok(());
    }
    render(&report, ctx.g.quiet, "");
    Ok(())
}

fn sync(ctx: &mut Ctx, dry_run: bool, flags: crate::cli::OutFlags) -> Result<()> {
    let (config_path, cfg) = setup(ctx, &flags)?;
    let report = todoist::sync(&cfg, &config_path, dry_run)?;
    if ctx.g.json {
        out::line(&out::json_line(&report.to_json()));
        return Ok(());
    }
    let tail = format!(
        " pushed={} conflicts={} failed={}",
        report.pushed,
        report.conflicts,
        report.failed.len()
    );
    render(&report.pulled, ctx.g.quiet, &tail);
    for note in &report.notes {
        out::line(&format!("note: {note}"));
    }
    for removal in &report.removed {
        let place = removal
            .path
            .as_deref()
            .map(|path| format!(" -> {path}"))
            .unwrap_or_default();
        out::line(&format!(
            "removed todoist {}: {}{place}",
            removal.todoist_id, removal.action
        ));
    }
    for path in &report.unreadable {
        out::line(&format!("unreadable task file: {path}"));
    }
    for (id, reason) in &report.failed {
        out::line(&format!("failed todoist {id}: {reason}"));
    }
    Ok(())
}

/// `tail` carries the extra `key=value` pairs a sync appends to the one summary line.
fn render(report: &Report, quiet: bool, tail: &str) {
    if report.dry_run {
        out::line("todoist: dry run — nothing was written");
    }
    out::line(&format!(
        "todoist: mirrored {} projects ({} allow-listed for push)",
        report.mirrored_projects.len(),
        report.allow_list.len()
    ));
    if !report.missing_projects.is_empty() {
        out::line(&format!(
            "missing projects: {}",
            report.missing_projects.join(", ")
        ));
    }

    if !quiet {
        for task in &report.tasks {
            if task.action == Action::Unchanged {
                continue;
            }
            let verb = planned_verb(task.action, report.dry_run);
            let who = match &task.vault_id {
                Some(id) => format!("{verb} {id}"),
                None if task.action == Action::Skipped => {
                    format!("{verb} todoist {}", task.todoist_id)
                }
                None => verb.to_string(),
            };
            let label = format!("{who} \"{}\"", task.title);
            match (&task.note, task.action) {
                (Some(note), _) => out::line(&format!("{label}: {note}")),
                (None, Action::Diverged) => {
                    out::line(&format!("{label}: local edits kept, Todoist not applied"))
                }
                _ => out::line(&format!("{label} (todoist {})", task.todoist_id)),
            }
        }
    }

    out::line(&format!(
        "summary: created={} updated={} unchanged={} diverged={} skipped={} changes={} retries={}{tail}",
        report.created(),
        report.updated(),
        report.unchanged(),
        report.diverged(),
        report.skipped(),
        report.changes(),
        report.retries
    ));

    let unsupported: Vec<_> = report
        .tasks
        .iter()
        .filter(|task| !task.unsupported.is_empty())
        .collect();
    if unsupported.is_empty() {
        out::line("field report: none");
    } else {
        out::line("field report:");
        for task in unsupported {
            let who = task
                .vault_id
                .clone()
                .unwrap_or_else(|| format!("todoist {}", task.todoist_id));
            out::line(&format!(
                "  {who} \"{}\": {}",
                task.title,
                task.unsupported.join(", ")
            ));
        }
    }
}
