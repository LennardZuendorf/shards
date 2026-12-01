---
type: concept
updated: 2026-11-30
---

# Dimension and drop plan

A **dimension** is a way to group tasks: `default` (the view's delivered grouping, level 0 only),
`none`, `due`, `priority`, `project`, `section`, `assignee`, `label` and `status` (which generalises
the board columns). A grouping is up to three levels, level 0 outermost. Group keys are stable and
persisted as collapse ids, so they never change spelling.

A **drop plan** says what dropping a task into one group does:

- `patch`: one task update (priority, project, section, owner, due date);
- `status`: a board status move run through the status actions (claim, release, complete, reopen);
- `null`: the drop is refused.

Plans are **merged along the level path**, level 0 first (`mergeDrops`). Any refusing level
refuses the whole drop, so does a second status plan, and on a conflicting key the deeper level
wins. One merged patch is one write with one undo.

Fixed rules: Today writes `due` keeping the time of day; day groups move the due day; Overdue,
Later, others and completed groups refuse drops; assignee `""` and label drops are refused. A drop
in a nested List level that would change status is refused with "Use the board to change status".
A label level makes the list non-reorderable.

Sorts are stable and total (manual order, then id); a missing value sorts last in both
directions, and title uses the shared numeric collator.

Related: [layouts](task-layout.md), [pure modules](../areas/task-view-pure-modules.md).

Parent: [Tech hub](../tech.md).
