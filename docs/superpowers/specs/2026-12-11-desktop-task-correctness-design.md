# Desktop task correctness design

## Context

The approved [refinement plan](../plans/2026-12-11-shards-refinement.md) section 4 aligns desktop readiness and recurrence with existing core behavior. The [task model contract](../../spec/features/task-model-v2/tech.md) defines recurrence and full-graph readiness; the [desktop contract](../../spec/features/desktop-app/tech.md) defines task views and Waiting. This is a correctness change within those surfaces, not a new task verb or recurrence engine.

## Approach

Use one Rust-derived readiness snapshot over the full task graph and deliver the required per-task answers in a batch through the existing desktop host read path, without adding a host verb. Reuse its listing snapshot where possible; if a second graph scan is necessary, keep it bounded and explain it. Never reopen individual rows. Preserve existing agent MCP/CLI task payloads and tool contracts; any host-only augmentation must respect the host boundary. Compute before view, project, date, and other predicates narrow the visible rows. An effective blocker is the union of a task's `blocked_by` and tasks whose `blocks` includes it. Only existing nonterminal blockers are unsatisfied; missing or terminal blockers are satisfied. `ready` additionally requires open and unclaimed. Expose effective and unsatisfied blocker IDs. Apply the core list `Availability::Ready` predicate, including recurring rest, for ready views; dependency `ready` itself remains dependency-only. Keep blockers distinct from `ready` so claimed or terminal tasks are not falsely called blocked. Preserve Waiting's operator-assignment and active-set semantics while using effective unsatisfied blockers. List, table and filters consume the same authoritative answers. Strict CLI claim behavior remains unchanged.

The rejected alternative is another TypeScript graph calculation: it duplicates core rules and risks divergence or incomplete view-scoped graphs. Do not fetch one task at a time; use a single graph snapshot per batch.

For recurrence, represent and label the valid core rule subset faithfully, including lists and negative `BYMONTHDAY`, yearly `BYMONTH` with optional day lists, and `recur_from=completion`. Preserve the original rule byte-for-byte when the simple picker cannot represent it; opening or dismissing an editor must not silently rewrite or discard fields. Explicit replacement or clearing is allowed. Share descriptions across detail, due chips and Quick Add. Retain the Quick Add first-occurrence behavior and remove the separate desktop next-occurrence preview only after confirming it has no live callers. Rust remains the authority for advancing recurring tasks.

## Verification

Exercise edges declared only in `blocks`, both directions with deduplication, completed and missing blockers, claimed tasks, and blockers across projects/views. Verify parity across list, table, filters and Waiting, and retain CLI claim regression coverage. Test recurrence labels and editor round trips for negative and multiple monthly days, yearly month lists and repeat-from-completion, including unsupported picker rules and unchanged raw values. Cover details, due chips and Quick Add; run focused host/core and desktop tests and type checking.
