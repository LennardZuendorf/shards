//! `shards sync`: link to a hub, run one pass, and look after kept versions and tokens.

use std::path::PathBuf;

use serde_json::{json, Value as Json};

use crate::cli::admin::write_config_setting;
use crate::cli::{out, Keep, OutFlags, SyncArgs, SyncSub, SyncTokenSub};
use crate::config::{self, Config};
use crate::ctx::Ctx;
use crate::domain::select::parse_csv;
use crate::error::{Result, ShardsError};
use crate::sync::client::KIND_REFUSED;
use crate::sync::link;
use crate::sync::pass::{self, Options, Report};
use crate::sync::state;

/// Where the admin secret is looked for before stdin.
pub const ADMIN_SECRET_ENV: &str = "SHARDS_HUB_ADMIN_SECRET";

/// The environment, else stdin or a hidden prompt. Only the invoking client calls this.
pub(super) fn read_admin_secret() -> Result<String> {
    if let Some(secret) = std::env::var(ADMIN_SECRET_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return Ok(secret);
    }
    super::todoist::read_secret_input("sync", "sync", "hub admin secret", "admin secret")
}

/// The field the client fills, on the commands that need it.
pub(super) fn admin_secret(sub: &mut SyncSub) -> Option<&mut Option<String>> {
    match sub {
        SyncSub::Setup { admin_secret, .. }
        | SyncSub::Token {
            sub:
                SyncTokenSub::Create { admin_secret, .. }
                | SyncTokenSub::List { admin_secret, .. }
                | SyncTokenSub::Revoke { admin_secret, .. },
        } => Some(admin_secret),
        _ => None,
    }
}

fn given_or_read(secret: Option<String>) -> Result<String> {
    secret.map_or_else(read_admin_secret, Ok)
}

fn load(ctx: &mut Ctx, flags: &OutFlags) -> Result<(PathBuf, Config)> {
    ctx.coalesce(flags.json, flags.quiet, None);
    let path = config::resolve_config_path(ctx.g.config.as_deref());
    Ok((path, ctx.cfg()?.clone()))
}

fn emit(ctx: &Ctx, value: &Json, lines: &[String]) {
    if ctx.g.json {
        out::line(&out::json_line(value));
    } else {
        lines.iter().for_each(|line| out::line(line));
    }
}

fn to_json<T: serde::Serialize>(value: &T) -> Result<Json> {
    serde_json::to_value(value)
        .map_err(|e| ShardsError::validation(format!("sync: cannot encode the result: {e}")))
}

fn report_lines(report: &Report) -> Vec<String> {
    let mut lines = vec![format!(
        "sync: sent={} written={} removed={} merged={} conflicts={} unsynced={}",
        report.sent,
        report.written,
        report.removed,
        report.merged,
        report.conflicts,
        report.unsynced
    )];
    for claim in &report.lost_claims {
        lines.push(format!(
            "claim lost: {} is held by {}",
            claim.id, claim.holder
        ));
    }
    for renamed in &report.renamed {
        lines.push(format!("renamed: {} is now {}", renamed.from, renamed.to));
    }
    for skip in &report.skipped {
        lines.push(format!("skipped: {}: {}", skip.what, skip.reason));
    }
    for skip in &report.refused {
        lines.push(format!("refused: {}: {}", skip.what, skip.reason));
    }
    if !report.held_deletes.is_empty() {
        lines.push(format!(
            "held {} deletes: {} (send them with `shards sync --once --allow-deletes`)",
            report.held_deletes.len(),
            report.held_deletes.join(", ")
        ));
    }
    lines
}

fn emit_report(ctx: &Ctx, report: &Report) -> Result<()> {
    emit(ctx, &to_json(report)?, &report_lines(report));
    Ok(())
}

/// Returns the exit status: a pass the hub partly refused has not synced everything, so it is not
/// 0. The report still prints.
pub fn run(ctx: &mut Ctx, args: SyncArgs) -> Result<i32> {
    if let Some(sub) = args.sub {
        return subcommand(ctx, sub);
    }
    let (_, cfg) = load(ctx, &args.out)?;
    let options = Options {
        allow_deletes: args.allow_deletes,
    };
    let report = pass::run(&cfg, &link::client(&cfg)?, options)?;
    emit_report(ctx, &report)?;
    if report.refused.is_empty() {
        return Ok(0);
    }
    let named: Vec<String> = report
        .refused
        .iter()
        .take(5)
        .map(|skip| format!("{}: {}", skip.what, skip.reason))
        .collect();
    let error = ShardsError::kinded(
        KIND_REFUSED,
        format!(
            "sync: the hub did not store {} changes, which stay here and are tried again ({})",
            report.refused.len(),
            named.join("; ")
        ),
    );
    out::err_line(&error.to_string());
    Ok(error.code())
}

fn subcommand(ctx: &mut Ctx, sub: SyncSub) -> Result<i32> {
    let done: Result<()> = match sub {
        SyncSub::Setup {
            hub,
            device,
            memories,
            forwarding,
            admin_secret,
            out: flags,
        } => {
            let (path, mut cfg) = load(ctx, &flags)?;
            cfg.sync.memories |= memories;
            cfg.sync.forwarding |= forwarding;
            let secret = given_or_read(admin_secret)?;
            let device = device.unwrap_or_else(|| link::default_device(&cfg));
            let done = link::setup(&cfg, &path, &hub, &secret, &device)?;
            let mut lines = vec![format!("linked to {} as {}", done.hub, done.device)];
            if done.todoist {
                lines.push("the hub now syncs with Todoist; this laptop no longer does".into());
                if !done.todoist_repeats {
                    lines.push(
                        "it has no timer, because background sync is off here: set `background = \
                         true` and an `interval_secs` under [todoist], then run setup again"
                            .into(),
                    );
                }
            }
            lines.extend(report_lines(&done.pass));
            emit(ctx, &to_json(&done)?, &lines);
            Ok(())
        }
        SyncSub::Status { out: flags } => status(ctx, &flags),
        SyncSub::Conflicts { out: flags } => {
            let (_, cfg) = load(ctx, &flags)?;
            let kept = link::conflicts(&cfg)?;
            let lines: Vec<String> = kept
                .iter()
                .map(|k| format!("{}  {} \"{}\"", k.name, k.id, k.title))
                .collect();
            emit(ctx, &json!({ "conflicts": to_json(&kept)? }), &lines);
            Ok(())
        }
        SyncSub::Resolve {
            name,
            keep,
            out: flags,
        } => {
            let (_, cfg) = load(ctx, &flags)?;
            let written = link::resolve(&cfg, &name, keep == Keep::Other)?;
            let line = match &written {
                Some(id) => format!("{id} now holds the kept version"),
                None => "kept version dropped".to_string(),
            };
            emit(ctx, &json!({ "name": name, "written": written }), &[line]);
            Ok(())
        }
        SyncSub::Restore { id, out: flags } => {
            let (_, cfg) = load(ctx, &flags)?;
            let report = link::restore(&cfg, &id)?;
            emit_report(ctx, &report)
        }
        SyncSub::Unlink { force, out: flags } => {
            let (path, cfg) = load(ctx, &flags)?;
            let done = link::unlink(&cfg, &path, force)?;
            let mut lines = report_lines(&done.pass);
            lines.push("unlinked: this vault no longer syncs with a hub".to_string());
            lines.extend(done.notice.clone());
            emit(ctx, &to_json(&done)?, &lines);
            Ok(())
        }
        SyncSub::Token { sub } => return token(ctx, sub),
    };
    done.map(|()| 0)
}

fn status(ctx: &mut Ctx, flags: &OutFlags) -> Result<()> {
    let (_, cfg) = load(ctx, flags)?;
    let mut status = state::status(cfg.vault());
    let linked = cfg.sync.hub.is_some();
    if linked {
        status.unsynced = pass::unsynced(&cfg)?;
    }
    let mut value = to_json(&status)?;
    if let Some(map) = value.as_object_mut() {
        map.insert("linked".into(), json!(linked));
        map.insert("hub".into(), json!(cfg.sync.hub));
        map.insert("device".into(), json!(cfg.sync.device));
    }
    let mut lines = vec![match &cfg.sync.hub {
        Some(hub) => format!("sync: linked to {hub}"),
        None => "sync: not linked".to_string(),
    }];
    if linked {
        lines.push(format!("unsynced: {}", status.unsynced));
    }
    if let Some(at) = &status.last_success {
        lines.push(format!("last success: {at}"));
    }
    if let Some(error) = &status.last_error {
        lines.push(format!("last error: {error}"));
    }
    for claim in &status.lost_claims {
        lines.push(format!(
            "claim lost: {} is held by {} ({})",
            claim.id, claim.holder, claim.at
        ));
    }
    for skip in &status.skipped {
        lines.push(format!("skipped: {}: {}", skip.what, skip.reason));
    }
    for skip in &status.refused {
        lines.push(format!("refused: {}: {}", skip.what, skip.reason));
    }
    if !status.held_deletes.is_empty() {
        lines.push(format!("held deletes: {}", status.held_deletes.join(", ")));
    }
    emit(ctx, &value, &lines);
    Ok(())
}

fn token(ctx: &mut Ctx, sub: SyncTokenSub) -> Result<i32> {
    match sub {
        SyncTokenSub::Create {
            agent,
            spaces,
            profile,
            allow,
            read_only,
            days,
            admin_secret,
            out: flags,
        } => {
            let (path, cfg) = load(ctx, &flags)?;
            let admin = link::admin_client(&cfg, &given_or_read(admin_secret)?)?;
            let mut request = json!({ "agent": agent });
            if let Some(map) = request.as_object_mut() {
                if let Some(spaces) = spaces {
                    map.insert("spaces".into(), json!(parse_csv(&spaces)));
                }
                if let Some(profile) = profile {
                    map.insert("profile".into(), json!(profile));
                }
                if let Some(allow) = allow {
                    map.insert("allow".into(), json!(parse_csv(&allow)));
                }
                if read_only {
                    map.insert("access".into(), json!("read"));
                }
                if let Some(days) = days {
                    map.insert("days".into(), json!(days));
                }
            }
            let reply = admin.create_token(&request)?;
            let token = reply
                .get("token")
                .and_then(Json::as_str)
                .ok_or_else(|| ShardsError::validation("sync: the hub sent no token"))?;
            // The hub shows a token once: it is printed even when the roster cannot be written.
            let roster = allow_agent(&cfg, &path, &agent);
            let (added, rebind) = *roster.as_ref().unwrap_or(&(false, false));
            let hub = cfg.sync.hub.as_deref().unwrap_or_default();
            let mcp = json!({ "mcpServers": { "shards": {
                "type": "http",
                "url": format!("{hub}/mcp"),
                "headers": { "Authorization": "Bearer ${SHARDS_TOKEN}" },
            } } });
            let snippet = serde_json::to_string_pretty(&mcp).unwrap_or_default();
            let mut lines = vec![
                format!("token for {agent} (shown once): {token}"),
                "Add this to the repository's .mcp.json and give the session SHARDS_TOKEN. \
                 Never commit the token."
                    .to_string(),
                snippet,
            ];
            if added {
                lines.push(format!("added {agent} to [tasks].collections"));
            }
            if rebind {
                lines.push("restart the daemon to apply it: `shards daemon stop`".to_string());
            }
            let value = json!({
                "id": reply.get("id"),
                "agent": agent,
                "token": token,
                "mcp_json": mcp,
                "added_to_collections": added,
                "rebind_required": rebind,
            });
            emit(ctx, &value, &lines);
            let Err(error) = roster else {
                return Ok(0);
            };
            let error = error.partial(format!(
                "the token was created and is printed above, but {agent} is not in \
                 [tasks].collections, so its claims are refused; add it to that list in {}",
                path.display()
            ));
            // Returned as a status, not an error: a forwarded command that fails drops what it
            // printed, and the token with it.
            out::render_error(ctx, &error);
            Ok(error.code())
        }
        SyncTokenSub::List {
            admin_secret,
            out: flags,
        } => {
            let (_, cfg) = load(ctx, &flags)?;
            let admin = link::admin_client(&cfg, &given_or_read(admin_secret)?)?;
            let tokens = admin.list_tokens()?;
            let lines: Vec<String> = tokens.iter().map(token_line).collect();
            emit(ctx, &json!({ "tokens": tokens }), &lines);
            Ok(0)
        }
        SyncTokenSub::Revoke {
            id,
            admin_secret,
            out: flags,
        } => {
            let (_, cfg) = load(ctx, &flags)?;
            let admin = link::admin_client(&cfg, &given_or_read(admin_secret)?)?;
            admin.revoke_token(&id)?;
            emit(ctx, &json!({ "revoked": id }), &[format!("revoked {id}")]);
            Ok(0)
        }
    }
}

/// A roster limits who may own and claim here, so a new agent joins it or its synced claims
/// would be refused. An empty roster already allows everyone. Returns `(added, rebind)`.
fn allow_agent(cfg: &Config, path: &std::path::Path, agent: &str) -> Result<(bool, bool)> {
    let mut roster = cfg.tasks.collections.clone();
    if roster.is_empty() || roster.iter().any(|a| a == agent) {
        return Ok((false, false));
    }
    roster.push(agent.to_string());
    let value = json!(roster).to_string();
    let (_, rebind) =
        write_config_setting(path, "tasks.collections", &value, None, Some(cfg.vault()))?;
    Ok((true, rebind))
}

/// One token row: whatever of id, name, scopes and state the hub sent.
fn token_line(row: &Json) -> String {
    let text = |key: &str| row.get(key).and_then(Json::as_str).unwrap_or_default();
    let name = match text("agent") {
        "" => text("device"),
        agent => agent,
    };
    let scopes = row.get("scopes").map(Json::to_string).unwrap_or_default();
    let revoked = if row.get("revoked").is_some_and(|v| !v.is_null()) {
        "  revoked"
    } else {
        ""
    };
    format!("{}  {name}  {scopes}{revoked}", text("id"))
}
