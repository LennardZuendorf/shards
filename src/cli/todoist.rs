//! `shards todoist pull | projects | sync | token | status`.

use crate::cli::out;
use crate::cli::{TodoistSub, TodoistTokenSub};
use std::path::PathBuf;

use crate::config::{self, Config};
use crate::ctx::Ctx;
use crate::error::{Result, ShardsError};
use crate::todoist::overview;
use crate::todoist::secret::{SecretStore, Source};
use crate::todoist::status::{self, Source as SyncSource, State, Status};
use crate::todoist::{self, planned_verb, Action, Report, SyncOptions, SyncOutcome};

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
        TodoistSub::Token { sub } => token(ctx, sub),
        TodoistSub::Connect { token, out: flags } => connect(ctx, token, flags),
        TodoistSub::Status { out: flags } => sync_status(ctx, flags),
    }
}

/// `shards todoist status`: the shared status file, read-only.
fn sync_status(ctx: &mut Ctx, flags: crate::cli::OutFlags) -> Result<()> {
    let (_, cfg) = setup(ctx, &flags)?;
    let current = status::read(cfg.vault())?;
    if ctx.g.json {
        let value = serde_json::to_value(&current).map_err(|e| {
            ShardsError::Validation(format!("todoist status: cannot encode the status: {e}"))
        })?;
        out::line(&out::json_line(&value));
        return Ok(());
    }
    for line in status_lines(&current) {
        out::line(&line);
    }
    Ok(())
}

/// The text form of a status, one fact per line.
fn status_lines(s: &Status) -> Vec<String> {
    let mut lines = Vec::new();
    let head = match s.state {
        State::Idle if s.last_ok.is_none() => "todoist sync: idle (never synced)".to_string(),
        State::NoToken => "todoist sync: no_token (run `shards todoist token set`)".to_string(),
        other => format!("todoist sync: {}", other.as_str()),
    };
    lines.push(head);
    let mut fact = |label: &str, value: Option<&str>| {
        if let Some(value) = value {
            lines.push(format!("{label}: {value}"));
        }
    };
    fact("last ok", s.last_ok.as_deref());
    fact("last started", s.last_started.as_deref());
    fact("last error", s.last_error.as_deref());
    fact("next due", s.next_due.as_deref());
    fact("source", s.source.map(SyncSource::as_str));
    if s.consecutive_failures > 0 {
        lines.push(format!("failures: {}", s.consecutive_failures));
    }
    if let Some(counts) = &s.last_report {
        lines.push(format!(
            "last report: pulled={} pushed={} conflicts={} failed={}",
            counts.pulled, counts.pushed, counts.conflicts, counts.failed
        ));
    }
    lines
}

/// `shards todoist token set | clear | status`.
fn token(ctx: &mut Ctx, sub: TodoistTokenSub) -> Result<()> {
    match sub {
        TodoistTokenSub::Set {
            value,
            token,
            out: flags,
        } => {
            // Refuse before anything else, and never print what was passed.
            if !value.is_empty() || token.is_some() {
                return Err(ShardsError::Validation(
                    "todoist token set: refusing a token on the command line (it would show in \
                     `ps` and shell history); pipe it on stdin or run it in a terminal for a \
                     hidden prompt"
                        .to_string(),
                ));
            }
            let (store, _) = token_store(ctx, &flags)?;
            let secret = read_token_input("todoist token set")?;
            let source = store.set(&secret)?;
            report_token(ctx, true, source);
            Ok(())
        }
        TodoistTokenSub::Clear { out: flags } => {
            let (store, _) = token_store(ctx, &flags)?;
            store.clear()?;
            if ctx.g.json {
                out::line(&out::json_line(&serde_json::json!({ "cleared": true })));
            } else {
                out::line("todoist token cleared (keychain and secrets file)");
            }
            Ok(())
        }
        TodoistTokenSub::Status { out: flags } => {
            let (store, _) = token_store(ctx, &flags)?;
            let source = store.source();
            report_token(ctx, source != Source::None, source);
            Ok(())
        }
    }
}

/// `shards todoist connect [--token <t>]`: store, configure and run one sync.
fn connect(ctx: &mut Ctx, token_flag: Option<String>, flags: crate::cli::OutFlags) -> Result<()> {
    let (config_path, cfg) = setup(ctx, &flags)?;
    let secret = match token_flag {
        Some(token) => token,
        None => read_token_input("todoist connect")?,
    };
    let outcome = overview::connect(&cfg, &config_path, &secret)?;
    if ctx.g.json {
        out::line(&out::json_line(&outcome.to_json()));
        return Ok(());
    }
    out::line(&format!(
        "todoist: connected (token source: {})",
        outcome.token.source.as_str()
    ));
    let section = &outcome.config;
    let state = if !section.background || section.interval_secs == 0 {
        "off".to_string()
    } else if section.interval_secs % 60 == 0 {
        format!("on, every {} min", section.interval_secs / 60)
    } else {
        format!("on, every {} s", section.interval_secs)
    };
    out::line(&format!("background sync: {state}"));
    if outcome.first_sync.busy {
        out::line("first sync: not run, another sync is in progress; it will sync next time");
    } else if let Some(error) = &outcome.first_sync.error {
        out::line(&format!(
            "first sync failed: {error} (the token and config are kept; the next run retries)"
        ));
    } else if let Some(report) = &outcome.first_sync.report {
        let counts = report.counts();
        out::line(&format!(
            "first sync: pulled={} pushed={} conflicts={} failed={}",
            counts.pulled, counts.pushed, counts.conflicts, counts.failed
        ));
    }
    Ok(())
}

/// The token store for the loaded config (the `[todoist]` section is optional here).
fn token_store(ctx: &mut Ctx, flags: &crate::cli::OutFlags) -> Result<(SecretStore, PathBuf)> {
    let (config_path, cfg) = setup(ctx, flags)?;
    let store = overview::token_store(&cfg, &config_path);
    Ok((store, config_path))
}

/// Print `present` and `source` only, as text or JSON.
fn report_token(ctx: &Ctx, present: bool, source: Source) {
    if ctx.g.json {
        out::line(&out::json_line(
            &serde_json::json!({ "present": present, "source": source.as_str() }),
        ));
    } else if present {
        out::line(&format!(
            "todoist token: present (source: {})",
            source.as_str()
        ));
    } else {
        out::line("todoist token: absent (source: none)");
    }
}

/// The token from stdin when piped, or a no-echo prompt on a terminal. `verb` names the command
/// in every message; the value itself is never echoed.
pub(super) fn read_token_input(verb: &str) -> Result<String> {
    read_secret_input(verb, "todoist token", "Todoist API token", "token")
}

/// [`read_token_input`] for any secret: `label` names it in the prompt, `noun` in errors, and
/// `terminal` starts the errors of the hidden prompt.
pub(super) fn read_secret_input(
    verb: &str,
    terminal: &str,
    label: &str,
    noun: &str,
) -> Result<String> {
    use std::io::{IsTerminal, Read};
    let stdin = std::io::stdin();
    let raw = if stdin.is_terminal() {
        prompt_hidden(&format!("{verb}: {label} (input hidden): "), terminal)?
    } else {
        let mut buf = String::new();
        stdin
            .lock()
            .take(4096)
            .read_to_string(&mut buf)
            .map_err(|_| ShardsError::Validation(format!("{verb}: stdin is not text")))?;
        buf
    };
    let first = raw.lines().next().unwrap_or("").trim().to_string();
    if first.is_empty() {
        return Err(ShardsError::Validation(format!(
            "{verb}: the {noun} is empty (pipe it on stdin)"
        )));
    }
    Ok(first)
}

/// Read one line from the terminal without echoing it.
fn prompt_hidden(prompt: &str, who: &str) -> Result<String> {
    use std::io::Write;
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    crossterm::terminal::enable_raw_mode().map_err(|_| terminal_error(who))?;
    let result = read_hidden_line(who, crossterm::event::read);
    let _ = crossterm::terminal::disable_raw_mode();
    eprintln!();
    result
}

fn terminal_error(who: &str) -> ShardsError {
    ShardsError::Validation(format!("{who}: could not read the terminal"))
}

/// The keys of [`prompt_hidden`], from `next` so that the failures can be tested.
fn read_hidden_line(
    who: &str,
    mut next: impl FnMut() -> std::io::Result<crossterm::event::Event>,
) -> Result<String> {
    use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
    let mut line = String::new();
    loop {
        match next() {
            Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Enter => return Ok(line),
                KeyCode::Backspace => {
                    line.pop();
                }
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Err(ShardsError::Validation(format!("{who}: cancelled")));
                }
                KeyCode::Char(c) => line.push(c),
                _ => {}
            },
            Ok(Event::Paste(text)) => line.push_str(&text),
            Ok(_) => {}
            Err(_) => return Err(terminal_error(who)),
        }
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
    if cfg.sync.hub.is_some() && !dry_run {
        crate::sync::link::client(&cfg)?.run_todoist()?;
        if ctx.g.json {
            out::line(&out::json_line(&serde_json::json!({ "requested": "hub" })));
        } else {
            out::line("todoist: this vault is linked; asked the hub to run a sync now");
        }
        return Ok(());
    }
    let options = SyncOptions::new(SyncSource::Cli, dry_run);
    let report = match todoist::sync(&cfg, &config_path, options)? {
        SyncOutcome::Done(report) => report,
        SyncOutcome::Busy => {
            return Err(ShardsError::Lock(
                "todoist sync: busy, another sync is running; nothing was changed \
                 (see `shards todoist status`)"
                    .to_string(),
            ))
        }
    };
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn the_hidden_prompt_names_the_caller_when_it_fails() {
        for who in ["todoist token", "sync"] {
            let cancel = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
            let error = read_hidden_line(who, || Ok(Event::Key(cancel))).unwrap_err();
            assert_eq!(error.to_string(), format!("{who}: cancelled"));
            let error = read_hidden_line(who, || Err(std::io::Error::other("gone"))).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("{who}: could not read the terminal")
            );
        }
    }
}
