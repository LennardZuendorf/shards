# CLI reference

Every command, with the behaviour that `--help` does not explain. `shards <command> --help` always matches
the version you have installed. Back to the [README](../README.md).

- [Basics](#basics): options, identity, output
- [`task`](#shards-task) · [dependencies](#dependencies) · [agent loop](#an-agent-loop)
- [`note`](#shards-note) · [`memory`](#shards-memory) · [`scratch`](#shards-scratch) · [`asset`](#shards-asset) · [`agent`](#shards-agent)
- [`search`](#shards-search) · [`todoist`](#shards-todoist) · [`sync`](#shards-sync) · [overviews and admin](#overviews-and-admin) · [`daemon`](#shards-daemon) · [`install`](#shards-install)
- [Errors](#errors) · [deleting](#deleting)

## Basics

```
shards [--json] [--quiet] [--owner ID] [--mine] [--config PATH] [--vault PATH] <command>
```

`--json`, `--quiet` and `--mine` work before or after the command, but only once on each side.

### Who you are

Put `--owner` **before** the command to act as someone:

```bash
shards --owner comet task claim t-1FEG      # comet claims the task
```

After the command, `--owner` means something else, and only some commands accept it:

| Commands | `--owner` after the command |
|---|---|
| `task new`, `note new`, `memory new`, `asset add` | Sets the owner. A new task's `created_by` stays you |
| `list`, `memory recall`, `search`, `recent-activity` | Shows only items with this owner |
| `task update`, `note update`, `memory update`, `note adopt` | Changes the owner; you stay yourself |
| `session-start` | Starts the session for this agent |

`--owner` as a filter matches the owner only. `--mine` matches what you own **or** have claimed.

### Output

| Option | Result |
|---|---|
| none | Text for people, styled only in a terminal |
| `--json` | One JSON value on stdout |
| `--quiet` | IDs only, without notices |

- With both options, commands that change something follow `--quiet`, and commands that read follow `--json`.
- `search` and `memory recall` always print JSON.
- Text rows from `task list` are separated by tabs when piped: ID, status, claimed by, due, priority, title.
- Notices go to stderr and never into JSON. Styling respects `NO_COLOR`.
- Times are UTC, such as `2026-12-23T15:13:31Z`. Task due dates are local and have no time zone.

### Tags

On `new`, `--tags` is a list. On `update`, it says how to change the tags:

| Value | Effect |
|---|---|
| `x,y` | Add both |
| `+x,-y` | Add `x`, remove `y` |
| `=x,y` | Replace all tags |

## `shards task`

```
task new      TITLE [--body TEXT] [--owner ID] [--priority urgent|high|normal|low] [--tags CSV]
                    [--due DATE] [--deadline DATE] [--recur RRULE] [--recur-from due|completion]
                    [--project ID] [--section NAME] [--parent ID] [--order NUM]
                    [--blocks CSV] [--blocked-by CSV]
task get      ID [--full] [--meta-only]
task list     [--status CSV] [--owner ID] [--mine] [--tags CSV] [--any-tag] [--project ID]
              [--available] [--ready] [--blocked] [--parent ID|none] [--section NAME|none]
              [--due-before DATE] [--due-after DATE] [--overdue] [--has-due]
              [--since DUR|ISO] [--stale DUR|ISO]
              [--sort updated|created|title|priority|due|order] [--limit 20 | --all]
task next     [--claim] [--strict] [--mine] [--project ID] [--tags CSV]
task claim    ID [--strict | --no-strict] [--takeover]
              [--harness NAME --session ID [--label TEXT]]
task append   ID TEXT [--section S] [--timestamp]
task update   ID [any option from new except --body] [--title T] [--status open]
task set-body ID TEXT [--expect-sha256 HEX]
task release  ID [--note TEXT] [--takeover] [--force] [--harness NAME --session ID]
task finish   ID [--outcome TEXT] [--expected-due DATE] [--final]
task cancel   ID [--reason TEXT]
task block    ID --on CSV
task unblock  ID [--on CSV] [--all]
task delete   ID [--force]
```

Commands take a task's ID, never its title. `task update` clears a field when you pass `""`.

**Listing.** `list` shows 20 tasks and says when there are more. Use `--all` for every task. JSON is
`{"tasks": [...], "total": N}`, where `total` counts all matches.

**Claiming.** Claiming a task you already hold changes nothing. If someone else holds it, the command exits
with 4. `--takeover` takes a claim that nobody has touched for two days. With `--harness` and `--session`, two
sessions of the same agent count as different holders.

**Replacing the text.** `set-body` overwrites the description. To avoid overwriting someone else's edit, pass
the `body_sha256` from `task get --json` as `--expect-sha256`. If the text has changed, the command exits with
4 and saves your version under `.conflicts/` in the tasks folder.

**Reopening.** `task update ID --status open` reopens a finished or cancelled task.

### Dates and recurrence

- `--due` takes `2027-01-15` or `2027-01-15T09:30`. `--deadline` takes a date and is a separate, hard limit.
- `--recur` takes a subset of RRULE:

| Repeat | Rule |
|---|---|
| Every 3 days | `FREQ=DAILY;INTERVAL=3` |
| Mondays and Wednesdays | `FREQ=WEEKLY;BYDAY=MO,WE` |
| First and last day of the month | `FREQ=MONTHLY;BYMONTHDAY=1,-1` |
| Every 29 February | `FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29` |

A rule needs a due date. If you leave it out, the first date on or after today is used. If a month is too
short, the last day of that month is used and the next one returns to normal.

Finishing a recurring task moves `due`, moves `deadline` by the same number of days, and releases the claim.
`--final` ends the series. `--expected-due` protects scripts that may run twice: if the due date has already
moved, nothing changes.

### Dependencies

`task block A --on B` means A waits for B.

- `--ready` lists tasks that you can start now. `--blocked` lists tasks that are waiting. `--available` lists
  unclaimed tasks and ignores dependencies.
- `task claim` warns when a task is blocked. With `--strict` it refuses and exits with 5. Set
  `[tasks].strict` to make that the default.
- `task finish` and `task cancel` report which tasks they unblocked.
- `task next` picks the ready task that is due soonest. Priority decides between tasks with the same due date.
  It takes any owner's task unless you pass `--mine`.

### An agent loop

1. **Start** with `task next --claim --mine`, which takes only tasks assigned to you. Exit code 3 means
   nothing is ready: stop, do not retry. A task you already hold is not offered again; find it with
   `task list --mine --status claimed`.
2. **Work**, and use `task append` to record progress.
3. **End** in one of these ways:
   - Done: `task finish ID --outcome "what changed"`
   - Cannot finish: `task release ID --note "why"`
   - Waiting for another task: `task block ID --on OTHER`, then release
   - For someone else: `task update ID --owner NEXT`, then release

Shards does not run this loop. [Agents that take tasks](agent-tasks.md) sets one up on a schedule, including
how to skip tasks that wait for an answer. Set a limit on how often it runs. Shards does not limit it. `task list --status claimed --stale 2d`
finds abandoned claims.

`task release --force` breaks a claim that is still active. Use it only when you know the holder is gone.

## `shards note`

```
note new     TITLE [--type note|log|decision|reference|project] [--tags CSV] [--owner ID]
                   [--body TEXT] [--file PATH]
note get     TARGET [--full] [--meta-only] [--related] [--foreign]
note list    [--type T] [--tags CSV] [--any-tag] [--owner ID] [--since DUR|ISO]
             [--sort updated|created|title] [--limit 20] [--foreign]
note append  TARGET TEXT [--section S] [--timestamp]
note update  TARGET [--title TEXT] [--type T] [--tags SPEC] [--owner ID]
note adopt   PATH... [--owner ID]
note claim   TARGET
note release TARGET [--force]
note delete  TARGET [--force]
```

`TARGET` is an ID or the title written as a slug. Logs, decisions, references and projects each go into their
own folder.

`--foreign` includes Markdown files that Shards did not create. `note adopt` gives such a file an ID, so you
can change it with Shards and link to it.

Renaming a note does not change links to it in other files. Shards warns you if a link breaks.

## `shards memory`

```
memory new    TITLE [--kind fact|preference|procedure|insight|episode] [--importance 1..5]
                    [--scope shared|private] [--source TEXT] [--project ID] [--expires DUR|ISO]
                    [--supersedes ID] [--tags CSV] [--owner ID] [--body TEXT] [--file PATH]
memory recall QUERY [--kind K] [--project ID] [--tags CSV] [--owner ID] [--mine]
                    [--min-importance N] [--threshold F] [--no-decay] [--include-expired]
                    [--meta-only] [--full] [--limit 10]
memory get    TARGET [--full] [--meta-only] [--related]
memory list   [--kind K] [--scope S] [--tags CSV] [--any-tag] [--owner ID] [--mine]
              [--min-importance N] [--since DUR|ISO] [--include-expired] [--include-superseded]
              [--sort updated|created|title|importance] [--limit 20]
memory append TARGET TEXT [--section S] [--timestamp]
memory update TARGET [--title T] [--kind K] [--scope S] [--importance N] [--source TEXT]
                     [--project ID] [--expires DUR|ISO|none] [--tags SPEC] [--owner ID]
memory forget TARGET [--force]
memory forget --expired [--force]
```

New memories are shared facts with importance 3, unless you say otherwise. `private` hides a memory from
other agents' lists. It does not protect the file.

`recall` combines how well a memory matches, its importance and its age:

```
importance = 0.6 + 0.1 × importance
recency    = 0.5 ^ (days since update / 90)
score      = match × importance × (0.35 + 0.65 × recency)
```

`--no-decay` ignores age. `--supersedes` hides the old memory from recall but keeps its file.

## `shards scratch`

```
scratch set    NAME [--body TEXT] [--file PATH] [-] [--agent ID]
scratch append NAME TEXT [--section S] [--timestamp] [--agent ID]
scratch get    NAME [--agent ID]
scratch list   [--agent ID] [--all-agents] [--since DUR|ISO]
scratch clear  NAME [--agent ID] [--force]
```

Each agent has its own pads, addressed by name. `set` replaces the whole pad, and `-` reads it from stdin.
`--agent` opens another agent's pads.

## `shards asset`

```
asset add    PATH [--title T] [--caption TEXT] [--attach ID] [--tags CSV] [--owner ID]
asset get    ID [--full] [--meta-only]
asset path   ID
asset list   [--media-type MT] [--tags CSV] [--any-tag] [--owner ID] [--mine] [--since DUR|ISO]
             [--sort updated|created|title|bytes] [--limit 20]
asset attach ID TARGET [--section S]
asset detach ID TARGET
asset remove ID [--force]
asset gc     [--apply]
```

`add` copies the file. Adding the same content again returns the existing ID. `path` prints where the file is,
ready to pass to another program. `attach` embeds the asset in a note, task or memory.

`remove` deletes the file for good, and refuses if something still uses it unless you pass `--force`. `gc`
reports leftover files, and removes them with `--apply`.

## `shards agent`

```
agent list
agent show NAME
agent new  NAME
```

Agent folders default to `agents/` in the workspace; a configured directory can live elsewhere. `show` lists discovered skill manifests, and `new` creates missing standard files without overwriting anything. See [Workspaces](workspaces.md).

## `shards search`

```
shards search [QUERY] [--space CSV] [--type T] [--kind K] [--tags CSV]... [--owner O]
              [--status CSV] [--project ID] [--engine auto|indexed|builtin|substring]
              [--threshold F] [--limit 10] [--full] [--meta-only]
shards search --health
```

The result is one JSON array. Each hit has `id`, `type`, `title`, `score` and `path`, and usually a `snippet`.
Files that Shards did not create have no `id`. Without a query, `--tags` returns everything with all of those
tags.

Search covers every space except scratch, unless you set `--space` or `[search].spaces`.

| Engine | Use it for |
|---|---|
| `auto` | The default: `indexed` if it is [set up](configuration.md#search), otherwise built-in |
| `builtin` | Keyword search |
| `indexed` | Search by meaning |
| `substring` | Simple text matching |

If `indexed` does not answer within 30 seconds, the built-in engine does. `--health` says which engine would
run, and why.

Keep the `indexed` index up to date with either of these:

```bash
shards reindex       # once
shards watch         # continuously, until you stop it
```

`watch` takes `--once`, `--debounce`, `--space`, `--no-index`, `--no-reconcile` and `--no-todoist`. It also
runs the Todoist sync, unless the vault is [linked to a hub](#shards-sync). Only one can run per vault.

## `shards todoist`

Copies your Todoist tasks into the vault and can send changes back for the projects you choose.

```bash
shards todoist connect            # store a token, add the settings, run the first sync
shards todoist status             # when it last ran, and any error
shards todoist projects           # which projects can be changed from Shards
shards todoist pull [--dry-run]   # Todoist to vault only
shards todoist sync [--dry-run]   # both directions
shards todoist token set|clear|status
```

```toml
[todoist]
projects = ["Work", "Home"]       # Shards may change these; leave empty to change none
interval_secs = 300               # how often `shards watch` syncs; 0 turns that off
```

- Every project is copied into the vault. Only the listed projects receive changes.
- If both sides changed the same field, Todoist wins. Your version is saved under `.conflicts/` in the tasks
  folder.
- `pull` leaves tasks that you edited in the vault alone and reports them as `diverged`.
- Todoist decides the next date of a recurring task.
- **Deletes travel both ways.** A task deleted in Todoist goes to your system Trash. In a listed project,
  deleting the task file completes the task in Todoist.
- The token is kept in the macOS keychain or a private file, and is never printed. You can also provide it as
  `TODOIST_API_TOKEN`.
- In a vault [linked to a hub](#shards-sync), the hub does the syncing: `todoist sync` asks it to run now, and
  `todoist pull` is refused.

## `shards sync`

Syncs your tasks with a [hub](../crates/shards-server/README.md) that you deploy yourself, so cloud agents and
other laptops see them.

```bash
shards sync setup --hub URL [--device NAME] [--memories] [--forwarding]
shards sync status                            # the link, and what is not synced yet
shards sync --once [--allow-deletes]          # run one sync pass now
shards sync conflicts                         # versions a merge kept aside
shards sync resolve NAME --keep current|other
shards sync restore ID                        # bring back a task the hub deleted
shards sync unlink [--force]                  # stop syncing
shards sync token create AGENT [--spaces CSV] [--profile NAME] [--allow CSV] [--read-only] [--days N]
shards sync token list
shards sync token revoke ID
```

`setup` and the `token` commands ask for the hub's admin secret at a hidden prompt, or read
`SHARDS_HUB_ADMIN_SECRET`.

- The daemon of a linked vault syncs on its own, and does not exit when idle.
- An agent token defaults to tasks. See [extended links](sync.md#extend-a-trusted-link) before enabling memory replication or access to local spaces.
- `task claim` asks the hub at once. If someone else got there first, it exits with 4. If the hub does not
  answer within 3 seconds, the claim stands for now and is checked at the next sync.
- Deletes that look like an accident, such as many tasks missing at once, are held. `status` lists them, and
  `--once --allow-deletes` sends them.
- `--once` does not exit with 0 if the hub refused some changes. They stay here and are tried again.

The [hub guide](../crates/shards-server/README.md) covers deployment, tokens and limits.

## Overviews and admin

| Command | Shows |
|---|---|
| `recent-activity` | What changed, newest first |
| `session-start` | An agent's tasks, mentions, memories and recent changes. `--budget N` limits the size |
| `project ID` | A project and its tasks |
| `graph ID` | What an item links to. `--direction in` shows what links to it |
| `build-context ID` | An item together with the text of what it links to, up to `--depth` |
| `status` | Counts, broken links, old locks, claims and where each space is |
| `dashboard` | A live, read-only view in the terminal. `q` quits |

These never change anything. `graph` and `build-context` leave out assets unless you pass
`--space notes,tasks,memories,assets`.

| Command | Does |
|---|---|
| `init` | Creates the config and vault. See [Configuration](configuration.md) |
| `config path`, `show`, `get`, `set` | Reads and changes settings |
| `completions SHELL` | Prints a completion script |
| `mcp` | Starts the [MCP server](mcp-reference.md) |

## `shards daemon`

The CLI, the app and the MCP server share [one daemon per vault](concepts.md#one-vault-one-daemon). It starts
when it is needed.

| Command | Does |
|---|---|
| `daemon status` | Shows whether it is running, without starting it |
| `daemon start` | Starts it and keeps it running until you stop it |
| `daemon stop` | Stops it. If it is still busy after 5 seconds, says so and leaves it running |

After an upgrade, stop the daemon so that the next command starts the new version.

If a command reports `outcome_unknown`, the connection was lost and the change may have been made. Read the item
before you try again.

## `shards install`

```
install [--agents claude,codex] [--dry-run] [--undo]
install --local [DIR] [--dry-run] [--undo]
```

| Flag | Does |
|---|---|
| `--agents claude,codex` | Sets up only these agents. Default: every one found on PATH |
| `--local [DIR]` | Writes the Shards instruction block into `DIR/AGENTS.md`, default this folder. Cannot be combined with `--agents` |
| `--dry-run` | Prints every change and makes none |
| `--undo` | Removes only what install added |

- Without `--agents`, in a terminal, install lists the agents it found and lets you type numbers to leave some out.
  Press Enter to keep them all.
- For each agent it writes a local marketplace under `~/.shards/plugin/` and registers it through that agent's
  own `plugin` commands. The plugin has the `shards` and `using-shards` skills and starts `shards-mcp`, with
  `SHARDS_AGENT` set to `claude-code` or `codex`. It also sets `SHARDS_CONFIG_PATH` when you use a config other
  than the default, and a later plain run keeps it; `--config` chooses again. `--vault` and `$SHARDS_VAULT` are not
  carried into the plugin. `shards-mcp` must be on PATH or beside `shards`.
- A separate `CLAUDE_CONFIG_DIR` or `CODEX_HOME` gets its own marketplace folder, so profiles do not affect each other.
- A plugin you disabled stays disabled when install updates it.
- The plugin it installs has no hooks. The guarded plugin is built separately; see [MCP reference](mcp-reference.md#local-agent-harness).
- If an entry named `shards` already exists in the agent and install did not create it, install leaves it alone and says so.
- When a config exists, the agent's identity is added to `[tasks].collections`. `--undo` does not remove it.
  A running daemon is stopped so that it reads the new list, and started again if it was kept running or serves a
  hub or the network. Restart the desktop app if it is open.
- `--undo` unregisters the plugin and deletes its marketplace folder. With `--local`, it removes the marked blocks,
  and deletes a file that is left empty.
- `--local` writes the block between `<!-- shards:instructions:start -->` and `<!-- shards:instructions:end -->`.
  It adds `@AGENTS.md` to `CLAUDE.md` inside its own marked block. It skips `CLAUDE.md` when that file is a link to
  `AGENTS.md`, or already imports it. If `CLAUDE.md` is a link to another file, add `@AGENTS.md` to that file by hand.
- Markers and `@AGENTS.md` lines inside a code fence are ignored.
- If the markers are unpaired, out of order or repeated, a code fence is left open, or a file is not UTF-8, install
  refuses and writes nothing.
- Exit status is 1 when an agent's own command failed.

## Errors

| Code | Meaning |
|---|---|
| 0 | It worked |
| 1 | A file, connection or internal problem, or you answered no to a prompt |
| 2 | Something in the command or config is not valid |
| 3 | Not found, or nothing is ready for `task next` |
| 4 | Conflict: claimed by someone else, locked, or changed since you read it |
| 5 | Blocked: `--strict` refused a task that is waiting for another |

With `--json`, an error is one JSON object on stderr:

```json
{"kind":"not_found","message":"note not found: nope",
 "next_action":"check the id and retry, or list to find the right one",
 "id_or_slug":"nope","candidates":["n-1WVR"]}
```

`candidates` suggests similar items. `retry_after_ms` appears when something was locked for a moment.

## Deleting

`note delete`, `task delete`, `memory forget`, `scratch clear` and `asset remove` ask first in a terminal. In
scripts, and with `--json` or `--quiet`, they refuse unless you pass `--force`.

Everything except assets goes to the system Trash, or to `.shards/trash/` in the vault if there is none. To
restore an item, move its file back. With `SHARDS_TRASH=off`, these commands refuse; `asset remove` still deletes.
