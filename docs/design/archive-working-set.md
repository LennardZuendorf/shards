# The archived working set: one boundary for R35

Status: **accepted and delivered.** Accepted by Lennard 2026-12-05 (Hermes HQ `q-f9fe027d`);
delivered on `main` as `6d05cd6` (the boundary, #169), `9595e90` (the call-site migration, #170)
and `715338e` (the enumeration test, #174, `Closes #171`).
Date: 2026-12-05. Verified against `b809ba5` (`main`); shipped state is `715338e`.
Related: `docs/spec/features/desktop-app/product.md` R35, `tech.md` § Archived projects;
card `t_8f0f8faa` (proposal), `t_206fdb83` (this spec).

> This is a decision record, not the canonical spec. The canonical policy now lives in
> `docs/spec/features/desktop-app/tech.md` **Archived projects (R35)**, written through the
> `spec` skill; `lib/archive.test.ts` is the executable copy of the table in §4.

## 1. Decision in one paragraph

Compute the archived-project exclusion once, at the boundary that turns the `open,claimed`
task pool plus the project list into a view's working set. The boundary is a pure function in
`apps/desktop/src/lib/archive.ts` — `workingSetOf(tasks, projects, view)` — with one React
binding, `useWorkingSet(view)` in `lib/hooks.ts`. Every view passes its real `ViewId`; the
policy table in §4 decides drop/keep; no caller can pass a boolean to opt out. The set stays
client-side: it is a presentation policy over two payloads the app already loads and caches,
and the Rust core has no project model to join it to.

## 2. Evidence, re-verified at HEAD

The proposal's grep is reproducible and exact for its five names:

```console
$ git rev-parse --short HEAD
b809ba5
$ git grep -l -E 'archivedProjectIds|inArchivedProject|selectableProjects|viewDropsArchived|isArchived' \
    -- apps/desktop/src | grep -v '\.test\.' | wc -l
15
```

The repeated fixes are real. The original exclusion landed 2026-11-02 (`d2799dc`); six
surface fixes followed in five days:

| PR | commit | date | the surface nobody had audited |
|---|---|---|---|
| #148 | `9b96974` | 2026-11-30 | Today badge |
| #153 | `cd19074` | 2026-12-01 | label counts |
| #156 | `7c8be1e` | 2026-12-02 | command palette project list |
| #162 | `d2618e1` | 2026-12-03 | saved-view query bar (`#` / `@` pickers) |
| #165 | `145a852` | 2026-12-04 | three memory pickers + memory Project facet |
| #167 | `b809ba5` | 2026-12-05 | query bar "n of m" count |

Two claims in the proposal do **not** survive verification, and the policy table below is
built from the code, not from the card:

1. **Search does not drop archived tasks at HEAD, and should not.** `SearchView.tsx:72-93`
   builds its pool from `useTasks()` with no archive filter; the spec's R35 list names only
   Today, Upcoming, Waiting on me and labels (`docs/spec/features/desktop-app/tech.md:314`).
   Search and Completed are global retrieval surfaces: a task must be findable by title even
   when its project is archived. The table records **keep** for both. The proposal's
   "today / upcoming / label / search drop" is wrong on `search`; the downstream cards copied
   it and need this correction.
2. **The grep undercounts the duplication.** The same rule is also written inline as
   `filter((p) => !p.archived)` and `archivedIds.has(...)`, outside the five names. Widening
   to `archived|Archived` finds **26** non-test modules in `apps/desktop/src`, of which ~20
   touch the rule (census in §7). The 15-module figure is a floor, not the size of the
   problem.

The design conclusion is nonetheless the proposal's: the rule is correct in each of those
places and wrong as an architecture, because the next surface has no invariant to fail.

## 3. The boundary

### 3.1 Owner and signatures

**Module:** `apps/desktop/src/lib/archive.ts` (extended; it already owns R35 and is React-free,
so `scope.ts`, `task-counts.ts`, `status.ts` and the pure group builders can import it without
a layering cycle).

**Function:** `workingSetOf` — the single implementation of the working-set decision.

```ts
export type ArchivePolicy = "drop" | "keep";

export interface WorkingSet {
  /** Open + claimed tasks this view may render. A "drop" view's archived rows are already gone. */
  tasks: Task[];
  /** Ids of archived projects. Empty while project metadata is absent. */
  archivedIds: ReadonlySet<string>;
  /** Per-task flag: true when the task's project is archived. No project means never archived. */
  isArchived: (task: Task) => boolean;
  /** True once project metadata has loaded. A "drop" view must not render rows or counts before it. */
  ready: boolean;
}

/** The one place a view id's R35 policy is decided. Exhaustive over ViewId (see §8). */
export function archivePolicyFor(view: ViewId): ArchivePolicy;

/** Pure selector: policy lookup + one filter pass. No React, no I/O, no mutation. */
export function workingSetOf(
  tasks: readonly Task[] | undefined,
  projects: ReadonlyArray<{ id: string; archived?: boolean }> | undefined,
  view: ViewId,
): WorkingSet;
```

**React binding:** `useWorkingSet` in `apps/desktop/src/lib/hooks.ts`, the only hook that may
apply the rule. It is deliberately thin — it loads, memoizes and delegates; it never filters.

```ts
export interface ViewWorkingSet extends WorkingSet {
  /** The underlying `OPEN_ARGS` query: isLoading, error and refetch, for the view's chrome. */
  query: UseQueryResult<Task[]>;
}

export function useWorkingSet(view: ViewId): ViewWorkingSet;
```

It calls the existing `useTasks()` (`OPEN_ARGS = { status: "open,claimed" }`, `hooks.ts:32`)
and `useProjects()` (`hooks.ts:100-109`, including its ghost-project filter and colours), then
`workingSetOf`. `useProjects` itself calls `useTasks`; React Query dedupes the shared key, so
one fetch backs all three. The archived set is computed once per projects change, not once
per surface.

### 3.2 What moves, what stays

Moves behind the boundary:

- the view-id → drop/keep decision (today split between `viewDropsArchived` in
  `lib/saved-views.ts:154` and the hand-written filters in every view);
- the archived-id derivation (today duplicated at `hooks.ts:151` and `hooks.ts:175-178`);
- the filter pass (today in `group-specs.ts` ×4, `scope.ts:66`, `task-counts.ts:35`,
  `status.ts:142`, `QueryBar.tsx:173`).

Stays, because it is a different rule:

- `selectableProjects(projects, current)` (`archive.ts:30-34`) — the **offer** rule: an
  archived project is never offered for a new choice, but a reference that already points at
  one keeps its value and its title. This is not the working-set rule and must survive.
- `archivedProjectIds` / `inArchivedProject` remain as the boundary's internals, but lose
  every component-layer importer.
- `useTasks()` remains public for (a) global retrieval surfaces — Search, Completed, the
  palette's task jump; (b) metadata builders (`useProjects`, `useMembers`, `useMemberMap`);
  (c) the saved-view sidebar counts, which are keep-policy. That list is an allowlist, not a
  default: the migration asserts it.

### 3.3 Call-site shape after the move

```ts
// TodayView, UpcomingView, LabelView, WaitingView
const ws = useWorkingSet("today");            // or the view's own id
const sets = todaySets(ws.tasks, now, scope, me);   // no archivedIds parameter left
if (!ws.ready) return <TaskListSkeleton />;   // drop views wait for project metadata

// QueryBar
const ws = useWorkingSet(view);
const count = ws.ready ? countFor(ws.tasks, ...) : null; // no dropsArchived branch

// ProjectView / SavedViewPage
const ws = useWorkingSet(`project:${id}`);    // or `view:${view.id}`; policy says keep
const rows = ws.tasks;                        // archived rows are present by contract
```

The pure builders (`todaySets`, `upcomingGroups`, `labelViewTasks`, `labelGroups`,
`labelCounts`, `sidebarCounts`, `waitingOnMe`) lose their `archivedIds`/`opts.archived`
parameters. That is what makes a seventh copy hard to write: the rule is not a parameter a
surface can forget to pass.

**One deliberate behaviour change.** Today a drop view can flash archived rows for one fetch
when tasks resolve before projects (`useProjects` is `enabled` on tasks). `ready` closes that
gap; the QueryBar already waits on it for its count (#167). The migration should gate drop
views on `ready` and test it. Keep surfaces ignore `ready` for rendering.

## 4. The policy table (the contract)

Enumerated from `ViewId` in `lib/ui-contract.ts:71`:

```ts
export type ViewId = "inbox" | "today" | "upcoming" | "waiting"
  | `project:${string}` | `label:${string}` | `view:${string}`;
```

| Surface | View id | Behaviour at HEAD | Policy | Evidence |
|---|---|---|---|---|
| Inbox | `inbox` | keeps — every row has no project, so the rule is vacuous | **keep** | `group-specs.ts:193-195` (`inboxTasks` = `!t.project`) |
| Today | `today` | drops archived rows | **drop** | `group-specs.ts:52-57`; `TodayView.tsx:44,48` |
| Upcoming | `upcoming` | drops archived rows | **drop** | `group-specs.ts:113-122`; `UpcomingView.tsx:38,39` |
| Waiting on me | `waiting` | drops archived rows | **drop** | `status.ts:76-77,133,142`; `WaitingView.tsx:160,163,177` |
| Project | `project:<id>` | keeps; an archived project still opens from the archived list and shows its work | **keep** | `ProjectView.tsx:66-70,146`; sidebar archived list `Sidebar.tsx:309-313` |
| Label | `label:<name>` | drops archived rows | **drop** | `group-specs.ts:164-177`; `LabelView.tsx:56-58,67` |
| Saved view | `view:<id>` | keeps — the query runs over the full pool | **keep** | `SavedViewPage.tsx:79`; `saved-views.ts:215-220` |
| Search *(route, not a ViewId)* | — | keeps (global retrieval) | **keep** | `SearchView.tsx:72-75,93`; the R35 list at `tech.md:314` then omitted it |
| Completed *(route, not a ViewId)* | — | keeps, by design ("archived ones included") | **keep** | `CompletedView.tsx:1-6,80` |
| Memory project *(not a task view)* | — | a memory already pointing at an archived project keeps its value and title | **keep current** | `FilterRail.tsx:167-171`; `selectableProjects` `archive.ts:30-34` |

Notes that belong to the contract:

- **`waiting` was missing from `viewDropsArchived`** (`saved-views.ts:154-156` covers only
  today/upcoming/label). The Waiting view has no query bar, so the gap never showed; the
  table closes it.
- **Saved views keep, including one saved from Today.** `saveCurrentAsView` bakes
  `scopeQueryFor("today")` (`today | overdue`) but not the drop policy, so a view saved from
  Today can show an archived project's due-today task that Today itself hides. This is
  today's behaviour and the proposal preserves it (behaviour-preserving migration).
  Reproducing the source list exactly would need a stored `archive: drop|keep` decision in
  the saved view (a view-state schema change). Open question, out of scope here.
- **The query-bar count is not a view.** It consumes its view's policy through
  `useWorkingSet(view)`; it must never decide on its own (that was #167).
- **The picker rule is separate and survives** (§7, category C). It answers "may this be
  chosen?", not "is this in the working set?", and depends on the currently selected value.

## 5. The escape hatch

A surface that legitimately wants archived work asks in one of two explicit ways, both
reviewable in a diff:

1. **It is a keep view id.** `project:*` and `view:*` keep by family: the operator selected
   that project (possibly from the archived list) or saved that query. A keep surface gets
   the archived rows in `tasks`; it does not read a second, unfiltered field.
2. **It is not a view.** Global retrieval and metadata call `useTasks()` directly — Search,
   Completed, the palette's task jump, and the `useProjects`/`useMembers` builders. This is
   the named raw-pool escape, used by a short allowlist the migration test pins.

Why it cannot be reached by accident:

- `useWorkingSet` takes a `ViewId`, never a boolean and never `null`. There is no
  `includeArchived` flag to leave on, and no raw pool in its return type to reach for.
- `archivePolicyFor` has no "allow by default": unknown ids fall to **drop**, the safe side.
  A new explicit view that forgets its row loses rows visibly in review; it cannot silently
  leak archived work.
- The view-id manifest (§8) is exhaustive at compile time and enumerated at test time, so a
  new `ViewId` without a policy row fails before merge.
- `archivedProjectIds` / `inArchivedProject` lose every non-test importer outside
  `archive.ts`; the component layer cannot rebuild the filter without re-importing an
  internal.

## 6. Host vs client: recommendation and cost

**Recommendation: compute the working set on the client, now.** Do not add a host tool, a
core flag, or a per-task field.

Why:

- The two inputs are already loaded and cached by TanStack Query: `shards_task_list
  {status:"open,claimed"}` and `host_projects`. The selector is one `O(tasks)` pass, the same
  pass today's per-surface filters already do, memoized per view.
- The decision is **per view id** — a presentation contract (Today drops, a project view
  keeps). The core has no view ids and no project model: `git grep archiv -- src` finds
  nothing in the core crate; `archived` exists only in `shards-host` (`tools.rs:600-730`,
  the `host_projects` row). Pushing view semantics into the host would put UI policy in the
  transport layer and still leave the table in TypeScript (or duplicate it in Rust).
- A core `task list` flag changes the CLI/MCP surface for a UI-only rule. AGENTS §0 requires a
  spec change and owner sign-off for a new flag family; §6 keeps the core independent of the
  app, and agents should keep seeing archived work by default.
- `host_projects` already does two full walks (notes + task rows). A `host_working_set` would
  add a third walk per invalidation, plus a new cache key, schema, tests and MCP exclusion
  rules, for a decision the client can make from bytes it already has.

Cost estimate (engineering, including tests and review):

| Option | Work | Permanent surface | Estimate |
|---|---|---|---|
| **Client selector (recommended)** | `archive.ts` + hook + ~13 call sites + enum/selector tests | none (internal module) | **~1.5 days** (2 with review); no Rust, no spec-core change, no bundle growth |
| `host_working_set(view)` UI-only tool | host tool + schema + host tests + client API/query key + the same TS policy table | new `host_*` tool, new IPC round trip | ~4–6 days |
| Core `task list --exclude-archived-projects` | project join in core (second read per listing or forbidden derived index) + flag + CLI/MCP/docs/tests + spec sign-off | public CLI/MCP flag family | ~5–8 days |
| Per-task `project_archived` on every row | join per listing + payload growth on every transport + still a TS policy table | every task payload, forever | ~3–4 days |

Revisit only if a second client (web/mobile) or the reserved sync API needs the same set
server-side; then `host_working_set` can be introduced once, with the policy table shipped as
data. Nothing in this design blocks that.

## 7. Migration census (verified at `b809ba5`, not copied)

Reproduce with the commands in the appendix. Categories: **A** = the working-set rule, must
migrate; **B** = archived-membership helpers, become boundary internals; **C** = the picker
rule, must survive; **D** = lifecycle/metadata, not this rule; **E** = keep surfaces, must
stay on the raw pool; **F** = the project loader.

### A. Working-set drop sites (migrate to `useWorkingSet` / `workingSetOf`)

| # | Call site | Today | After |
|---|---|---|---|
| A1 | `views/tasks/TodayView.tsx:44,48` | derives ids, passes to `todaySets` | `useWorkingSet("today")`; drop the param |
| A2 | `views/tasks/UpcomingView.tsx:38,39` | same for `upcomingGroups` | `useWorkingSet("upcoming")` |
| A3 | `views/tasks/LabelView.tsx:56,58,67` | ids → `labelViewTasks` → `labelGroups` | `useWorkingSet(\`label:${name}\`)`; drop both params |
| A4 | `views/tasks/WaitingView.tsx:160,163,177` | ids → `waitingOnMe(..., {archived})` | `useWorkingSet("waiting")`; drop `opts.archived` |
| A5 | `components/task/QueryBar.tsx:14-15,167-178` | `viewDropsArchived` + inline filter + `archivedLoaded` | one `useWorkingSet(view)`; count over `ws.tasks`, wait on `ws.ready` |
| A6 | `components/task/group-specs.ts:24,52-57,113-122,164-165,174-177` | five filter/param sites + re-export | builders take the already-filtered set; delete re-export |
| A7 | `lib/scope.ts:59-66` | `labelCounts(open, archivedIds)` | drop the param; count the label working set |
| A8 | `lib/task-counts.ts:19-35,46` | inline `archivedIds.has` + `waitingOnMe({archived})` | drop the param; count the derived working set |
| A9 | `lib/status.ts:76-77,133,142` | `waitingOnMe(..., {archived})` | drop `opts.archived`; the set is pre-filtered |
| A10 | `lib/hooks.ts:148-157` | `useLabels` derives ids → `labelCounts` | `useWorkingSet("label:")` — the prefix with no name is the badge scope |
| A11 | `lib/hooks.ts:168-182` | `useTaskCounts` builds the set inline again | `useWorkingSet("today")` (today/upcoming/waiting share drop) |
| A12 | `components/views/use-view-query.ts:25` | `labelCounts(tasks, archivedProjectIds(projects))` | one working-set label count for `@` suggestions |
| A13 | `lib/saved-views.ts:148-156` | `viewDropsArchived` | delete; policy lives in `archivePolicyFor` |

### B. Membership helpers (move behind the boundary)

| # | Call site | After |
|---|---|---|
| B1 | `lib/archive.ts:10-16` `archivedProjectIds` | keep; internal to `workingSetOf` (and `selectableProjects` callers) |
| B2 | `lib/archive.ts:19-21` `inArchivedProject` | keep; internal to `workingSetOf` |
| B3 | `lib/golden-fixtures.ts:10,151,161,170,180,190` | fixture call sites; update to the new builder signatures (no behaviour change) |

### C. Picker / offer rule (`selectableProjects` family — survives as-is)

| # | Call site | Rule |
|---|---|---|
| C1 | `lib/archive.ts:30-34` `selectableProjects` | hide archived **unless it is the current value** |
| C2 | `components/memory/MemoryDialog.tsx:204` | memory project select |
| C3 | `components/memory/MemoryDetail.tsx:396` | memory project select (keeps current) |
| C4 | `components/memory/FilterRail.tsx:68,167-171` | memory facet: hide archived unless applied; waits for metadata |
| C5 | `components/task/pickers.tsx:403` | inline copy of C1 — should call `selectableProjects` (cleanup, not required) |
| C6 | `lib/task-query.ts:671` | `#` suggestions hide archived; resolution still sees all |
| C7 | `components/views/use-view-query.ts:20-22` | full list with `archived` for resolution + picker filter |
| C8 | `app/CommandPalette.tsx:54` | palette never offers an archived project |
| C9 | `app/QuickAddForm.tsx:204` | quick-add project picker |
| C10 | `app/Sidebar.tsx:309-313` | the one surface that must show archived projects (with Unarchive) |

### D. Lifecycle and metadata (not the rule)

| # | Call site | Why it stays |
|---|---|---|
| D1 | `components/task/project-actions.ts:34,83-96` | writes `archived: true/false`; undo |
| D2 | `components/task/ProjectMenu.tsx:95-96` | Archive/Unarchive menu item |
| D3 | `views/tasks/ProjectView.tsx:146` | archived badge + Unarchive in the project view |
| D4 | `lib/api/host.ts:31,40,82` | `host_project_update` field; `projectsSafe` fallback |
| D5 | `lib/types.ts:238-239` | `Project.archived` |
| D6 | `crates/shards-host/src/tools.rs:600,637-638,730,850,918-919` | host row and update; the only Rust knowledge of `archived` |

### E. Global retrieval surfaces (keep archived; do not migrate)

| # | Call site | Why |
|---|---|---|
| E1 | `views/tasks/SearchView.tsx:72-75,93` | global search; archived tasks must be findable |
| E2 | `views/tasks/CompletedView.tsx:1-6,80` | completed log explicitly includes archived projects |
| E3 | `app/CommandPalette.tsx:50` | jump-to-task by title, same retrieval rule |
| E4 | `views/tasks/ProjectView.tsx:66-70` | explicit project selection; keep |
| E5 | `views/tasks/SavedViewPage.tsx:79` | explicit saved query; keep |
| E6 | `app/Sidebar.tsx:322-330` | saved-view counts over the raw pool (keep policy) |

### F. The project loader

| # | Call site | Note |
|---|---|---|
| F1 | `lib/hooks.ts:100-109` `useProjects` | the one project loader; keep the ghost-project filter at :106 |
| F2 | `lib/api/host.ts:82` `projectsSafe` | host rows, derived fallback when `host_projects` is missing |

**Counts.** The proposal's grep: 15 modules (including `archive.ts` and the test fixture).
The rule-touching production set above: A1–A13 (13), B1–B2 (2, plus the fixture B3), C1–C10
(10), with `archive.ts`, `hooks.ts` and `use-view-query` appearing in more than one category.
The sites the five-name grep does not name are A8, A9, A11's inline set, C5, C6, C8, C9, E3,
E6 and the D category — which is why the census, not the grep, is the migration checklist.

## 8. The enumeration test (the executable table)

The table is only a contract if adding a view without deciding fails. The test has two gates:

1. **Compile-time completeness.** A runtime manifest in `lib/ui-contract.ts` mirrors `ViewId`:

   ```ts
   export const VIEW_IDS = ["inbox", "today", "upcoming", "waiting"] as const;
   export const VIEW_ID_PREFIXES = ["project:", "label:", "view:"] as const;

   type Covered = (typeof VIEW_IDS)[number] | `${(typeof VIEW_ID_PREFIXES)[number]}${string}`;
   const _exhaustive: Exclude<ViewId, Covered> extends never ? true : never = true;
   ```

   A new literal member of `ViewId` fails `tsc` until it is added to the manifest.

2. **Test-time policy + behaviour.** `archive.test.ts` iterates the manifest and asserts:
   - `archivePolicyFor(id)` is defined for every id (and the prefix families are exercised
     with one representative each);
   - a fixture with one task in a live project, one in an archived project, and one with no
     project: **absent** for `today`, `upcoming`, `waiting`, `label:x`; **present** for
     `project:p-old`, `view:v1`, `inbox` (the no-project task);
   - `isArchived` is true only for the archived-project task;
   - `ready === false` while projects are `undefined`, and a drop view returns no rows then.

The failure message names the missing id and says: *"Add a row to `ARCHIVE_POLICY` in
`lib/archive.ts` (drop or keep) and to the table in `docs/design/archive-working-set.md`."*
A UI integration test (`query-count-archived.test.tsx` already exists) keeps the #167
regression honest: the strip's number equals the rows rendered.

## 9. Risks, non-goals, open questions

- **Risk: a keep surface reads the wrong field.** Mitigated by returning no raw pool from
  `useWorkingSet`; keep surfaces simply get their rows. Search/Completed keep using
  `useTasks()` by name.
- **Risk: `useWorkingSet` double-loads.** It calls `useProjects`, which calls `useTasks`; the
  shared query key dedupes. Verify with a render-count test, not by assumption.
- **Risk: metadata failure.** `projectsSafe` can fall back to a derived project list without
  `archived` when `host_projects` is missing; `ready` is then true and the archived set is
  empty, so a drop view shows archived rows. That is today's degradation (archive state needs
  the host) and should be documented, not silently "fixed" by dropping on missing data. If the
  projects query errors outright, `ready` stays false: a drop view shows the error branch, not
  the rows. Reuse the task query's error surface.
- **Non-goal: changing `selectableProjects`.** It is the offer rule; keep it, and optionally
  route `pickers.tsx:403` through it in a separate cleanup.
- **Open question (product, not architecture):** should a saved view created from Today
  inherit Today's drop policy? Current answer: no (saved views keep). Reproducing the source
  list would need a stored policy in the view state.
- **Open question (owner):** does Search keep archived tasks by contract? This document says
  yes, matching HEAD and R35's four-surface list. If the owner wants search to drop, that is
  a separate product change to R35, not a migration detail.

## Appendix: reproduce the census

```bash
cd /home/agent/projects/shards
git rev-parse --short HEAD                     # b809ba5

# the proposal's count (15 modules, tests excluded)
git grep -l -E 'archivedProjectIds|inArchivedProject|selectableProjects|viewDropsArchived|isArchived' \
  -- apps/desktop/src | grep -v '\.test\.' | wc -l

# the wider duplication (26 modules, tests excluded)
git grep -l -E 'archived|Archived' -- apps/desktop/src | grep -v '\.test\.' | sort

# every line, for the checklist
git grep -n -E 'archivedProjectIds|inArchivedProject|selectableProjects|viewDropsArchived|isArchived' \
  -- apps/desktop/src | grep -v -E '\.test\.|node_modules'

# the rule never reached the core
git grep -n archiv -- src | head
```
