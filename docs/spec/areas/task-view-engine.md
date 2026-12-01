---
type: area
updated: 2026-11-30
code:
  - apps/desktop/src/components/task/useTaskTable.ts
  - apps/desktop/src/components/task/board-model.ts
  - apps/desktop/src/components/task/table
  - apps/desktop/src/components/task/QueryBar.tsx
  - apps/desktop/src/components/task/GroupHeader.tsx
  - apps/desktop/src/components/task/LayoutToggle.tsx
  - apps/desktop/src/components/task/TaskList.tsx
  - apps/desktop/src/components/task/TaskBoard.tsx
  - apps/desktop/src/components/task/selection.ts
---

# Task view engine and layouts

Where the pure modules meet React, in `apps/desktop/src/components/task/`.

- `useTaskTable.ts`: the controlled TanStack table over the pipeline's rows
  ([decision](../decisions/task-views-engine.md)).
- `table/`: `TaskTable.tsx`, `HeaderCell.tsx`, `GroupRow.tsx`, `ColumnMenu.tsx`, `cells.tsx` and
  `table-state.ts`; the Table layout ([layouts](../concepts/task-layout.md)).
- `board-model.ts`: the Board as a projection of the view state: the column axis, `boardCaption`,
  drop planning and `runBoardDrop`, and the project layout seed (`projectLayoutState`).
- `TaskList.tsx`, `TaskBoard.tsx`: the List and Board renderers. Both take view-level policy
  flags such as reorderability as inputs; neither re-derives them.
- `QueryBar.tsx`: the query input, suggestions, inline error and count; `FilterChips.tsx` and
  `FilterMenu.tsx` edit the same query text.
- `GroupHeader.tsx`: nested group headers; `LayoutToggle.tsx`: the Layout switch.
- `selection.ts`: the explicit visible-order registry (`setVisibleOrder`, `registerTasks`); the
  DOM walk over `[data-task-row]` is the fallback.

Related: [pure modules](task-view-pure-modules.md), [saved views UI](saved-views-ui.md).

Parent: [Tech hub](../tech.md).
