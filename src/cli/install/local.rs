//! `shards install --local`: the marked instruction block in `AGENTS.md`, and the marked
//! import in `CLAUDE.md`. Text outside the markers is never changed.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::cli::out;
use crate::ctx::Ctx;
use crate::error::{Result, ShardsError};

const BLOCK: &str = include_str!("../install_block.md");
const START: &str = "<!-- shards:instructions:start -->";
const END: &str = "<!-- shards:instructions:end -->";
const BOM: char = '\u{feff}';

/// What one file needs.
struct Plan {
    name: &'static str,
    /// The real file, behind any link.
    path: PathBuf,
    action: &'static str,
    /// The new content of a created or updated file.
    content: String,
    note: Option<&'static str>,
}

impl Plan {
    fn skipped(name: &'static str, path: PathBuf, note: &'static str) -> Plan {
        Plan {
            name,
            path,
            action: "skipped",
            content: String::new(),
            note: Some(note),
        }
    }
}

pub(super) fn run(ctx: &Ctx, dir: &Path, dry_run: bool, undo: bool) -> Result<i32> {
    if !dir.is_dir() {
        return Err(ShardsError::validation(format!(
            "not a directory: {}",
            dir.display()
        )));
    }
    // Both files are planned before either is written, so a refusal writes nothing.
    let agents = plan_agents(dir, undo)?;
    let claude = plan_claude(dir, &agents.path, undo)?;
    let plans = [agents, claude];
    if !dry_run {
        for plan in &plans {
            match plan.action {
                "created" | "updated" => {
                    crate::storage::atomic_write(&plan.path, &plan.content)?;
                }
                "deleted" => std::fs::remove_file(&plan.path)?,
                _ => {}
            }
        }
    }
    emit(ctx, dir, &plans, dry_run, undo);
    Ok(0)
}

fn refuse(name: &str, why: &str) -> ShardsError {
    ShardsError::validation(format!(
        "{name}: {why}; fix it by hand. Nothing was written"
    ))
}

fn read(name: &str, path: &Path) -> Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| refuse(name, "not UTF-8")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn plan_agents(dir: &Path, undo: bool) -> Result<Plan> {
    let name = "AGENTS.md";
    let mut path = dir.join(name);
    let linked = path.is_symlink();
    if linked {
        path = std::fs::canonicalize(&path).map_err(|_| refuse(name, "a broken link"))?;
    }
    let current = read(name, &path)?;
    plan(name, path, current.as_deref(), BLOCK, undo, linked)
}

fn plan_claude(dir: &Path, agents: &Path, undo: bool) -> Result<Plan> {
    let name = "CLAUDE.md";
    let path = dir.join(name);
    if let Ok(target) = std::fs::read_link(&path) {
        let reaches = target == Path::new("AGENTS.md")
            || target == Path::new("./AGENTS.md")
            || same_file(&path, agents);
        let note = if reaches {
            "a link to AGENTS.md"
        } else {
            "a link to another file: add the line `@AGENTS.md` to it, or Claude Code will not \
             see the block"
        };
        return Ok(Plan::skipped(name, path, note));
    }
    if same_file(&path, agents) {
        return Ok(Plan::skipped(name, path, "the same file as AGENTS.md"));
    }
    let current = read(name, &path)?;
    if !undo {
        if let Some(text) = current.as_deref() {
            let body = text.strip_prefix(BOM).unwrap_or(text);
            let span = region(body).map_err(|why| refuse(name, why))?;
            let (a, b) = span.unwrap_or((body.len(), body.len()));
            let imports = prose(body).0.iter().any(|(at, line)| {
                (*at < a || *at >= b) && matches!(line.trim(), "@AGENTS.md" | "@./AGENTS.md")
            });
            if imports {
                return Ok(Plan::skipped(name, path, "already imports AGENTS.md"));
            }
        }
    }
    let import = format!("{START}\n@AGENTS.md\n{END}\n");
    plan(name, path, current.as_deref(), &import, undo, false)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// The lines that are not inside a ``` or ~~~ fence, with their byte offsets, and whether a
/// fence is still open at the end.
fn prose(body: &str) -> (Vec<(usize, &str)>, bool) {
    let mut lines = Vec::new();
    let mut open: Option<(char, usize)> = None;
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        let at = offset;
        offset += line.len();
        let text = line.trim_start_matches(' ');
        let indented = line.len() - text.len() > 3;
        let fence = text
            .chars()
            .next()
            .filter(|c| !indented && matches!(c, '`' | '~'))
            .map(|c| (c, text.chars().take_while(|x| *x == c).count()))
            .filter(|(_, run)| *run >= 3);
        match (open, fence) {
            (None, Some((c, run))) => {
                // A backtick after a backtick fence makes it inline code.
                if c == '`' && text.chars().skip(run).any(|x| x == '`') {
                    lines.push((at, line));
                } else {
                    open = Some((c, run));
                }
            }
            (None, None) => lines.push((at, line)),
            (Some((c, run)), Some((d, closing)))
                if c == d
                    && closing >= run
                    && text.chars().skip(closing).all(char::is_whitespace) =>
            {
                open = None;
            }
            (Some(_), _) => {}
        }
    }
    (lines, open.is_some())
}

/// The byte range of the marked region, both marker lines and their line breaks included.
fn region(body: &str) -> std::result::Result<Option<(usize, usize)>, &'static str> {
    let (mut starts, mut ends) = (Vec::new(), Vec::new());
    for (at, line) in prose(body).0 {
        match line.trim_end_matches(['\n', '\r']) {
            START => starts.push(at),
            END => ends.push((at, at + line.len())),
            _ => {}
        }
    }
    match (starts.as_slice(), ends.as_slice()) {
        ([], []) => Ok(None),
        ([a], [(at, b)]) if a < at => Ok(Some((*a, *b))),
        ([_], [_]) => Err("the end marker comes before the start marker"),
        ([], _) | (_, []) => Err("it has only one of the two markers"),
        _ => Err("it has more than one marker pair"),
    }
}

fn plan(
    name: &'static str,
    path: PathBuf,
    current: Option<&str>,
    block: &str,
    undo: bool,
    linked: bool,
) -> Result<Plan> {
    let text = current.unwrap_or_default();
    let body = text.strip_prefix(BOM).unwrap_or(text);
    let bom = if body.len() < text.len() {
        "\u{feff}"
    } else {
        ""
    };
    let span = region(body).map_err(|why| refuse(name, why))?;
    let eol = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let block = block.replace('\n', eol);
    let head = |a: usize| body.get(..a).unwrap_or_default();
    let tail = |b: usize| body.get(b..).unwrap_or_default();

    // An open fence would swallow an appended block, and may be hiding one from undo.
    if span.is_none() && prose(body).1 && (!undo || body.lines().any(|line| line == START)) {
        return Err(refuse(name, "it has an unclosed code fence"));
    }
    // A file without a final newline gets a block without one, so undo can tell.
    let open_block = || block.strip_suffix(eol).unwrap_or(&block);
    let blank = format!("{eol}{eol}");
    let next = match (undo, span) {
        (false, Some((a, b))) => {
            let closed = body.get(a..b).is_some_and(|old| old.ends_with('\n'));
            let block = if closed { block.as_str() } else { open_block() };
            format!("{}{block}{}", head(a), tail(b))
        }
        (false, None) if body.is_empty() => block.clone(),
        // Always one blank line of our own, so undo can take exactly it back.
        (false, None) if body.ends_with(eol) => format!("{body}{eol}{block}"),
        (false, None) => format!("{body}{blank}{}", open_block()),
        (true, None) => body.to_string(),
        (true, Some((a, b))) => {
            let mut before = head(a).to_string();
            if tail(b).is_empty() && before.ends_with(&blank) {
                let closed = body.ends_with('\n');
                let ours = if closed { eol.len() } else { blank.len() };
                before.truncate(before.len().saturating_sub(ours));
            }
            before + tail(b)
        }
    };

    let action = if next == body {
        "unchanged"
    } else if current.is_none() {
        "created"
    } else if undo && next.is_empty() && !linked {
        "deleted"
    } else {
        "updated"
    };
    Ok(Plan {
        name,
        path,
        action,
        content: format!("{bom}{next}"),
        note: None,
    })
}

fn emit(ctx: &Ctx, dir: &Path, plans: &[Plan], dry_run: bool, undo: bool) {
    if ctx.g.quiet && !ctx.g.json {
        return;
    }
    let mut lines = Vec::new();
    for plan in plans {
        let mut line = match (dry_run, plan.action) {
            (true, "created") => format!("{}: would create", plan.name),
            (true, "updated") => format!("{}: would update", plan.name),
            (true, "deleted") => format!("{}: would delete", plan.name),
            (_, action) => format!("{}: {action}", plan.name),
        };
        if let Some(note) = plan.note {
            line.push_str(&format!(" ({note})"));
        }
        lines.push(line);
        if dry_run && matches!(plan.action, "created" | "updated") {
            lines.extend(plan.content.lines().map(|l| format!("  | {l}")));
        }
    }
    let value = json!({
        "dry_run": dry_run,
        "undo": undo,
        "dir": dir.display().to_string(),
        "files": plans
            .iter()
            .map(|p| json!({"file": p.name, "action": p.action, "note": p.note}))
            .collect::<Vec<_>>(),
    });
    out::object(ctx, &value, |_| lines.join("\n"));
}
