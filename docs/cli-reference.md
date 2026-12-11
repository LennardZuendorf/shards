# Shards CLI reference

Every verb, flag, output class and exit code. `shards --help` is always the source of
truth for the live command list; this page is the shape behind it. Back to the
[README](../README.md).

---

```
shards [--version] [--json] [--quiet] [--owner ID] [--mine] [--config PATH] [--vault PATH] <command>
```

`--json`, `--quiet` and `--mine` are accepted **on either side of the command name** on every
command, admin commands included, with identical effect. One spelling on each side is accepted;
spelling the same flag twice on one side is exit 2 (`the argument '--json' cannot be used multiple
times`).

`--owner` is accepted **before the command name** on every command, where it is the acting
identity. A trailing `--owner` is accepted only by the verbs that declare one of their own, and
there it is that verb's owner argument:

- `task new`, `note new`, `memory new`, `asset add` — the owner written, and the acting identity.
- `task list`, `note list`, `memory list`, `memory recall`, `asset list`, `search`,
  `recent-activity` — the exact `owner` filter, and the acting identity.
- `session-start` — the warm-start identity, not a filter: it builds *that agent's* `mine`/`me`
  view, so it matches `owner` or `claimed_by`, the same rule as `--mine`.
- `task update`, `note update`, `memory update`, `note adopt` — that entity's `owner` only; the
  acting identity is unchanged, so put `--owner` before the command name to act as someone else.

Every other verb takes `--owner` on the global side only: `shards task claim X --owner comet` is
exit 2, while `shards --owner comet task claim X` claims as `comet`. `shards <verb> --help` lists
the flags a verb itself declares.

For the filter verbs in that list, `--owner` is an exact match on the `owner` field and never
matches `claimed_by`; `--mine` is the owner-or-`claimed_by` lens against the acting identity. So
after `shards --owner comet task claim X`, `shards task list --owner comet` does not list X (its
owner is whoever created it), while `SHARDS_AGENT=comet shards task list --mine` does.

**Output classes.** Every command declares one, so precedence is never a guess:

| Class | Commands | Rule |
|---|---|---|
| **M** — mutation | create, append, update, claim, release, finish, cancel, delete, block, unblock, `scratch set`, `asset add`/`attach`/`detach`, `config set` | `--quiet` beats `--json`. Quiet prints the id (or name) alone; JSON is `{"id", …fields, "updated"}` in that order |
| **L** — listing / lens / object / admin | `get`, `list`, the five lenses, `task next`, `asset path`, `asset gc`, `init`, `status`, `reindex`, `watch`, `config` | `--json` beats `--quiet` |
| **S** — search | `search`, `memory recall` | output is *always* one JSON array line; `--json` is accepted and inert; `--quiet` suppresses only the stderr degradation notice |

Timestamps render identically everywhere: `YYYY-MM-DDTHH:MM:SS[.ffffff]Z`, microseconds only when
non-zero. Human previews are a plain 200-code-point slice of the body.

## `shards daemon`

The desktop, CLI and local MCP adapter connect to the same daemon for the selected vault. A vault command starts it on demand. Help, version, completions and configuration bootstrap run locally.

| Command | Behavior |
|---|---|
| `shards daemon status` | Check whether the vault has a running daemon and see its PID. |
| `shards daemon start` | Start the daemon or keep the existing process running until explicitly stopped. |
| `shards daemon stop` | Ask the verified owner to shut down. Finish active work and close live subscriptions if it reports busy. |

After upgrading the package, compatible clients can continue using the running daemon. To switch it to the installed version, stop it and issue a new vault command. A client reports incompatible versions before dispatch. If a mutation reports `outcome_unknown`, read the affected record before attempting another write.

## `shards note`

`new` · `adopt` · `append` · `update` · `get` · `list` · `delete`

```
note new    TITLE  [--type note|log|decision|reference|project] [--tags CSV] [--owner ID]
                   [--body TEXT] [--file PATH]
note adopt  PATH... [--owner ID]
note append TARGET TEXT [--section S] [--timestamp]
note update TARGET [--tags SPEC] [--type T] [--title TEXT]
note get    TARGET [--full] [--meta-only] [--related] [--foreign]
note list   [--tags CSV] [--any-tag] [--owner ID] [--type T] [--since DUR|ISO]
            [--sort updated|created|title] [--limit 20] [--foreign]
note delete TARGET [--force]
```

`TARGET` is an `n-` id or a title slug. Types route into folders under the notes root: `note` →
`<notes>/`, and `log`/`decision`/`reference`/`project` → `logs/`, `decisions/`, `references/`,
`projects/`. Rows are `{id}··{type}··{title}` (two spaces).

`--tags` on `update` is a grammar, not a list: bare `x,y` **merges** (additive, idempotent),
`=x,y` replaces the whole list, `+x,-y` is a per-token delta. A mixed spec is exit 2 rather than
a guess.

`--foreign` surfaces non-shards Markdown living in the notes space (`id: null`, title from the
first `# H1`, else the filename stem). Foreign files stay invisible to every mutating verb.
`note update --title` prints one stderr advisory when the rename dangles `[[Old Title]]`
backlinks — an advisory, never a refusal: shards does not rewrite bodies it did not write.

## `shards task`

`new` · `update` · `append` · `set-body` · `claim` · `release` · `finish` · `cancel` · `get` ·
`list` · `delete` · `block` · `unblock` · `next`

```
task new     TITLE [--priority urgent|high|normal|low] [--tags CSV] [--owner ID] [--body TEXT]
                   [--project ID] [--blocks CSV] [--blocked-by CSV]
                   [--due DATE] [--deadline DATE] [--recur RRULE] [--recur-from due|completion]
                   [--parent ID] [--section NAME] [--order NUM]
task update  TASK_ID [--priority P] [--tags SPEC] [--title T] [--project ID] [--owner ID]
                     [--blocks CSV] [--blocked-by CSV] [--status open]
                     [--due DATE] [--deadline DATE] [--recur RRULE] [--recur-from due|completion]
                     [--parent ID] [--section NAME] [--order NUM]      ("" clears each)
task append  TASK_ID TEXT [--section S] [--timestamp]
task set-body TASK_ID TEXT [--expect-sha256 HEX]
task claim   TASK_ID [--strict | --no-strict] [--takeover]
task release TASK_ID [--force] [--takeover] [--note TEXT]
task finish  TASK_ID [--outcome TEXT] [--expected-due DUE] [--final]
task cancel  TASK_ID [--reason TEXT]
task get     TASK_ID [--full] [--meta-only]
task list    [--status CSV] [--owner ID] [--mine] [--tags CSV] [--any-tag] [--project ID]
             [--since DUR|ISO] [--stale DUR|ISO] [--available] [--ready] [--blocked]
             [--due-before DATE] [--due-after DATE] [--overdue] [--has-due]
             [--parent ID|none] [--section NAME|none]
             [--sort updated|created|title|priority|due|order] [--limit 20 | --all]
task delete  TASK_ID [--force]
task block   TASK_ID --on CSV
task unblock TASK_ID [--on CSV] [--all]
task next    [--claim] [--strict] [--mine] [--project ID] [--tags CSV]
```

`TASK_ID` is id-only — a title slug never resolves a task. Status routes the file:
`open`/`claimed` live in `<tasks>/open/`, `done`/`cancelled` in `<tasks>/done/`, each walked
non-recursively. Rows are `{id}\t{status}\t{claimed_by|-}\t{due|-}\t{priority|-}\t{title}`, with
`-` for an absent value and the free-text title last — the `due` and `priority` columns are what
`task next` ranks by.

`task list` stops at 20 rows unless you say otherwise. **`--all`** lists every matching task,
whatever the cap; it cannot be combined with an explicit `--limit`. A negative `--limit` keeps
its historical unbounded meaning, and `--limit 0` is now exit 2 with
`invalid limit: 0 (use --all to list every task)` — a zero cap cannot also mean "everything",
and a silent empty list reads as an empty vault. When a listing is capped, exactly one line
goes to stderr (`showing 20 of 41 tasks — use --all`, suppressed by `--quiet`), and `--json`
always answers `{"tasks": [...], "total": N}` where `total` is the true match count before the
cap. `--all` and an uncapped result keep that same shape with `total` equal to `len(tasks)`.

`claim` is an atomic test-and-set under an `O_EXCL` lock: reclaiming your own task from the same
session is a no-op that does not rewrite the file (a session-less claim by the same actor is
adopted: the session keys are written once), and another agent's claim — or a second live
session of the same actor (`--harness` and `--session` together) — is exit 4 unless `--takeover`
applies to a claim untouched for two days. `release`, `cancel` and a
non-recurring `finish` are idempotent the same way — a second `finish` adds no second
`## Outcome` section and does not bump `updated`; a recurring `finish` advances `due` each time,
so it is not idempotent. `--since` is a recency floor, `--stale` its exact inverse.

`task set-body` replaces a task's description instead of extending it. `task get --json` reports
`body_sha256` for the description it handed you; pass that back as `--expect-sha256` and the write
is refused (exit 4, kind `conflict`) if the description on disk is no longer that one — nothing
is written, the task file keeps its managed line and `line_digest`, and the refused draft is kept
as a task file under `<tasks>/.conflicts/`, whose path the refusal names. Without
`--expect-sha256` it overwrites, which is what a caller with no draft of its own wants and what a
racing writer must not do.

**Priorities** (highest first): `urgent`, `high`, `normal`, `low`. They map Todoist's P1–P4, and
`--sort priority` puts unset last.

**Task model v2 fields** are written when set, plus two actor stamps written whenever an identity
resolves:

- `due`: `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`, floating local time (no zone). `deadline`:
  `YYYY-MM-DD`, a hard limit separate from `due`; it may fall before the due date.
- `recur`: an RRULE subset: `FREQ=DAILY|WEEKLY|MONTHLY|YEARLY`, `INTERVAL=n`, `BYDAY=MO,WE`
  (weekly), `BYMONTHDAY=1,-1` (monthly), `BYMONTH=2;BYMONTHDAY=29` (yearly). Anything else is
  exit 2. `recur_from`: `due` (default, Todoist "every") or `completion` ("every!").
  A rule written without a `due` starts on the first occurrence on or after today (pinning the
  intended day when that occurrence itself clamps); clearing
  `due` while the rule stays is `recur requires due`, and `recur_from` without a rule is
  `recur_from requires recur` (both exit 2, writing nothing). Clearing `recur` also clears
  `recur_from`.
- `parent` (an existing task id, no self or cycle), `section` (free text) and `order` (a number;
  lower sorts first).
- `completed`: set on finish, cleared on reopen (`task update ID --status open`).
- `created_by` (once, on create) and `updated_by` (on every write that changes the file): the
  acting identity from `[core].agent` / `SHARDS_AGENT`, never `--owner`; a write with no identity
  removes `updated_by`.

**Finishing a recurring task** does not close it. `due` moves to the next occurrence (and
`deadline` by the same number of days), any claim is released, `completed` is set, the body is
not touched, and the result reports `next_due`. A day that does not exist in a month clamps to
the last day, and the rule is then stored with that day pinned, so the series does not drift.
Each finish advances once more, so a caller that may retry passes `--expected-due` (the `due` it
saw): when the stored `due` differs, the finish writes nothing and warns. A stored `recur` that
does not parse never blocks a finish: the task closes and a warning says why. **`--final`** ends
a series instead of advancing it: the ordinary finish applies (status `done`, `completed`, an
`## Outcome` section, the file in `<tasks>/done/`) and no `next_due` is reported; the rule stays
in the file as history.

On `task list`, `--parent none` and `--section none` keep only tasks where that relation is
absent — a predicate on the frontmatter, not a match on the word "none".

## The task dependency graph

`blocked_by` is authoritative; `blocks` is a best-effort mirror maintained one file at a time,
under that file's own lock. **Readiness is derived, never stored** — it is computed at read time
from the union of both edge directions, so no verb ever writes another entity's file as part of
its own transaction and there is no stored flag to go stale.

- `task block T --on B1,B2` adds edges (additive, order-preserving); `task unblock T --on B1` or
  `--all` removes them. Both are idempotent, and a self-edge or a cycle is exit 2
  (`dependency cycle: t-a -> t-b -> t-a`).
- `task list --ready` = `--available`, unblocked **and** not resting (a recurring task due after
  today); `task list --blocked` = open or claimed
  with at least one unsatisfied blocker. `--available` stays deliberately dependency-blind.
- `task get` prints a `ready: true|false` line and appends `"ready"` after `body`, with
  `body_sha256` last, in `--json`.
- `task claim --strict` refuses a blocked task with **exit 5**, writing nothing. Without
  `--strict` the claim succeeds and prints `task t-x is blocked by t-a, t-b` on stderr. The
  default comes from `[tasks].strict`.
- `task finish` / `task cancel` report the tasks their completion unblocked as
  `"unblocked": [...]` — a report, not a cascade of writes.
- `task next` is the "give me work" primitive: it selects the ready, unclaimed task that is due
  soonest — a task due today outranks an undated one of any priority, `priority` breaking ties
  among tasks with the same due — and, with `--claim`, takes it in the same invocation, retrying
  across candidates when it loses a race. Nothing ready is exit 3 (`no ready task`).

### Running a bounded agent loop

`task next --claim` (MCP `shards_task_next` with `claim: true`) is the entry call: it only ever
returns a ready, unclaimed task. Wrap it in a loop you bound yourself — the CLI holds no budget.

- **exit, success** — `task finish ID --outcome TEXT`. The outcome is what the next reader sees;
  finishing with no outcome is the one thing rule 6 of the agent playbook rules out.
- **exit, not finishable** — `task release ID` hands the task back untouched; `task block ID --on
  ...` records a real dependency you discovered (rule 7). `cancel` is neither: it is for tasks
  that should not exist.
- **stop** — `task next` exits **3** with `no ready task`. That means the queue is drained: stop.
  The MCP envelope says the same in `message`. Its generic `next_action` ("check the id and
  retry") does not apply, because `next` never took an id — do not retry it.
- **handoff** — `owner` is the assignment, `claimed_by` the current holder, and a claim never
  looks at `owner`. Hand off with `task update ID --owner NEXT`, then `task release ID`: between
  the two writes the task is still held by you while already assigned to them, and the moment you
  release it, anyone may claim it whoever `owner` names.
- **recovery** — your own abandoned claim is cleared by re-running `task release ID`; a peer's
  needs `task release ID --takeover` once it is two days stale (`shards_task_release` has
  `takeover`, not `force`), or `--force` to override a live one. Forcing is
  the override — you stay yourself and do not act as the stale holder. Find one with
  `task list --status claimed --stale <dur>`.

## `shards memory`

`new` · `append` · `update` · `get` · `list` · `recall` · `forget`

```
memory new    TITLE [--kind fact|preference|procedure|insight|episode] [--scope shared|private]
                    [--importance 1..5] [--source TEXT] [--expires DUR|ISO] [--supersedes m-ID]
                    [--tags CSV] [--owner ID] [--body TEXT] [--file PATH]
memory append TARGET TEXT [--section S] [--timestamp]
memory update TARGET [--tags SPEC] [--title T] [--kind K] [--scope S] [--importance N]
                     [--source TEXT] [--expires DUR|ISO|none] [--owner ID]
memory get    TARGET [--full] [--meta-only] [--related]
memory list   [--kind K] [--scope S] [--tags CSV] [--any-tag] [--owner ID] [--mine]
              [--min-importance N] [--since DUR|ISO] [--include-expired] [--include-superseded]
              [--sort updated|created|title|importance] [--limit 20]
memory recall QUERY [--kind K] [--tags CSV] [--owner ID] [--mine] [--min-importance N]
                    [--limit 10] [--threshold F] [--no-decay] [--include-expired]
                    [--meta-only] [--full]
memory forget TARGET [--force] [--expired]
```

A memory is a note-shaped Markdown file with the id prefix `m-`, laid out **flat** in the
memories space — no identity-derived folders, so a typo'd `$SHARDS_AGENT` cannot fork a namespace,
and no memory verb ever moves a file. Reads are recursive, so filing memories into subfolders by
hand keeps working. `TARGET` is an `m-` id or a title slug.

| field | default | meaning |
|---|---|---|
| `kind` | `fact` | `fact` \| `preference` \| `procedure` \| `insight` \| `episode`; closed on write, free-form on read |
| `scope` | `shared` | `private` is hidden from listings whose effective owner differs — a courtesy filter, never a security boundary |
| `importance` | `3` | 1..5; a sort and ranking key, never a cutoff |
| `source` | `null` | free text: an id, a URL, a session label. Never interpreted |
| `expires` | `null` | soft TTL; expired memories drop out of `list` and `recall`, and **nothing is ever deleted automatically** |
| `superseded_by` | `null` | set by `memory new --supersedes m-OLD`; excluded from recall and default listings, kept for the audit trail |

There is no `use_count`, no `last_used` and no touch-on-read: a read verb that writes would break
idempotence, contend locks and dirty git on every hit. `recall` ranks

```
importance_weight = 0.6 + 0.1 * importance          # 0.7 .. 1.1
recency           = 0.5 ^ (age_days / 90)           # age from `updated`, not `created`
final             = match_score * importance_weight * (0.35 + 0.65 * recency)
```

so a re-confirmed memory stays hot; `--no-decay` drops the recency term for audits. Decay is
ranking, never deletion — expiry, supersession and `memory forget` are the only ways a memory
leaves recall. `memory forget --expired` is the bulk sweep, under the same delete guard.

## `shards scratch`

`set` · `append` · `get` · `list` · `clear`

```
scratch set    NAME [--body TEXT] [--file PATH] [-] [--agent ID]
scratch append NAME TEXT [--section S] [--timestamp] [--agent ID]
scratch get    NAME [--agent ID]
scratch list   [--agent ID] [--all-agents] [--since DUR|ISO]
scratch clear  NAME [--force] [--agent ID]
```

Scratch is name-addressed, not id-addressed: the file lives at
`<scratch>/<slugify(agent)>/<slugify(name)>.md` and carries a six-key frontmatter block
(`type`, `name`, `agent`, `tags`, `created`, `updated`) so one reader, one row parser and one
filter path serve the whole system. Both path components are validated the same way: a name —
or an `--agent` identity — that slugifies to empty is exit 2, never a silent collapse to a
shared file.

`set` is a whole-body overwrite and is idempotent — an identical body leaves the file's bytes
untouched. `-` reads the body from stdin (the one place shards reads stdin outside `shards mcp`).
`get` prints the body **verbatim**, with no preview truncation. `--agent ID` addresses a peer's
namespace for both reads and writes; identity here is a convention, not a boundary.

Scratch is excluded from the default search corpus, from `recent-activity`, `graph`,
`build-context` and `session-start`. It is a workbench, not memory — `search --space scratch`
opts in explicitly.

## `shards asset`

`add` · `get` · `path` · `list` · `attach` · `detach` · `remove` · `gc`

```
asset add    PATH [--title T] [--tags CSV] [--owner ID] [--caption TEXT] [--attach ID]
asset get    ASSET_ID [--meta-only] [--full]
asset path   ASSET_ID
asset list   [--tags CSV] [--any-tag] [--owner ID] [--mine] [--media-type MT]
             [--since DUR|ISO] [--sort updated|created|title|bytes] [--limit 20]
asset attach ASSET_ID TARGET [--section S]
asset detach ASSET_ID TARGET
asset remove ASSET_ID [--force]
asset gc     [--apply]
```

An asset is a blob plus a sidecar sharing one stem:

```
assets/a-7Q3KDX9M.png     the bytes, verbatim
assets/a-7Q3KDX9M.md      an ordinary shards entity: filename, media_type, bytes, sha256, blob
```

**The id is the content address** — `a-` plus Crockford base32 of `sha256(bytes)` — so
`asset add` is idempotent by content: identical bytes return the same id, write nothing, do not
bump `updated`, exit 0, and say so on stderr. Ingest is **copy only**; `move` and `link` were
rejected as a data-loss footgun. The blob is written **before** the sidecar, and a failed sidecar
write unlinks the blob: a crash can leave an orphan blob that `asset gc` finds, never a sidecar
pointing at nothing. The source extension is kept only when it is lowercase `[a-z0-9]{1,12}`;
the original filename is preserved in frontmatter as data, never as a path component, so a
hostile filename can never traverse.

`asset attach a-X TARGET` appends `![[a-7Q3KDX9M.png]]` to the target's body through the ordinary
append path and links both `related` lists. Assets sit outside those lenses' default space set,
so pass `--space notes,tasks,memories,assets` to see the pair in `graph`/`build-context`. `asset path` prints the absolute blob path and nothing else — that is what gets piped into
an image tool. `asset remove` on a still-referenced asset is exit 2 unless you pass `--force`.

## `shards search`

```
shards search [QUERY] [--type T] [--tags CSV]... [--owner O] [--status CSV] [--kind K]
            [--project ID] [--space CSV] [--engine auto|indexed|builtin|substring] [--limit 10]
            [--threshold F] [--meta-only] [--full] [--health]
```

Output is **always** one JSON array line on stdout. `--tags` is comma-split *and* repeatable and
every tag is ANDed; `--status` is a CSV union whose unknown value is exit 2, exactly as on
`task list`. With no query it becomes an exact tag pull (`score = 1.0`, metadata only). Hit keys,
in order: `id`, `type`, `title`, `score`, `path` always; then `tags`, `owner`, `updated`,
`snippet` and `space` when they apply. There is no `body` key — `--full` overloads `snippet`.
`--project ID` scopes hits to one project's envelope — its notes, tasks and memories, by the
same rules `shards project` reports. The seed resolves before any engine work: an id that does not
resolve exits 3 with `candidates`, and a foreign file answers
`seed is not shards-native (no shards id)`.

Engines:

| `--engine` | Behaviour |
|---|---|
| `auto` (default) | `indexed` when `[search].hybrid` is on, a collection is configured and the binary is on `PATH`; otherwise the built-in engine |
| `indexed` | the `indexed` branch even with `hybrid = false`; degrades with the standard notice when unavailable |
| `builtin` | BM25-lite over the corpus, with the four legacy tiers (title-exact 1.0, title-substring 0.8, tag 0.6, body 0.4) kept as score floors |
| `substring` | the legacy scoring and head-of-body snippets, byte-for-byte |

`indexed` invocations get a 30-second wall clock; a timeout, a missing binary, a non-zero exit
or an unrecognised payload degrades to the built-in engine with one stderr notice and is never an
error. The effective threshold is sent as `--min-relevance` (`0.1500` for `memory recall`).
`--space` defaults to `[search].spaces` (notes, tasks, memories, assets — scratch is opt-in)
and is applied on both engines. `--health`
short-circuits before everything else, never shells `indexed`, and reports which branch would run
and why:

```json
{"mode":"fallback","hybrid_configured":true,"collection":null,
 "daemon_up":false,"indexed_binary_available":false,
 "reason":"no collection configured ([search].collection unset)"}
```

`--threshold` resolves as the flag, then `[search].threshold` **only when it is physically
present in the TOML**, then the engine's own `0.4` floor. That is why `shards init` omits the key:
writing the nominal `0.65` makes the tag and body tiers unreachable.

Two commands keep an external index fresh, and both are optional:

```bash
shards reindex               # `index update C`, else one `index create files --path <vault>`; always exit 0
shards watch                 # foreground watcher: reconcile misfiled files + incremental index
shards watch --once          # one sweep and exit
```

The collection is vault-wide: `reindex --space X` still parses, but prints
`reindex: the indexed collection is vault-wide; --space no longer narrows it` and indexes the
vault root. `search --space` narrows at query time instead.

`shards watch` is an accelerator, never a gatekeeper: every command behaves identically whether or
not a watcher is running. A second watcher on the same vault exits 4.

## `shards todoist`

Mirrors Todoist into the tasks space and, for projects you allow, pushes local changes back.

```toml
[todoist]
token_env = "TODOIST_API_TOKEN"   # env var holding the API token; a .env beside the config or in the vault root also works
projects = ["Work", "Home"]       # push allow-list; empty pushes nothing
base_url = "https://api.todoist.com"
```

```
shards todoist pull [--dry-run]      # mirror every project into tasks; read-only toward Todoist
shards todoist projects              # list projects and whether each is pushed
shards todoist sync [--dry-run]      # pull, merge per field, push allow-listed local changes
```

- `pull` creates and updates task files for every Todoist project. A pulled task whose file you
  edited is reported `diverged` and left alone.
- `sync` compares each linked task with the last agreed snapshot in `.shards/todoist/<id>.json`.
  A change on one side wins for that field; a local change reaches Todoist only for a listed
  project. If both sides changed one field, Todoist wins and your version is copied to
  `tasks/.conflicts/<id>.<stamp>.md`.
- Todoist owns the next occurrence of a recurring task: a tick or `task finish` sends one close.
- A task deleted in Todoist moves to the platform Trash; a file you delete here closes the task
  in Todoist (listed projects only) and leaves a marker in `.shards/todoist/deleted/` so the next
  pull does not bring it back. To restore: move the file back out of the Trash, or reopen the
  task in Todoist.
- `--dry-run` writes and sends nothing. `--json` prints the report. The token never appears in
  output.

## Lenses and admin

Read-only lenses, all accepting `--space CSV`: `recent-activity` (`--since`, `--owner`, `--mine`,
`--limit`), `build-context SEED_ID` (`--depth`), `graph SEED_ID` (`--depth`,
`--direction out|in|both`), `project PROJECT_ID`, and `session-start` (`--owner`, `--team`,
`--meta-only`, `--no-memories`, `--budget`). `session-start` composes tasks → mentions →
memories → recent activity, deduped by id with the earlier section winning and a `reason` on
every entry; `--budget N` trims bodies first, then whole entries, and records the drop as one
final `{"reason": "truncated", "dropped": N}` entry.

Admin: `shards init`, `shards status`, `shards reindex`, `shards watch`,
`shards dashboard` (a live read-only terminal screen over the vault; `q` quits),
`shards config {path,show,get,set}`, `shards completions SHELL`, `shards mcp`. `shards status` is
strictly read-only and reports counts per space, freshness, dangling links (capped at 50, with
the real total alongside), stale locks, the per-agent claim breakdown, the dependency summary
(`blocked`, `ready`, `cycles`, `dangling_blockers`), every resolved space path and watcher
liveness. There is no `shards doctor`: `status` plus `config show` cover it.

## Exit codes and errors

| code | meaning |
|---|---|
| 0 | ok |
| 1 | io / infrastructure (`io error: {e}`); a declined delete prompt; an internal error |
| 2 | validation: a bad enum value, sort, tag spec or direction; an ambiguous slug; an unknown owner; a sandbox escape; a disabled space; a missing config; no body on a headless path; the delete guard; a referenced `asset remove`; a self-edge or a cycle; a non-finite `--threshold`; an unknown or wrong-typed `config set` key; a document over the 4 MiB readable limit; a parse failure; the no-args help case |
| 3 | not found — including any corrupt-frontmatter entity on a read or amend verb (kind `not_found`; it stays deletable, which is the repair path), a truncated or unparsable task file on a write (kind `malformed`, which names the file and deletes nothing), and `task next` with nothing ready |
| 4 | claim conflict, contended lock, a description write refused against a stale `--expect-sha256`, a second `shards watch` |
| 5 | blocked: `task claim --strict` / `task next --strict --claim` on a task with an unsatisfied blocker |

There is never a backtrace: a panic that escapes prints `internal error: {msg}` and exits 1.

Human mode writes one plain-text line to stderr. Under `--json`, a failure writes **one JSON
object** to stderr instead, with identical exit codes:

```json
{"kind":"not_found","message":"note not found: nope",
 "next_action":"check the id and retry, or list to find the right one",
 "id_or_slug":"nope","candidates":["n-1WVR"]}
```

`candidates` appears on a not-found (near misses by edit distance), `retry_after_ms` on a lock
conflict. Degradation notices — the substring fallback, a blocked claim, a duplicate title, a
dangling rename — are one stderr line, suppressed by `--quiet`, and **never** enter a payload.

**Terminal styling.** On a terminal only, output is lightly styled; nothing a machine reads
changes. Styling applies when the stream is a terminal (stdout for payloads, stderr for errors
and notices) and none of `NO_COLOR` (non-empty), `TERM=dumb`, `--json` or `--quiet` is in effect;
piped output is byte-identical to unstyled output. Rows keep their columns and order but are
padded instead of tab-separated, with ids and `-` dim, actor names bold and a dim footer such as
`3 tasks · 1 claimed`. An error is two lines: the `kind` in carnelian and the message, then a dim
`next  …` line. The root `--help` gains a `shards <version>` header and groups commands by space.
Only bold, dim and one foreground accent are used (truecolor `#E8622C`, 256-colour 202, else
16-colour yellow, chosen from `COLORTERM`/`TERM`); a background is never set. Dates stay ISO.

**Delete guard**, on `note delete`, `task delete`, `memory forget`, `scratch clear` and
`asset remove`: `--force` deletes immediately; without it, a machine path (`--json`/`--quiet`) or
a non-tty is exit 2 with nothing removed, and a tty prompts `Delete {id}? [y/N]: ` (anything but
`y` is exit 1). A delete moves the file to the platform Trash and the payload names where
(`"trash": {"path", "system"}`); with no Trash reachable it moves to `<vault>/.shards/trash/` and
says so, and `SHARDS_TRASH=off` refuses instead of unlinking. Versioning is the vault owner's job.

---
