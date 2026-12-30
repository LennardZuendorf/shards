//! The complete clap tree. Frozen after phase 0 — no implementation agent edits this file.
//!
//! Every command, subcommand, positional, flag, default and help string lives here; each verb
//! file only implements `run`. `--json`/`--quiet` are declared on the root *and* on every
//! non-admin subcommand, then merged by [`crate::ctx::Ctx::coalesce`] (the R6 flag contract).

pub mod admin;
pub mod agent;
pub mod asset;
pub mod daemon_capabilities;
pub mod daemon_request;
pub mod dashboard;
pub mod forward;
pub mod install;
pub mod lens;
pub mod mark;
pub mod memory;
pub mod note;
pub mod out;
mod presentation;
pub mod scratch;
pub mod search;
pub mod sync;
pub mod task;
pub mod task_dep;
pub mod todoist;
pub mod watch;

pub use crate::{globals, style};

use std::path::PathBuf;

use clap::builder::Styles;
use clap::{Args, Parser, Subcommand};

use crate::ctx::Ctx;
use crate::error::Result;

/// The root help line: five spaces over one folder, the shape the surface actually has.
pub const ROOT_ABOUT: &str =
    "Five spaces over one shared Markdown folder — notes and memories recall, tasks coordinate, scratch and assets hold the working surface.";

const OWNER_WRITE_HELP: &str =
    "Owner identity (checked against [tasks].collections and [[members]] when that roster is non-empty).";
const OWNER_FILTER_HELP: &str = "Filter by exact owner.";
const TAGS_CSV_HELP: &str = "Comma-separated tags.";
const TAGS_FILTER_HELP: &str = "Comma-separated tag filter (AND).";
const ANY_TAG_HELP: &str = "Switch --tags to OR semantics.";
const LIMIT_HELP: &str = "Cap the number of results.";
const SECTION_HELP: &str = "Append under this '## section', creating it when absent.";
const TIMESTAMP_HELP: &str = "Prefix the appended block with an attribution stamp.";
const FORCE_DELETE_HELP: &str = "Delete without the confirmation prompt.";
const SPACE_HELP: &str = "Comma-separated spaces to read (default: [search].spaces).";
/// `recent-activity`, `project` and `session-start` read notes and tasks, not `[search].spaces`.
const LENS_SPACE_HELP: &str = "Comma-separated spaces to read (default: notes, tasks).";
/// `build-context` and `graph` walk notes, tasks and memories.
const CONTEXT_SPACE_HELP: &str =
    "Comma-separated spaces to read (default: notes, tasks, memories).";
/// `watch` reconciles and indexes every enabled space, not the search corpus.
const WATCH_SPACE_HELP: &str = "Comma-separated spaces to watch (default: every enabled space).";

/// A score floor clap accepts: a finite `f64`.
///
/// `NaN` disables the floor entirely, because every comparison against it is false, and
/// `init --threshold nan` renders Rust's `NaN` into the config, which TOML then refuses to
/// parse — one flag leaving a config no shards command can read. An infinity is a floor no
/// score can clear. All three are rejected here, once, for every `--threshold` in the
/// surface.
fn finite_score(raw: &str) -> std::result::Result<f64, String> {
    let value: f64 = raw
        .parse()
        .map_err(|_| format!("invalid float literal: '{raw}'"))?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("expected a finite number, got '{raw}'"))
    }
}

/// `--json` / `--quiet`, redeclared on every non-admin subcommand.
#[derive(Args, Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct OutFlags {
    /// Machine-readable JSON output.
    #[arg(long, help = "Machine-readable JSON output.")]
    pub json: bool,
    /// IDs only; suppress stderr notes.
    #[arg(long, help = "IDs only; suppress stderr notes.")]
    pub quiet: bool,
}

/// `shards` — the root command.
#[derive(Parser, Debug)]
#[command(
    name = "shards",
    about = ROOT_ABOUT,
    styles = clap_styles(),
    disable_version_flag = true,
    disable_help_subcommand = true,
    subcommand_required = false,
    arg_required_else_help = false
)]
pub struct Cli {
    #[arg(long, help = "Show version and exit.")]
    pub version: bool,
    #[arg(long, global = true, help = "Machine-readable JSON output.")]
    pub json: bool,
    #[arg(long, global = true, help = "IDs only; suppress stderr notes.")]
    pub quiet: bool,
    // Deliberately NOT `global = true`: four verbs declare their own `--owner` (a
    // reassignment), and a global argument would fold the root spelling into that field,
    // reassigning on `shards --owner alice memory update X`. Placement is documented in
    // docs/cli-reference.md and pinned by `owner_is_accepted_before_the_command_name_only`.
    #[arg(long, value_name = "TEXT", help = "Act as this agent identity.")]
    pub owner: Option<String>,
    #[arg(long, global = true, help = "Filter to owner or claimed_by == me.")]
    pub mine: bool,
    #[arg(
        long,
        value_name = "PATH",
        help = "Config file to read (above $SHARDS_CONFIG_PATH)."
    )]
    pub config: Option<PathBuf>,
    #[arg(
        long,
        value_name = "PATH",
        help = "Vault folder to use (above $SHARDS_VAULT and [core].vault_path)."
    )]
    pub vault: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// The root command list, in fixed `--help` order.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Command {
    #[command(display_order = 1, about = "Capture knowledge as Markdown.")]
    Note(NoteArgs),
    #[command(display_order = 2, about = "Coordinate work as claimable task files.")]
    Task(TaskArgs),
    #[command(
        display_order = 3,
        about = "Recall across notes, tasks, memories and assets: ranked query, or a tag pull (--tags)."
    )]
    Search(SearchArgs),
    #[command(
        display_order = 4,
        about = "Remember what an agent learned about the operator or the fleet."
    )]
    Memory(MemoryArgs),
    #[command(
        display_order = 5,
        about = "Keep this session's working state, per agent."
    )]
    Scratch(ScratchArgs),
    #[command(
        display_order = 6,
        about = "Store files beside the vault, content-addressed."
    )]
    Asset(AssetArgs),
    #[command(
        display_order = 7,
        about = "Agent folders: list them, show their routines and tasks."
    )]
    Agent(AgentArgs),
    #[command(
        display_order = 7,
        about = "Write ~/.shards/config.toml (or $SHARDS_CONFIG_PATH); --force to overwrite."
    )]
    #[serde(skip)]
    Init(InitArgs),
    #[command(
        display_order = 8,
        about = "Report vault health (counts, freshness, links, locks)."
    )]
    Status(StatusArgs),
    #[command(
        display_order = 9,
        about = "Rebuild the search index (delegates to indexed)."
    )]
    Reindex(ReindexArgs),
    #[command(
        name = "recent-activity",
        display_order = 10,
        about = "List recent vault changes (newest first; --since, --mine)."
    )]
    RecentActivity(RecentActivityArgs),
    #[command(
        name = "build-context",
        display_order = 11,
        about = "Expand the related graph around a seed id (BFS to --depth)."
    )]
    BuildContext(BuildContextArgs),
    #[command(
        display_order = 12,
        about = "Query what's connected to a seed id (tree, or JSON nodes+edges)."
    )]
    Graph(GraphArgs),
    #[command(
        display_order = 13,
        about = "Show a project note and the tasks scoped to it (read-only lens)."
    )]
    Project(ProjectArgs),
    #[command(
        name = "session-start",
        display_order = 14,
        about = "Warm-start: my tasks + mentions of me + my memories + recent activity."
    )]
    SessionStart(SessionStartArgs),
    #[command(
        display_order = 15,
        about = "Watch the vault and keep the search index fresh (foreground)."
    )]
    Watch(WatchArgs),
    #[command(
        display_order = 16,
        about = "Live read-only dashboard over the vault (foreground; q quits)."
    )]
    Dashboard(DashboardArgs),
    #[command(
        display_order = 17,
        about = "Mirror Todoist into the tasks space; sync pushes allow-listed changes back."
    )]
    Todoist(TodoistArgs),
    #[command(
        display_order = 18,
        about = "Sync tasks with an always-on hub, so cloud agents see them."
    )]
    Sync(SyncArgs),
    #[command(display_order = 19, about = "Inspect and edit the shards config.")]
    Config(ConfigArgs),
    #[command(display_order = 20, about = "Print a shell completion script.")]
    #[serde(skip)]
    Completions(CompletionsArgs),
    #[command(display_order = 21, about = "Run the stdio MCP server.")]
    #[serde(skip)]
    Mcp(McpArgs),
    #[command(display_order = 22, about = "Manage the local vault daemon.")]
    #[serde(skip)]
    Daemon(DaemonArgs),
    #[command(
        display_order = 23,
        about = "Register Shards with Claude Code and Codex, or write its instructions into a folder."
    )]
    #[serde(skip)]
    Install(InstallArgs),
}

// ---------------------------------------------------------------------------------------
// note
// ---------------------------------------------------------------------------------------

/// `shards note`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct NoteArgs {
    #[command(subcommand)]
    pub sub: Option<NoteSub>,
}

/// `shards note …` in registration order.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum NoteSub {
    #[command(display_order = 1, about = "Create a note.")]
    New {
        #[arg(help = "Note title (a blank one is an error).")]
        title: String,
        #[arg(
            long = "type",
            default_value = "note",
            value_name = "TEXT",
            help = "Note type: note | log | decision | reference | project."
        )]
        note_type: String,
        #[arg(long, value_name = "TEXT", help = TAGS_CSV_HELP)]
        tags: Option<String>,
        #[arg(long, value_name = "TEXT", help = OWNER_WRITE_HELP)]
        owner: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Note body text.")]
        body: Option<String>,
        #[arg(long, value_name = "PATH", help = "Read the body from this file.")]
        file: Option<PathBuf>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 2,
        about = "Adopt existing Markdown: mint a shards id in place, in the notes space."
    )]
    Adopt {
        #[arg(
            value_name = "PATH",
            required = true,
            help = "Files to adopt: vault-relative or absolute."
        )]
        paths: Vec<PathBuf>,
        #[arg(long, value_name = "TEXT", help = OWNER_WRITE_HELP)]
        owner: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 3, about = "Append a block to a note's body.")]
    Append {
        #[arg(help = "Note id or title slug.")]
        target: String,
        #[arg(help = "Text to append.")]
        text: String,
        #[arg(long, value_name = "TEXT", help = SECTION_HELP)]
        section: Option<String>,
        #[arg(long, help = TIMESTAMP_HELP)]
        timestamp: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 4, about = "Update a note's tags, type or title.")]
    Update {
        #[arg(help = "Note id or title slug.")]
        target: String,
        #[arg(long, value_name = "TEXT", help = crate::domain::TAG_SPEC_SEMANTICS)]
        tags: Option<String>,
        #[arg(
            long = "type",
            value_name = "TEXT",
            help = "Move the note to this type's folder: note | log | decision | reference | project."
        )]
        new_type: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Rewrite the note title.")]
        title: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Set the owner: the long-term area.")]
        owner: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 5, about = "Read one note.")]
    Get {
        #[arg(help = "Note id or title slug.")]
        target: String,
        #[arg(long, help = "Print the whole body instead of a preview.")]
        full: bool,
        #[arg(long = "meta-only", help = "Print the metadata block only.")]
        meta_only: bool,
        #[arg(long, help = "Print the related ids instead of the note.")]
        related: bool,
        #[arg(
            long,
            help = "Also resolve non-shards Markdown by stem or relative path."
        )]
        foreign: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 6, about = "List notes.")]
    List {
        #[arg(long, value_name = "TEXT", help = TAGS_FILTER_HELP)]
        tags: Option<String>,
        #[arg(long = "any-tag", help = ANY_TAG_HELP)]
        any_tag: bool,
        #[arg(long, value_name = "TEXT", help = OWNER_FILTER_HELP)]
        owner: Option<String>,
        #[arg(long, help = "Only notes I own or have claimed.")]
        mine: bool,
        #[arg(
            long = "type",
            value_name = "TEXT",
            help = "Filter by note type; a blank value is an error."
        )]
        note_type: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Recency: 7d or an ISO date.")]
        since: Option<String>,
        #[arg(
            long,
            default_value = "updated",
            value_name = "TEXT",
            help = "updated | created | title."
        )]
        sort: String,
        #[arg(long, default_value_t = 20, value_name = "INT", allow_negative_numbers = true, help = LIMIT_HELP)]
        limit: i64,
        #[arg(
            long,
            help = "Also list non-shards Markdown (id null, title from the first # H1)."
        )]
        foreign: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 7,
        about = "Claim a note (atomic test-and-set on claimed_by)."
    )]
    Claim {
        #[arg(help = "Note id or title slug.")]
        target: String,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 8, about = "Release a note claim.")]
    Release {
        #[arg(help = "Note id or title slug.")]
        target: String,
        #[arg(
            long,
            help = "Break another agent's claim (cooperation override, not auth)."
        )]
        force: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 9, about = "Delete a note.")]
    Delete {
        #[arg(help = "Note id or title slug.")]
        target: String,
        #[arg(long, help = FORCE_DELETE_HELP)]
        force: bool,
        #[command(flatten)]
        out: OutFlags,
    },
}

// ---------------------------------------------------------------------------------------
// task
// ---------------------------------------------------------------------------------------

const PRIORITY_HELP: &str = "Priority: urgent | high | normal | low.";
const DUE_HELP: &str = "Due date, YYYY-MM-DD or YYYY-MM-DDTHH:MM (floating local time).";
const DUE_UPDATE_HELP: &str = "Set the due date, YYYY-MM-DD or YYYY-MM-DDTHH:MM (\"\" clears).";
const DEADLINE_HELP: &str = "Hard deadline, YYYY-MM-DD (distinct from --due).";
const DEADLINE_UPDATE_HELP: &str = "Set the hard deadline, YYYY-MM-DD (\"\" clears).";
const RECUR_HELP: &str = "Repeat rule (RRULE subset): FREQ=DAILY|WEEKLY|MONTHLY|YEARLY, INTERVAL=n, BYDAY=MO,.. (weekly), BYMONTHDAY=1,-1 (monthly), BYMONTH=2;BYMONTHDAY=29 (yearly). Finishing advances due instead of closing.";
const RECUR_UPDATE_HELP: &str = "Set the repeat rule (RRULE subset, see task new) (\"\" clears).";
const RECUR_FROM_HELP: &str =
    "Advance a repeat from the due date (due, default) or from completion (completion).";
const RECUR_FROM_UPDATE_HELP: &str = "Set recur_from: due | completion (\"\" clears).";
const PARENT_HELP: &str = "Make this a subtask of an existing task id.";
const PARENT_UPDATE_HELP: &str = "Set the parent task id; no self or cycle (\"\" clears).";
const TASK_SECTION_HELP: &str = "Section inside the project (list header / board column).";
const TASK_SECTION_UPDATE_HELP: &str = "Set the section (\"\" clears).";
const ORDER_HELP: &str = "Manual rank within the parent/section (a number).";
const ORDER_UPDATE_HELP: &str = "Set the manual rank, a number (\"\" clears).";

/// `shards task`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct TaskArgs {
    #[command(subcommand)]
    pub sub: Option<TaskSub>,
}

/// `shards task …` in registration order.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum TaskSub {
    #[command(display_order = 1, about = "Create a task.")]
    New {
        #[arg(help = "Task title (a blank one is an error).")]
        title: String,
        #[arg(long, value_name = "TEXT", help = PRIORITY_HELP)]
        priority: Option<String>,
        #[arg(long, value_name = "TEXT", help = TAGS_CSV_HELP)]
        tags: Option<String>,
        #[arg(long, value_name = "TEXT", help = OWNER_WRITE_HELP)]
        owner: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Task body text.")]
        body: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Soft-link this task to a project note id."
        )]
        project: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Comma-separated task ids this blocks."
        )]
        blocks: Option<String>,
        #[arg(
            long = "blocked-by",
            value_name = "TEXT",
            help = "Comma-separated task ids blocking this."
        )]
        blocked_by: Option<String>,
        #[arg(long, value_name = "DATE", help = DUE_HELP)]
        due: Option<String>,
        #[arg(long, value_name = "DATE", help = DEADLINE_HELP)]
        deadline: Option<String>,
        #[arg(long, value_name = "RRULE", help = RECUR_HELP)]
        recur: Option<String>,
        #[arg(long = "recur-from", value_name = "TEXT", help = RECUR_FROM_HELP)]
        recur_from: Option<String>,
        #[arg(long, value_name = "ID", help = PARENT_HELP)]
        parent: Option<String>,
        #[arg(long, value_name = "TEXT", help = TASK_SECTION_HELP)]
        section: Option<String>,
        #[arg(long, value_name = "NUM", allow_negative_numbers = true, help = ORDER_HELP)]
        order: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 2, about = "Update a task's fields.")]
    Update {
        #[arg(help = "Task id.")]
        task_id: String,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Set the priority: urgent | high | normal | low (\"\" clears)."
        )]
        priority: Option<String>,
        #[arg(long, value_name = "TEXT", help = crate::domain::TAG_SPEC_SEMANTICS)]
        tags: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Rewrite the task title.")]
        title: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Set the project soft link (a project note id; \"\" clears)."
        )]
        project: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Reassign owner (checked against [tasks].collections and [[members]] when non-empty)."
        )]
        owner: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Replace the blocks list (comma-separated)."
        )]
        blocks: Option<String>,
        #[arg(
            long = "blocked-by",
            value_name = "TEXT",
            help = "Replace the blocked_by list (comma-separated)."
        )]
        blocked_by: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Only 'open': reopen a done or cancelled task (clears completed and any stale claim)."
        )]
        status: Option<String>,
        #[arg(long, value_name = "DATE", help = DUE_UPDATE_HELP)]
        due: Option<String>,
        #[arg(long, value_name = "DATE", help = DEADLINE_UPDATE_HELP)]
        deadline: Option<String>,
        #[arg(long, value_name = "RRULE", help = RECUR_UPDATE_HELP)]
        recur: Option<String>,
        #[arg(long = "recur-from", value_name = "TEXT", help = RECUR_FROM_UPDATE_HELP)]
        recur_from: Option<String>,
        #[arg(long, value_name = "ID", help = PARENT_UPDATE_HELP)]
        parent: Option<String>,
        #[arg(long, value_name = "TEXT", help = TASK_SECTION_UPDATE_HELP)]
        section: Option<String>,
        #[arg(long, value_name = "NUM", allow_negative_numbers = true, help = ORDER_UPDATE_HELP)]
        order: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 3, about = "Append a block to a task's body.")]
    Append {
        #[arg(help = "Task id.")]
        task_id: String,
        #[arg(help = "Text to append.")]
        text: String,
        #[arg(long, value_name = "TEXT", help = SECTION_HELP)]
        section: Option<String>,
        #[arg(long, help = TIMESTAMP_HELP)]
        timestamp: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 4,
        about = "Replace a task's description, refusing a stale write."
    )]
    SetBody {
        #[arg(help = "Task id.")]
        task_id: String,
        #[arg(help = "The new description (the managed line is re-emitted).")]
        text: String,
        #[arg(
            long,
            value_name = "HEX",
            help = "Refuse unless the description still hashes to this sha256 (from `task get --json`)."
        )]
        expect_sha256: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 5, about = "Claim a task (atomic test-and-set).")]
    Claim {
        #[arg(help = "Task id.")]
        task_id: String,
        #[arg(
            long,
            help = "Refuse to claim a task with an unsatisfied blocker, exit 5 (default: [tasks].strict)."
        )]
        strict: bool,
        #[arg(
            long = "no-strict",
            help = "Claim even when blocked, warning on stderr."
        )]
        no_strict: bool,
        #[arg(
            long,
            help = "Take over a claim left untouched for 2 days (a dead owner); a fresher claim still conflicts."
        )]
        takeover: bool,
        #[arg(
            long,
            help = "Harness holding the claim: claude-code, codex, opencode, other:<slug>. Needs --session."
        )]
        harness: Option<String>,
        #[arg(long, help = "Your session id; records the claim to it.")]
        session: Option<String>,
        #[arg(long, help = "Short plain-text display label. Needs --session.")]
        label: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 6, about = "Release a claim.")]
    Release {
        #[arg(help = "Task id.")]
        task_id: String,
        #[arg(
            long,
            help = "Break another agent's claim (cooperation override, not auth)."
        )]
        force: bool,
        #[arg(
            long,
            help = "Break a claim left untouched for 2 days and return the task to open; a fresher claim still conflicts. The audited alternative to --force."
        )]
        takeover: bool,
        #[arg(long, help = "Harness that holds the claim. Needs --session.")]
        harness: Option<String>,
        #[arg(long, help = "Session id the claim was made under.")]
        session: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Append this text via task append (e.g. why you're releasing)."
        )]
        note: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 7, about = "Finish a task.")]
    Finish {
        #[arg(help = "Task id.")]
        task_id: String,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Outcome text recorded under the ## Outcome section."
        )]
        outcome: Option<String>,
        #[arg(
            long,
            value_name = "DUE",
            help = "The due you saw (YYYY-MM-DD[THH:MM], \"\" for none). A recurring finish whose stored due differs writes nothing, so a retry cannot skip an occurrence."
        )]
        expected_due: Option<String>,
        #[arg(
            long = "final",
            help = "End a recurring series: finish for good (done, completed, ## Outcome, file in done/) instead of advancing due. No effect on a one-off task."
        )]
        r#final: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 8, about = "Cancel a task.")]
    Cancel {
        #[arg(help = "Task id.")]
        task_id: String,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Reason recorded under the ## Cancelled section."
        )]
        reason: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 9, about = "Read one task.")]
    Get {
        #[arg(help = "Task id.")]
        task_id: String,
        #[arg(long, help = "Print the whole body instead of a preview.")]
        full: bool,
        #[arg(long = "meta-only", help = "Print the metadata block only.")]
        meta_only: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 10,
        about = "List tasks.",
        long_about = "List tasks.\n\n\
            --ready and --blocked read the dependency graph once for the whole result set, not \
            once per row. --ready also leaves out resting work: a recurring task whose due date \
            is after today stays out of ready work until the day arrives, and out of `task next` \
            (R14). A resting task still appears in every other listing."
    )]
    List {
        #[arg(
            long,
            value_name = "TEXT",
            help = "Filter by status (comma-separated union, e.g. open,claimed): open | claimed | done | cancelled."
        )]
        status: Option<String>,
        #[arg(long, value_name = "TEXT", help = OWNER_FILTER_HELP)]
        owner: Option<String>,
        #[arg(long, help = "Only tasks I own or have claimed.")]
        mine: bool,
        #[arg(long, value_name = "TEXT", help = TAGS_FILTER_HELP)]
        tags: Option<String>,
        #[arg(long = "any-tag", help = ANY_TAG_HELP)]
        any_tag: bool,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Only tasks scoped to this project note id; a blank value is an error."
        )]
        project: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Recency floor: updated within <dur> (7d) or since an ISO date."
        )]
        since: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Recency ceiling: not updated within <dur> (2d) — the inverse of --since."
        )]
        stale: Option<String>,
        #[arg(
            long,
            help = "Only takeable work: status open and unclaimed (defaults --sort to priority)."
        )]
        available: bool,
        #[arg(
            long,
            help = "Only ready work: available and unblocked, excluding resting recurring tasks due after today (defaults --sort to priority)."
        )]
        ready: bool,
        #[arg(
            long,
            help = "Only open or claimed tasks with an unsatisfied blocker; resting recurring tasks still appear here."
        )]
        blocked: bool,
        #[arg(
            long = "due-before",
            value_name = "DATE",
            help = "Only tasks due strictly before this date (YYYY-MM-DD)."
        )]
        due_before: Option<String>,
        #[arg(
            long = "due-after",
            value_name = "DATE",
            help = "Only tasks due strictly after this date (YYYY-MM-DD)."
        )]
        due_after: Option<String>,
        #[arg(
            long,
            help = "Only tasks not done or cancelled whose due has passed (local time): a date before today, or a timed due earlier than now."
        )]
        overdue: bool,
        #[arg(long = "has-due", help = "Only tasks that have a due date.")]
        has_due: bool,
        #[arg(
            long,
            value_name = "ID",
            help = "Only direct subtasks of this task id, or none for tasks with no parent; a blank value is an error."
        )]
        parent: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Only tasks in this section (exact match), or none for tasks with no section."
        )]
        section: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "updated | created | title | priority | due | order (default: updated, or priority with --available)."
        )]
        sort: Option<String>,
        #[arg(long, default_value_t = 20, value_name = "INT", allow_negative_numbers = true, help = LIMIT_HELP)]
        limit: i64,
        #[arg(
            long,
            conflicts_with = "limit",
            help = "List every matching task instead of stopping at the default cap."
        )]
        all: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 11,
        about = "Delete a task — the file moves to the Trash.",
        long_about = "Delete a task — the file moves to the Trash, so a delete is recoverable.\n\n\
            Restore it with one move: on macOS `mv ~/.Trash/<file> <vault>/tasks/open/<id>.md`, \
            on Linux `mv ~/.local/share/Trash/files/<file> <vault>/tasks/open/<id>.md`. When no \
            system Trash is reachable the file moves to <vault>/.shards/trash/ instead and this \
            command names that path; SHARDS_TRASH=off refuses the delete instead."
    )]
    Delete {
        #[arg(help = "Task id.")]
        task_id: String,
        #[arg(long, help = FORCE_DELETE_HELP)]
        force: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 12, about = "Add blocking edges to a task.")]
    Block {
        #[arg(help = "Task id to block.")]
        task_id: String,
        #[arg(long, value_name = "TEXT", help = "Comma-separated blocker task ids.")]
        on: String,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 13, about = "Remove blocking edges from a task.")]
    Unblock {
        #[arg(help = "Task id to unblock.")]
        task_id: String,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Comma-separated blocker task ids to drop."
        )]
        on: Option<String>,
        #[arg(long, help = "Drop every blocker.")]
        all: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 14,
        about = "Pick the next ready task, optionally claiming it."
    )]
    Next {
        #[arg(long, help = "Claim the selected task in the same invocation.")]
        claim: bool,
        #[arg(
            long,
            help = "With --claim, exit 5 rather than skipping a blocked candidate."
        )]
        strict: bool,
        #[arg(long, help = "Only tasks I own or have claimed.")]
        mine: bool,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Only tasks scoped to this project note id; a blank value is an error."
        )]
        project: Option<String>,
        #[arg(long, value_name = "TEXT", help = TAGS_FILTER_HELP)]
        tags: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
}

// ---------------------------------------------------------------------------------------
// memory
// ---------------------------------------------------------------------------------------

/// `shards memory`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct MemoryArgs {
    #[command(subcommand)]
    pub sub: Option<MemorySub>,
}

/// `shards memory …` in registration order.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum MemorySub {
    #[command(display_order = 1, about = "Record a memory.")]
    New {
        #[arg(help = "Memory title (a blank one is an error).")]
        title: String,
        #[arg(
            long,
            default_value = "fact",
            value_name = "TEXT",
            help = "Memory kind: fact | preference | procedure | insight | episode."
        )]
        kind: String,
        #[arg(
            long,
            default_value = "shared",
            value_name = "TEXT",
            help = "Visibility: shared | private (a courtesy filter, never authorisation)."
        )]
        scope: String,
        #[arg(
            long,
            default_value_t = 3,
            value_name = "INT",
            help = "Importance 1..5."
        )]
        importance: i64,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Where this came from; free text, never interpreted."
        )]
        source: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Soft-link this memory to a project note id (no existence check); a blank value is an error."
        )]
        project: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Soft TTL: 7d, 12h, 2w or an ISO datetime."
        )]
        expires: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Mark this m- id superseded by the new memory; a blank value is an error."
        )]
        supersedes: Option<String>,
        #[arg(long, value_name = "TEXT", help = TAGS_CSV_HELP)]
        tags: Option<String>,
        #[arg(long, value_name = "TEXT", help = OWNER_WRITE_HELP)]
        owner: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Memory body text.")]
        body: Option<String>,
        #[arg(long, value_name = "PATH", help = "Read the body from this file.")]
        file: Option<PathBuf>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 2, about = "Append a block to a memory's body.")]
    Append {
        #[arg(help = "Memory id or title slug.")]
        target: String,
        #[arg(help = "Text to append.")]
        text: String,
        #[arg(long, value_name = "TEXT", help = SECTION_HELP)]
        section: Option<String>,
        #[arg(long, help = TIMESTAMP_HELP)]
        timestamp: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 3, about = "Update a memory's fields.")]
    Update {
        #[arg(help = "Memory id or title slug.")]
        target: String,
        #[arg(long, value_name = "TEXT", help = crate::domain::TAG_SPEC_SEMANTICS)]
        tags: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Rewrite the memory title.")]
        title: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Set the kind.")]
        kind: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Set the scope: shared | private.")]
        scope: Option<String>,
        #[arg(long, value_name = "INT", help = "Set importance 1..5.")]
        importance: Option<i64>,
        #[arg(long, value_name = "TEXT", help = "Set the source.")]
        source: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Set the project soft link (a project note id; no existence check; \"\" clears)."
        )]
        project: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Set the soft TTL (7d, an ISO datetime, or 'none' to clear)."
        )]
        expires: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Reassign owner (checked against [tasks].collections and [[members]] when non-empty)."
        )]
        owner: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 4, about = "Read one memory.")]
    Get {
        #[arg(help = "Memory id or title slug.")]
        target: String,
        #[arg(long, help = "Print the whole body instead of a preview.")]
        full: bool,
        #[arg(long = "meta-only", help = "Print the metadata block only.")]
        meta_only: bool,
        #[arg(long, help = "Print the related ids instead of the memory.")]
        related: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 5, about = "List memories.")]
    List {
        #[arg(
            long,
            value_name = "TEXT",
            help = "Filter by kind; a blank value is an error."
        )]
        kind: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Filter by scope; a blank value is an error."
        )]
        scope: Option<String>,
        #[arg(long, value_name = "TEXT", help = TAGS_FILTER_HELP)]
        tags: Option<String>,
        #[arg(long = "any-tag", help = ANY_TAG_HELP)]
        any_tag: bool,
        #[arg(long, value_name = "TEXT", help = OWNER_FILTER_HELP)]
        owner: Option<String>,
        #[arg(long, help = "Only memories I own.")]
        mine: bool,
        #[arg(
            long = "min-importance",
            value_name = "INT",
            help = "Keep importance >= N."
        )]
        min_importance: Option<i64>,
        #[arg(long, value_name = "TEXT", help = "Recency: 7d or an ISO date.")]
        since: Option<String>,
        #[arg(
            long = "include-expired",
            help = "Include memories past their soft TTL."
        )]
        include_expired: bool,
        #[arg(long = "include-superseded", help = "Include superseded memories.")]
        include_superseded: bool,
        #[arg(
            long,
            default_value = "updated",
            value_name = "TEXT",
            help = "updated | created | title | importance."
        )]
        sort: String,
        #[arg(long, default_value_t = 20, value_name = "INT", allow_negative_numbers = true, help = LIMIT_HELP)]
        limit: i64,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 6, about = "Recall memories relevant to a query.")]
    Recall {
        #[arg(help = "Query text.")]
        query: String,
        #[arg(long, value_name = "TEXT", help = "Filter by kind.")]
        kind: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Scope recall to one project's memories (id or slug)."
        )]
        project: Option<String>,
        #[arg(long, value_name = "TEXT", help = TAGS_FILTER_HELP)]
        tags: Option<String>,
        #[arg(long, value_name = "TEXT", help = OWNER_FILTER_HELP)]
        owner: Option<String>,
        #[arg(long, help = "Only memories I own.")]
        mine: bool,
        #[arg(
            long = "min-importance",
            value_name = "INT",
            help = "Keep importance >= N."
        )]
        min_importance: Option<i64>,
        #[arg(
            long,
            default_value_t = 10,
            value_name = "INT",
            allow_negative_numbers = true,
            help = "Cap the number of hits."
        )]
        limit: i64,
        #[arg(
            long,
            value_name = "FLOAT",
            value_parser = finite_score,
            help = "Min score to keep."
        )]
        threshold: Option<f64>,
        #[arg(
            long = "no-decay",
            help = "Drop the recency term from the ranking (audits)."
        )]
        no_decay: bool,
        #[arg(
            long = "include-expired",
            help = "Include memories past their soft TTL."
        )]
        include_expired: bool,
        #[arg(long = "meta-only", help = "Omit snippets from hits.")]
        meta_only: bool,
        #[arg(long, help = "Include the full Markdown body per hit.")]
        full: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 7, about = "Delete a memory.")]
    Forget {
        #[arg(help = "Memory id or title slug.", default_value = "")]
        target: String,
        #[arg(long, help = FORCE_DELETE_HELP)]
        force: bool,
        #[arg(long, help = "Forget every expired memory instead of one target.")]
        expired: bool,
        #[command(flatten)]
        out: OutFlags,
    },
}

// ---------------------------------------------------------------------------------------
// scratch
// ---------------------------------------------------------------------------------------

/// `shards agent`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct AgentArgs {
    #[command(subcommand)]
    pub sub: Option<AgentSub>,
}

/// `shards agent …` in registration order.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum AgentSub {
    #[command(display_order = 1, about = "List agent folders.")]
    List {
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 2,
        about = "Show an agent's files, routines and unfinished tasks."
    )]
    Show {
        #[arg(help = "Agent name (its folder name).")]
        name: String,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 3,
        about = "Create an agent folder, or add the standard files it lacks."
    )]
    New {
        #[arg(help = "Agent name: lowercase letters, digits and '-'.")]
        name: String,
        #[command(flatten)]
        out: OutFlags,
    },
}

/// `shards scratch`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct ScratchArgs {
    #[command(subcommand)]
    pub sub: Option<ScratchSub>,
}

/// `shards scratch …` in registration order.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum ScratchSub {
    #[command(
        display_order = 1,
        about = "Write a scratch file (whole-body overwrite)."
    )]
    Set {
        #[arg(help = "Scratch name (slugified; it is the address).")]
        name: String,
        #[arg(
            value_name = "-",
            allow_hyphen_values = true,
            help = "Pass '-' to read the body from stdin."
        )]
        source: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Scratch body text.")]
        body: Option<String>,
        #[arg(long, value_name = "PATH", help = "Read the body from this file.")]
        file: Option<PathBuf>,
        #[arg(long, value_name = "TEXT", help = "Address this agent's namespace.")]
        agent: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 2, about = "Append a block to a scratch file.")]
    Append {
        #[arg(help = "Scratch name.")]
        name: String,
        #[arg(help = "Text to append.")]
        text: String,
        #[arg(long, value_name = "TEXT", help = SECTION_HELP)]
        section: Option<String>,
        #[arg(long, help = TIMESTAMP_HELP)]
        timestamp: bool,
        #[arg(long, value_name = "TEXT", help = "Address this agent's namespace.")]
        agent: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 3, about = "Print a scratch body verbatim.")]
    Get {
        #[arg(help = "Scratch name.")]
        name: String,
        #[arg(long, value_name = "TEXT", help = "Address this agent's namespace.")]
        agent: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 4, about = "List scratch files.")]
    List {
        #[arg(long, value_name = "TEXT", help = "Address this agent's namespace.")]
        agent: Option<String>,
        #[arg(long = "all-agents", help = "List every agent's scratch files.")]
        all_agents: bool,
        #[arg(long, value_name = "TEXT", help = "Recency: 7d or an ISO date.")]
        since: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 5, about = "Delete a scratch file.")]
    Clear {
        #[arg(help = "Scratch name.")]
        name: String,
        #[arg(long, value_name = "TEXT", help = "Address this agent's namespace.")]
        agent: Option<String>,
        #[arg(long, help = FORCE_DELETE_HELP)]
        force: bool,
        #[command(flatten)]
        out: OutFlags,
    },
}

// ---------------------------------------------------------------------------------------
// asset
// ---------------------------------------------------------------------------------------

/// `shards asset`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct AssetArgs {
    #[command(subcommand)]
    pub sub: Option<AssetSub>,
}

/// `shards asset …` in registration order.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum AssetSub {
    #[command(
        display_order = 1,
        about = "Store a file, content-addressed, with a sidecar."
    )]
    Add {
        #[arg(help = "Path to the file to copy in.")]
        path: PathBuf,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Title (default: the source basename)."
        )]
        title: Option<String>,
        #[arg(long, value_name = "TEXT", help = TAGS_CSV_HELP)]
        tags: Option<String>,
        #[arg(long, value_name = "TEXT", help = OWNER_WRITE_HELP)]
        owner: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Sidecar body text.")]
        caption: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Attach to this note, task or memory id."
        )]
        attach: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 2, about = "Read an asset sidecar.")]
    Get {
        #[arg(help = "Asset id.")]
        asset_id: String,
        #[arg(long = "meta-only", help = "Print the metadata block only.")]
        meta_only: bool,
        #[arg(long, help = "Print the whole caption instead of a preview.")]
        full: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 3, about = "Print the absolute blob path.")]
    Path {
        #[arg(help = "Asset id.")]
        asset_id: String,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 4, about = "List assets.")]
    List {
        #[arg(long, value_name = "TEXT", help = TAGS_FILTER_HELP)]
        tags: Option<String>,
        #[arg(long = "any-tag", help = ANY_TAG_HELP)]
        any_tag: bool,
        #[arg(long, value_name = "TEXT", help = OWNER_FILTER_HELP)]
        owner: Option<String>,
        #[arg(long, help = "Only assets I own.")]
        mine: bool,
        #[arg(
            long = "media-type",
            value_name = "TEXT",
            help = "Filter by media type; a blank value is an error."
        )]
        media_type: Option<String>,
        #[arg(long, value_name = "TEXT", help = "Recency: 7d or an ISO date.")]
        since: Option<String>,
        #[arg(
            long,
            default_value = "updated",
            value_name = "TEXT",
            help = "updated | created | title | bytes."
        )]
        sort: String,
        #[arg(long, default_value_t = 20, value_name = "INT", allow_negative_numbers = true, help = LIMIT_HELP)]
        limit: i64,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 5,
        about = "Attach an asset to a note, task or memory."
    )]
    Attach {
        #[arg(help = "Asset id.")]
        asset_id: String,
        #[arg(help = "Target note, task or memory id.")]
        target: String,
        #[arg(long, value_name = "TEXT", help = SECTION_HELP)]
        section: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 6, about = "Detach an asset from an entity.")]
    Detach {
        #[arg(help = "Asset id.")]
        asset_id: String,
        #[arg(help = "Target note, task or memory id.")]
        target: String,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 7, about = "Delete an asset and its blob.")]
    Remove {
        #[arg(help = "Asset id.")]
        asset_id: String,
        #[arg(long, help = "Delete even when other entities still reference it.")]
        force: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 8, about = "Report orphan blobs and sidecars.")]
    Gc {
        #[arg(long, help = "Actually remove what the report lists.")]
        apply: bool,
        #[command(flatten)]
        out: OutFlags,
    },
}

// ---------------------------------------------------------------------------------------
// search and the lenses
// ---------------------------------------------------------------------------------------

/// `shards search`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct SearchArgs {
    #[arg(help = "Query text (omit with --tags for a tag pull).")]
    pub query: Option<String>,
    #[arg(long = "type", value_name = "TEXT", help = "Filter by note/task type.")]
    pub type_filter: Option<String>,
    #[arg(
        long,
        value_name = "TEXT",
        action = clap::ArgAction::Append,
        help = "Require all these tags (AND); CSV or repeatable."
    )]
    pub tags: Vec<String>,
    #[arg(long, value_name = "TEXT", help = OWNER_FILTER_HELP)]
    pub owner: Option<String>,
    #[arg(long, value_name = "TEXT", help = "Filter by task status.")]
    pub status: Option<String>,
    #[arg(long, value_name = "TEXT", help = "Filter by memory kind.")]
    pub kind: Option<String>,
    #[arg(
        long,
        value_name = "TEXT",
        help = "Scope hits to a project's envelope (id or slug)."
    )]
    pub project: Option<String>,
    #[arg(long, value_name = "TEXT", help = SPACE_HELP)]
    pub space: Option<String>,
    #[arg(
        long,
        default_value = "auto",
        value_name = "TEXT",
        help = "Ranking engine: auto | indexed | builtin | substring."
    )]
    pub engine: String,
    #[arg(
        long,
        default_value_t = 10,
        value_name = "INT",
        allow_negative_numbers = true,
        help = "Cap the number of hits."
    )]
    pub limit: i64,
    #[arg(
        long,
        value_name = "FLOAT",
        value_parser = finite_score,
        help = "Min score to keep (unset: [search].threshold if explicit, else the engine's own floor)."
    )]
    pub threshold: Option<f64>,
    #[arg(long = "meta-only", help = "Omit body/snippet from hits.")]
    pub meta_only: bool,
    #[arg(long, help = "Include the full Markdown body per hit.")]
    pub full: bool,
    #[arg(
        long,
        help = "Report indexed reachability vs. the built-in engine (JSON), then exit."
    )]
    pub health: bool,
    #[command(flatten)]
    pub out: OutFlags,
}

/// `shards recent-activity`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct RecentActivityArgs {
    #[arg(long, value_name = "TEXT", help = "Recency window: 7d, 12h, or ISO.")]
    pub since: Option<String>,
    #[arg(long, value_name = "TEXT", help = OWNER_FILTER_HELP)]
    pub owner: Option<String>,
    #[arg(long, help = "Filter to owner or claimed_by == me.")]
    pub mine: bool,
    #[arg(
        long,
        default_value_t = 20,
        value_name = "INT",
        allow_negative_numbers = true,
        help = "Cap the number of rows."
    )]
    pub limit: i64,
    #[arg(long, value_name = "TEXT", help = LENS_SPACE_HELP)]
    pub space: Option<String>,
    #[command(flatten)]
    pub out: OutFlags,
}

/// `shards build-context`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct BuildContextArgs {
    #[arg(help = "Seed id to expand from (n-…, t-…, m-…, or a note title slug).")]
    pub seed_id: String,
    #[arg(
        long,
        default_value_t = 1,
        value_name = "INT",
        help = "Hops to walk (0 = seed only; 1 = direct)."
    )]
    pub depth: i64,
    #[arg(long, value_name = "TEXT", help = CONTEXT_SPACE_HELP)]
    pub space: Option<String>,
    #[command(flatten)]
    pub out: OutFlags,
}

/// `shards graph`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct GraphArgs {
    #[arg(help = "Seed id to expand from (n-…, t-…, m-…, or a note title slug).")]
    pub seed_id: String,
    #[arg(
        long,
        default_value_t = 1,
        value_name = "INT",
        help = "Hops to walk (0 = seed only; 1 = direct)."
    )]
    pub depth: i64,
    #[arg(
        long,
        default_value = "out",
        value_name = "TEXT",
        help = "Edge direction to walk: out (related, default), in (backlinks), both."
    )]
    pub direction: String,
    #[arg(long, value_name = "TEXT", help = CONTEXT_SPACE_HELP)]
    pub space: Option<String>,
    #[command(flatten)]
    pub out: OutFlags,
}

/// `shards project`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct ProjectArgs {
    #[arg(help = "Project note id (n-…) to scope to.")]
    pub project_id: String,
    #[arg(long, value_name = "TEXT", help = LENS_SPACE_HELP)]
    pub space: Option<String>,
    #[command(flatten)]
    pub out: OutFlags,
}

/// `shards session-start`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct SessionStartArgs {
    #[arg(
        long,
        value_name = "TEXT",
        help = "Show this agent's warm start instead of mine."
    )]
    pub owner: Option<String>,
    #[arg(
        long,
        help = "Widen the activity feed to every agent (tasks, mentions and memories stay mine)."
    )]
    pub team: bool,
    #[arg(
        long = "meta-only",
        help = "Omit note/task bodies (token-budget path)."
    )]
    pub meta_only: bool,
    #[arg(
        long = "no-memories",
        help = "Leave recalled memories out of the payload."
    )]
    pub no_memories: bool,
    #[arg(
        long,
        default_value_t = 0,
        value_name = "INT",
        help = "Character budget (0 = unbounded); trims bodies, then entries."
    )]
    pub budget: i64,
    #[arg(long, value_name = "TEXT", help = LENS_SPACE_HELP)]
    pub space: Option<String>,
    #[command(flatten)]
    pub out: OutFlags,
}

// ---------------------------------------------------------------------------------------
// admin
// ---------------------------------------------------------------------------------------

/// `shards init`.
#[derive(Args, Debug)]
pub struct InitArgs {
    #[arg(
        long,
        value_name = "TEXT",
        help = "Vault folder ([core].vault_path). Defaults to ~/.shards/vault."
    )]
    pub path: Option<String>,
    #[arg(
        long,
        value_name = "TEXT",
        help = "This agent's identity ([core].agent). Defaults to $SHARDS_AGENT, else 'agent'."
    )]
    pub agent: Option<String>,
    #[arg(
        long,
        value_name = "TEXT",
        help = "Comma-separated roster of valid --owner identities ([tasks].collections). Default: empty — an open roster, any owner string accepted."
    )]
    pub collections: Option<String>,
    #[arg(
        long = "search-collection",
        value_name = "TEXT",
        help = "indexed collection name ([search].collection). Default: unset."
    )]
    pub search_collection: Option<String>,
    #[arg(
        long,
        help = "Hybrid lexical+vector search via indexed ([search].hybrid). Default: on."
    )]
    pub hybrid: bool,
    #[arg(
        long = "no-hybrid",
        help = "Turn hybrid search off ([search].hybrid = false)."
    )]
    pub no_hybrid: bool,
    #[arg(
        long,
        value_name = "FLOAT",
        value_parser = finite_score,
        help = "Score floor ([search].threshold). Default: unset — the key is omitted so the engine keeps its own floor."
    )]
    pub threshold: Option<f64>,
    #[arg(
        long,
        default_value = "auto",
        value_name = "TEXT",
        help = "Default ranking engine ([search].engine): auto | indexed | builtin | substring."
    )]
    pub engine: String,
    #[arg(long, help = "Write the [spaces] block. Default: on.")]
    pub spaces: bool,
    #[arg(
        long = "no-spaces",
        help = "Leave the [spaces] block out of the config."
    )]
    pub no_spaces: bool,
    #[arg(long, help = "Expose an existing Obsidian vault: notes = \".\".")]
    pub obsidian: bool,
    #[arg(long, help = "Overwrite an existing config. Default: refuse.")]
    pub force: bool,
}

/// `shards status`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct StatusArgs {}

/// `shards reindex`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct ReindexArgs {
    #[arg(
        long,
        value_name = "TEXT",
        help = "Accepted for compatibility; the indexed collection is vault-wide, so it no longer narrows the rebuild."
    )]
    pub space: Option<String>,
}

/// `shards dashboard` — the human-only live screen (admin family: no local output flags).
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DashboardArgs {
    #[arg(
        long,
        default_value_t = 2,
        value_name = "SECONDS",
        value_parser = clap::value_parser!(u64).range(1..),
        help = "Seconds between refreshes (the tick, at least 1)."
    )]
    pub interval: u64,
}

/// `shards watch`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct WatchArgs {
    #[arg(
        long,
        help = "Do one reconcile + index sweep and exit (runs no Todoist sync)."
    )]
    pub once: bool,
    #[arg(long = "no-index", help = "Reconcile only; never drive indexed.")]
    pub no_index: bool,
    #[arg(
        long = "no-reconcile",
        help = "Index only; never move a misfiled file."
    )]
    pub no_reconcile: bool,
    #[arg(
        long,
        default_value_t = 250,
        value_name = "INT",
        help = "Debounce window in milliseconds."
    )]
    pub debounce: u64,
    #[arg(long, value_name = "TEXT", help = WATCH_SPACE_HELP)]
    pub space: Option<String>,
    #[arg(
        long = "no-todoist",
        help = "Never run the background Todoist sync (see [todoist].interval_secs)."
    )]
    pub no_todoist: bool,
    #[arg(long, help = "Emit an NDJSON event log on stdout.")]
    pub json: bool,
}

/// `shards todoist`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct TodoistArgs {
    #[command(subcommand)]
    pub sub: Option<TodoistSub>,
}

/// `shards todoist …`.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum TodoistSub {
    #[command(
        display_order = 1,
        about = "Pull every Todoist project into tasks (read-only, never writes to Todoist)."
    )]
    Pull {
        #[arg(long, help = "Print the intended creates and updates; write nothing.")]
        dry_run: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 2,
        about = "List Todoist projects and whether each is pushed (on the allow-list)."
    )]
    Projects {
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 3,
        about = "Pull every project, merge per field, push allow-listed local changes to Todoist."
    )]
    Sync {
        #[arg(
            long,
            help = "Report the intended pulls and pushes; write and send nothing."
        )]
        dry_run: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 4,
        about = "Store a token, create the [todoist] section and run the first sync."
    )]
    Connect {
        /// Prefer stdin: an argument shows in `ps` and in shell history.
        #[arg(
            long,
            help = "The API token. Omit it to read the token from stdin or a hidden prompt."
        )]
        token: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 5,
        about = "Set, clear or inspect the Todoist token (keychain, then ~/.shards/secrets/todoist)."
    )]
    #[serde(skip)]
    Token {
        #[command(subcommand)]
        sub: TodoistTokenSub,
    },
    #[command(
        display_order = 6,
        about = "Show the last sync: state, times, counts and the last error (reads the status file)."
    )]
    Status {
        #[command(flatten)]
        out: OutFlags,
    },
}

/// `shards todoist token …`.
#[derive(Subcommand, Debug)]
pub enum TodoistTokenSub {
    #[command(
        display_order = 1,
        about = "Store the token, read from stdin or a hidden prompt (never from an argument)."
    )]
    Set {
        /// Refused: a token in argv is visible to `ps` and shell history.
        #[arg(hide = true, num_args = 0..)]
        value: Vec<String>,
        /// Refused for the same reason as a positional value.
        #[arg(long, hide = true)]
        token: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 2,
        about = "Remove the stored token from the keychain and the secrets file."
    )]
    Clear {
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 3,
        about = "Say whether a token is available and where from (never the value)."
    )]
    Status {
        #[command(flatten)]
        out: OutFlags,
    },
}

/// `shards sync`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
#[command(args_conflicts_with_subcommands = true)]
pub struct SyncArgs {
    #[arg(long, help = "Run one sync pass with the hub now.")]
    pub once: bool,
    #[arg(
        long,
        requires = "once",
        help = "With --once: send the deletes the mass-delete guard held."
    )]
    pub allow_deletes: bool,
    #[command(flatten)]
    pub out: OutFlags,
    #[command(subcommand)]
    pub sub: Option<SyncSub>,
}

/// `shards sync …`. The admin secret is read from the environment or stdin and filled in by the
/// invoking client; it is never an argument.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum SyncSub {
    #[command(
        display_order = 1,
        about = "Link this vault to a hub and upload its tasks. Safe to run again."
    )]
    Setup {
        #[arg(long, value_name = "URL", help = "The hub's https address.")]
        hub: String,
        #[arg(
            long,
            value_name = "NAME",
            help = "This laptop's name (default: the host name)."
        )]
        device: Option<String>,
        #[arg(
            long,
            help = "Sync complete shared and private memories to this trusted hub and its enabled devices."
        )]
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        memories: bool,
        #[arg(
            long,
            help = "Allow scoped remote agents on this trusted hub to use linked local spaces."
        )]
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        forwarding: bool,
        #[arg(skip)]
        admin_secret: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 2, about = "Show the link and what is not synced yet.")]
    Status {
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 3, about = "List the versions a merge kept aside.")]
    Conflicts {
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 4, about = "Drop a kept version, or make it the task.")]
    Resolve {
        #[arg(help = "File name, as `shards sync conflicts` shows it.")]
        name: String,
        #[arg(long, value_enum, help = "Which version stays.")]
        keep: Keep,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 5, about = "Bring back a task the hub deleted.")]
    Restore {
        #[arg(help = "Task id.")]
        id: String,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(
        display_order = 6,
        about = "Stop syncing; this vault syncs with Todoist itself again."
    )]
    Unlink {
        /// Remove the link without contacting the hub, which may keep running Todoist.
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 7, about = "Create, list and revoke agent tokens.")]
    Token {
        #[command(subcommand)]
        sub: SyncTokenSub,
    },
}

/// `shards sync token …`.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum SyncTokenSub {
    #[command(
        display_order = 1,
        about = "Create a token for one agent and print it once."
    )]
    Create {
        #[arg(help = "Agent name, e.g. claude-cloud.")]
        agent: String,
        #[arg(
            long,
            value_name = "CSV",
            help = "Allowed spaces (default tasks). Choose tasks, memories, notes, scratch or assets."
        )]
        spaces: Option<String>,
        #[arg(long,value_parser=crate::mcp::ToolProfile::NAMES,help="Tool profile for this key. Defaults to all permitted legacy tools.")]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        #[arg(
            long,
            value_name = "CSV",
            help = "Additional permissions from guide:read, notes:adopt, memories:supersede and memories:forget."
        )]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        allow: Option<String>,
        #[arg(long, help = "Allow reading only.")]
        read_only: bool,
        #[arg(long, help = "Days until the token expires (default: 90).")]
        days: Option<u32>,
        #[arg(skip)]
        admin_secret: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 2, about = "List tokens (never their values).")]
    List {
        #[arg(skip)]
        admin_secret: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
    #[command(display_order = 3, about = "Revoke a token.")]
    Revoke {
        #[arg(help = "Token id, as `shards sync token list` shows it.")]
        id: String,
        #[arg(skip)]
        admin_secret: Option<String>,
        #[command(flatten)]
        out: OutFlags,
    },
}

/// Which version `sync resolve` keeps.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    /// The task as it is now; the kept version is dropped.
    Current,
    /// The kept version replaces the task.
    Other,
}

/// `shards config`.
#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub sub: Option<ConfigSub>,
}

/// `shards config …`.
#[derive(Subcommand, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum ConfigSub {
    #[command(display_order = 1, about = "Print the resolved config path.")]
    #[serde(skip)]
    Path,
    #[command(
        display_order = 2,
        about = "Print the effective config, spaces and sandbox roots."
    )]
    #[serde(skip)]
    Show {
        #[arg(long, help = "Machine-readable JSON output.")]
        json: bool,
    },
    #[command(display_order = 3, about = "Print one config value.")]
    #[serde(skip)]
    Get {
        #[arg(help = "Dotted key, e.g. core.agent.")]
        key: String,
    },
    #[command(display_order = 4, about = "Set one config value in place.")]
    Set {
        #[arg(help = "Dotted key, e.g. core.agent.")]
        key: String,
        #[arg(help = "New value.")]
        value: String,
    },
}

/// `shards install`.
#[derive(Args, Debug)]
pub struct InstallArgs {
    #[arg(
        long,
        value_name = "AGENTS",
        value_delimiter = ',',
        value_parser = ["claude", "codex"],
        conflicts_with = "local",
        help = "Agents to set up, comma-separated (default: every one found on PATH)."
    )]
    pub agents: Vec<String>,
    #[arg(
        long,
        value_name = "DIR",
        num_args = 0..=1,
        default_missing_value = ".",
        help = "Write the Shards instruction block into DIR/AGENTS.md (default: this folder)."
    )]
    pub local: Option<PathBuf>,
    #[arg(long = "dry-run", help = "Print every change and make none.")]
    pub dry_run: bool,
    #[arg(long, help = "Remove only what install added.")]
    pub undo: bool,
    #[command(flatten)]
    pub out: OutFlags,
}

/// `shards completions`.
#[derive(Args, Debug)]
pub struct CompletionsArgs {
    #[arg(value_enum, help = "Shell to generate a completion script for.")]
    pub shell: clap_complete::Shell,
}

/// `shards mcp`.
#[derive(Args, Debug)]
pub struct McpArgs {
    #[arg(
        long = "tools",
        value_enum,
        default_value = "all",
        help = "Tool profile to mount. Existing clients default to all."
    )]
    pub tools: crate::mcp::ToolProfile,
}

/// `shards daemon` — local daemon management.
#[derive(Args, Debug)]
pub struct DaemonArgs {
    #[command(subcommand)]
    pub sub: Option<DaemonSub>,
}

/// `shards daemon …`.
#[derive(Subcommand, Debug)]
pub enum DaemonSub {
    #[command(about = "Start or keep the local vault daemon running.")]
    Start,
    #[command(about = "Stop the local vault daemon.")]
    Stop,
    #[command(about = "Report local daemon liveness without starting it.")]
    Status,
}

/// Print a command's long help to **stdout** and report exit code 2 (deviation 18).
pub fn help_to_stdout(path: &[&str], style: &style::Style) -> i32 {
    if path.is_empty() && style.enabled {
        out::line(root_help(style).trim_end());
        return 2;
    }
    let mut command = <Cli as clap::CommandFactory>::command();
    for name in path {
        let next = command.find_subcommand(name).cloned();
        match next {
            Some(sub) => command = sub,
            None => break,
        }
    }
    let text = command.render_long_help().to_string();
    out::line(text.trim_end());
    2
}

/// The command groups of the home screen and root help, by what they do.
const HELP_GROUPS: &[(&str, &[&str])] = &[
    (
        "work",
        &[
            "task",
            "project",
            "session-start",
            "dashboard",
            "watch",
            "agent",
        ],
    ),
    (
        "recall",
        &[
            "note",
            "memory",
            "search",
            "graph",
            "build-context",
            "recent-activity",
        ],
    ),
    ("hold", &["scratch", "asset"]),
    ("connect", &["mcp", "sync", "todoist"]),
    (
        "set up",
        &[
            "init",
            "config",
            "status",
            "reindex",
            "daemon",
            "completions",
            "install",
        ],
    ),
];

const TAGLINE: [&str; 2] = [
    "Productivity for humans and agents,",
    "in Markdown you own.",
];

/// The one next step the home screen offers.
const NEXT_STEP: &str = "shards task next --claim";

/// `shards` with no command, for a person at a terminal: the mark, the version, the tagline,
/// one next step and the grouped commands. `None` where stdout is not read by a person, which
/// keeps clap's own text.
pub fn home(caps: &style::Caps, json: bool, quiet: bool) -> Option<String> {
    if !caps.reader(json, quiet) {
        return None;
    }
    let style = caps.stdout(json, quiet);
    let header = [
        format!("{} {}", style.bold("shards"), style.dim(crate::VERSION)),
        TAGLINE[0].to_string(),
        TAGLINE[1].to_string(),
        format!("{}  {NEXT_STEP}", style.dim("next")),
    ];
    let mut text = match caps.mark(json, quiet) {
        Some(ink) => mark::lines(mark::MEDIUM, ink)
            .iter()
            .zip(&header)
            .map(|(piece, line)| format!("{piece}   {line}\n"))
            .collect::<String>(),
        None => header.iter().map(|line| format!("{line}\n")).collect(),
    };
    text.push('\n');
    for (group, names) in HELP_GROUPS {
        let pad = " ".repeat(10_usize.saturating_sub(group.len()));
        text.push_str(&format!("{}{pad}{}\n", style.dim(group), names.join("  ")));
    }
    Some(text)
}

/// The styled root help: header, every command with its description under its group, then the
/// global flags. Only printed on a styled terminal; piped and machine runs keep clap's text.
pub fn root_help(style: &style::Style) -> String {
    let root = <Cli as clap::CommandFactory>::command();
    let subs: Vec<&clap::Command> = root
        .get_subcommands()
        .filter(|c| !c.is_hide_set())
        .collect();
    let width = subs
        .iter()
        .map(|c| c.get_name().chars().count())
        .max()
        .unwrap_or(0);
    let mut text = format!(
        "{} {}  {} {}\n",
        style.bold("shards"),
        style.dim(crate::VERSION),
        TAGLINE[0],
        TAGLINE[1]
    );
    for (group, names) in HELP_GROUPS {
        text.push_str(&format!("\n{}\n", style.dim(group)));
        for c in names
            .iter()
            .filter_map(|name| subs.iter().find(|c| c.get_name() == *name))
        {
            let name = c.get_name();
            let pad = " ".repeat(width.saturating_sub(name.chars().count()) + 2);
            let about = c.get_about().map(ToString::to_string).unwrap_or_default();
            text.push_str(&format!("  {}{pad}{about}\n", style.bold(name)));
        }
    }
    text.push_str(&format!("\n{}\n", style.dim("options")));
    for arg in root.get_arguments() {
        let (Some(long), Some(help)) = (arg.get_long(), arg.get_help()) else {
            continue;
        };
        text.push_str(&format!("  {}  {help}\n", style.bold(&format!("--{long}"))));
    }
    text.push_str(&format!(
        "\n{}\n",
        style.dim("run `shards <command> --help` for a command's verbs")
    ));
    text
}

/// clap's own help and usage-error colours: no background, carnelian for errors at the depth
/// this terminal shows. clap itself drops them when piped or under `NO_COLOR`.
fn clap_styles() -> clap::builder::Styles {
    use clap::builder::styling::{Ansi256Color, AnsiColor, Color, Effects, RgbColor, Style};
    let shades = style::Hue::Carnelian.shades();
    let accent = match style::Caps::detect().stdout(false, false).depth {
        style::Depth::Truecolor => {
            let (r, g, b) = shades.rgb;
            Color::Rgb(RgbColor(r, g, b))
        }
        style::Depth::Ansi256 => Color::Ansi256(Ansi256Color(shades.ansi256)),
        style::Depth::Ansi16 => Color::Ansi(AnsiColor::Yellow),
    };
    Styles::styled()
        .header(Style::new().effects(Effects::BOLD))
        .usage(Style::new().effects(Effects::BOLD))
        .literal(Style::new().effects(Effects::BOLD))
        .placeholder(Style::new().effects(Effects::DIMMED))
        .error(Style::new().fg_color(Some(accent)).effects(Effects::BOLD))
        .valid(Style::new())
        .invalid(Style::new())
}

/// The subcommand a bare group verb's `--json` hint names, per group.
///
/// Every hint is verified to emit JSON on stdout under `--json` by
/// `every_json_hint_names_a_subcommand_that_really_emits_json`. `None` means the group has no
/// JSON-emitting subcommand, so the message says that instead of inventing a spelling.
const JSON_SUBCOMMAND: &[(&str, Option<&str>)] = &[
    ("note", Some("list")),
    ("task", Some("list")),
    ("memory", Some("list")),
    ("scratch", Some("list")),
    ("asset", Some("list")),
    ("agent", Some("list")),
    ("sync", Some("status")),
    ("config", Some("show")),
    ("daemon", Some("status")),
];

/// The one stderr line for a group verb reached bare with `--json`.
fn needs_subcommand(group: &str) -> String {
    let hint = JSON_SUBCOMMAND
        .iter()
        .find(|(name, _)| *name == group)
        .and_then(|(_, sub)| *sub);
    match hint {
        Some(sub) => {
            format!("error: '--json' needs a subcommand — try 'shards {group} {sub} --json'")
        }
        None => format!(
            "error: '--json' needs a subcommand — no 'shards {group}' subcommand emits JSON; \
             run 'shards {group} --help'"
        ),
    }
}

/// Answer a group verb reached without its subcommand: `shards config`, `shards config --json`.
///
/// Without `--json` this is the historical shape and keeps it: the group's long help on
/// **stdout**, exit 2 (deviation 18).
///
/// With `--json` it is a usage error instead — exit 2, one line on **stderr**, nothing on
/// stdout — because help text answered a caller that asked for machine output, so
/// `shards config --json | jq` died on a parse error far from its cause. The flag that failed is
/// `--json` itself, so the message is the human one, in the shape clap's own usage errors print.
/// `config --json` is deliberately not an alias for `config show --json`: that would invent a
/// spelling per group verb.
fn bare_group(ctx: &Ctx, group: &str) -> Result<i32> {
    if !ctx.g.json {
        return Ok(help_to_stdout(&[group], &ctx.style()));
    }
    out::err_line(&needs_subcommand(group));
    Ok(2)
}

/// Route a parsed command to its verb file.
pub fn dispatch(ctx: &mut Ctx, command: Command) -> Result<i32> {
    match command {
        Command::Note(args) => match args.sub {
            None => bare_group(ctx, "note"),
            Some(sub) => note::run(ctx, sub).map(|()| 0),
        },
        Command::Task(args) => match args.sub {
            None => bare_group(ctx, "task"),
            Some(sub) if is_dep_verb(&sub) => task_dep::run(ctx, sub).map(|()| 0),
            Some(sub) => task::run(ctx, sub).map(|()| 0),
        },
        Command::Search(args) => search::run(ctx, args).map(|()| 0),
        Command::Memory(args) => match args.sub {
            None => bare_group(ctx, "memory"),
            Some(sub) => memory::run(ctx, sub).map(|()| 0),
        },
        Command::Scratch(args) => match args.sub {
            None => bare_group(ctx, "scratch"),
            Some(sub) => scratch::run(ctx, sub).map(|()| 0),
        },
        Command::Asset(args) => match args.sub {
            None => bare_group(ctx, "asset"),
            Some(sub) => asset::run(ctx, sub).map(|()| 0),
        },
        Command::Agent(args) => match args.sub {
            None => bare_group(ctx, "agent"),
            Some(sub) => agent::run(ctx, sub).map(|()| 0),
        },
        Command::Init(args) => admin::init(ctx, args).map(|()| 0),
        Command::Status(args) => admin::status(ctx, args).map(|()| 0),
        Command::Reindex(args) => admin::reindex(ctx, args).map(|()| 0),
        Command::RecentActivity(args) => lens::recent_activity(ctx, args).map(|()| 0),
        Command::BuildContext(args) => lens::build_context(ctx, args).map(|()| 0),
        Command::Graph(args) => lens::graph(ctx, args).map(|()| 0),
        Command::Project(args) => lens::project(ctx, args).map(|()| 0),
        Command::SessionStart(args) => lens::session_start(ctx, args).map(|()| 0),
        Command::Watch(args) => watch::run(ctx, args).map(|()| 0),
        Command::Dashboard(args) => dashboard::run(ctx, args).map(|()| 0),
        Command::Todoist(args) => match args.sub {
            None => bare_group(ctx, "todoist"),
            Some(sub) => todoist::run(ctx, sub).map(|()| 0),
        },
        Command::Sync(args) if args.sub.is_none() && !args.once => bare_group(ctx, "sync"),
        Command::Sync(args) => sync::run(ctx, args),
        Command::Config(args) => match args.sub {
            None => bare_group(ctx, "config"),
            Some(sub) => admin::config(ctx, sub).map(|()| 0),
        },
        Command::Completions(args) => admin::completions(ctx, args).map(|()| 0),
        Command::Install(args) => install::run(ctx, args),
        Command::Mcp(args) => Ok(crate::mcp::serve_as(
            &mut std::io::stdin().lock(),
            &mut std::io::stdout(),
            ctx.g.config.clone(),
            ctx.g.vault.clone(),
            ctx.g.owner.clone(),
            args.tools,
        )),
        Command::Daemon(args) => match args.sub {
            None => bare_group(ctx, "daemon"),
            Some(sub) => admin::daemon(ctx, sub).map(|()| 0),
        },
    }
}

fn is_dep_verb(sub: &TaskSub) -> bool {
    matches!(
        sub,
        TaskSub::Block { .. } | TaskSub::Unblock { .. } | TaskSub::Next { .. }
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
    use clap::CommandFactory;

    #[test]
    fn the_clap_tree_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn every_visible_command_is_in_exactly_one_help_group() {
        let command = Cli::command();
        let mut visible: Vec<&str> = command
            .get_subcommands()
            .filter(|c| !c.is_hide_set())
            .map(clap::Command::get_name)
            .collect();
        let mut grouped: Vec<&str> = HELP_GROUPS
            .iter()
            .flat_map(|(_, names)| names.iter().copied())
            .collect();
        visible.sort();
        grouped.sort();
        assert_eq!(grouped, visible);
    }

    #[test]
    fn the_home_screen_follows_the_terminal() {
        let caps = |extra: &'static [(&str, &str)], tty: bool| {
            style::Caps::from_parts(
                move |key| {
                    extra
                        .iter()
                        .chain(&[("TERM", "xterm"), ("LANG", "en_US.UTF-8")])
                        .find(|(k, _)| *k == key)
                        .map(|(_, v)| (*v).to_string())
                },
                tty,
                tty,
            )
        };
        let full = home(&caps(&[], true), false, false).unwrap();
        assert!(full.starts_with("▟███▌"), "{full}");
        assert!(full.contains("shards task next --claim"), "{full}");
        let plain = home(&caps(&[("NO_COLOR", "1")], true), false, false).unwrap();
        assert!(plain.starts_with("▟███▌▐█▄   shards "), "{plain}");
        assert!(!plain.contains('\x1b'), "{plain}");
        let ascii = home(&caps(&[("LANG", "C")], true), false, false).unwrap();
        assert!(ascii.contains("shards"), "{ascii}");
        assert!(!ascii.contains('▟'), "{ascii}");
        assert!(home(&caps(&[("TERM", "dumb")], true), false, false).is_none());
        assert!(home(&caps(&[], false), false, false).is_none());
        assert!(home(&caps(&[], true), true, false).is_none());
        assert!(home(&caps(&[], true), false, true).is_none());
    }

    #[test]
    fn root_help_order_is_fixed_not_alphabetical() {
        let command = Cli::command();
        let names: Vec<&str> = command
            .get_subcommands()
            .filter(|c| !c.is_hide_set())
            .map(clap::Command::get_name)
            .collect();
        assert_eq!(
            names,
            [
                "note",
                "task",
                "search",
                "memory",
                "scratch",
                "asset",
                "agent",
                "init",
                "status",
                "reindex",
                "recent-activity",
                "build-context",
                "graph",
                "project",
                "session-start",
                "watch",
                "dashboard",
                "todoist",
                "sync",
                "config",
                "completions",
                "mcp",
                "daemon",
                "install"
            ]
        );
    }

    #[test]
    fn daemon_is_visible_in_help() {
        let command = Cli::command();
        let daemon = command.find_subcommand("daemon").unwrap();
        assert!(!daemon.is_hide_set());
    }

    fn sub_names(command: &clap::Command, name: &str) -> Vec<String> {
        command
            .find_subcommand(name)
            .unwrap()
            .get_subcommands()
            .map(|c| c.get_name().to_string())
            .collect()
    }

    #[test]
    fn subcommand_registration_order_is_preserved() {
        let command = Cli::command();
        assert_eq!(
            sub_names(&command, "note"),
            ["new", "adopt", "append", "update", "get", "list", "claim", "release", "delete"]
        );
        assert_eq!(
            sub_names(&command, "task"),
            [
                "new", "update", "append", "set-body", "claim", "release", "finish", "cancel",
                "get", "list", "delete", "block", "unblock", "next"
            ]
        );
        assert_eq!(
            sub_names(&command, "memory"),
            ["new", "append", "update", "get", "list", "recall", "forget"]
        );
        assert_eq!(
            sub_names(&command, "scratch"),
            ["set", "append", "get", "list", "clear"]
        );
        assert_eq!(
            sub_names(&command, "asset"),
            ["add", "get", "path", "list", "attach", "detach", "remove", "gc"]
        );
        assert_eq!(
            sub_names(&command, "config"),
            ["path", "show", "get", "set"]
        );
        assert_eq!(sub_names(&command, "daemon"), ["start", "stop", "status"]);
        assert_eq!(
            sub_names(&command, "sync"),
            [
                "setup",
                "status",
                "conflicts",
                "resolve",
                "restore",
                "unlink",
                "token"
            ]
        );
    }

    #[test]
    fn admin_commands_declare_no_local_output_flags() {
        let command = Cli::command();
        for name in [
            "init",
            "status",
            "reindex",
            "dashboard",
            "completions",
            "mcp",
        ] {
            let sub = command.find_subcommand(name).unwrap();
            let has = sub.get_arguments().any(|a| a.get_id() == "json");
            assert!(!has, "{name} must not declare a local --json");
        }
    }

    #[test]
    fn non_admin_commands_declare_local_output_flags() {
        let command = Cli::command();
        let note_new = command
            .find_subcommand("note")
            .unwrap()
            .find_subcommand("new")
            .unwrap();
        assert!(note_new.get_arguments().any(|a| a.get_id() == "json"));
        assert!(note_new.get_arguments().any(|a| a.get_id() == "quiet"));
        let search = command.find_subcommand("search").unwrap();
        assert!(search.get_arguments().any(|a| a.get_id() == "json"));
    }

    #[test]
    fn flags_parse_on_either_side_of_the_command_name() {
        let left = Cli::try_parse_from(["shards", "--json", "note", "list"]).unwrap();
        assert!(left.json);
        // The right-hand spelling reaches the *same* global argument: the propagated arg keeps
        // its id, so the root field is set too. `Ctx::coalesce` still folds the leaf copy.
        let right = Cli::try_parse_from(["shards", "note", "list", "--json"]).unwrap();
        assert!(right.json);
        match right.command {
            Some(Command::Note(args)) => match args.sub {
                Some(NoteSub::List { out, .. }) => assert!(out.json),
                other => panic!("wrong subcommand: {other:?}"),
            },
            other => panic!("wrong command: {other:?}"),
        }
    }

    #[test]
    fn task_claim_and_release_parse_session_flags() {
        let parsed = Cli::try_parse_from([
            "shards",
            "task",
            "claim",
            "t-1",
            "--harness",
            "codex",
            "--session",
            "s-1",
            "--label",
            "me",
        ]);
        assert!(parsed.is_ok());
        let parsed = Cli::try_parse_from([
            "shards",
            "task",
            "release",
            "t-1",
            "--harness",
            "codex",
            "--session",
            "s-1",
        ]);
        assert!(parsed.is_ok());
        assert!(Cli::try_parse_from(["shards", "task", "release", "t-1", "--label", "x"]).is_err());
    }

    #[test]
    fn machine_and_mine_flags_parse_after_every_verb() {
        // `--json`, `--quiet` and `--mine` are one global argument propagated into every
        // command, so the trailing spelling reaches the root field too.
        let parsed = Cli::try_parse_from(["shards", "task", "claim", "t-1", "--mine"]).unwrap();
        assert!(parsed.mine);
        let parsed = Cli::try_parse_from(["shards", "task", "claim", "t-1", "--quiet"]).unwrap();
        assert!(parsed.quiet);
        let parsed = Cli::try_parse_from(["shards", "init", "--json"]).unwrap();
        assert!(parsed.json);
    }

    #[test]
    fn owner_is_accepted_before_the_command_name_only() {
        // Issue #71: `--owner` is deliberately not global, because four verbs also declare it
        // as their reassignment flag. A verb that does not declare it rejects the trailing
        // spelling, which is exactly what docs/cli-reference.md documents.
        let parsed =
            Cli::try_parse_from(["shards", "--owner", "comet", "task", "claim", "t-1"]).unwrap();
        assert_eq!(parsed.owner.as_deref(), Some("comet"));
        let rejected = Cli::try_parse_from(["shards", "task", "claim", "t-1", "--owner", "comet"]);
        assert!(
            rejected.is_err(),
            "trailing --owner on claim must be exit 2"
        );
    }

    #[test]
    fn a_verb_owner_field_is_the_verbs_own_argument() {
        // `task update --owner` reassigns. It is a different clap argument from the root
        // `--owner`, so the global spelling keeps the acting identity and does not fold into it.
        let parsed =
            Cli::try_parse_from(["shards", "task", "update", "t-1", "--owner", "bob"]).unwrap();
        assert_eq!(parsed.owner, None);
        match parsed.command {
            Some(Command::Task(args)) => match args.sub {
                Some(TaskSub::Update { owner, .. }) => assert_eq!(owner.as_deref(), Some("bob")),
                other => panic!("wrong subcommand: {other:?}"),
            },
            other => panic!("wrong command: {other:?}"),
        }

        let parsed = Cli::try_parse_from([
            "shards", "--owner", "alice", "task", "update", "t-1", "--owner", "bob",
        ])
        .unwrap();
        assert_eq!(parsed.owner.as_deref(), Some("alice"));
        match parsed.command {
            Some(Command::Task(args)) => match args.sub {
                Some(TaskSub::Update { owner, .. }) => assert_eq!(owner.as_deref(), Some("bob")),
                other => panic!("wrong subcommand: {other:?}"),
            },
            other => panic!("wrong command: {other:?}"),
        }
    }

    #[test]
    fn repeated_global_booleans_are_idempotent() {
        // One argument, so a second spelling is not a clap conflict.
        let parsed =
            Cli::try_parse_from(["shards", "--json", "task", "claim", "t-1", "--json"]).unwrap();
        assert!(parsed.json);
        let parsed = Cli::try_parse_from(["shards", "--mine", "task", "list", "--mine"]).unwrap();
        assert!(parsed.mine);
    }

    #[test]
    fn defaults_match_the_surface_contract() {
        let parsed = Cli::try_parse_from(["shards", "note", "list"]).unwrap();
        match parsed.command {
            Some(Command::Note(args)) => match args.sub {
                Some(NoteSub::List { limit, sort, .. }) => {
                    assert_eq!(limit, 20);
                    assert_eq!(sort, "updated");
                }
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
        let parsed = Cli::try_parse_from(["shards", "search", "q"]).unwrap();
        match parsed.command {
            Some(Command::Search(args)) => {
                assert_eq!(args.limit, 10);
                assert_eq!(args.engine, "auto");
                assert_eq!(args.query.as_deref(), Some("q"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_sub_app_with_no_subcommand_parses_to_none() {
        let parsed = Cli::try_parse_from(["shards", "note"]).unwrap();
        match parsed.command {
            Some(Command::Note(args)) => assert!(args.sub.is_none()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_group_verb_has_a_json_hint_and_nothing_invented_without_one() {
        // `config --json` names the subcommand that really emits JSON.
        assert_eq!(
            needs_subcommand("config"),
            "error: '--json' needs a subcommand — try 'shards config show --json'"
        );
        // A group with no JSON-emitting subcommand says so; it never names one.
        let none = needs_subcommand("frobnicate");
        assert!(
            none.contains("no 'shards frobnicate' subcommand emits JSON"),
            "{none}"
        );
        assert!(!none.contains("try 'shards"), "{none}");
        // Every group `dispatch` can reach bare is in the table, so no arm is a silent hole.
        for group in [
            "note", "task", "memory", "scratch", "asset", "config", "daemon",
        ] {
            assert!(
                JSON_SUBCOMMAND.iter().any(|(name, _)| *name == group),
                "{group} missing from JSON_SUBCOMMAND"
            );
            assert!(needs_subcommand(group).contains(&format!("try 'shards {group} ")));
        }
    }

    #[test]
    fn repeatable_search_tags_are_anded() {
        let parsed =
            Cli::try_parse_from(["shards", "search", "--tags", "a", "--tags", "b"]).unwrap();
        match parsed.command {
            Some(Command::Search(args)) => assert_eq!(args.tags, ["a", "b"]),
            other => panic!("{other:?}"),
        }
    }
}
