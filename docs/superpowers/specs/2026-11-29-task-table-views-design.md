# Task table views — design

Status: IMPLEMENTED on branch claude/great-goodall-f3l2yg, pending owner review and wrap-up (promote) before merge. Topic: `task-table-views`. Plan:
[`../plans/2026-11-29-task-table-views.md`](../plans/2026-11-29-task-table-views.md).
Frozen once the plan is approved; scope changes route back here.

## Goal

Rebase the desktop task views on a TanStack Table engine, add a columnar **Table** layout next to
List and Board, and give them multi-level grouping, multi-sort, column controls, a Todoist-style
filter query and saved views, in a refined visual language. The behaviour the app delivers today
stays unchanged unless this document says otherwise.

## Constraints (from the owner and AGENTS.md)

- UI and infra only, inside `apps/desktop`. No change to `src/`, `crates/`, host tools, verbs or
  the MCP surface. Tauri stays 2.12.
- All new state is local to the device (localStorage). Nothing is stored in the vault.
- Markdown stays the source of truth. The app holds no task logic beyond view logic.
- Spec first: R43 and R44 and the desktop-app design and tech notes are amended before code (U0).
- Pinned dependency: `@tanstack/react-table` 8.x, exact version, recorded in `package.json` and
  `docs/spec/tech/architecture/tech-tech-stack.md`.

## Decisions (owner, 2026-11-29)

| # | Decision |
|---|---|
| D1 | TanStack Table is the engine under List, Table and Board, plus a new Table layout. |
| D2 | Multi-level grouping, multi-sort, column visibility/order/resize, saved views are in scope. |
| D3 | Manual order is unchanged: manual means no sort keys; any sort key disables drag-reorder. |
| D4 | Table reorder is keyboard-only (`⌥↑/⌥↓`, indent keys). No row drag in Table. |
| D5 | The Board shares the per-view state (filters, grouping, sort) with List and Table. |
| D6 | Virtualisation is out of scope for this round. |
| D7 | A saved view is a named sidebar destination defined by a Todoist-style filter query plus view settings. |
| D8 | Every list (Inbox, Today, projects, labels, saved views) remembers its layout, grouping, sort and columns. |
| D9 | The look follows the Shards mock on Flint tokens, with more padding than the first mock. |

## Current state (verified in code)

- Pipeline: `useTasks()` -> per-view delivered `TaskGroupSpec[]` (`group-specs.ts`) ->
  `applyViewOptions` (`lib/view-options.ts`) -> `TaskList` builds trees (`model.ts`).
- Options: `shards.view.<ViewId>` holds `{group, sort, dir, density, filters}`.
- A `TaskGroupSpec` carries semantics beyond grouping: stable group key (persisted collapse id),
  drop rules (Today moves `due`; Overdue, Later, others and completed refuse), a fixed tail,
  empty drop-target groups, inline composer defaults and the reorder gate.
- Selection reads the mounted DOM (`[data-task-row]`); rows register on mount.
- The Board has its own dnd and ignores Filter and Display; its layout lives under
  `shards.project.<id>.layout`.
- TanStack Table is not yet a dependency; tasks are not virtualised.

## Architecture

### Engine seam

`useTaskTable(viewState, tasks)` wraps a fully controlled `useReactTable` over the flat task pool.
TanStack owns state, row identity, the column and header model, sizing, visibility and ordering.
Our pure modules plug in as the row-model stages, because v8's built-in grouping cannot express
empty drop-target groups, label-duplicated tasks, or subtask trees built after filtering:

1. data: pool pre-sorted by `compareManual`, so `row.index` is the manual tie-break;
2. filter: predicate from the compiled query, applied flat before any tree exists;
3. group: custom grouped row model over dimensions (multi-level), fixed tail, empty targets,
   label copies (`${taskId}@${groupKey}`), tree per leaf group;
4. sort: `sortingFn`s per sort key; group rows and child order are exempt;
5. expand: `manualExpanding`; our own `flattenVisible` honours the persisted collapse sets.

Fallback (decided by spike U9): keep TanStack for state, columns, headers and row identity, and feed
it rows from a pure pipeline (`manualFiltering/Sorting/Grouping`). Both variants share the same
pure modules, so the spike changes wiring only.

### Pure modules (no React)

`lib/task-dimensions.ts` (dimensions, `DropPlan`), `lib/task-columns.ts` (column specs, sorting
keys, collator), `lib/task-query.ts` (query language), `lib/task-pipeline.ts` (pipeline, flatten,
places, containers), `lib/view-state.ts` (state, migration, saved views), `lib/collapse.ts`.
`applyViewOptions`, `groupTasks`, `sortTasks`, `filterTasks`, `dropPlan` and `parseViewOptions`
remain exported as adapters while the golden tests (U1) pin their behaviour.

### Semantics that must survive

Group keys stay byte-identical (stored collapse sets keep working). Today writes `due` keeping the
time of day; day groups write `moveDueToDay`; Overdue, Later, others, completed refuse drops;
assignee `""` and label drops are refused. Sorts are stable and total (manual then id); null sorts
last in both directions; title uses the shared numeric collator. A sorted list still accepts
cross-group drops but not in-group reorder. Move toasts keep Undo.

### Dimensions

`default` (the view's delivered grouping, level 0 only), `none`, `due`, `priority`, `project`,
`section`, `assignee`, `label`, plus new `status`, which generalises the board columns. A level
path merges drop plans in order; any refusing level refuses the drop. A label level makes the list
non-reorderable.

## View state

`ViewStateV2` keeps the key `shards.view.<ViewId>`; `ViewId` gains `view:<savedId>`.

```ts
interface ViewStateV2 {
  v: 2;
  layout: "list" | "table" | "board";
  grouping: GroupBy[];                  // ["default"] is the delivered grouping
  sorting: { by: SortKey; dir: SortDir }[];   // [] means manual / the view's default
  query: string;                        // canonical filter, "" means no filter
  density: Density;
  columns: { visibility; order; sizing; pinned? };  // Table layout
}
```

- v1 `{group, sort, dir, density, filters}` upgrades field by field on read; an invalid field
  resets alone; `section` is valid only in project views. `filters` migrate into `query`.
- The legacy `group/sort/dir` fields are dual-written for one release so a downgrade keeps views.
- `shards.project.<id>.layout` seeds `layout` on first read (`board-section` and `board-status`
  become layout board with grouping `section` or `status`) and stays readable for the a11y suite.
- State is fully controlled and keyed by `ViewId`: navigating project A to B re-reads
  synchronously, so sizing and visibility never leak across projects (lesson: key destination
  UI state by the route path including parameters).

## Layouts

- **List**: today's rows, now on the engine; multi-level grouping renders nested headers.
- **Table**: native `<table>` markup, sticky header and group rows, sort headers with sort-index
  badges (click sorts, Shift-click adds a key), column menu (visibility, order, resize),
  `data-task-row` on `<tr>`, roving tabindex, subtask rows. Reorder is keyboard-only (D4). A wide
  table makes Focus mode ineligible and its scroller carries the zoom-runner allowlist attribute.
- **Board**: a projection of the same row model. Columns are grouping level 0 (default: `section`
  in projects, `status` elsewhere); filters and sort apply to the cards; levels beyond 0 are
  ignored with a hint. Drops keep their rules: section writes `{section}` plus `planReorder`,
  status runs the `statusDrop` actions, other dimensions use their drop plan.
- Availability: Inbox, Today, Project, Label and saved views offer all three layouts. Upcoming and
  Waiting stay List-only this round (day scroll-spy and their own row markup).

## Filter query (D7)

A Todoist-style syntax over the open and claimed task pool, evaluated client-side. Operators `&`,
`|`, `!` and parentheses; `|` binds weaker than `&`. Terms (final catalogue fixed in U6 against
`lib/types.ts`): `p1`..`p4`, `today`, `overdue`, `tomorrow`, `no date`, `has deadline`,
`due before: <date>`, `due after: <date>`, `#Project`, `@label`, `assigned to: me|<member>|none`,
`held by: <member>|any|none`, `status: open|claimed|blocked|ready`, `search: <text>`. Example:
`(today | overdue) & p1 & assigned to: me`. Mapping to `Task`: `pN` priority rank, due terms the
existing `DueBucket` (`next 7 days` is `week`), `#Project` `project`, `@label` `tags`, `assigned to`
`owner`, `held by` `claimed_by`, `status` `status` plus derived blocked/ready (open blockers, as
rows show them), `search` the title (case-insensitive). Names match case-insensitively; `me` is
the configured acting human. Waiting-on-me stays its own route and has no term.

- Pure lexer, parser, evaluator, printer and suggester in `lib/task-query.ts`; an invalid query
  never throws: it returns a message and a position, the view keeps the last valid result and
  shows the error inline.
- Filter chips are the friendly view of simple queries: a query that is a conjunction of
  single-field OR groups shows as removable chips; anything else shows one "Custom query" chip.
  Chip edits rewrite the query text. The R28 "filtered to zero" state is unchanged.
- No new host call: the pool is already loaded with `limit: ALL`.

## Saved views (D7, D8)

- A saved view is `{id, name, state: ViewStateV2}` in `shards.views` (`{v:1, order, views}`),
  local to the device, with JSON export and import. Its working copy lives at
  `shards.view.view:<id>`; `dirty` is working differs from saved.
- Sidebar group "Views" lists them with counts and a modified dot; actions: create, rename,
  duplicate, reorder, delete (confirm), edit query, update from current, save as new, reset to
  saved. A manager dialog lists views with their query. The palette gets "Go to view" and "Save
  current view".
- "Save as view" from a list bakes that list's implicit scope into the query (a project list adds
  `#Project`, a label list adds `@label`).
- Every regular list keeps only its working state (D8); it is not a saved view.

## Accessibility and QA

Table: `<th scope="col">`, accessible names for icon-only headers, group rows as row headers,
`treegrid` with `aria-level`/`aria-expanded` when groups or subtasks exist. Add a `tasks-table`
route to the a11y runner with a seeded layout and keep the 200% zoom check green. Visual QA runs
in the owner's actual surface in both themes, measuring title, checkbox, avatar and action
centres together (lessons).

## Visual direction

Flint tokens and fonts as the mock uses them (Newsreader, Hanken Grotesk, JetBrains Mono): 12px
row radius, no hairlines in rows, raise for hover and selection, a square selection box apart from
the round completion circle, level-1 groups as inset pills with roll-ups, 16px sort-index chips,
owner and held-by as separate columns. Padding is more generous than the first mock; the final
values come from the revised mock and the token note. Resolve the compact-row conflict
(`design-tokens.md` 36px, `design.md` 32px, code `min-h-9`) in U0.

## Risks

- Engine wiring (custom row-model stages) is unverified against v8 internals and TS 7; the
  spike U9 decides the variant before any UI depends on it.
- Row-creation cost at 2k to 5k rows (`createRow`) may break the 100 ms first-render budget
  without virtualisation; measure in U9, escalate to the owner rather than silently virtualise.
- Selection still reads the DOM; U8 adds an explicit registry first.
- Views call `applyViewOptions` unmemoised today; the engine needs stable memoised inputs.
- A query language widens the surface; keep the grammar small and golden-tested.

## Spec impact (U0, owner sign-off)

Amend R43 (single group, single sort, fixed menu), R44 ("no query language, no saved filters"),
`design.md` Display and Filter mock (lines ~296-316), `tech.md` view-options block (~345-403),
the unvirtualised note (~384) and `tech-tech-stack.md`; add the Table to the design-system
components and the a11y scan scope; state Focus ineligibility; fix the 32px/36px drift.

## Out of scope

Virtualisation, Table row drag, Board swimlanes, host or CLI changes, vault-stored views, query
language beyond the catalogue, Upcoming and Waiting layouts.
