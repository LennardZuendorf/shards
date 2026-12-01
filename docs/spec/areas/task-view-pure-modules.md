---
type: area
updated: 2026-11-30
code:
  - apps/desktop/src/lib/task-pipeline.ts
  - apps/desktop/src/lib/task-dimensions.ts
  - apps/desktop/src/lib/drop-plan.ts
  - apps/desktop/src/lib/task-columns.ts
  - apps/desktop/src/lib/task-query.ts
  - apps/desktop/src/lib/view-state.ts
  - apps/desktop/src/lib/saved-views.ts
  - apps/desktop/src/lib/view-storage.ts
  - apps/desktop/src/lib/collapse.ts
  - apps/desktop/src/lib/view-options.ts
  - apps/desktop/src/lib/view-options.golden.test.ts
---

# Task view pure modules

The React-free layer under every task list, in `apps/desktop/src/lib/`.

| Module | Owns |
|---|---|
| `task-pipeline.ts` | filter, pool and dedupe, multi-level grouping with a fixed tail, subtask trees per leaf group, multi-sort, label copies, `flattenVisible`, `rowPlaces`, `containers` |
| `task-dimensions.ts` | the dimension registry and group keys ([concept](../concepts/dimension-and-drop-plan.md)) |
| `drop-plan.ts` | `DropPlan` and `mergeDrops` |
| `task-columns.ts` | column specs, sort keys, the numeric collator, one comparator builder |
| `task-query.ts` | lexer, parser, evaluator, printer, suggester, chip bridge, member directory ([concept](../concepts/filter-query.md)) |
| `view-state.ts` | `ViewStateV2`, parse and migration, legacy mirror, Display menu edits ([concept](../concepts/view-state-v2.md)) |
| `saved-views.ts` | the saved views store, scope baking, JSON import and export ([concept](../concepts/saved-view.md)) |
| `view-storage.ts` | the one device storage adapter with an in-memory fallback |
| `collapse.ts` | persisted collapse sets (`shards.collapsed.<key>`, `shards.collapsed.parents`) |
| `view-options.ts` | `applyViewOptions`, `groupTasks`, `sortTasks`, `filterTasks`, `dropPlan` and `parseViewOptions` as adapters over the modules above |

`lib/view-options.golden.test.ts` replays frozen fixtures in `lib/__golden__/` (group keys, root
order, tree ids, drop plans, `reorder`) and pins the delivered behaviour.

Related: [engine decision](../decisions/task-views-engine.md), [rules](../tech/task-view-rules.md),
[engine area](task-view-engine.md).

Parent: [Tech hub](../tech.md).
