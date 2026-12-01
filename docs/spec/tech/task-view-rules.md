---
type: tech
applies: "apps/desktop/src/**"
updated: 2026-11-30
---

# Task view rules

Rules for code that renders or stores task lists, Table and Board views.

- **Pure modules take no React.** `lib/task-*.ts`, `drop-plan.ts`, `view-state.ts`, `collapse.ts`
  and `saved-views.ts` logic imports no component or hook; renderers and `useTaskTable.ts` wire
  them.
- **The golden oracle pins view behaviour.** `lib/view-options.golden.test.ts` with `lib/__golden__/`
  must stay byte-equal for single-level grouping; change the fixtures only with a stated behaviour
  change.
- **Storage keys.** `shards.view.<ViewId>` holds the v2 state with a legacy mirror,
  `shards.views` the saved views, `shards.project.<id>.layout` a legacy seed read once.
- **One storage adapter.** Stored view state is read only through `lib/view-storage.ts`, never
  through `localStorage` directly, so every reader sees the same value when storage is blocked.
- **Policy flags are inputs.** Pass view-level capability flags (such as reorderable) to every
  renderer; a renderer never re-derives them. In non-manual contexts no `order` write occurs.
- **Persist ids, not names.** Member and project references are written as ids when a name is
  ambiguous; saved scopes bake the project id. The suggester, chips, menu and evaluator use one
  resolver.
- **A11y runner.** `apps/desktop/a11y/run.mjs` scans `tasks-table` and `tasks-view-table` in both
  themes; the Table scroller keeps its zoom allowlist attribute.
- **Pin `@tanstack/react-table` exactly** (8.21.3) in `package.json` and the tech stack note.
- **Date-dependent fixtures** derive from the clock or pin it with fake timers.

Related: [engine decision](../decisions/task-views-engine.md), [pure modules](../areas/task-view-pure-modules.md).

Parent: [Tech hub](../tech.md).
