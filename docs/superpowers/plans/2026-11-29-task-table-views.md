# Task table views — plan

**Spec:** [`docs/superpowers/specs/2026-11-29-task-table-views-design.md`](../specs/2026-11-29-task-table-views-design.md)

Design: [`../specs/2026-11-29-task-table-views-design.md`](../specs/2026-11-29-task-table-views-design.md)
(frozen: approved by the owner 2026-11-29 for autonomous execution). Status: IMPLEMENTED on branch claude/great-goodall-f3l2yg, pending owner review and wrap-up (promote) before merge. Unit IDs are `ttv/n`; cite them in tests and commits.

Every unit that touches `apps/desktop` ends with `pnpm -C apps/desktop build` (`tsc -b`), `lint` and
`test`, plus `pnpm -C apps/desktop a11y` where UI changes. Pure-logic units come first. Commit
subjects: `type(scope): subject`, imperative, lowercase, at most 50 characters.

## Order and ship points

`U0 -> U1 -> {U2, U3, U4, U5, U6} -> {U7, U8} -> U9 (gate) -> U10 -> {U11, U13} -> U12 -> {U14, U15} -> U16 -> U17 -> U18`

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
Scope: pure `GroupDef`, renderer-side `GroupDecor`, `TaskGroupSpec = GroupDef & GroupDecor`
re-exported from `TaskList.tsx`. Does not edit `lib/view-options.ts` (ttv/4 removes its
`TaskList` type import). Files: `components/task/group-def.ts`, `group-specs.ts`, `TaskList.tsx`
(type only). Risk L. Verify: `group-specs.test.ts`, `tsc -b`.

### ttv/4 Dimension registry
Scope: move `groupTasks`, `dropPatch`, `weekTarget`; add `status`, `default`, multi flag, `DropPlan`
(`patch | status | null`), `mergeDrops`; old exports delegate; the only unit in the wave that
edits `lib/view-options.ts` (also drops its `TaskList` type import in favour of `group-def`).
Files: `lib/task-dimensions.ts`, `lib/drop-plan.ts`, `lib/view-options.ts`. Risk M. Verify: ttv/1 golden, multi-level merge and refusal tests, the 2,000-task
timing pin stays at most 8 ms.

### ttv/5 Column model
Scope: `ColumnSpec`s, sort keys, numeric collator, `sortUndefined` semantics, capabilities and
default widths. New pure module only; does not edit `lib/view-options.ts` (ttv/7 wires the
adapters). Files: `lib/task-columns.ts`. Risk L-M. Verify: unit tests equal `sortTasks` over the
golden corpus; timing pins.

### ttv/6 Filter query language
Scope: lexer, parser, evaluator, printer, suggester, error reporting, `chipsToQuery` and
`queryToChips`, `filtersToQuery` (v1 migration). New pure module only; ttv/7 re-points
`filterTasks` at it. The term catalogue is the one in the design doc. Files:
`lib/task-query.ts`. Risk M. Verify: table-driven and fuzz tests (never
throws), chip round-trip property tests, v1 filter migration equivalence over the golden corpus,
2,000-task timing pin.

### ttv/7 Pure pipeline
Scope: filter, pool and dedupe, multi-level grouping with fixed tail, trees per leaf group, multi-sort,
label copies, `flattenVisible`, `visibleTaskIds`, `rowPlaces`, `containers`, collapse sets. Files:
`lib/task-pipeline.ts`, `lib/collapse.ts`. Risk M. Verify: byte-equal to the golden for single
level; new cases for multi-level, multi-sort, orphan breadcrumbs, empty targets, label copies,
fixed tail; timing pin for 2 levels + 2 sorts at 2k and 5k. Also wires the adapters:
`sortTasks` over the column model and `filterTasks` over the query module, in `lib/view-options.ts`.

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
friendly view; "Edit as query"; the header modified strip with Save view, Update view, Save as new
and Reset. Files: new `QueryBar.tsx`, `FilterChips.tsx`, `FilterMenu.tsx`.
Risk M. Verify: component tests for error and chip round trip; R28 filtered-to-zero unchanged.

### ttv/13 Saved views
Scope: store, sidebar "Views" group with modified dot, manager dialog, create, rename, duplicate,
reorder, delete, update, save as new, reset, JSON export and import, palette entries, "Save as
view" action (bakes scope into the query). The header "modified" strip lands in ttv/12. Files: new hook and menus, `Sidebar.tsx`,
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

## Execution (autonomous, subagent-driven)

Owner approved the plan-to-impl gate on 2026-11-29 and asked for an end-to-end, mergeable PR.

- Waves follow the order line. Agents in one wave own disjoint files and do not commit; the
  coordinator runs `pnpm -C apps/desktop test`, `lint` and `build` after every wave, then commits one
  commit per unit (`type(scope): subject`, citing `ttv/n`).
- Models: sonnet for well-specified units; opus for ttv/7, ttv/9, ttv/10, ttv/15 and the final
  review. No fable agents, no Workflow tool.
- Every agent brief carries: design and plan paths, its unit text, the baseline (983 passing tests,
  `tsc -b` and lint clean), file ownership, the rule not to touch `crates/`, `src/` or host tools,
  and a reply limit of 150 words with the file list.
- Gate per wave: all of test, lint (no new errors) and build green before the next wave. A failing
  gate is fixed by a follow-up agent before moving on.
- Honest limits: no Tauri runtime and no owner browser here. Visual QA is Playwright in Chromium at
  2x; a11y and e2e run when the toolchain allows and are reported otherwise.
- Close-out: opus review of the whole diff, fixes, spec validation (`vibe-spec validate` when it
  builds), push to `claude/great-goodall-f3l2yg`, PR to `main` with a test-evidence section.

## Delivered vs planned

Every unit is done on the branch. Commit subjects, in plan order:

| Unit | Commit |
|---|---|
| ttv/0 | `99413e1` docs(spec): amend R43 and R44 for table views |
| ttv/1 | `c957aeb` test(desktop): freeze view pipeline golden oracle |
| ttv/2 | `b97747f` feat(desktop): add view state v2 and saved views schema |
| ttv/3 | `c02509f` refactor(task): split group spec into def and decor |
| ttv/4 | `ff423ae` refactor(desktop): add dimension registry and drop plans |
| ttv/5 | `78701e5` feat(desktop): add pure task column model |
| ttv/6 | `aacd8ac` feat(desktop): add pure filter query language |
| ttv/7 | `c7c6d0c` feat(desktop): add pure task pipeline and collapse |
| ttv/8 | `6ae467b` feat(task): add explicit selection order registry |
| ttv/9 | `2b34bed` feat(task): add TanStack engine hook, pin table 8.21.3 |
| ttv/10 | `e886895` refactor(task): drive list views from the engine |
| ttv/11 | `6954dcd` feat(task): add multi-level grouping and multi-sort UI |
| ttv/12 | `c4b1b6d` feat(task): add query bar, chips and save view popover |
| ttv/13 | `067d20f` feat(desktop): add saved views store, sidebar and dialogs |
| ttv/14 | `d2b3ae0` feat(task): run the board on the shared view state |
| ttv/15 | `15583fa` feat(task): add table layout component |
| ttv/16 | `f3532ed` feat(task): add layout toggle and wire table and board |
| ttv/17 | `e71f4c3` style(task): refine task surface rhythm and tokens |
| ttv/18 | Spec reconcile: the typed notes, `desktop-app` design, tech and product, the sequence, parity matrix and roadmap rows, README files |

## Deviations

- The engine is variant B: TanStack Table owns state, columns, headers and row identity, and the
  pure pipeline owns row order. Variant A (custom row-model stages) was not used.
- The Board refuses label columns and shows a caption naming the dimension it uses instead.
- Drag-reorder in the sidebar Views group is deferred; Move up and Move down in the view menu
  reorder.
- The header crumb "Views /" on a saved view is deferred.
- The `g v` row in the Settings shortcut list is deferred; the chord and its palette hint work.
- Virtualisation stays out of scope.
- The main bundle grew by about 60 kB (about 20 kB gzip), because the pipeline, query language
  and saved views load in the main chunk.
- Independent review fixes: only section boards reorder cards, and only where manual order is
  delivered (Project and Inbox); assignee filters write the member id when a display name is
  ambiguous; saved-view scope bakes the project id; Save as view shares the live view state when
  storage is blocked; an invalid grouping level is dropped alone; a stored v1 grouping survives
  the legacy board layout seed.
- Known gaps: a project titled "Inbox" still collides with the Inbox list's own `#Inbox` scope;
  the Table's Priority header truncates beside its sort badge at 1280px; wide tables scroll
  sideways; the Board has no due sub-groups.
