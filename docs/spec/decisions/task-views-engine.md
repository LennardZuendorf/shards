---
type: decision
updated: 2026-11-30
---

# Task views engine

**Decision:** TanStack Table 8.21.3 (`@tanstack/react-table`, exact pin) is the state, column,
header and row-identity engine under List, Table and Board. A pure pipeline owns the row stages:
filter, grouping, subtask trees, sort and collapse. TanStack runs fully controlled with
`manualFiltering`, `manualSorting`, `manualGrouping` and `manualExpanding`, and renders the
pipeline's flattened rows as given (`components/task/useTaskTable.ts`).

**Why:** custom row-model stages would rewrite the pipeline inside TanStack. Four task-list
semantics are not expressible in the v8 built-ins:

- empty drop-target groups (a grouped model is built from leaf rows);
- label copies, one task shown in several groups (`${taskId}@${groupKey}`);
- subtask trees built after filtering (`getSubRows` cannot do that);
- child order and group rows exempt from the built-in sort.

**Instead of:** custom `getGroupedRowModel` and `getSortedRowModel` stages (variant A), and no
engine at all. The pure modules take no React, so the engine is wiring around them.

Every controlled slice is derived from the view state on each render, so a route change from
project A to project B never leaks sizing, visibility or sort.

Related: [task views scope](task-views-scope.md), [pure modules](../areas/task-view-pure-modules.md),
[task view rules](../tech/task-view-rules.md).

Parent: [Tech hub](../tech.md).
