//! `shards dashboard` — the operator's read-only screen.
//!
//! Two halves, one verb.
//!
//! The **snapshot**: one read pass that composes the same domain surfaces the CLI verbs already
//! print — the `status` census, the `task list` slices, the recent-activity lens and the
//! search-health report — into a plain frame model. It adds no second source of truth, holds
//! no lock and writes nothing.
//!
//! The **terminal shell**: a tty guard, an alternate-screen lifecycle whose restoration is a
//! `Drop` guard (so a quit, an error and the panic unwinding through `main`'s catch all give
//! the shell back), and an event loop that re-reads the folder on a tick. This module is the
//! only place `ratatui` and `crossterm` are imported.

use std::collections::HashSet;
use std::io::{self, IsTerminal, Stdout};
use std::time::{Duration, Instant};

use crossterm::cursor;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{Frame, Terminal};
use serde_json::Value as Json;

use crate::cli::mark::{self, Piece};
use crate::cli::style::{Depth, Hue, YOU};
use crate::cli::DashboardArgs;
use crate::config::Config;
use crate::ctx::Ctx;
use crate::domain::activity;
use crate::domain::select::{Filter, SortKey};
use crate::domain::tasks::{self, Availability};
use crate::error::{Result, ShardsError};
use crate::model::task::Task;

/// How the dashboard is run.
#[derive(Clone, Debug)]
pub struct DashOpts {
    /// The tick interval: how long the loop waits before re-reading the folder.
    pub interval: Duration,
}

/// One agent's row in the agents pane: an identity plus the census the status report built.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentRow {
    /// The owner or claimer identity, as the census reports it.
    pub identity: String,
    /// Tasks this identity owns that are still open.
    pub owns_open: u64,
    /// Tasks this identity holds a claim on.
    pub claimed: u64,
    /// Claims past the stale window.
    pub stale_claims: u64,
    /// Notes this identity owns.
    pub notes_owned: u64,
    /// Notes this identity holds a claim on.
    pub notes_claimed: u64,
    /// An open task it holds is tagged as waiting for an answer.
    #[serde(default)]
    pub needs_you: bool,
}

/// One task row in the tasks pane: the columns the pane prints.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TaskRow {
    pub id: String,
    pub title: String,
    /// The claimer, for the claimed slice; `None` for ready and blocked rows.
    pub claimed_by: Option<String>,
}

/// The three slices of the tasks pane, in the order the pane renders them.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct TasksByState {
    /// Takeable work: open, unclaimed and unblocked.
    pub ready: Vec<TaskRow>,
    /// Open or claimed work with an unsatisfied blocker.
    pub blocked: Vec<TaskRow>,
    /// Work currently held: `status == claimed`.
    pub claimed: Vec<TaskRow>,
    /// Open work tagged as waiting for an answer that nobody holds. It can also be in `ready`
    /// or `blocked`; a resting recurring task is in neither.
    #[serde(default)]
    pub waiting: Vec<TaskRow>,
}

/// One row of the recent-activity pane, from the seven-key activity row.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct ActivityRow {
    pub id: String,
    /// The row's entity type (`note`, `task`, `memory`, …).
    pub kind: String,
    pub title: String,
    pub owner: Option<String>,
    pub claimed_by: Option<String>,
    pub path: String,
    /// The file mtime in epoch seconds — the pane's clock.
    pub mtime_seconds: f64,
    /// The word the pane ends the row with: finished, cancelled, claimed or edited.
    #[serde(default)]
    pub outcome: String,
}

/// The vault-health pane: the counts, the findings, and the watcher/index liveness.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
pub struct HealthSummary {
    /// Shards-native notes (id-bearing files, adopted ones included).
    pub notes_native: u64,
    /// Foreign Markdown: no shards id, invisible to every lens.
    pub notes_foreign: u64,
    /// The dangling link targets the report lists (capped).
    pub dangling_links: Vec<String>,
    /// The real dangling total, beyond the report's cap.
    pub dangling_links_total: u64,
    /// Lock files past the staleness window.
    pub stale_locks: u64,
    pub watcher_running: bool,
    pub watcher_pid: Option<u32>,
    /// `indexed` when every search gate is open, `fallback` otherwise.
    pub search_mode: String,
    /// The first closed search gate's reason, when search is degraded.
    pub search_reason: Option<String>,
}

/// One frame: everything a single read pass produces.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
pub struct DashFrame {
    pub agents: Vec<AgentRow>,
    pub tasks: TasksByState,
    pub activity: Vec<ActivityRow>,
    pub health: HealthSummary,
}

/// Compose one frame from the domain reads the CLI already prints. Pure: one read pass, no
/// writes, no locks, no second source of truth.
///
/// * the **agents** pane is the `status` census (`lenses::status_report`), which already
///   carries each identity's task counts and note ownership/claims;
/// * the **tasks** pane is three `tasks::list` calls — the `--ready` and `--blocked`
///   availabilities and the `claimed` status slice;
/// * the **activity** pane is the recent-activity lens over its default notes+tasks corpus;
/// * the **health** pane takes the report's link, lock, watcher and note counts and joins the
///   search-health report for the index line.
///
/// `mine` narrows the agents, tasks and activity panes to the acting identity:
/// `cfg.agent()`, the `--owner`-else-`[core].agent` identity every `--mine` resolves — the
/// caller folds `--owner` in through `Config::with_agent`, exactly as `recent-activity` and
/// `session-start` do. With no identity configured, `mine` narrows to nothing, matching the
/// `--mine` discipline everywhere else. The health pane is vault-global and never narrows.
///
/// Fail-soft: every read either degrades on its own (the census and the search report are
/// total) or is collapsed here to an empty pane, so one unreadable or malformed file can
/// never fail the frame.
pub fn snapshot(cfg: &Config, mine: bool) -> DashFrame {
    let report = crate::domain::lenses::status_report(cfg);
    let me: Option<&str> = cfg.agent();
    // One scan of every task serves both the waiting agents and the recent rows' words.
    let every = every_task(cfg);
    DashFrame {
        agents: agent_rows(&report, mine, me, &waiting_identities(cfg, &every)),
        tasks: TasksByState {
            ready: task_rows(cfg, mine, me, Availability::Ready, None),
            blocked: task_rows(cfg, mine, me, Availability::Blocked, None),
            claimed: task_rows(cfg, mine, me, Availability::Any, Some("claimed")),
            waiting: released_rows(cfg, mine, me, &every),
        },
        activity: activity_rows(cfg, mine, &every),
        health: health_summary(&report, cfg),
    }
}

/// The agents pane: one row per identity the census reports, in the census's own
/// identity-ascending order. With `mine` the pane keeps only the acting identity — and keeps
/// nothing at all when no identity is configured.
fn agent_rows(
    report: &Json,
    mine: bool,
    me: Option<&str>,
    waiting: &HashSet<String>,
) -> Vec<AgentRow> {
    let Some(agents) = report.get("agents").and_then(Json::as_object) else {
        return Vec::new();
    };
    agents
        .iter()
        .filter(|(identity, _)| !mine || me.is_some_and(|want| want == identity.as_str()))
        .map(|(identity, counts)| AgentRow {
            identity: identity.clone(),
            owns_open: count_of(counts, "owns_open"),
            claimed: count_of(counts, "claimed"),
            stale_claims: count_of(counts, "stale_claims"),
            notes_owned: count_of(counts, "notes_owned"),
            notes_claimed: count_of(counts, "notes_claimed"),
            needs_you: waiting.contains(identity),
        })
        .collect()
}

/// The labels an agent sets on a task it holds when it waits for an answer.
const NEEDS_INPUT_TAGS: [&str; 2] = ["needs-input", "awaiting-input"];

fn is_waiting(task: &Task) -> bool {
    task.tags
        .iter()
        .any(|tag| NEEDS_INPUT_TAGS.contains(&tag.as_str()))
}

/// Every task, open and done.
fn every_task(cfg: &Config) -> Vec<Task> {
    let filter = Filter {
        sort: SortKey::Updated,
        limit: None,
        ..Filter::default()
    };
    tasks::list(cfg, &filter, Availability::Any)
        .unwrap_or_default()
        .into_iter()
        .map(|view| view.item)
        .collect()
}

/// Whoever holds an open or claimed task tagged as waiting; owning it is not holding it. Never the identity that
/// reads `you`: your own task does not wait on you the way an agent's does.
fn waiting_identities(cfg: &Config, every: &[Task]) -> HashSet<String> {
    // The same rule as `Ctx::you`: `[core].me`, else the acting identity.
    let you = cfg
        .core
        .me
        .as_deref()
        .filter(|name| !name.is_empty())
        .or_else(|| cfg.agent());
    every
        .iter()
        .filter(|task| matches!(task.status.as_str(), "open" | "claimed"))
        .filter(|task| is_waiting(task))
        .filter_map(|task| task.claimed_by.clone())
        .filter(|identity| you != Some(identity.as_str()))
        .collect()
}

/// The open tasks that wait and that nobody holds, whatever their readiness.
fn released_rows(cfg: &Config, mine: bool, me: Option<&str>, every: &[Task]) -> Vec<TaskRow> {
    let released: HashSet<&str> = every
        .iter()
        .filter(|task| task.status == "open" && task.claimed_by.is_none() && is_waiting(task))
        .map(|task| task.id.as_str())
        .collect();
    if released.is_empty() {
        return Vec::new();
    }
    let mut rows = task_rows(cfg, mine, me, Availability::Any, Some("open"));
    rows.retain(|row| released.contains(row.id.as_str()));
    rows
}

/// One tasks-pane slice: `tasks::list` under the slice's availability, plus the `claimed`
/// status predicate. The sort key mirrors `task list`'s computed default — priority for the
/// ready and blocked slices, updated otherwise — so the dashboard and the CLI agree on the
/// row order. The slice is unbounded; the pane scrolls.
fn task_rows(
    cfg: &Config,
    mine: bool,
    me: Option<&str>,
    availability: Availability,
    status: Option<&str>,
) -> Vec<TaskRow> {
    let filter = Filter {
        mine,
        me: me.map(str::to_string),
        sort: if status.is_some() {
            SortKey::Updated
        } else {
            SortKey::Priority
        },
        limit: None,
        ..Filter::default()
    }
    .with_extra("status", status);
    tasks::list(cfg, &filter, availability)
        .unwrap_or_default()
        .into_iter()
        .map(|view| TaskRow {
            id: view.item.id,
            title: view.item.title,
            claimed_by: view.item.claimed_by,
        })
        .collect()
}

/// The activity pane: the recent-activity lens, capped by its own default limit. `mine` is
/// handed to the lens, which resolves the acting identity itself.
fn activity_rows(cfg: &Config, mine: bool, every: &[Task]) -> Vec<ActivityRow> {
    let ids = |status: &str| -> HashSet<&str> {
        every
            .iter()
            .filter(|task| task.status == status)
            .map(|task| task.id.as_str())
            .collect()
    };
    let (done, cancelled) = (ids("done"), ids("cancelled"));
    activity::recent_activity_in(
        cfg,
        None,
        None,
        mine,
        activity::DEFAULT_LIMIT,
        &activity::DEFAULT_SPACES,
    )
    .unwrap_or_default()
    .iter()
    .map(|entry| {
        let mut row = to_activity_row(entry);
        row.outcome = if done.contains(row.id.as_str()) {
            "finished"
        } else if cancelled.contains(row.id.as_str()) {
            "cancelled"
        } else if row.claimed_by.is_some() {
            "claimed"
        } else {
            "edited"
        }
        .to_string();
        row
    })
    .collect()
}

/// One seven-key activity row, read by column.
fn to_activity_row(entry: &Json) -> ActivityRow {
    ActivityRow {
        id: text_of(entry, "id"),
        kind: text_of(entry, "type"),
        title: text_of(entry, "title"),
        owner: option_text_of(entry, "owner"),
        claimed_by: option_text_of(entry, "claimed_by"),
        path: text_of(entry, "path"),
        mtime_seconds: entry.get("mtime").and_then(Json::as_f64).unwrap_or(0.0),
        outcome: String::new(),
    }
}

/// The vault-health pane: the report's counts and findings plus the search-health line.
fn health_summary(report: &Json, cfg: &Config) -> HealthSummary {
    let search = crate::search::health::payload(cfg);
    let watcher = report.get("watcher");
    HealthSummary {
        notes_native: count_of(report, "notes"),
        notes_foreign: count_of(report, "notes_foreign"),
        dangling_links: string_list(report.get("dangling_links")),
        dangling_links_total: count_of(report, "dangling_links_total"),
        stale_locks: report
            .get("stale_locks")
            .and_then(Json::as_array)
            .map_or(0, |locks| locks.len() as u64),
        watcher_running: watcher
            .and_then(|value| value.get("running"))
            .and_then(Json::as_bool)
            .unwrap_or(false),
        watcher_pid: watcher
            .and_then(|value| value.get("pid"))
            .and_then(Json::as_u64)
            .and_then(|pid| u32::try_from(pid).ok()),
        search_mode: search
            .get("mode")
            .and_then(Json::as_str)
            .unwrap_or("fallback")
            .to_string(),
        search_reason: search
            .get("reason")
            .and_then(Json::as_str)
            .map(str::to_string),
    }
}

/// A count column: `0` when the key is absent or not a number.
fn count_of(value: &Json, key: &str) -> u64 {
    value.get(key).and_then(Json::as_u64).unwrap_or(0)
}

/// A string column: `""` when the key is absent or null.
fn text_of(entry: &Json, key: &str) -> String {
    entry
        .get(key)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string()
}

/// An identity column: `None` when absent, null or empty.
fn option_text_of(entry: &Json, key: &str) -> Option<String> {
    entry
        .get(key)
        .and_then(Json::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// A string array, or an empty list when the key is absent or not an array.
fn string_list(value: Option<&Json>) -> Vec<String> {
    value
        .and_then(Json::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Json::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------
// the terminal shell
// ---------------------------------------------------------------------------------------

/// The four panes, in `Tab` order, which is reading order: two on top, two below.
const PANE_TITLES: [&str; 4] = ["Tasks", "Agents", "Recent", "Vault"];

/// design.md's four calm empty states: never an error, never a spinner.
const EMPTY_AGENTS: &str = "no agents yet";
const EMPTY_TASKS: &str = "no tasks — all clear";
const EMPTY_ACTIVITY: &str = "no recent activity";
const EMPTY_HEALTH: &str = "healthy";

/// What one key asks the loop to do. This enum is the whole of R3: five keys, read-only, and
/// not one of them claims, edits or deletes anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    /// `q`, or Ctrl-C read as a key event in raw mode.
    Quit,
    /// `r`: re-read the folder now, without waiting for the tick.
    Refresh,
    /// `m`: flip the mine-only filter.
    ToggleMine,
    /// `Tab`: hand the focus to the next pane.
    FocusNext,
    /// `↑`: scroll the focused pane up one row.
    ScrollUp,
    /// `↓`: scroll the focused pane down one row.
    ScrollDown,
    /// No key this version acts on — and no key event that is not a key press.
    Ignore,
}

/// What the loop must do after one action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    /// Nothing beyond the next draw pass: an ignored key, a moved focus, a scroll.
    Idle,
    /// Re-read the folder now.
    Refresh,
    /// Leave the loop; the guard restores the terminal on the way out.
    Quit,
}

/// Everything one render pass reads: the last good frame, the filter, the focus.
#[derive(Clone, Debug, Default, PartialEq)]
struct DashState {
    /// The last frame read from the folder. A failed refresh never replaces it.
    frame: DashFrame,
    /// The mine-only filter: seeded from the global `--mine`, flipped by `m`.
    mine: bool,
    /// The focused pane, as an index into [`PANE_TITLES`].
    focus: usize,
    /// Per-pane scroll offset in rows, one slot per [`PANE_TITLES`] entry.
    scroll: [usize; PANE_TITLES.len()],
    /// The vault clock of the last successful refresh (`HH:MM:SS`, UTC).
    refreshed_at: Option<String>,
    /// The last refresh failure, shown under the keys; `None` while the frame is fresh.
    status: Option<String>,
    /// What this terminal can show.
    theme: Theme,
    /// The vault path as the header prints it.
    vault: String,
    /// Whose name reads `you`.
    me: Option<String>,
}

/// The terminal's part in the drawing: colour, its depth, and whether the mark is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Theme {
    colour: bool,
    depth: Depth,
    mark: bool,
}

impl Default for Theme {
    fn default() -> Theme {
        Theme {
            colour: false,
            depth: Depth::Ansi16,
            mark: false,
        }
    }
}

impl Theme {
    /// A foreground hue, or nothing where colour is off.
    fn hue(self, hue: Hue) -> Style {
        if !self.colour {
            return Style::default();
        }
        let shades = hue.shades();
        Style::default().fg(match self.depth {
            Depth::Truecolor => {
                let (r, g, b) = shades.rgb;
                Color::Rgb(r, g, b)
            }
            Depth::Ansi256 => Color::Indexed(shades.ansi256),
            Depth::Ansi16 => match shades.sgr16 {
                33 => Color::Yellow,
                37 => Color::Gray,
                _ => Color::DarkGray,
            },
        })
    }
}

/// The config the panes read: the global `--owner` swaps the effective identity, exactly as
/// the lenses do, so `--mine` resolves `me` from the flag rather than `[core].agent`.
#[cfg(test)]
fn effective_config(ctx: &Ctx) -> Result<Config> {
    Ok(ctx.cfg()?.with_agent(ctx.g.owner.as_deref()))
}

/// `shards dashboard` — the whole verb. Never returns until the operator quits.
pub fn run(ctx: &mut Ctx, args: DashboardArgs) -> Result<()> {
    // The gate comes first: with no terminal there is nothing to read keys from or draw on,
    // and an agent that asked for a dashboard should be told so, not left hanging.
    terminal_gate(ctx.tty, io::stdout().is_terminal())?;
    let opts = DashOpts {
        interval: Duration::from_secs(args.interval),
    };
    let mut source = DaemonSource { ctx };

    let session = CrosstermSession::enter(source.ctx.style().depth == Depth::Ansi16)?;
    // From here on every exit path is the guard's: a quit, an error, or the unwind `main`
    // catches.
    let mut guard = SessionGuard::new(session);

    let caps_mark = source.ctx.mark();
    let style = source.ctx.style();
    let mut state = DashState {
        mine: source.ctx.g.mine,
        theme: Theme {
            colour: style.enabled,
            depth: style.depth,
            mark: caps_mark.is_some(),
        },
        vault: short_path(source.ctx.cfg()?.vault()),
        me: source.ctx.you().map(str::to_string),
        ..DashState::default()
    };
    // The first frame is read before the first draw, so the screen opens populated.
    let outcome = source.read(state.mine);
    apply_refresh(&mut state, outcome, clock_now());

    drive(guard.session(), &mut source, &mut state, opts.interval)?;
    Ok(())
}

/// A path with the home directory written as `~`.
fn short_path(path: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(|p| p.to_owned())) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The tty gate: the dashboard reads keys on stdin and draws on stdout, so both must be a
/// terminal. A headless agent gets an error at exit 2, never a hang.
fn terminal_gate(stdin_tty: bool, stdout_tty: bool) -> Result<()> {
    if stdin_tty && stdout_tty {
        Ok(())
    } else {
        Err(ShardsError::validation("dashboard needs a terminal"))
    }
}

/// The key map, in one place.
fn action_for(key: KeyEvent) -> Action {
    // Windows reports a Release beside every Press; acting on both would double every key.
    if key.kind != KeyEventKind::Press {
        return Action::Ignore;
    }
    match key.code {
        // Ctrl-C is a key event in raw mode, not a signal — there is no signal handler here.
        KeyCode::Char('c' | 'C') if key.modifiers.contains(KeyModifiers::CONTROL) => Action::Quit,
        // A terminal reports the shifted letter as its uppercase form, so Shift-Q quits too.
        KeyCode::Char('q' | 'Q') => Action::Quit,
        KeyCode::Char('r' | 'R') => Action::Refresh,
        KeyCode::Char('m' | 'M') => Action::ToggleMine,
        KeyCode::Tab => Action::FocusNext,
        KeyCode::Up => Action::ScrollUp,
        KeyCode::Down => Action::ScrollDown,
        _ => Action::Ignore,
    }
}

/// Fold one action into the state. Pure: the loop renders whatever this leaves behind.
fn apply_action(state: &mut DashState, action: Action) -> Effect {
    match action {
        Action::Quit => Effect::Quit,
        Action::Refresh => Effect::Refresh,
        // The filter changes what the next frame holds, so it re-reads at once.
        Action::ToggleMine => {
            state.mine = !state.mine;
            Effect::Refresh
        }
        Action::FocusNext => {
            state.focus = (state.focus + 1) % PANE_TITLES.len();
            Effect::Idle
        }
        Action::ScrollUp => {
            state.scroll[state.focus] = state.scroll[state.focus].saturating_sub(1);
            Effect::Idle
        }
        Action::ScrollDown => {
            let last = pane_rows(state, state.focus).saturating_sub(1);
            let offset = state.scroll[state.focus].saturating_add(1).min(last);
            state.scroll[state.focus] = offset;
            Effect::Idle
        }
        Action::Ignore => Effect::Idle,
    }
}

/// A failed refresh leaves the previous frame visible.
trait FrameSource {
    fn read(&mut self, mine: bool) -> std::result::Result<DashFrame, String>;
}

struct DaemonSource<'a> {
    ctx: &'a mut Ctx,
}

impl FrameSource for DaemonSource<'_> {
    fn read(&mut self, mine: bool) -> std::result::Result<DashFrame, String> {
        self.ctx.g.mine = mine;
        let result = (|| {
            let request = super::daemon_request::Invocation::prepare(
                self.ctx,
                super::Command::Dashboard(DashboardArgs { interval: 1 }),
            )?;
            let config = crate::config::resolve_config_path(self.ctx.g.config.as_deref());
            let client = crate::core_connection::connect(self.ctx.cfg()?.vault(), &config)?;
            let mut args = serde_json::to_value(request)
                .map_err(|e| ShardsError::validation(e.to_string()))?;
            super::forward::require_cli(&client, &mut args)?;
            let reply = client
                .call_shaped(
                    super::daemon_request::CAPABILITY,
                    &args,
                    crate::core_client::Shape::Cli,
                    self.ctx.actor(),
                )
                .map_err(crate::core_connection::client_error)?;
            serde_json::from_value(reply.value).map_err(|e| {
                ShardsError::CoreUnavailable(format!("invalid dashboard snapshot: {e}"))
            })
        })();
        result.map_err(|e| e.to_string())
    }
}

/// Record one refresh attempt: a good frame replaces it and stamps the clock; a failed one
/// keeps the last good frame and shows the status line. Never fails.
fn apply_refresh(
    state: &mut DashState,
    outcome: std::result::Result<DashFrame, String>,
    clock: String,
) {
    match outcome {
        Ok(frame) => {
            state.frame = frame;
            state.refreshed_at = Some(clock);
            state.status = None;
        }
        Err(reason) => state.status = Some(format!("refresh failed: {reason}")),
    }
}

/// Now, on the vault's clock.
fn clock_now() -> String {
    crate::timefmt::clock_utc(&crate::timefmt::now_utc())
}

/// What the loop needs from the terminal: draw one frame, and give the operator's shell back.
///
/// The restore half is a seam, so the `Drop` guard below is testable without a real tty; the
/// production session runs the real crossterm calls.
trait Session {
    /// Paint the state. A failure here is fatal — the terminal is gone.
    fn draw(&mut self, state: &DashState, interval: Duration) -> io::Result<()>;
    /// Restore cooked mode, the main screen buffer and the cursor.
    fn restore(&mut self);
}

/// Crossterm writes even the basic colours as `38;5;N`. At sixteen colours this writes their
/// plain SGR codes instead, one flushed frame at a time.
struct Screen<W: io::Write> {
    out: W,
    frame: Vec<u8>,
    sixteen: bool,
}

impl<W: io::Write> io::Write for Screen<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.frame.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.sixteen {
            self.frame = basic_colours(&self.frame);
        }
        self.out.write_all(&self.frame)?;
        self.frame.clear();
        self.out.flush()
    }
}

/// `ESC[38;5;N` for the hues the dashboard uses, as `ESC[3x` or `ESC[9x`.
fn basic_colours(bytes: &[u8]) -> Vec<u8> {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    for (index, sgr) in [(2, 32), (3, 33), (7, 37), (8, 90)] {
        for end in [';', 'm'] {
            text = text.replace(
                &format!("\x1b[38;5;{index}{end}"),
                &format!("\x1b[{sgr}{end}"),
            );
        }
    }
    text.into_bytes()
}

/// The real terminal: raw mode plus the alternate screen, drawn through crossterm.
struct CrosstermSession {
    terminal: Terminal<CrosstermBackend<Screen<Stdout>>>,
}

impl CrosstermSession {
    /// Enter the alternate screen and raw mode.
    fn enter(sixteen: bool) -> io::Result<CrosstermSession> {
        enable_raw_mode()?;
        // Anything that fails past this point must undo the raw mode it already set, or a
        // failure that never reached the guard would leave the shell broken.
        let entered = (|| -> io::Result<CrosstermSession> {
            execute!(io::stdout(), EnterAlternateScreen)?;
            Ok(CrosstermSession {
                terminal: Terminal::new(CrosstermBackend::new(Screen {
                    out: io::stdout(),
                    frame: Vec::new(),
                    sixteen,
                }))?,
            })
        })();
        if entered.is_err() {
            let _ = disable_raw_mode();
        }
        entered
    }
}

impl Session for CrosstermSession {
    fn draw(&mut self, state: &DashState, interval: Duration) -> io::Result<()> {
        self.terminal
            .draw(|frame| draw_ui(frame, state, interval))
            .map(|_| ())
    }

    fn restore(&mut self) {
        // Cooked mode first: it has the most side effects. The failures are ignored on
        // purpose — a dashboard that cannot restore has nothing useful left to say.
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, cursor::Show);
    }
}

/// Owns the session and gives the terminal back when it goes away — on a normal quit, on an
/// error, and on the unwind that `main`'s panic-catch swallows. Nothing else calls `restore`.
struct SessionGuard<S: Session> {
    session: S,
}

impl<S: Session> SessionGuard<S> {
    /// Take ownership of an entered session; dropping the guard restores it.
    fn new(session: S) -> SessionGuard<S> {
        SessionGuard { session }
    }

    /// The session, for the loop to draw on.
    fn session(&mut self) -> &mut S {
        &mut self.session
    }
}

impl<S: Session> Drop for SessionGuard<S> {
    fn drop(&mut self) {
        self.session.restore();
    }
}

/// The foreground loop: draw, wait for a key or the tick deadline, act, repeat. Returns when
/// the operator quits, or when the terminal can no longer be drawn on.
fn drive<S: Session>(
    session: &mut S,
    source: &mut dyn FrameSource,
    state: &mut DashState,
    interval: Duration,
) -> io::Result<()> {
    let mut last_tick = Instant::now();
    loop {
        session.draw(state, interval)?;
        let action = match event::poll(interval.saturating_sub(last_tick.elapsed())) {
            Ok(true) => next_action()?,
            // The tick landed with no key waiting: re-read the folder.
            Ok(false) => Action::Refresh,
            Err(error) => return Err(error),
        };
        match apply_action(state, action) {
            Effect::Quit => return Ok(()),
            Effect::Refresh => {
                let outcome = source.read(state.mine);
                apply_refresh(state, outcome, clock_now());
                last_tick = Instant::now();
            }
            Effect::Idle => {}
        }
    }
}

/// Read one event and map it: only keys act, and a resize simply redraws on the next pass.
fn next_action() -> io::Result<Action> {
    match event::read()? {
        Event::Key(key) => Ok(action_for(key)),
        _ => Ok(Action::Ignore),
    }
}

// ---------------------------------------------------------------------------------------
// the render mapping: the frame model rendered once into widgets
// ---------------------------------------------------------------------------------------

/// Paint one frame: the header, the four panes without boxes, the key line and the status.
fn draw_ui(frame: &mut Frame, state: &DashState, interval: Duration) {
    let [header, _, body, keys_row, status_row] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    draw_header(frame, header, state, interval);
    let [left, right] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)])
        .spacing(4)
        .areas(body);
    let [tasks, recent] = Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)])
        .spacing(1)
        .areas(left);
    let [agents, vault] = Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)])
        .spacing(1)
        .areas(right);
    for (pane, area) in [(0, tasks), (1, agents), (2, recent), (3, vault)] {
        render_pane(frame, area, pane, state);
    }
    frame.render_widget(Paragraph::new(chrome(state)), keys_row);
    frame.render_widget(Paragraph::new(status_line(state)), status_row);
}

/// The small mark, then the name, the vault and the counts; the frame's own facts at the right.
fn draw_header(frame: &mut Frame, area: Rect, state: &DashState, interval: Duration) {
    let [mark_area, text_area] = Layout::horizontal([
        Constraint::Length(if state.theme.mark { 9 } else { 0 }),
        Constraint::Fill(1),
    ])
    .areas(area);
    if state.theme.mark {
        frame.render_widget(Paragraph::new(mark_lines(state.theme)), mark_area);
    }
    let facts = facts(state, interval);
    let lines = vec![
        ends(
            vec![Span::styled("shards", bold_style())],
            Span::styled(facts, dim_style()),
            usize::from(text_area.width),
        ),
        Line::styled(state.vault.clone(), dim_style()),
        Line::styled(
            format!(
                "{} working, {} ready",
                working(&state.frame.tasks).count(),
                state.frame.tasks.ready.len()
            ),
            dim_style(),
        ),
    ];
    frame.render_widget(Paragraph::new(lines), text_area);
}

/// The filter, the clock of the frame on screen and the tick.
fn facts(state: &DashState, interval: Duration) -> String {
    let mine = if state.mine { "mine:on" } else { "mine:off" };
    let clock = state.refreshed_at.as_deref().unwrap_or("--:--:--");
    format!("{mine} · refreshed {clock} UTC · {}s", interval.as_secs())
}

fn mark_lines(theme: Theme) -> Vec<Line<'static>> {
    mark::SMALL
        .iter()
        .map(|row| {
            Line::from(
                row.iter()
                    .map(|(piece, text): &(Piece, &str)| {
                        let style = piece.hue().map_or_else(Style::default, |h| theme.hue(h));
                        Span::styled(*text, style)
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

/// `left`, then `right` flush with the edge. The last span of `left` is cut to make room, but
/// `left` keeps at least half the line: after that `right` is cut, so a label never vanishes.
/// The words that ask for you are never cut: there `left` gives up its half.
fn ends(mut left: Vec<Span<'static>>, right: Span<'static>, width: usize) -> Line<'static> {
    let used: usize = left.iter().map(Span::width).sum();
    let mut floor = used.min(width / 2);
    if right.content.contains(" need") || right.content.starts_with("need") {
        floor = floor.min(width.saturating_sub(right.width() + 1));
    }
    let most = width.saturating_sub(floor + 1);
    let right = if right.width() > most {
        Span::styled(cut_to(&right.content, most), right.style)
    } else {
        right
    };
    let taken = right.width() + 1;
    if used + taken > width {
        if let Some(last) = left.pop() {
            let others: usize = left.iter().map(Span::width).sum();
            let room = width.saturating_sub(others + taken);
            left.push(Span::styled(cut_to(&last.content, room), last.style));
        }
    }
    let used: usize = left.iter().map(Span::width).sum();
    let gap = width.saturating_sub(used + right.width());
    left.push(Span::raw(" ".repeat(gap)));
    left.push(right);
    Line::from(left)
}

/// `text` in at most `room` terminal cells, ending in `…`. The width is measured on the string
/// built so far: an emoji followed by a variation selector is wider than its two characters.
fn cut_to(text: &str, room: usize) -> String {
    if room == 0 {
        return String::new();
    }
    let mut cut = String::new();
    for ch in text.chars() {
        cut.push(ch);
        if Span::raw(cut.as_str()).width() >= room {
            cut.pop();
            break;
        }
    }
    cut.push('…');
    cut
}

/// How many rows wait for you: waiting agents, and waiting tasks nobody holds.
fn signals(frame: &DashFrame) -> usize {
    frame.agents.iter().filter(|a| a.needs_you).count() + frame.tasks.waiting.len()
}

/// The style of one row's `needs you`: carnelian only when it is the only one on screen.
fn needs_you_style(state: &DashState) -> Style {
    if signals(&state.frame) == 1 {
        state.theme.hue(Hue::Carnelian)
    } else {
        dim_style()
    }
}

/// Draw one pane: a bold title, underlined when focused, then its rows from the scroll offset.
fn render_pane(frame: &mut Frame, area: Rect, pane: usize, state: &DashState) {
    let width = usize::from(area.width);
    let title = pane_title(pane);
    let mut style = bold_style();
    if state.focus == pane {
        style = style.add_modifier(Modifier::UNDERLINED);
    }
    let heading = vec![Span::styled(title, style)];
    // Several at once: one title says it, and the rows stay quiet. It is the agents' title
    // unless a task nobody holds is among them.
    let total = signals(&state.frame);
    let by_agents = state.frame.agents.iter().filter(|a| a.needs_you).count();
    let speaker = if by_agents == total { 1 } else { 0 };
    let need = (total > 1 && pane == speaker)
        .then(|| Span::styled(format!("{total} need you"), state.theme.hue(Hue::Carnelian)));
    let heading = match (need, pane) {
        (Some(need), _) => ends(heading, need, width),
        (None, 0) => ends(
            heading,
            Span::styled(
                format!("{} ready", state.frame.tasks.ready.len()),
                dim_style(),
            ),
            width,
        ),
        _ => Line::from(heading),
    };
    let rows = pane_lines(state, pane, width);
    let offset = state.scroll[pane].min(rows.len());
    let lines: Vec<Line> = std::iter::once(heading)
        .chain(rows.into_iter().skip(offset))
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

/// The rows of one pane at this width, before the scroll offset.
fn pane_lines(state: &DashState, pane: usize, width: usize) -> Vec<Line<'static>> {
    match pane {
        0 => task_lines(state, width),
        1 => agents_lines(state, width),
        2 => activity_lines(state, width),
        _ => health_lines(state, width),
    }
}

/// How many rows a pane holds, for the scroll clamp.
fn pane_rows(state: &DashState, pane: usize) -> usize {
    // The count does not depend on the width, and width 0 pads nothing.
    pane_lines(state, pane, 0).len()
}

/// The title of a pane, by index.
fn pane_title(pane: usize) -> &'static str {
    PANE_TITLES.get(pane).copied().unwrap_or("")
}

/// An identity as a row shows it: `you` in bold for your own.
fn who(state: &DashState, identity: &str, other: Style) -> Span<'static> {
    if state.me.as_deref() == Some(identity) {
        Span::styled(YOU, bold_style())
    } else {
        Span::styled(identity.to_string(), other)
    }
}

/// The agents pane: each identity and, in words, whether it waits for you or what it holds.
fn agents_lines(state: &DashState, width: usize) -> Vec<Line<'static>> {
    let agents = &state.frame.agents;
    if agents.is_empty() {
        return vec![Line::styled(EMPTY_AGENTS, dim_style())];
    }
    // Whoever needs you comes first, so it cannot sit below the fold.
    let mut ordered: Vec<&AgentRow> = agents.iter().collect();
    ordered.sort_by_key(|row| !row.needs_you);
    ordered
        .into_iter()
        .map(|row| {
            let name = who(state, &row.identity, Style::default());
            let room = width.saturating_sub(name.width() + 1);
            let word = if row.needs_you {
                Span::styled("needs you", needs_you_style(state))
            } else {
                Span::styled(holdings(row, room), dim_style())
            };
            ends(vec![name], word, width)
        })
        .collect()
}

/// The non-zero counts in words, else `idle`. Counts that do not fit in `room` cells are
/// left out from the end, so the identity stays readable.
fn holdings(row: &AgentRow, room: usize) -> String {
    let parts: Vec<String> = [
        (row.claimed, "claimed"),
        (row.stale_claims, "stale"),
        (row.owns_open, "open"),
        (row.notes_owned, "notes"),
        (row.notes_claimed, "notes claimed"),
    ]
    .iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, word)| format!("{count} {word}"))
    .collect();
    let mut text = String::new();
    for part in parts {
        if text.is_empty() {
            text = part;
        } else if text.len() + 2 + part.len() <= room {
            text = format!("{text}, {part}");
        } else {
            break;
        }
    }
    if text.is_empty() {
        "idle".to_string()
    } else {
        text
    }
}

/// The claimed rows that are not blocked: what is in progress.
fn working(tasks: &TasksByState) -> impl Iterator<Item = &TaskRow> {
    let blocked: HashSet<&str> = tasks.blocked.iter().map(|row| row.id.as_str()).collect();
    tasks
        .claimed
        .iter()
        .filter(move |row| !blocked.contains(row.id.as_str()))
}

/// The tasks pane: claimed, ready, then blocked; each row ends in who holds it or its state.
/// A claimed task with an unsatisfied blocker is listed once, as blocked.
fn task_lines(state: &DashState, width: usize) -> Vec<Line<'static>> {
    let tasks = &state.frame.tasks;
    let released: HashSet<&str> = tasks.waiting.iter().map(|row| row.id.as_str()).collect();
    let held = working(tasks).map(|row| {
        let end = match &row.claimed_by {
            Some(claimer) => who(state, claimer, dim_style()),
            None => Span::styled("claimed", dim_style()),
        };
        (row, end)
    });
    let ready = tasks
        .ready
        .iter()
        .map(|row| (row, Span::styled("ready", Style::default())));
    let blocked = tasks
        .blocked
        .iter()
        .map(|row| (row, Span::styled("blocked", dim_style())));
    // What waits for you comes first, so it cannot sit below the fold.
    let rows: Vec<(&TaskRow, Span<'static>)> = tasks
        .waiting
        .iter()
        .map(|row| (row, Span::styled("needs you", needs_you_style(state))))
        .chain(
            held.chain(ready)
                .chain(blocked)
                .filter(|(row, _)| !released.contains(row.id.as_str())),
        )
        .collect();
    if rows.is_empty() {
        return vec![Line::styled(EMPTY_TASKS, dim_style())];
    }
    let id_width = rows
        .iter()
        .map(|(row, _)| row.id.chars().count())
        .max()
        .unwrap_or(0);
    rows.into_iter()
        .map(|(row, end)| {
            let left = vec![
                Span::styled(format!("{:<id_width$}  ", row.id), dim_style()),
                Span::raw(row.title.clone()),
            ];
            ends(left, end, width)
        })
        .collect()
}

/// The recent pane: the vault clock, the title and what happened, newest first.
fn activity_lines(state: &DashState, width: usize) -> Vec<Line<'static>> {
    if state.frame.activity.is_empty() {
        return vec![Line::styled(EMPTY_ACTIVITY, dim_style())];
    }
    state
        .frame
        .activity
        .iter()
        .map(|row| {
            let left = vec![
                Span::styled(format!("{}  ", clock_of(row.mtime_seconds)), dim_style()),
                Span::raw(row.title.clone()),
            ];
            ends(left, Span::styled(row.outcome.clone(), dim_style()), width)
        })
        .collect()
}

/// The vault clock of one file's mtime, to the minute. An instant shards cannot place renders
/// as a placeholder rather than failing the frame.
fn clock_of(mtime_seconds: f64) -> String {
    chrono::DateTime::from_timestamp_secs(mtime_seconds as i64).map_or_else(
        || "--:--".to_string(),
        |at| crate::timefmt::clock_utc(&at).chars().take(5).collect(),
    )
}

/// The vault pane: links and locks, the watcher, the corpus split and the index.
fn health_lines(state: &DashState, width: usize) -> Vec<Line<'static>> {
    let health = &state.frame.health;
    let row = |label: &'static str, value: String| {
        ends(
            vec![Span::raw(label)],
            Span::styled(value, dim_style()),
            width,
        )
    };
    let mut lines = vec![row("links", findings_text(health))];
    if !health.dangling_links.is_empty() {
        lines.push(Line::styled(health.dangling_links.join(", "), dim_style()));
    }
    lines.push(row("watcher", watcher_text(health)));
    let foreign = health.notes_foreign;
    lines.push(row(
        "notes",
        format!("{} shards-native, {foreign} foreign", health.notes_native),
    ));
    lines.push(row("index", health.search_mode.clone()));
    if let Some(reason) = &health.search_reason {
        lines.push(Line::styled(reason.clone(), dim_style()));
    }
    lines
}

/// The dangling-link and stale-lock counts, or the calm word when there are none.
fn findings_text(health: &HealthSummary) -> String {
    if health.dangling_links_total == 0 && health.stale_locks == 0 {
        return EMPTY_HEALTH.to_string();
    }
    format!(
        "{} dangling, {} stale locks",
        health.dangling_links_total, health.stale_locks
    )
}

/// The watcher line: running with its pid, or stopped.
fn watcher_text(health: &HealthSummary) -> String {
    match health.watcher_pid {
        Some(pid) if health.watcher_running => format!("running (pid {pid})"),
        _ => "stopped".to_string(),
    }
}

/// The one key line. It names the focused pane, so focus never depends on colour.
fn chrome(state: &DashState) -> Line<'static> {
    Line::styled(
        format!(
            "q quit   r refresh   m mine   tab focus   arrows scroll   focus {}",
            pane_title(state.focus)
        ),
        dim_style(),
    )
}

/// The status line under the keys: the last refresh failure, or empty while the frame on
/// screen is the folder. Carnelian only when no agent already carries it.
fn status_line(state: &DashState) -> Line<'static> {
    let Some(status) = &state.status else {
        return Line::default();
    };
    let (head, tail) = status.split_once(':').unwrap_or((status, ""));
    let taken = signals(&state.frame) > 0;
    let style = if taken {
        dim_style()
    } else {
        state.theme.hue(Hue::Carnelian)
    };
    let mut spans = vec![Span::styled(head.to_string(), style)];
    if !tail.is_empty() {
        spans.push(Span::styled(format!(":{tail}"), dim_style()));
    }
    Line::from(spans)
}

fn bold_style() -> Style {
    Style::default().add_modifier(Modifier::BOLD)
}

/// The dim style: ids, hints, state that is not news.
fn dim_style() -> Style {
    Style::default().add_modifier(Modifier::DIM)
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
    use crate::config::test_support::config_for;
    use std::cell::RefCell;
    use std::fs;
    use std::path::Path;
    use std::rc::Rc;
    use std::time::Duration;

    /// A fresh `updated` stamp, so no fixture task reads as stale against the status window.
    fn stamp() -> String {
        crate::timefmt::iso_z(&crate::timefmt::now_utc())
    }

    /// One note file, optionally owned or claimed.
    fn note(dir: &Path, rel: &str, id: &str, title: &str, owner: Option<&str>, body: &str) {
        let owner = owner.map_or("null".to_string(), str::to_string);
        let text = format!(
            "---\nid: {id}\ntype: note\ntitle: {title}\ntags: []\nowner: {owner}\n\
             created: 2026-01-01T00:00:00Z\nupdated: {}\nrelated: []\n---\n\n{body}\n",
            stamp()
        );
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// One open task file, optionally claimed and blocked.
    fn task(
        dir: &Path,
        id: &str,
        title: &str,
        status: &str,
        owner: &str,
        claimed_by: Option<&str>,
        blocked_by: &[&str],
    ) {
        let claimed = claimed_by.map_or("null".to_string(), str::to_string);
        let blockers: String = blocked_by
            .iter()
            .map(|blocker| format!("\"{blocker}\""))
            .collect::<Vec<String>>()
            .join(", ");
        let text = format!(
            "---\nid: {id}\ntype: task\ntitle: {title}\ntags: []\nowner: {owner}\n\
             created: 2026-01-01T00:00:00Z\nupdated: {}\nrelated: []\nstatus: {status}\n\
             priority: null\nclaimed_by: {claimed}\nproject: null\nblocks: []\n\
             blocked_by: [{blockers}]\n---\n\nbody\n",
            stamp()
        );
        let path = dir.join("tasks").join("open").join(format!("{id}.md"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// The scenario vault: two agents, a claimed, a blocked and a ready task, a dangling
    /// link, an adopted note (foreign stem, shards id) and a foreign note (no id at all).
    fn fixture(dir: &Path) {
        note(
            dir,
            "notes/team-sol.md",
            "n-adopt",
            "Team solution",
            Some("alice"),
            "Context on [[Missing Page]].",
        );
        note(
            dir,
            "notes/n-bob.md",
            "n-bob",
            "Bob's native note",
            Some("bob"),
            "Bob's words.",
        );
        fs::write(
            dir.join("notes/loose.md"),
            "# Loose Heading\n\nno frontmatter here\n",
        )
        .unwrap();
        task(
            dir,
            "t-claimed",
            "Claimed work",
            "claimed",
            "alice",
            Some("alice"),
            &[],
        );
        task(
            dir,
            "t-blocker",
            "Blocking work",
            "open",
            "alice",
            None,
            &[],
        );
        task(
            dir,
            "t-blocked",
            "Blocked work",
            "open",
            "alice",
            None,
            &["t-blocker"],
        );
        task(dir, "t-ready", "Ready work", "open", "bob", None, &[]);
    }

    fn sorted_task_ids(rows: &[TaskRow]) -> Vec<String> {
        let mut ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        ids.sort();
        ids
    }

    fn sorted_activity_ids(rows: &[ActivityRow]) -> Vec<String> {
        let mut ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        ids.sort();
        ids
    }

    #[test]
    fn every_pane_reads_one_pass_of_the_domain_surfaces() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        fixture(dir.path());
        let frame = snapshot(&cfg, false);

        assert_eq!(
            frame.agents,
            vec![
                AgentRow {
                    identity: "alice".to_string(),
                    owns_open: 2,
                    claimed: 1,
                    stale_claims: 0,
                    notes_owned: 1,
                    notes_claimed: 0,
                    needs_you: false,
                },
                AgentRow {
                    identity: "bob".to_string(),
                    owns_open: 1,
                    claimed: 0,
                    stale_claims: 0,
                    notes_owned: 1,
                    notes_claimed: 0,
                    needs_you: false,
                },
            ]
        );

        assert_eq!(
            sorted_task_ids(&frame.tasks.ready),
            ["t-blocker", "t-ready"]
        );
        assert_eq!(sorted_task_ids(&frame.tasks.blocked), ["t-blocked"]);
        assert_eq!(sorted_task_ids(&frame.tasks.claimed), ["t-claimed"]);
        assert_eq!(frame.tasks.claimed[0].title, "Claimed work");
        assert_eq!(frame.tasks.claimed[0].claimed_by.as_deref(), Some("alice"));

        // The feed is the notes+tasks corpus: two notes and four tasks; the foreign note
        // carries no id and never appears.
        assert_eq!(
            sorted_activity_ids(&frame.activity),
            [
                "n-adopt",
                "n-bob",
                "t-blocked",
                "t-blocker",
                "t-claimed",
                "t-ready"
            ]
        );
        let claimed_row = frame
            .activity
            .iter()
            .find(|row| row.id == "t-claimed")
            .unwrap();
        assert_eq!(claimed_row.kind, "task");
        assert_eq!(claimed_row.claimed_by.as_deref(), Some("alice"));
        assert_eq!(claimed_row.owner.as_deref(), Some("alice"));
        assert!(!claimed_row.path.is_empty());

        assert_eq!(frame.health.notes_native, 2);
        assert_eq!(frame.health.notes_foreign, 1);
        assert_eq!(frame.health.dangling_links, ["Missing Page"]);
        assert_eq!(frame.health.dangling_links_total, 1);
        assert_eq!(frame.health.stale_locks, 0);
        assert!(!frame.health.watcher_running);
        assert_eq!(frame.health.watcher_pid, None);
        assert_eq!(frame.health.search_mode, "fallback");
        assert_eq!(
            frame.health.search_reason.as_deref(),
            Some(crate::search::health::REASON_COLLECTION)
        );
    }

    #[test]
    fn the_global_owner_becomes_the_effective_agent() {
        let dir = tempfile::tempdir().unwrap();
        let g = crate::cli::globals::GlobalOpts {
            owner: Some("bob".into()),
            ..Default::default()
        };
        let ctx = Ctx::with_config(g, config_for(dir.path()), true);
        assert_eq!(effective_config(&ctx).unwrap().agent(), Some("bob"));
    }

    #[test]
    fn mine_narrows_the_agents_tasks_and_activity_panes() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path()).with_agent(Some("alice"));
        fixture(dir.path());
        let frame = snapshot(&cfg, true);

        assert_eq!(frame.agents.len(), 1);
        assert_eq!(frame.agents[0].identity, "alice");
        assert_eq!(frame.agents[0].notes_owned, 1);

        assert_eq!(sorted_task_ids(&frame.tasks.ready), ["t-blocker"]);
        assert_eq!(sorted_task_ids(&frame.tasks.blocked), ["t-blocked"]);
        assert_eq!(sorted_task_ids(&frame.tasks.claimed), ["t-claimed"]);

        assert_eq!(
            sorted_activity_ids(&frame.activity),
            ["n-adopt", "t-blocked", "t-blocker", "t-claimed"]
        );

        // Vault health is global: the mine filter never narrows it.
        assert_eq!(frame.health.notes_native, 2);
        assert_eq!(frame.health.notes_foreign, 1);
    }

    #[test]
    fn mine_without_an_identity_narrows_to_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_for(dir.path());
        cfg.core.agent = None;
        fixture(dir.path());
        let frame = snapshot(&cfg, true);

        // `--mine` with no identity configured matches nothing, the discipline every other
        // `--mine` keeps — never "every unclaimed row".
        assert!(frame.agents.is_empty());
        assert_eq!(frame.tasks, TasksByState::default());
        assert!(frame.activity.is_empty());
        // Without the filter the same vault still reports everything.
        let all = snapshot(&cfg, false);
        assert_eq!(all.agents.len(), 2);
        assert_eq!(all.tasks.claimed.len(), 1);
        assert_eq!(all.activity.len(), 6);
    }

    #[test]
    fn an_empty_vault_renders_a_calm_empty_frame() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let frame = snapshot(&cfg, false);

        assert!(frame.agents.is_empty());
        assert_eq!(frame.tasks, TasksByState::default());
        assert!(frame.activity.is_empty());
        assert_eq!(frame.health.notes_native, 0);
        assert_eq!(frame.health.notes_foreign, 0);
        assert!(frame.health.dangling_links.is_empty());
        assert_eq!(frame.health.dangling_links_total, 0);
        assert_eq!(frame.health.stale_locks, 0);
        assert!(!frame.health.watcher_running);
        assert_eq!(frame.health.search_mode, "fallback");
    }

    #[test]
    fn one_corrupt_file_degrades_its_own_pane_and_not_the_frame() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        fixture(dir.path());
        let before = snapshot(&cfg, false);
        // The base frame is real before the corrupt files land, so the equality below is
        // not vacuously true.
        assert_eq!(before.agents.len(), 2);
        assert_eq!(before.tasks.claimed.len(), 1);
        assert_eq!(before.activity.len(), 6);

        fs::write(
            dir.path().join("notes/n-bad.md"),
            "---\ntitle: [oops\n---\n\nx",
        )
        .unwrap();
        fs::write(
            dir.path().join("tasks/open/t-bad.md"),
            "---\nid: t-bad\nstatus: [oops\n---\n\nx",
        )
        .unwrap();
        let after = snapshot(&cfg, false);

        assert_eq!(
            after, before,
            "a corrupt file must not move any other number"
        );
    }

    // ------------------------------------------------------------------------------------
    // the terminal shell: every part of the loop that needs no real terminal
    // ------------------------------------------------------------------------------------

    /// The chrome as text, at the default tick.
    fn chrome_text(state: &DashState) -> String {
        format!(
            "{} | {}",
            facts(state, Duration::from_secs(2)),
            chrome(state)
        )
    }

    /// One pane's rendered rows as text. The render mapping has no pixel tests, so this is
    /// what the tests below assert on.
    fn pane_text(frame: &DashFrame, pane: usize) -> String {
        let state = DashState {
            frame: frame.clone(),
            ..DashState::default()
        };
        pane_lines(&state, pane, 60)
            .iter()
            .map(Line::to_string)
            .collect::<Vec<String>>()
            .join("\n")
    }

    fn agent(identity: &str) -> AgentRow {
        AgentRow {
            identity: identity.to_string(),
            ..AgentRow::default()
        }
    }

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    /// The headless stand-in for the real terminal: records what the loop asked of it.
    #[derive(Default)]
    struct RecordingSession {
        log: Rc<RefCell<Vec<String>>>,
    }

    impl Session for RecordingSession {
        fn draw(&mut self, state: &DashState, _interval: Duration) -> std::io::Result<()> {
            self.log
                .borrow_mut()
                .push(format!("draw mine={}", state.mine));
            Ok(())
        }

        fn restore(&mut self) {
            self.log.borrow_mut().push("restore".to_string());
        }
    }

    /// The refresh seam: one scripted outcome per call, the last one repeating.
    struct ScriptedSource {
        outcomes: Vec<std::result::Result<DashFrame, String>>,
        calls: usize,
    }

    impl FrameSource for ScriptedSource {
        fn read(&mut self, _mine: bool) -> std::result::Result<DashFrame, String> {
            let index = self.calls.min(self.outcomes.len().saturating_sub(1));
            self.calls += 1;
            self.outcomes
                .get(index)
                .cloned()
                .unwrap_or_else(|| Ok(DashFrame::default()))
        }
    }

    #[test]
    fn the_tty_gate_needs_a_terminal_on_both_streams() {
        assert!(terminal_gate(true, true).is_ok());
        for (stdin_tty, stdout_tty) in [(false, false), (false, true), (true, false)] {
            let error = terminal_gate(stdin_tty, stdout_tty).unwrap_err();
            assert_eq!(error.code(), 2);
            assert_eq!(error.to_string(), "dashboard needs a terminal");
        }
    }

    #[test]
    fn the_key_map_is_the_whole_of_r3() {
        let plain = KeyModifiers::NONE;
        assert_eq!(action_for(press(KeyCode::Char('q'), plain)), Action::Quit);
        assert_eq!(
            action_for(press(KeyCode::Char('r'), plain)),
            Action::Refresh
        );
        assert_eq!(
            action_for(press(KeyCode::Char('m'), plain)),
            Action::ToggleMine
        );
        assert_eq!(action_for(press(KeyCode::Tab, plain)), Action::FocusNext);
        assert_eq!(action_for(press(KeyCode::Up, plain)), Action::ScrollUp);
        assert_eq!(action_for(press(KeyCode::Down, plain)), Action::ScrollDown);
        // Ctrl-C arrives as a key event in raw mode, never as a signal.
        assert_eq!(
            action_for(press(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Action::Quit
        );
        // A plain `c` is not Ctrl-C.
        assert_eq!(action_for(press(KeyCode::Char('c'), plain)), Action::Ignore);
        // v1 is read-only: no other key claims, edits, deletes or leaves the screen.
        for code in [
            KeyCode::Enter,
            KeyCode::Esc,
            KeyCode::Char('d'),
            KeyCode::Char('x'),
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::PageDown,
            KeyCode::Backspace,
        ] {
            assert_eq!(action_for(press(code, plain)), Action::Ignore, "{code:?}");
        }
        // A Windows Release event beside the Press is not a second action.
        let mut release = press(KeyCode::Char('q'), plain);
        release.kind = KeyEventKind::Release;
        assert_eq!(action_for(release), Action::Ignore);
    }

    #[test]
    fn r_refreshes_at_once_and_m_changes_what_the_next_frame_holds() {
        let mut state = DashState::default();
        assert_eq!(apply_action(&mut state, Action::Refresh), Effect::Refresh);
        assert_eq!(apply_action(&mut state, Action::Quit), Effect::Quit);
        assert_eq!(apply_action(&mut state, Action::Ignore), Effect::Idle);

        // `m` flips the filter and re-reads, so the panes change in the same tick.
        assert_eq!(
            apply_action(&mut state, Action::ToggleMine),
            Effect::Refresh
        );
        assert!(state.mine);
        assert_eq!(
            apply_action(&mut state, Action::ToggleMine),
            Effect::Refresh
        );
        assert!(!state.mine);
    }

    #[test]
    fn the_chrome_carries_the_tick_the_mine_badge_the_clock_and_the_focus() {
        let state = DashState {
            refreshed_at: Some("09:41:07".to_string()),
            ..DashState::default()
        };
        let text = chrome_text(&state);
        assert!(text.contains(" 2s |"), "{text}");
        assert!(text.contains("mine:off"), "{text}");
        assert!(text.contains("refreshed 09:41:07 UTC"), "{text}");
        assert!(text.contains("focus Tasks"), "{text}");
        assert!(text.contains("q quit"), "{text}");

        // The badge follows the filter, so the mine state is visible in the chrome.
        let on = DashState {
            mine: true,
            ..state.clone()
        };
        assert!(chrome_text(&on).contains("mine:on"), "{}", chrome_text(&on));
        assert!(!chrome_text(&on).contains("mine:off"));
    }

    #[test]
    fn tab_cycles_the_focus_and_the_arrows_scroll_only_the_focused_pane() {
        let mut state = DashState {
            frame: DashFrame {
                agents: vec![agent("alice"), agent("bob")],
                ..DashFrame::default()
            },
            ..DashState::default()
        };
        assert_eq!(apply_action(&mut state, Action::FocusNext), Effect::Idle);
        assert_eq!(state.focus, 1);
        // Tab cycles through the four panes and never leaves them.
        for _ in 0..PANE_TITLES.len() {
            apply_action(&mut state, Action::FocusNext);
        }
        assert_eq!(state.focus, 1);

        // The tasks pane is empty: there is nothing to scroll past.
        state.focus = 0;
        apply_action(&mut state, Action::ScrollDown);
        assert_eq!(state.scroll[0], 0);

        // The arrows move the focused pane only, and stop at its last row.
        state.focus = 1;
        apply_action(&mut state, Action::ScrollDown);
        assert_eq!(state.scroll[1], 1);
        assert_eq!(state.scroll[0], 0);
        apply_action(&mut state, Action::ScrollDown);
        assert_eq!(state.scroll[1], 1, "two rows: one scroll and no further");
        apply_action(&mut state, Action::ScrollUp);
        assert_eq!(state.scroll[1], 0);
        apply_action(&mut state, Action::ScrollUp);
        assert_eq!(state.scroll[1], 0);
    }

    #[test]
    fn a_failed_refresh_keeps_the_last_good_frame_and_dims_a_status_line() {
        let first = DashFrame {
            agents: vec![agent("alice")],
            ..DashFrame::default()
        };
        let second = DashFrame {
            agents: vec![agent("alice"), agent("bob")],
            ..DashFrame::default()
        };
        let mut source = ScriptedSource {
            outcomes: vec![
                Ok(first.clone()),
                Err("a pane could not be read".to_string()),
                Ok(second.clone()),
            ],
            calls: 0,
        };
        let mut state = DashState::default();

        // The first read lands: frame in, clock stamped, no status line.
        let outcome = source.read(state.mine);
        apply_refresh(&mut state, outcome, "10:00:00".to_string());
        assert_eq!(state.frame, first);
        assert_eq!(state.refreshed_at.as_deref(), Some("10:00:00"));
        assert_eq!(state.status, None);

        // The failed read keeps the last good frame and says so — never a crash.
        let outcome = source.read(state.mine);
        apply_refresh(&mut state, outcome, "10:00:02".to_string());
        assert_eq!(state.frame, first, "the previous frame stays on screen");
        assert_eq!(state.refreshed_at.as_deref(), Some("10:00:00"));
        assert_eq!(
            state.status.as_deref(),
            Some("refresh failed: a pane could not be read")
        );

        // The next good read replaces the frame and clears the status line.
        let outcome = source.read(state.mine);
        apply_refresh(&mut state, outcome, "10:00:04".to_string());
        assert_eq!(state.frame, second);
        assert_eq!(state.refreshed_at.as_deref(), Some("10:00:04"));
        assert_eq!(state.status, None);
    }

    #[test]
    fn the_drop_guard_restores_the_terminal() {
        let session = RecordingSession::default();
        let log = Rc::clone(&session.log);
        {
            let mut guard = SessionGuard::new(session);
            guard
                .session()
                .draw(&DashState::default(), Duration::from_secs(2))
                .unwrap();
            assert_eq!(log.borrow().as_slice(), ["draw mine=false"]);
        }
        // Leaving the scope restored the terminal — the one exit path the guard owns.
        assert_eq!(log.borrow().as_slice(), ["draw mine=false", "restore"]);
    }

    #[test]
    fn the_frame_draws_into_a_terminal_buffer() {
        // Not a pixel test: it only proves the whole mapping runs — every pane, the chrome
        // and the status line — and lands on a real buffer without failing.
        let state = DashState {
            refreshed_at: Some("09:41:07".to_string()),
            status: Some("refresh failed: a pane could not be read".to_string()),
            ..DashState::default()
        };
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| draw_ui(frame, &state, Duration::from_secs(2)))
            .unwrap();

        let buffer = terminal.backend().buffer();
        let width = buffer.area.width as usize;
        let mut rendered = String::new();
        for (index, cell) in buffer.content.iter().enumerate() {
            if index > 0 && index % width == 0 {
                rendered.push('\n');
            }
            rendered.push_str(cell.symbol());
        }
        for expected in [
            "Agents",
            "Tasks",
            "Recent",
            "Vault",
            "no agents yet",
            "mine:off",
            "2s",
            "refresh failed: a pane could not be read",
        ] {
            assert!(
                rendered.contains(expected),
                "{expected} missing:\n{rendered}"
            );
        }
    }

    #[test]
    fn an_empty_vault_renders_the_four_calm_empty_states() {
        let frame = DashFrame::default();
        for (pane, expected) in [
            (0, "no tasks — all clear"),
            (1, "no agents yet"),
            (2, "no recent activity"),
            (3, "healthy"),
        ] {
            let text = pane_text(&frame, pane);
            assert!(text.contains(expected), "pane {pane}: {text}");
        }
    }

    #[test]
    fn the_panes_render_the_frame_they_are_given() {
        let mtime = 1_772_000_000.0;
        let clock = clock_of(mtime);
        let frame = DashFrame {
            agents: vec![AgentRow {
                identity: "alice".to_string(),
                owns_open: 2,
                claimed: 1,
                stale_claims: 0,
                notes_owned: 0,
                notes_claimed: 0,
                needs_you: false,
            }],
            tasks: TasksByState {
                ready: vec![TaskRow {
                    id: "t-A".to_string(),
                    title: "Ready work".to_string(),
                    claimed_by: None,
                }],
                blocked: vec![TaskRow {
                    id: "t-B".to_string(),
                    title: "Blocked work".to_string(),
                    claimed_by: None,
                }],
                claimed: vec![TaskRow {
                    id: "t-C".to_string(),
                    title: "Claimed work".to_string(),
                    claimed_by: Some("alice".to_string()),
                }],
                waiting: vec![],
            },
            activity: vec![ActivityRow {
                id: "n-1".to_string(),
                kind: "note".to_string(),
                title: "A note".to_string(),
                owner: Some("alice".to_string()),
                claimed_by: None,
                path: "/vault/n-1.md".to_string(),
                mtime_seconds: mtime,
                outcome: "edited".to_string(),
            }],
            health: HealthSummary {
                notes_native: 2,
                notes_foreign: 1,
                dangling_links: vec!["Missing Page".to_string()],
                dangling_links_total: 1,
                stale_locks: 0,
                watcher_running: true,
                watcher_pid: Some(42),
                search_mode: "indexed".to_string(),
                search_reason: None,
            },
        };

        let agents = pane_text(&frame, 1);
        assert!(agents.contains("alice"), "{agents}");
        assert!(agents.contains("1 claimed, 2 open"), "{agents}");

        let tasks = pane_text(&frame, 0);
        for expected in ["ready", "t-A", "Ready work", "blocked", "t-B", "alice"] {
            assert!(tasks.contains(expected), "{expected} missing from {tasks}");
        }

        let activity = pane_text(&frame, 2);
        assert!(activity.contains(&clock), "{activity}");
        assert!(
            activity.contains("A note") && activity.contains("edited"),
            "{activity}"
        );

        let health = pane_text(&frame, 3);
        for expected in [
            "2 shards-native, 1 foreign",
            "1 dangling",
            "Missing Page",
            "running (pid 42)",
            "indexed",
        ] {
            assert!(
                health.contains(expected),
                "{expected} missing from {health}"
            );
        }
        assert!(
            !health.contains("healthy"),
            "findings are on screen: {health}"
        );
    }

    #[test]
    fn a_tagged_open_task_makes_its_holder_need_you() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        fixture(dir.path());
        let path = dir.path().join("tasks/open/t-claimed.md");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("tags: []", "tags: [needs-input]")).unwrap();
        let frame = snapshot(&cfg, false);

        let waiting: Vec<&str> = frame
            .agents
            .iter()
            .filter(|a| a.needs_you)
            .map(|a| a.identity.as_str())
            .collect();
        assert_eq!(waiting, ["alice"]);
        assert!(pane_text(&frame, 1).contains("needs you"));

        let mut mine = cfg.clone();
        mine.core.me = Some("alice".to_string());
        assert!(snapshot(&mine, false).agents.iter().all(|a| !a.needs_you));

        // With no `[core].me`, the acting identity is `you` and does not need you either.
        let acting = cfg.with_agent(Some("alice"));
        assert!(snapshot(&acting, false).agents.iter().all(|a| !a.needs_you));
    }

    /// The drawn screen as text, and the foreground of the first cell of `needle`.
    fn screen(state: &DashState, needle: &str) -> (String, Color) {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(90, 20)).unwrap();
        terminal
            .draw(|frame| draw_ui(frame, state, Duration::from_secs(2)))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let width = usize::from(buffer.area.width);
        let cells: Vec<&str> = buffer.content.iter().map(|c| c.symbol()).collect();
        let text: Vec<String> = cells.chunks(width).map(|row| row.concat()).collect();
        let first: String = needle.chars().take(1).collect();
        let at = (0..cells.len())
            .find(|&i| cells[i] == first && cells[i..].concat().starts_with(needle))
            .unwrap();
        (text.join("\n"), buffer.content[at].fg)
    }

    #[test]
    fn the_header_draws_the_small_mark_only_where_it_may() {
        let theme = Theme {
            colour: true,
            depth: Depth::Truecolor,
            mark: true,
        };
        let state = DashState {
            theme,
            vault: "~/vault".to_string(),
            ..DashState::default()
        };
        let (text, piece) = screen(&state, "▐▙");
        assert!(text.contains("███▌▐▙"), "{text}");
        assert_eq!(piece, Color::Rgb(217, 95, 45));
        assert_eq!(screen(&state, "Tasks").1, Color::Reset);
        for border in ["│", "┌", "─"] {
            assert!(!text.contains(border), "no boxes: {text}");
        }

        // NO_COLOR keeps the shape in the foreground colour.
        let plain = DashState {
            theme: Theme {
                colour: false,
                ..theme
            },
            ..state.clone()
        };
        assert_eq!(screen(&plain, "▐▙").1, Color::Reset);
        assert_eq!(screen(&plain, "Tasks").1, Color::Reset);

        let bare = DashState {
            theme: Theme {
                mark: false,
                ..theme
            },
            ..state
        };
        assert!(!screen(&bare, "shards").0.contains("▐▙"));
    }

    #[test]
    fn your_own_rows_read_you() {
        let state = DashState {
            me: Some("ada".to_string()),
            frame: DashFrame {
                agents: vec![agent("ada")],
                ..DashFrame::default()
            },
            ..DashState::default()
        };
        let rows = pane_lines(&state, 1, 30);
        assert_eq!(rows[0].to_string(), format!("you{}idle", " ".repeat(23)));
        // Bold and no hue sets it apart at every depth, with colour or without.
        assert_eq!(rows[0].spans[0].style, bold_style());
    }

    #[test]
    fn the_focused_pane_title_is_underlined_with_or_without_colour() {
        for colour in [true, false] {
            let state = DashState {
                theme: Theme {
                    colour,
                    depth: Depth::Ansi16,
                    mark: false,
                },
                ..DashState::default()
            };
            let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
            terminal
                .draw(|frame| draw_ui(frame, &state, Duration::from_secs(2)))
                .unwrap();
            let underlined: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .filter(|cell| cell.modifier.contains(Modifier::UNDERLINED))
                .map(|cell| cell.symbol())
                .collect();
            assert_eq!(underlined, "Tasks", "colour: {colour}");
        }
    }

    #[test]
    fn owning_a_waiting_task_without_holding_it_does_not_need_you() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        task(dir.path(), "t-free", "Unclaimed", "open", "bob", None, &[]);
        let path = dir.path().join("tasks/open/t-free.md");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("tags: []", "tags: [needs-input]")).unwrap();
        assert!(snapshot(&cfg, false).agents.iter().all(|a| !a.needs_you));
    }

    #[test]
    fn each_recent_row_says_what_happened() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        task(dir.path(), "t-open", "Open", "open", "bob", None, &[]);
        task(
            dir.path(),
            "t-held",
            "Held",
            "claimed",
            "bob",
            Some("bob"),
            &[],
        );
        for (id, status) in [("t-done", "done"), ("t-cut", "cancelled")] {
            task(dir.path(), id, status, status, "bob", None, &[]);
            let from = dir.path().join(format!("tasks/open/{id}.md"));
            let to = dir.path().join(format!("tasks/done/{id}.md"));
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::rename(from, to).unwrap();
        }
        let mut outcomes: Vec<(String, String)> = snapshot(&cfg, false)
            .activity
            .into_iter()
            .map(|row| (row.id, row.outcome))
            .collect();
        outcomes.sort();
        let expected = [
            ("t-cut", "cancelled"),
            ("t-done", "finished"),
            ("t-held", "claimed"),
            ("t-open", "edited"),
        ]
        .map(|(id, word)| (id.to_string(), word.to_string()));
        assert_eq!(outcomes, expected);
    }

    #[test]
    fn several_waiting_agents_are_counted_in_the_title_once() {
        let waiting = |identity: &str| AgentRow {
            needs_you: true,
            ..agent(identity)
        };
        let state = DashState {
            theme: Theme {
                colour: true,
                depth: Depth::Truecolor,
                mark: false,
            },
            frame: DashFrame {
                agents: vec![waiting("flights-agent"), waiting("ops-agent")],
                ..DashFrame::default()
            },
            ..DashState::default()
        };
        assert_eq!(screen(&state, "2 need you").1, Color::Rgb(217, 95, 45));
        assert_eq!(screen(&state, "needs you").1, Color::Reset);
    }

    #[test]
    fn a_failed_refresh_is_carnelian_only_when_no_agent_is() {
        let mut state = DashState {
            theme: Theme {
                colour: true,
                depth: Depth::Truecolor,
                mark: false,
            },
            status: Some("refresh failed: x".to_string()),
            ..DashState::default()
        };
        let carnelian = Color::Rgb(217, 95, 45);
        assert_eq!(screen(&state, "refresh failed").1, carnelian);
        state.frame.agents = vec![AgentRow {
            needs_you: true,
            ..agent("ops-agent")
        }];
        assert_eq!(screen(&state, "refresh failed").1, Color::Reset);
    }

    #[test]
    fn a_claimed_and_blocked_task_is_listed_once_as_blocked() {
        let row = TaskRow {
            id: "t-1".to_string(),
            title: "Stuck".to_string(),
            claimed_by: Some("alice".to_string()),
        };
        let frame = DashFrame {
            tasks: TasksByState {
                ready: vec![],
                blocked: vec![row.clone()],
                claimed: vec![row],
                waiting: vec![],
            },
            ..DashFrame::default()
        };
        let text = pane_text(&frame, 0);
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.ends_with("blocked"), "{text}");

        // Stuck work is not counted as in progress.
        let state = DashState {
            frame,
            ..DashState::default()
        };
        assert!(screen(&state, "shards").0.contains("0 working, 0 ready"));
        assert_eq!(pane_rows(&state, 0), 1);
    }

    #[test]
    fn a_narrow_agents_pane_keeps_the_name_and_drops_the_last_counts() {
        let state = DashState {
            frame: DashFrame {
                agents: vec![AgentRow {
                    claimed: 1,
                    stale_claims: 1,
                    owns_open: 2,
                    notes_owned: 3,
                    ..agent("flights-agent")
                }],
                ..DashFrame::default()
            },
            ..DashState::default()
        };
        let line = pane_lines(&state, 1, 38)[0].to_string();
        assert!(line.starts_with("flights-agent "), "{line}");
        assert!(line.ends_with("1 claimed, 1 stale"), "{line}");
    }

    #[test]
    fn a_wide_title_is_cut_by_cells_and_the_word_stays() {
        let line = ends(
            vec![Span::raw("t-1  "), Span::raw("漢字漢字漢字漢字漢字")],
            Span::raw("ready"),
            20,
        );
        assert_eq!(line.width(), 20, "{line}");
        assert!(line.to_string().ends_with("… ready"), "{line}");
    }

    #[test]
    fn an_emoji_title_is_cut_by_what_it_draws() {
        let line = ends(
            vec![Span::raw("t-1  "), Span::raw("\u{2764}\u{fe0f}".repeat(30))],
            Span::raw("ops-agent"),
            40,
        );
        assert_eq!(line.width(), 40, "{line}");
        assert!(line.to_string().ends_with("… ops-agent"), "{line}");
    }

    #[test]
    fn a_narrow_line_cuts_the_right_side_before_the_label_vanishes() {
        let line = ends(
            vec![Span::raw("shards")],
            Span::raw("mine:off · refreshed 09:41:07 UTC · 2s"),
            31,
        );
        assert!(line.to_string().starts_with("shards mine:off"), "{line}");
        assert_eq!(line.width(), 31);
        let row = ends(vec![Span::raw("links")], Span::raw("x".repeat(40)), 20);
        assert!(row.to_string().starts_with("links x"), "{row}");
    }

    #[test]
    fn a_released_task_that_waits_says_needs_you_on_its_row() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        task(
            dir.path(),
            "t-free",
            "Which fare source",
            "open",
            "bob",
            None,
            &[],
        );
        task(dir.path(), "t-idle", "Other work", "open", "bob", None, &[]);
        let path = dir.path().join("tasks/open/t-free.md");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("tags: []", "tags: [needs-input]")).unwrap();
        let mut state = DashState {
            theme: Theme {
                colour: true,
                depth: Depth::Truecolor,
                mark: false,
            },
            frame: snapshot(&cfg, false),
            ..DashState::default()
        };
        let first = pane_lines(&state, 0, 60)[0].to_string();
        assert!(
            first.starts_with("t-free") && first.ends_with("needs you"),
            "{first}"
        );
        let carnelian = Color::Rgb(217, 95, 45);
        assert_eq!(screen(&state, "needs you").1, carnelian);

        // A second signal: the title says it once and the rows go quiet.
        state.frame.agents[0].needs_you = true;
        assert_eq!(screen(&state, "2 need you").1, carnelian);
        // A released task is among them, so the Tasks title carries the count.
        let title = screen(&state, "2 need you").0;
        let line = title.lines().find(|l| l.contains("2 need you")).unwrap();
        assert!(line.starts_with("Tasks"), "{line}");
        assert_eq!(screen(&state, "needs you").1, Color::Reset);
    }

    #[test]
    fn sixteen_colours_are_written_as_plain_sgr_codes() {
        let mut screen = Screen {
            out: Vec::new(),
            frame: Vec::new(),
            sixteen: true,
        };
        for colour in [
            crossterm::style::Color::DarkYellow,
            crossterm::style::Color::DarkGreen,
            crossterm::style::Color::Grey,
            crossterm::style::Color::DarkGrey,
        ] {
            execute!(screen, crossterm::style::SetForegroundColor(colour)).unwrap();
        }
        assert_eq!(
            String::from_utf8_lossy(&screen.out),
            "\x1b[33m\x1b[32m\x1b[37m\x1b[90m"
        );
    }

    #[test]
    fn needs_you_is_never_cut_in_a_narrow_pane() {
        let state = DashState {
            frame: DashFrame {
                agents: vec![AgentRow {
                    needs_you: true,
                    ..agent("flights-agent")
                }],
                ..DashFrame::default()
            },
            ..DashState::default()
        };
        // A 40-column screen gives each pane about this much.
        for width in [18, 19, 12] {
            let row = pane_lines(&state, 1, width)[0].to_string();
            assert!(row.ends_with(" needs you"), "{width}: {row}");
            assert_eq!(Span::raw(row.as_str()).width(), width, "{row}");
        }
    }

    #[test]
    fn a_waiting_agent_is_listed_first_so_it_stays_on_screen() {
        let mut agents: Vec<AgentRow> = (0..20).map(|i| agent(&format!("a{i:02}"))).collect();
        agents.push(AgentRow {
            needs_you: true,
            ..agent("zed")
        });
        let state = DashState {
            frame: DashFrame {
                agents,
                ..DashFrame::default()
            },
            ..DashState::default()
        };
        assert!(screen(&state, "needs you").0.contains("zed"));
    }

    #[test]
    fn a_resting_recurring_task_that_waits_still_shows() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        task(
            dir.path(),
            "t-rest",
            "Weekly fare check",
            "open",
            "bob",
            None,
            &[],
        );
        let path = dir.path().join("tasks/open/t-rest.md");
        let text = fs::read_to_string(&path).unwrap().replace(
            "tags: []",
            "tags: [needs-input]\ndue: 2999-01-01\nrecur: FREQ=WEEKLY",
        );
        fs::write(&path, text).unwrap();
        let frame = snapshot(&cfg, false);
        assert!(frame.tasks.ready.is_empty(), "it rests");
        let rows = pane_text(&frame, 0);
        assert!(
            rows.starts_with("t-rest") && rows.ends_with("needs you"),
            "{rows}"
        );
    }

    #[test]
    fn a_long_title_is_cut_with_an_ellipsis_and_the_word_stays() {
        let line = ends(
            vec![Span::raw("t-1  "), Span::raw("A very long title")],
            Span::raw("ready"),
            20,
        );
        assert_eq!(line.to_string(), "t-1  A very l… ready");
    }
}
