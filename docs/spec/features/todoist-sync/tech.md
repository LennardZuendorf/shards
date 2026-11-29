---
type: feature-tech
feature: todoist-sync
status: slice-2
sibling: product.md
parent: ../../tech/architecture/README.md
updated: 2026-11-29
---

# Feature: Todoist Sync — Architecture (pull, merge, write-back)

The sync engine in the core pulls every Todoist project into the tasks space and, for tasks of
allow-listed projects, pushes local changes back. A stored base snapshot per linked task lets a
three-way merge tell which side changed which field. Todoist wins a same-field conflict; the
local version is kept. Removals go to the Trash. The core is a library: a command, MCP, `watch` or
`shards-host` calls it once per run; it spawns no thread and no daemon.

**Parent:** [../../tech/architecture/README.md](../../tech/architecture/README.md)
**Code:** `src/todoist/` (`client.rs`, `model.rs`, `store.rs`, `base.rs`, `merge.rs`, `sync.rs`,
`mod.rs`), `src/cli/todoist.rs`. `client.rs` holds the read calls and the write methods
(`update_task`, `move_task`, `close_task`, `reopen_task`, `get_task`).
**API coverage:** [research.md](research.md)

---

## Configuration

```toml
[todoist]
token_env = "TODOIST_API_TOKEN"   # default
projects = ["Work", "Home"]       # push allow-list; pull mirrors every project
base_url = "https://api.todoist.com"
```

The token is read from `token_env` in the process environment, then a `.env` beside the config
file, then one in the vault root. It never enters frontmatter, a log line, an error message or a
written file: every HTTP failure names the request path and status only, and a test feeds a 401
whose body echoes the credential to prove the body is never printed.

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
