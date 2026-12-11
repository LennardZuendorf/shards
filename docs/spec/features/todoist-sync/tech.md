---
type: feature-tech
feature: todoist-sync
status: slice-2
sibling: product.md
parent: ../../tech/architecture/README.md
updated: 2026-12-10
---

# Feature: Todoist Sync — Architecture (pull, merge, write-back)

The sync engine in the core pulls every Todoist project into the tasks space and, for tasks of
allow-listed projects, pushes local changes back. A stored base snapshot per linked task lets a
three-way merge tell which side changed which field. Todoist wins a same-field conflict; the
local version is kept. Removals go to the Trash. The synchronous library performs one run per call. Under the [daemon design](../../tech/architecture/tech-resident-core-design.md), clients delegate the run to the vault’s daemon and any enabled schedule runs there once per vault.

**Parent:** [../../tech/architecture/README.md](../../tech/architecture/README.md)
**Code:** `src/todoist/` (`client.rs`, `model.rs`, `store.rs`, `base.rs`, `merge.rs`, `sync.rs`,
`mod.rs`), `src/cli/todoist.rs`. `client.rs` holds the read calls and the write methods
(`update_task`, `move_task`, `close_task`, `reopen_task`, `get_task`).
**API coverage:** [research.md](research.md)
**Offline proof:** `tests/todoist_offline_scenario.rs`; results in [dogfood log](../../../research/todoist-dogfood.md)

---

## Configuration

```toml
[todoist]
token_env = "TODOIST_API_TOKEN"   # default
projects = ["Work", "Home"]       # push allow-list; pull mirrors every project
base_url = "https://api.todoist.com"
interval_secs = 300               # background sync every N seconds; 0 = off
background = true                 # false = never sync in the background
```

The token lookup order is: `token_env` in the process environment, the macOS keychain (service
`shards-todoist`, through `/usr/bin/security`), the owner-only file `~/.shards/secrets/todoist`
(mode 0600, written through an exclusive temp file and a rename), then a `.env` beside the config
and one in the vault root. `shards todoist token set|clear|status` manages it: `set` reads stdin or
a no-echo prompt and refuses an argv value; the keychain gets the token on stdin, never in argv;
`status` prints `present` and `source` only. The token never enters frontmatter, a log line, an
error or a written file: every HTTP failure names the request path and status only, and a test
feeds a 401 whose body echoes the credential to prove the body is never printed.

Every server project is pulled. `projects` only limits what is pushed back (product R1); an
allow-listed name with no matching server project is reported as missing.

## Identity model

| Key | Meaning |
|---|---|
| `id` | The vault's ordinary hash id (`t-…`), minted once at first pull. |
| `todoist_id` | The upstream Todoist task id. This is the join key, never the vault id. |
| `todoist_project` | The mirrored Todoist project name. `project` stays reserved for a vault project note (`n-…`). |
| `todoist_digest` | sha256 of the vault-representable snapshot the last pull wrote. |

A pull indexes the tasks space by `todoist_id`, so pulling the same Todoist task again updates
the existing file. It never mints a second id and never writes when the desired snapshot equals
the current one, which keeps a repeat pull byte-identical (`updated` included). Two vault tasks
carrying one `todoist_id` are ambiguous and are skipped with a report.

`todoist_digest` covers title, body, tags, priority, due, deadline, section, project, parent and
terminal state. It is the fast "unchanged" check. In **`pull`** (pull-only) a file whose digest
disagrees is reported **diverged** and left untouched, even when Todoist also moved; the check
repeats under the entity lock. In **`sync`** that rule is gone: a local edit is a change to merge
(see Three-way merge). A local claim or owner change is never a divergence: `claimed` and `open`
share one state value. `cancelled` keeps its own value instead of folding into `done`.

The digest is taken over the body **as the vault reads it back**, not over the raw description:
`taskline::without_line` drops the newline between the managed line and the body plus any leading
blank lines, so the description is normalised the same way before both the write and the hash. A
description that starts with a blank line would otherwise mark the pull's own output divergent.

Subtasks map to `parent` only when the parent is itself in the mirrored set and resolves in the
same pull. A parent outside the allow-list, an unresolved ancestor, or a loop skips the child
with a report. `blocked_by` is never inferred: Todoist has no dependency edge to copy.

## Field report

Every pull prints a per-task list of Todoist properties the vault cannot represent, in human and
`--json` output, even when the answer is "none". The report stays in `sync` output; a field shards does not write is reported, not dropped.

- `due.timezone` — the vault keeps a floating wall clock; a zoned datetime is converted to local
  time and the zone is lost.
- `duration`, `assignee_id`, reminders, comments, attachments and any other unrecognised task key
  — reported by name from the raw payload, so a new Todoist property is never silently dropped.
  The report is driven by an allow-list of the keys the mapping actually writes, so a property
  cannot be suppressed by being listed as "mapped" when it is not: `url`, `added_at`,
  `added_by_uid`, `assigned_by_uid` and `user_id` are reported today. `added_at` is the obvious
  candidate to become the vault's `created` in a later slice; until it does, it is reported.
- `section` — a `section_id` the mirror cannot resolve.
- An unparsable `due.date`, `due.datetime` or `deadline` is reported instead of guessed.

Mapped fields are `content` → `title`, `description` → body, `due` and `deadline` → calendar
fields, `priority` (API 4,3,2,1 = client p1..p4) → `urgent|high|normal|low`, `labels` → `tags`, project → `todoist_project`,
section → `section`, and completion → `status: done` plus `completed` (created in `tasks/done/`).

## Pull behaviour

- `--dry-run` runs the same reconciliation and prints the intended creates and updates; it writes
  nothing.
- A `429` is retried up to three times, honouring `Retry-After` when present, with a bounded
  fallback backoff; the number of retries is reported in the summary and in `retries`.
- Completion state comes from `/api/v1/tasks` and the last 90 days of
  `/api/v1/tasks/completed/by_completion_date`. Active rows win over history when both carry an id.
- `sync` runs the same fetch, creates new tasks through the pull path, then merges every linked
  task (below). `projects` lists projects only.

## Base snapshot

Per linked task, `.shards/todoist/<todoist_id>.json` holds `{snapshot, recur, remote_updated}`:
the field values both sides last agreed on, Todoist's recurrence rule string and its `updated_at`.
It is written atomically (exclusive temp file, fsync, rename), refuses a symlink, and rejects an
id that is not a safe file name. A missing base is `None`; a corrupt one is an error. If no base
exists and the file still matches the last pull's digest, the local file is the base; if the file
moved, the task is skipped with a note (a push would be a guess). A no-op sync writes no task
file and no base. The walk's dot-prefix skip keeps `.shards/` out of every scan.

## Three-way merge and conflicts

`merge.rs` is pure. Per field (title, body, tags, priority, due, deadline, section, project,
parent, state) it compares base, local and remote:

- equal sides: nothing; only one side differs from base: take that side (a local change is a
  push candidate);
- both differ from base and from each other: **Todoist wins** the live file. The prior local file is
  first copied to `tasks/.conflicts/<id>.<stamp>.md` and the report names the field.
- tags merge per tag (add and remove); only a tag changed differently on both sides conflicts.
- a cleared local priority counts as "no change"; the write puts the agreed priority back.

## Push mapping and move

Only tasks of an allow-listed project are pushed; a change in another project is held and stays
local. `update` carries title (`content`), body (`description`), tags (`labels`), priority, due
(`due_date` or `due_datetime`, one per call) and `deadline_date`. Priority maps urgent 4, high 3,
normal 2, low 1. A project, section or parent change goes through `POST /tasks/<id>/move`, one
destination field per call: project, then section, then parent; a cleared section or parent moves
the task to its project root. A name with no unique Todoist id (project, section, parent) is held
and reported as `unsupported push: <field>`, never guessed. Clearing a due and changing the due of
a recurring task are held. Close or reopen goes last (not idempotent for a recurring task). After
the sends, the base records exactly what went out, so a failed local write cannot repeat a send. A
failed push leaves the base untouched, is reported under `failed`, and the next run retries it; it
never stops other tasks.

## Removals, trash and the 404 rule

For a linked, non-terminal file whose Todoist id is in neither the active nor the completed list,
`GET /tasks/<id>` decides. The file goes to the platform Trash (`storage::trash`, never unlinked)
only when Todoist positively says deleted: `is_deleted`, or 404 while the id is also absent from
the 90-day completed window. A completed answer closes the file (a recurring one is kept open
with a note). Still open, or any error: nothing changes. Residual risk: a task completed more than
90 days before a sync, with no sync between, looks deleted; its file then goes to the Trash
(recoverable), not unlinked.

A local delete of a linked task closes it in Todoist only when no task file could be it (the scan
reads cleanly, and a second scan right before acting confirms; a truncated file, or one whose
frontmatter is not closed, counts as possibly holding the link) and the project is allow-listed.
A base with no readable file never produces a create.

Guards (`sync.rs`): when links exist, the scan finds no readable and no unreadable file and
`tasks::folders_present` is false (space disabled, or no `open/` and no `done/`), no local delete is
processed (no close, tombstone or trash) and one note is reported. `MAX_LOCAL_CLOSES` (10) bounds
the closes per run; later ones keep their base and are retried, with a `cap reached, N pending`
note. A recurring remote task is never closed by a local delete: the tombstone carries its current
`updated_at` and the note says so. A failed base or tombstone write is a per-task `failed` entry,
never a run abort.

## Tombstones

A processed local delete writes `.shards/todoist/deleted/<todoist_id>.json` (id, `deleted_at`,
`remote_updated`) before the base is removed, so a crash retries. Without it the next pull would
re-create the task from the completed window (or, in a pull-only project, from the active list).
A pull skips a tombstoned task that is completed. It also skips an active one whose `updated_at`
equals the stamp stored at delete: the pull-only-project rule, because nothing closed it
remotely. A different `updated_at`, or a reopen, clears the tombstone and the task is re-created.
An unreadable tombstone still counts as one.

## Recurrence

Todoist owns the next occurrence (D8). A linked recurring task keeps its rule in `Base.recur`. An
editor tick and `task finish` each push exactly one close and never advance `due` locally; a local
`due` change on a recurring task is held. The next sync takes the new `due` from Todoist.

## Races

Before any push the file is read again under the entity lock; if its digest moved since the scan,
nothing is sent and the next run retries. The write-back also compares under the lock; a mid-sync
edit is reported and not overwritten. A file missing at the first scan but back at the removal
pass (an `open/` to `done/` move) is not a local delete.

## Status file and overlap lock

Every non-dry `sync` holds `.shards/todoist/sync.lock` (`O_EXCL`, the pid inside, mtime refreshed
per task). A lock of a dead pid, or older than the 300 s TTL, is reclaimed; a live one makes `sync`
return `SyncOutcome::Busy` before any read, request or write (the CLI exits 4, `busy`). A dry run
takes no lock. `SyncOptions { dry_run, source }` carries who syncs (`watch`, `cli`, `host`).

The run writes `.shards/todoist/status.json` atomically (temp file plus rename): `state`
(`idle|running|error|no_token|off`), `last_started`, `last_ok`, `last_error` (cut to 500
characters), `consecutive_failures`, `next_due` (set by a scheduling caller), `last_report`
(`pulled`, `pushed`, `conflicts`, `failed` counts) and `source`. It holds no token and no task
content. A run-level failure (network, auth, config) happens before any write, sets `error` and
`consecutive_failures + 1`, and leaves task files and bases untouched; success resets the counter.
Per-task failures stay in the report and the run is `idle`. No token records `no_token` and keeps
the counter. A `running` status with no live lock, or started more than the TTL ago, reads as
`error` (the file is not rewritten). The status is advisory: a failed write never fails a sync.
`status` is a reserved stem: `base::ids` skips `status.json` and no task id may be `status`.
`shards todoist status [--json]` prints it read-only.

## Background sync in `shards watch`

The current foreground watcher supplies the scheduling behavior below. The [daemon rollout](../../flows/delivery/plan-resident-core-rollout.md) moves that responsibility into the daemon. With a
`[todoist]` table it syncs at start and then every `interval_secs`, inline on the 200 ms event
loop, with `SyncOptions { source: watch }`. The timing is the pure `todoist::schedule::Schedule`
(time injected, no clock read, no thread): after a success the next sync is one interval away; after
a run-level failure the delay is 30 s, doubling to a 900 s cap, and a success resets it; `Busy`
(the CLI or the app holds the lock) reschedules one interval later and counts as no failure.
`interval_secs = 0` or `background = false` is never due and records state `off` once at start.
`config set todoist.interval_secs <n>` takes a non-negative integer; a negative, fractional or
non-integer value in the file is a validation error naming the key.

With no token the watcher skips the sync, records `no_token` (no failure), prints one notice and
keeps reconciling and indexing; it re-checks each interval, so a token set later is picked up
without a restart. After each attempt it writes `next_due` to the status file. A failure never
leaves the loop: it becomes a status, one stderr notice per failure streak and a reschedule. Under
`--json` each attempt emits `{"event":"todoist","outcome":"ok|busy|error|no_token|off"}`.
`--no-todoist` and `--once` run no Todoist sync and write no status. Tests shorten the schedule with
the hidden `SHARDS_WATCH_TODOIST_UNIT_MS` (the length of one schedule second, default 1000).

Run it at login on macOS with a launchd agent (`~/Library/LaunchAgents/com.shards.watch.plist`,
then `launchctl load` it; adjust the two paths):

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>com.shards.watch</string>
  <key>ProgramArguments</key><array>
    <string>/usr/local/bin/shards</string><string>watch</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardErrorPath</key><string>/tmp/shards-watch.err</string>
</dict></plist>
```

A second watcher exits 4 (`already running`), so `KeepAlive` only restarts a dead one. The token
comes from the keychain or the 0600 file, never from the plist.

## Source and sync state on task rows

The desktop reads tasks through `Host::call("shards_task_list" | "shards_task_get")`, and the
host adds two derived, read-only keys to each row (`shards-host` `Host::annotated`, core
`todoist::linkstate::annotate`). The agent MCP table, its schemas and the CLI do not carry them,
and nothing is stored. `source` is `local` (no `todoist_id`), `todoist` (linked, `todoist_project`
on the allow-list: two-way) or `todoist_readonly` (linked, not on the allow-list, or no
`[todoist]` section: pull only). `sync_state` is `null` for `local` and otherwise one of:

| `sync_state` | Rule (first match wins) |
|---|---|
| `conflict` | a file `<id>.<stamp>.md` exists in `<tasks>/.conflicts/`; stays until a person removes the copy |
| `unknown` | the base is missing, corrupt or unsafe, or the task file is unreadable |
| `synced` | the file's local snapshot equals the base snapshot |
| `pending` | two-way, snapshot differs from the base: the next sync pushes it |
| `diverged` | pull-only, snapshot differs from the base: a local edit that is never pushed |

`.conflicts/` also holds editor-race copies, so `conflict` means "a kept copy exists", not only a
sync conflict. A list pass lists `.conflicts/` once and only if a row is linked, then reads one base
and one task file per linked, non-conflict row; a local task costs nothing (`linkstate::Stats`
pins this). No error text from a base or file read reaches a row, and no token is read. Only
`shards_task_list` and `shards_task_get` are annotated; a write verb's reply is not (the UI
refetches).

## Desktop surfaces

Browser and Tauri windows read `host_todoist_status` every 10 s and on window focus (never gated on
the change stream, because other processes write the status file) and run one-shot syncs through
`host_todoist_sync`; the desktop starts no loop. A failed read is an error result, not a throw. The
Todoist row is hidden until a `[todoist]` section exists and on a host without the tools.

| Surface | Behaviour |
|---|---|
| Sidebar footer | State dot plus words (`Synced 2 min ago`, `Syncing…`, `Sync failed`, `No token`, `Sync off`). A press runs Sync now; with no token it opens Settings. The token fact beats a stale `no_token` in the file. |
| Settings > Todoist | Write-only masked token field (cleared after every save, never echoed), Save and Remove (keychain and file only), Sync now (doubles as the connection test and shows the typed error inline), read-only interval, background flag and allow-list with `shards config set` hints. |
| Task row and detail | `SyncBadge`: nothing for `local`; `Todoist`, `Todoist · read-only`, or the state word (`pending`, `edited here`, `conflict`, `unknown`) with the full sentence as tooltip and screen-reader text. A write refetches, so the badge follows. |

## Output shapes

`sync --json`: `dry_run`, `pushed`, `conflicts`, `failed` (`[{todoist_id, error}]`), `notes`,
`removed` (`[{todoist_id, vault_id, action, path}]`; action `trashed`, `closed`, `closed_remote`,
`unlinked`, `kept`, with `would_` before the first three in a dry run), `unreadable` (paths) and
`pulled` (the pull payload: `projects{allow_list, mirrored, missing}`, `counts`, `retries`,
`tasks[{todoist_id, vault_id, title, action, unsupported, note?}]`). `projects --json`:
`{"projects":[{id, name, pushed, parent_id}]}`. A dry run posts and writes nothing.

## Dependencies

`ureq` 3 (rustls, no default features) is a **default** dependency of the core engine, so a plain
`cargo build` compiles it. The core is the sync engine (design D9), so the transport cannot sit
behind the non-default `sync` feature; `features/sync/tech.md` is amended to say the same. No
user-facing verb changes, and the core dependency guard (no tokio, axum or tauri) still holds.
