---
type: feature-research
feature: todoist-sync
parent: product.md
updated: 2026-11-30
---

# Todoist sync: dogfood log

The owner replaces Todoist with Shards day to day (#101, #99). This log records what ran, what it
found and what is still open. Newest entry first. Design and rules: [tech.md](tech.md).

## 2026-11-30: offline proof and live dry run

**Ran**

- `tests/todoist_offline_scenario.rs` (`FakeTodoist` with `simulate` on, fixture HOME, keychain off):
  Todoist is down (HTTP 500, refused connection, a held lock, a short `shards watch`) while the owner
  creates, edits, ticks, finishes, deletes and edits a pull-only task. Then it comes back.
  - Down: no vault byte changed (task files, bases, Trash, tombstones), `consecutive_failures`
    grew 1 to 4, backoff 30/60/120 schedule seconds, no panic, no lock left, `Busy` is no failure.
  - Back: one sync sent each edit once (2 updates, 4 closes, no create, nothing to the pull-only
    task); the recurring tick gave one completion and one next occurrence; the delete closed once,
    went to the Trash, was tombstoned and never came back; the title conflict kept Todoist's value
    with the local copy in `tasks/.conflicts/`. Sync 2 pulled Todoist's new recurring `due`, sync 3
    changed nothing on either side.
  - A truncated file and a `chmod 000` file (one at a time) sent no close, no update, no create and no
    tombstone; both were listed as unreadable; after the restore the sync wrote nothing.
  - Mass-close guard: a missing `tasks/` folder closes nothing. Empty but present `open/` and `done/`
    close up to the cap of 10 per run (see Open items).
- Live dry run on the owner's vault: 167 tasks would be created across 4 projects, 0 conflicts,
  0 failures. Nothing was written or sent.

**Defects found**

- None in the product code. The scenario passed on the first full run against the existing engine.
- Test-harness findings, fixed in the scenario: a `FakeTodoist` guard held in an assert message
  deadlocks the fake; a truncated file blocks every other link's delete, so damaged files must be
  tested one at a time; a killed `watch` can leave a `.status.json.*.tmp` beside the status file.

**Open items**

- Live overlap check of the 9 vault tasks that may already exist in Todoist: pending, the owner runs it.
- First real two-way sync (`shards todoist sync` with the token, then a day of use): pending.
- Known gap: with `open/` and `done/` present but empty while links exist, up to 10 linked tasks per
  run are closed in Todoist (reversible by reopening there). Only a missing folder is guarded.
- `shards watch` has no signal handler, so a stopped watcher can leave a dead lock (self-heals on
  the TTL) and one status temp file.
- Link this log from #101 and #99: the owner decides.
