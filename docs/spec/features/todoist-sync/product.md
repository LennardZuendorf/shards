---
type: feature-product
feature: todoist-sync
status: slice-2
sibling: tech.md
parent: ../../concepts/product/README.md
updated: 2026-12-10
---

# Feature: Todoist Sync — Product (pull, projects, sync)

Shards is the task backend; Todoist is an external tracker it copies data in from. `shards todoist
pull` mirrors every Todoist project as ordinary task files that keep a link to their origin.
`shards todoist sync` pulls, merges per field against the last agreed snapshot, and pushes local
changes of allow-listed projects back. `shards todoist projects` lists projects and whether each
is pushed.

**Status:** pull, `projects` and `sync` (R7-R12) are built; owner sign-off for the `projects` and
`sync` verbs recorded 2026-11-29. Decisions D1-D9 of the design are accepted: everything from
Todoist is in Shards; not everything from Shards goes to Todoist. The [daemon design](../../tech/architecture/tech-resident-core-design.md) places manual runs and enabled background scheduling in the vault’s daemon. The desktop can close while the schedule runs.
**Architecture:** [tech.md](tech.md)
**API coverage:** [research.md](research.md)
**Dogfood log:** [dogfood log](../../../research/todoist-dogfood.md)

---

## Scope

| | |
|---|---|
| **Owns** | `shards todoist pull` and `sync` with their `--dry-run`: the `[todoist]` token source and push allow-list, the `todoist_id` / `todoist_project` / `todoist_digest` task keys, Todoist-to-vault field mapping, the pull-only divergence rule, the three-way merge and push mapping, and the per-task field report. |
| **Does not own** | Todoist project or section creation. The vault's own `project` note link and dependency edges (`blocked_by`). |
| **Deferred** | Reminders, durations, attachments, comments, assignees, and Todoist's ordering fields. |

---

## Requirements

### Requirement: Pull all projects; the allow-list governs push (R1)

A pull MUST mirror every Todoist project, listed or not. `[todoist].projects` is the push
allow-list: only tasks of a listed project may be written back to Todoist. A task from an unlisted
project MUST carry `todoist_project` and MUST NOT be pushed. An empty list MUST still allow a
pull and MUST make sync push nothing.

#### Scenario: An unlisted project is pulled but not pushed

- **Given** Todoist has `Work` and `Someday`, and `projects = ["Work"]`
- **When** an operator runs `shards todoist pull`
- **Then** tasks of both projects are created, none is skipped, and a local edit to a `Someday`
  task is never sent to Todoist

### Requirement: Stable identity and idempotence (R2)

Every pulled task MUST carry a vault `t-…` id and the upstream `todoist_id`. Re-pulling MUST match
on `todoist_id` and update the same file. A pull with nothing to change MUST create nothing and
MUST NOT rewrite the file.

#### Scenario: A second pull changes nothing

- **Given** a pull created one task
- **When** the same pull runs again
- **Then** it reports `created=0`, `updated=0` and `changes=0`, and the file's bytes are unchanged

### Requirement: Local edits survive (R3)

In `pull` (pull-only), a task whose vault state differs from the digest the last pull wrote MUST be
reported as divergent and MUST be left untouched, even when Todoist also moved. The comparison MUST
be repeated under the entity lock. `sync` does not use this rule: it merges local edits (R7).

#### Scenario: A local title survives an upstream rename

- **Given** a pulled task was renamed locally
- **When** Todoist renames it too and a `pull` runs
- **Then** the local title remains on disk and the task is reported as divergent

### Requirement: Field report (R4)

Every pull MUST print, per task, the Todoist properties the vault cannot represent. The report
MUST appear in human and JSON output and MUST NOT be silently dropped; an empty report MUST say
`none`.

#### Scenario: Timezone and duration are reported, recurrence is kept

- **Given** a Todoist task carries `is_recurring`, a timezone and a duration
- **When** a pull runs
- **Then** `due.timezone` and `duration` appear in that task's field report; the recurrence rule is kept in the sync base, not reported as lost

### Requirement: No credential leakage (R5)

The API token MUST be read from the configured variable or a `.env` file and MUST NOT appear in
output, an error message, or a written file, including when the server echoes it back.

#### Scenario: A 401 body echoing the token is not printed

- **Given** the API returns 401 with the bearer token in its body
- **When** a pull runs
- **Then** the command exits 2 naming only the path and status, and stdout and stderr do not
  contain the token

### Requirement: Bounded rate-limit retry (R6)

A `429` MUST be retried with backoff and the number of retries MUST be reported. The pull MUST NOT
fail on a transient limit and MUST NOT retry unbounded.

#### Scenario: Two 429s are spent and counted

- **Given** the server answers 429 twice and then succeeds
- **When** a pull runs
- **Then** the task is created and the summary reports two retries

### Requirement: Per-field merge against a base (R7)

A sync MUST compare each field of a linked task with the last agreed snapshot, stored at
`.shards/todoist/<todoist_id>.json`. A field changed on one side only MUST be taken from that side;
a local change is pushed only for a listed project. A project, section or parent change MUST be
sent through `POST /tasks/<id>/move`, one destination field per call; a name with no unique
Todoist id MUST be held and reported, not guessed. A Todoist property the vault cannot hold MUST
be reported, never dropped. A no-op sync MUST write nothing.

#### Scenario: Disjoint edits both survive

- **Given** a linked task, its title edited locally and its due date moved in Todoist
- **When** a sync runs
- **Then** the file keeps the new title and the new due date, and Todoist receives the title
- **And** moving the task to another project locally posts one move with that project's id

### Requirement: Todoist wins a same-field conflict (R8)

When both sides changed one field to different values, the live file MUST take the Todoist value.
The prior local file MUST first be copied to `tasks/.conflicts/<id>.<stamp>.md`, and the report
MUST name the conflicting field.

#### Scenario: Both sides rename a task

- **Given** a linked task renamed locally and, differently, in Todoist
- **When** a sync runs
- **Then** the file holds the Todoist title and `tasks/.conflicts/` holds the local version

### Requirement: Todoist owns the next recurrence (R9)

For a linked recurring task, a local completion (an editor tick or `task finish`) MUST be pushed as
one completion and MUST NOT advance `due` locally; a local `due` change is held. The next pull MUST set `due` from Todoist, so a tick yields exactly one
next occurrence.

#### Scenario: One tick, one occurrence

- **Given** a pulled recurring task ticked once in an editor
- **When** a full sync runs, and then a second one
- **Then** the task has the one next due date Todoist computed, and the second sync changes nothing

### Requirement: Removals are recoverable (R10)

A linked task that is in neither Todoist list MUST be moved to the platform trash through
`storage::trash` and reported only when Todoist positively says it is deleted (`is_deleted`, or 404
by id while the id is absent from the 90-day completed window); it MUST NOT be unlinked. A
completed answer MUST close the file, not trash it. Any other answer MUST change nothing. A task
completed more than 90 days before a sync that never ran in between cannot be told from a deleted
one and is trashed (recoverable).

#### Scenario: A deleted Todoist task is trashed

- **Given** a linked task that Todoist no longer returns
- **When** a sync runs
- **Then** the file is in the trash, not unlinked, and the report names it

### Requirement: A malformed file never deletes remotely (R11)

A local delete MUST close a linked task in Todoist only when no task file could be it, confirmed by
a second scan before acting, and only for a listed project. A missing, truncated or malformed file
MUST produce no remote close or delete and MUST be reported. A processed local delete leaves a
tombstone in `.shards/todoist/deleted/`, so the next pull MUST NOT recreate the task from Todoist's
completed window, nor from the active list of a pull-only project until Todoist changes it; a task
Todoist reopens or changes is recreated.

Three guards limit the damage of a bad scan. No local delete is processed when the tasks folder is
missing (or neither `open/` nor `done/` exists) and nothing is readable while links exist; the run
reports one note. A run closes at most 10 tasks for local deletes; the rest are reported as
pending and processed next run. A recurring task deleted locally MUST NOT be closed in Todoist,
because a close would advance it; it is left open, tombstoned with its current `updated_at`, and
returns only after a later Todoist change.

#### Scenario: A truncated save is not a delete

- **Given** a linked task file truncated before its frontmatter closes
- **When** a sync runs
- **Then** Todoist receives no close or delete for it, and the file is left as it is

### Requirement: A failed push is retried once (R12)

A push that fails MUST leave the base snapshot untouched, MUST be reported, and MUST NOT stop the
run for other tasks. The next sync MUST retry it and MUST NOT create a duplicate.

#### Scenario: A 5xx mid-push, then success

- **Given** the server answers 500 to one task update, then recovers
- **When** a sync runs, then runs again
- **Then** the first reports the failure and keeps the base, and the second sends the update once
