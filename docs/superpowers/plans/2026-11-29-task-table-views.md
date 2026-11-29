# Task table views — plan

Design: [`../specs/2026-11-29-task-table-views-design.md`](../specs/2026-11-29-task-table-views-design.md)
(frozen once approved). Status: DRAFT. Unit IDs are `ttv/n`; cite them in tests and commits.

Every unit that touches `apps/desktop` ends with `pnpm -C apps/desktop build` (`tsc -b`), `lint` and
`test`, plus `pnpm -C apps/desktop a11y` where UI changes. Pure-logic units come first. Commit
subjects: `type(scope): subject`, imperative, lowercase, at most 50 characters.

## Order and ship points

`U0 -> U1 -> {U2, U3, U4, U5, U6} -> U7 -> U8 -> U9 (gate) -> U10 -> {U11, U12, U13} -> U14 -> U15 -> U16 -> U17 -> U18`

- Ship after U10: engine under the list, no visible change.
- Ship after U13: multi-group, multi-sort, query bar, saved views on lists.
- Ship after U15: Board on the shared state and the Table layout.

## Units

### ttv/0 Spec gate
Scope: amend R43, R44, desktop-app `design.md` and `tech.md`, tech-stack, design-system
components, a11y scan scope, Focus ineligibility; settle the compact row height. Through the
`spec` skill, with owner sign-off per edit. Files: `docs/spec/**`. Risk L.
Verify: spec validation (`vibe-spec validate`, or say "validation unavailable").

### ttv/1 Golden oracle
Scope: freeze current `applyViewOptions` plus `buildTree` output (group keys, root order, tree ids,
drop plans, `reorder`) over 5 view fixtures x 8 groupings x 6 sorts x 2 dirs x filter sets, recorded
before any change. Files: `lib/view-options.golden.test.ts` plus checked-in JSON. Risk L.
Verify: vitest; record the baseline commit.

### ttv/2 View state v2 and migration
Scope: `ViewStateV2`, `parseViewState` (accepts v1, per-field reset), `filters` to `query`
migration, legacy dual-write, layout-key seeding, saved-views schema, `view:<id>` ViewId. Keep
`parseViewOptions` and `DEFAULT_VIEW_OPTIONS`. Files: `lib/view-state.ts`, `lib/ui-contract.ts`.
Risk L-M. Verify: property tests (v1 survives, per-field reset, section only in projects, unknown
version falls back); `ui-contract.test.ts` green.

### ttv/3 Group definition split
Scope: pure `GroupDef`, renderer-side `GroupDecor`, `TaskGroupSpec = GroupDef & GroupDecor`;
remove the `view-options` to `TaskList` type import. Files: `components/task/group-def.ts`,
`group-specs.ts`. Risk L. Verify: `group-specs.test.ts`, `tsc -b`.

### ttv/4 Dimension registry
Scope: move `groupTasks`, `dropPatch`, `weekTarget`; add `status`, `default`, multi flag, `DropPlan`
(`patch | status | null`), `mergeDrops`; old exports delegate. Files: `lib/task-dimensions.ts`,
`lib/drop-plan.ts`. Risk M. Verify: ttv/1 golden, multi-level merge and refusal tests, the 2,000-task
timing pin stays at most 8 ms.

### ttv/5 Column model
Scope: `ColumnSpec`s, sort keys, numeric collator, `sortUndefined` semantics, capabilities and
default widths; split `filterTasks` predicates. Files: `lib/task-columns.ts`. Risk L-M.
Verify: golden, filter tests, timing pins.

### ttv/6 Filter query language
Scope: lexer, parser, evaluator, printer, suggester, error reporting, `chipsToQuery` and
`queryToChips`; `filterTasks` reimplemented over it. Final term catalogue fixed against
`lib/types.ts`. Files: `lib/task-query.ts`. Risk M. Verify: table-driven and fuzz tests (never
throws), chip round-trip property tests, v1 filter migration equivalence over the golden corpus,
2,000-task timing pin.

### ttv/7 Pure pipeline
Scope: filter, pool and dedupe, multi-level grouping with fixed tail, trees per leaf group, multi-sort,
label copies, `flattenVisible`, `visibleTaskIds`, `rowPlaces`, `containers`, collapse sets. Files:
`lib/task-pipeline.ts`, `lib/collapse.ts`. Risk M. Verify: byte-equal to the golden for single
level; new cases for multi-level, multi-sort, orphan breadcrumbs, empty targets, label copies,
fixed tail; timing pin for 2 levels + 2 sorts at 2k and 5k.

### ttv/8 Selection registry
Scope: explicit `setVisibleOrder` and `registerTasks` in the selection store; DOM walk stays as
fallback (Waiting renders its own rows). Files: `components/task/selection.ts`, `TaskList.tsx`.
Risk M. Verify: selection, bulk and palette tests with unchanged export names; jsdom keyboard
test (j/k, Shift range, Cmd-click, bulk) green under both sources.

### ttv/9 Engine spike (decision gate)
Scope: add the exact-pinned `@tanstack/react-table` 8.x; `useTaskTable` with controlled state and
custom stages. Prove: custom grouped model and group-row values, built-in sort with exempt group
and child rows, `sortUndefined`, no autoReset of controlled state, visible rows equal the pure
pipeline (differential), project A to B parameter navigation. Files: `package.json`,
`pnpm-lock.yaml`, `components/task/useTaskTable.ts`. Risk H.
Verify: `tsc -b` under TS 7, vitest, bundle-size report, `createRow` cost at 2k and 5k, pnpm
release-age check. If custom stages fail, take the fallback variant (see design).

### ttv/10 List on the engine
Scope: `TaskList`/`SectionedList` consume `useTaskTable`; `useViewOptions` reads `ViewStateV2`;
memoised inputs; `applyViewOptions` stays as adapter. No visible change. Files: `TaskList.tsx`,
`SectionedList.tsx`, `components/task/hooks.ts`, the views. Risk H.
Verify: golden, `task-list-dnd.test.tsx` unchanged, `flint-regressions`, a11y baseline unchanged,
owner-surface visual check in both themes.

### ttv/11 Multi-level grouping and multi-sort UI
Scope: Display menu adds levels and sort keys; nested group headers; merged drop plans; reorder
off while any sort key exists; label levels are non-reorderable. Files: `DisplayMenu.tsx`,
`TaskList.tsx`. Risk M. Verify: merge and gate tests; R43 scenarios ("Sort disables reorder",
priority drop plus Undo).

### ttv/12 Query bar and chips
Scope: query input with highlighting, suggestions, inline error and result count; chips as the
friendly view; "Edit as query". Files: new `QueryBar.tsx`, `FilterChips.tsx`, `FilterMenu.tsx`.
Risk M. Verify: component tests for error and chip round trip; R28 filtered-to-zero unchanged.

### ttv/13 Saved views
Scope: store, sidebar "Views" group with modified dot, manager dialog, create, rename, duplicate,
reorder, delete, update, save as new, reset, JSON export and import, palette entries, "Save as
view" from any list (bakes scope into the query). Files: new hook and menus, `Sidebar.tsx`,
`nav-lists.ts`, `routes.tsx`, `CommandPalette.tsx`. Risk L-M. Verify: schema and migration
tests, parameter-only navigation tests, blocked-storage behaviour, hotkey conflict check.

### ttv/14 Board on the shared state
Scope: `TaskBoard` consumes the engine with grouping level 0 as columns; filters and sort apply;
keep section and status drop logic; layout-key migration. Files: `TaskBoard.tsx`,
`ProjectView.tsx`. Risk M-H. Verify: rewritten `project-view-layout.test.tsx`,
`flint-regressions` board cases, Focus ineligibility.

### ttv/15 Table layout
Scope: `TaskTable.tsx` and shadcn `components/ui/table.tsx`; columns, sort headers with Shift
multi-sort and index badges, column menu (visibility, order, resize), sticky header and group
rows, cells reuse `PriorityCheckbox`, `DueChip`, `LabelChip`, `Avatar`; `data-task-row` on `<tr>`;
keyboard-only reorder; wide layout; zoom allowlist attribute. Files: new components, views.
Risk H. Verify: new a11y route with seeded layout (zero new violations or a stated baseline), 200%
zoom check, keyboard walk.

### ttv/16 Layout toggle and per-list memory
Scope: List | Table | Board toggle on Inbox, Today, Project, Label and saved views; each
remembers layout, grouping, sort and columns; Upcoming and Waiting stay List-only. Files: views,
header. Risk L-M. Verify: per-destination persistence tests; A to B navigation.

### ttv/17 Visual refinement
Scope: padding and density tokens from the approved mock, hover, focus and selection states,
wrapped metadata, both themes. Files: `styles/flint.css`, task components. Risk L-M.
Verify: browser measurement of title, checkbox, avatar and action centres, composited contrast,
a11y.

### ttv/18 Spec reconcile
Scope: status mirrors in `plan.md`, README a11y targets, tech-stack, lessons. Risk L.
Verify: `vibe-spec validate` and `vibe-spec check-drift --pre-merge`, or say "validation
unavailable".

## Open items for the owner

- Confirm the query term catalogue in ttv/6 before implementation.
- Confirm Upcoming and Waiting stay List-only this round.
- Approve the revised mock (padding, saved-views UI) before ttv/17.
