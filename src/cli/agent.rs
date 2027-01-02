//! `shards agent …`.

use serde_json::{json, Value as Json};

use crate::cli::{out, AgentSub};
use crate::ctx::Ctx;
use crate::domain::tasks::Availability;
use crate::domain::{agents, tasks, Filter};
use crate::error::Result;
use crate::model::task::Task;

/// Open and claimed tasks, grouped by the caller.
fn unfinished(ctx: &mut Ctx) -> Result<Vec<Task>> {
    let cfg = ctx.cfg()?;
    if !cfg.spaces.enabled(crate::spaces::Space::Tasks) {
        return Ok(Vec::new());
    }
    Ok(tasks::list(cfg, &Filter::unbounded(), Availability::Any)?
        .into_iter()
        .map(|v| v.item)
        .filter(|t| matches!(t.status.as_str(), "open" | "claimed"))
        .collect())
}

/// Run one `agent` subcommand.
pub fn run(ctx: &mut Ctx, sub: AgentSub) -> Result<()> {
    match sub {
        AgentSub::List { out: flags } => {
            ctx.coalesce(flags.json, flags.quiet, None);
            let names = agents::list(ctx.cfg()?)?;
            let open = unfinished(ctx)?;
            let cfg = ctx.cfg()?;
            let rows: Vec<Json> = names
                .iter()
                .filter_map(|name| {
                    let folder = agents::folder(cfg, name)?;
                    Some(json!({
                        "name": name,
                        "path": folder.display().to_string(),
                        "routines": agents::routines(&folder).len(),
                        "open_tasks": open
                            .iter()
                            .filter(|t| t.owner.as_deref() == Some(name))
                            .count(),
                    }))
                })
                .collect();
            if ctx.g.json {
                out::line(&Json::Array(rows).to_string());
                return Ok(());
            }
            for row in rows {
                let name = row["name"].as_str().unwrap_or_default();
                if ctx.g.quiet {
                    out::line(name);
                } else {
                    out::line(&format!(
                        "{name}\t{} tasks\t{} routines",
                        row["open_tasks"], row["routines"]
                    ));
                }
            }
            Ok(())
        }
        AgentSub::Show { name, out: flags } => {
            ctx.coalesce(flags.json, flags.quiet, None);
            let folder = agents::require(ctx.cfg()?, &name)?;
            let open: Vec<Task> = unfinished(ctx)?
                .into_iter()
                .filter(|t| t.owner.as_deref() == Some(&name))
                .collect();
            let files = agents::entries(&folder);
            let routines = agents::routines(&folder);
            if ctx.g.json {
                let tasks: Vec<Json> = open
                    .iter()
                    .map(|t| json!({ "id": t.id, "title": t.title, "status": t.status }))
                    .collect();
                out::line(
                    &json!({
                        "name": name,
                        "path": folder.display().to_string(),
                        "files": files,
                        "skills": agents::skills(&folder),
                        "routines": routines,
                        "tasks": tasks,
                    })
                    .to_string(),
                );
                return Ok(());
            }
            if ctx.g.quiet {
                out::line(&folder.display().to_string());
                return Ok(());
            }
            out::line(&folder.display().to_string());
            out::line(&format!("files: {}", files.join(" ")));
            for skill in agents::skills(&folder) {
                out::line(&format!("skill: {skill}"));
            }
            for routine in routines {
                out::line(&format!(
                    "routine: {}\t{}",
                    routine.name,
                    routine.schedule.as_deref().unwrap_or("-")
                ));
            }
            for task in open {
                out::line(&format!(
                    "task: {}\t{}\t{}",
                    task.id, task.status, task.title
                ));
            }
            Ok(())
        }
        AgentSub::New { name, out: flags } => {
            ctx.coalesce(flags.json, flags.quiet, None);
            let (folder, created) = agents::scaffold(ctx.cfg()?, &name)?;
            let path = folder.display().to_string();
            if ctx.g.json {
                out::line(&json!({ "name": name, "path": path, "created": created }).to_string());
            } else if ctx.g.quiet {
                out::line(&name);
            } else if created.is_empty() {
                out::line(&format!("agent {name} is complete: {path}"));
            } else {
                out::line(&format!("created {path}: {}", created.join(" ")));
            }
            Ok(())
        }
    }
}
