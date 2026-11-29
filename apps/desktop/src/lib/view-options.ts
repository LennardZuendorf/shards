/**
 * View options for task lists (R43, R44; tech.md § Planned "View options"): pure group, sort,
 * drop and parse helpers over the loaded active set. No React, no I/O. Every sort is stable and
 * total: ties fall back to manual order, then id, so a list never jitters between refetches.
 */
import type { TaskGroupSpec } from "@/components/task/TaskList";
import { compareManual } from "@/components/task/model";
import { BUCKET_LABEL, BUCKET_ORDER, type DueBucket } from "./dates";
import { PRIORITY_META, asPriority } from "./priority";
import { sortTasksMulti } from "./task-columns";
import { dropPatch, dueBucketMemo, groupTasks, type GroupContext } from "./task-dimensions";
import { filtersQueryText, queryPredicate } from "./task-pipeline";
import { PRIORITIES, type Priority, type Task } from "./types";
import { DEFAULT_VIEW_OPTIONS, type GroupBy, type SortBy, type SortDir, type TaskFilters, type ViewId, type ViewOptions } from "./ui-contract";
import { serializeViewState, toLegacyOptions, type SerializedViewState, type ViewStateV2 } from "./view-state";

/* ------------------------------------------------------------- parse */

const GROUPS: readonly GroupBy[] = ["default", "none", "due", "priority", "project", "section", "assignee", "label"];
const SORTS: readonly SortBy[] = ["manual", "due", "priority", "title", "created", "updated"];

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);

function parseFilters(raw: unknown): TaskFilters {
  if (!isObj(raw)) return {};
  const out: TaskFilters = {};
  const priority = strings(raw.priority).filter((p): p is Priority => (PRIORITIES as readonly string[]).includes(p));
  if (priority.length) out.priority = priority;
  const due = strings(raw.due).filter((b): b is DueBucket => (BUCKET_ORDER as readonly string[]).includes(b));
  if (due.length) out.due = due;
  const labels = strings(raw.labels);
  if (labels.length) out.labels = labels;
  const assignees = strings(raw.assignees);
  if (assignees.length) out.assignees = assignees;
  if (typeof raw.hasDeadline === "boolean") out.hasDeadline = raw.hasDeadline;
  if (typeof raw.blocked === "boolean") out.blocked = raw.blocked;
  return out;
}

/**
 * Stored options → valid options. Each field is checked on its own against an allowlist, so a
 * bad or older value resets only that field. Section grouping exists only in project views.
 */
export function parseViewOptions(raw: unknown, view: ViewId): ViewOptions {
  if (!isObj(raw)) return DEFAULT_VIEW_OPTIONS;
  const d = DEFAULT_VIEW_OPTIONS;
  let group = GROUPS.includes(raw.group as GroupBy) ? (raw.group as GroupBy) : d.group;
  if (group === "section" && !view.startsWith("project:")) group = d.group;
  return {
    group,
    sort: SORTS.includes(raw.sort as SortBy) ? (raw.sort as SortBy) : d.sort,
    dir: raw.dir === "asc" || raw.dir === "desc" ? raw.dir : d.dir,
    density: raw.density === "comfortable" || raw.density === "compact" ? raw.density : d.density,
    filters: parseFilters(raw.filters),
  };
}

/* -------------------------------------------------------------- sort */

/**
 * Stable sort by `sort` (`desc` reverses the primary key only). Ties keep manual order, then id.
 * The column model's `sortTasksMulti` with one key; `null` sorts last in both directions.
 */
export function sortTasks(tasks: readonly Task[], sort: SortBy, dir: SortDir): Task[] {
  return sortTasksMulti(tasks, sort === "manual" ? [] : [{ by: sort, dir }]);
}

/** A comparator that reproduces `sortTasks(pool, …)` for any task in `pool` (roots of a tree). */
function rankCompare(pool: readonly Task[], sort: SortBy, dir: SortDir): (a: Task, b: Task) => number {
  const rank = new Map(sortTasks(pool, sort, dir).map((t, i) => [t.id, i]));
  const at = (t: Task) => rank.get(t.id) ?? Number.MAX_SAFE_INTEGER;
  return (a, b) => at(a) - at(b) || compareManual(a, b);
}

/* ------------------------------------------------------------ filter */

const hasValues = (v: readonly unknown[] | undefined): v is readonly unknown[] => !!v && v.length > 0;

/** Whether any filter narrows the list (an empty value list does not). */
export function filtersActive(f: TaskFilters): boolean {
  return hasValues(f.priority) || hasValues(f.due) || hasValues(f.labels) || hasValues(f.assignees) || f.hasDeadline !== undefined || f.blocked !== undefined;
}

/**
 * Tasks matching every active filter (AND); several values inside one filter match any (OR).
 * `blocked` is the readiness a row shows: an open blocker, not a bare `blocked_by` entry. A label
 * nobody carries any more still filters (to nothing), so a stored chip stays honest. Runs the
 * filters' migrated query (`filtersToQuery`), parsed once per distinct filter set.
 */
export function filterTasks(tasks: readonly Task[], f: TaskFilters, ctx: Pick<GroupContext, "now" | "openIds"> = {}): Task[] {
  if (!filtersActive(f)) return tasks as Task[];
  const { predicate } = queryPredicate(filtersQueryText(f), { now: ctx.now, openIds: ctx.openIds });
  return predicate ? tasks.filter(predicate) : [...tasks];
}

export interface FilterChip {
  /** Filter field, stable across renders. */
  key: keyof TaskFilters;
  label: string;
  /** The filters with this one removed. */
  clear: (f: TaskFilters) => TaskFilters;
}

/** One removable chip per active filter, in menu order. */
export function filterChips(f: TaskFilters, memberName: (id: string) => string = (id) => id): FilterChip[] {
  const without = (key: keyof TaskFilters) => (cur: TaskFilters) => {
    const next = { ...cur };
    delete next[key];
    return next;
  };
  const chips: FilterChip[] = [];
  const list = (key: "priority" | "due" | "labels" | "assignees", name: string, show: (v: string) => string) => {
    const v = f[key] as string[] | undefined;
    if (v?.length) chips.push({ key, label: `${name}: ${v.map(show).join(", ")}`, clear: without(key) });
  };
  list("priority", "Priority", (p) => PRIORITY_META[asPriority(p)].label);
  list("due", "Due", (b) => BUCKET_LABEL[b as DueBucket]);
  list("labels", "Label", (l) => l);
  list("assignees", "Assignee", (id) => (id ? memberName(id) : "Unassigned"));
  if (f.hasDeadline !== undefined) chips.push({ key: "hasDeadline", label: f.hasDeadline ? "Has deadline" : "No deadline", clear: without("hasDeadline") });
  if (f.blocked !== undefined) chips.push({ key: "blocked", label: f.blocked ? "Blocked" : "Not blocked", clear: without("blocked") });
  return chips;
}

/* ------------------------------------------------------------- group */

export { dropPatch, dueBucketMemo, groupTasks };
export type { GroupContext, TaskGroup } from "./task-dimensions";

/* ------------------------------------------------------------- apply */

/** Label grouping repeats a task in several groups, so its list renders without drag & drop. */
export const isStaticGrouping = (o: ViewOptions) => o.group === "label";

/**
 * Apply view options to a view's delivered groups. `default` + `manual` returns `defaults`
 * itself (filters off). Another sort keeps the groups and orders inside them, with reorder off. Another
 * grouping regroups every task except the `fixed` tail groups (delegated, completed), which
 * stay as delivered at the end.
 */
export function applyViewOptions(delivered: TaskGroupSpec[], o: ViewOptions, ctx: GroupContext): TaskGroupSpec[] {
  const sorted = o.sort !== "manual";
  // Filters narrow every delivered group first (the fixed tail too), then grouping and sort run.
  const defaults = filtersActive(o.filters) ? delivered.map((s) => ({ ...s, tasks: filterTasks(s.tasks, o.filters, ctx) })) : delivered;
  if (o.group === "default" && !sorted) return defaults;
  const fixed = defaults.filter((s) => s.fixed);
  const live = defaults.filter((s) => !s.fixed);
  const seen = new Set<string>();
  const pool: Task[] = [];
  for (const s of live) {
    for (const t of s.tasks) {
      if (seen.has(t.id)) continue;
      seen.add(t.id);
      pool.push(t);
    }
  }
  const compare = sorted ? rankCompare(pool, o.sort, o.dir) : null;

  if (o.group === "default") return [...live.map((s) => ({ ...s, compare: compare ?? s.compare, reorder: false })), ...fixed];

  const group = o.group;
  const base = live.find((s) => s.compare)?.compare ?? compareManual;
  const reorder = !sorted && group !== "label" && live.some((s) => s.reorder);
  const specs: TaskGroupSpec[] = groupTasks(pool, group, ctx).map((g) => ({
    key: `${group}:${g.key}`,
    title: g.title || undefined,
    label: g.title || undefined,
    tasks: g.tasks,
    compare: compare ?? base,
    reorder,
    dropArgs: (t: Task) => dropPatch(group, g.key, { task: t, now: ctx.now }),
    dropZoneOnly: g.tasks.length === 0,
  }));
  return [...specs, ...fixed];
}

/* ------------------------------------------------------ v2 state (ttv/10) */

/** Active v1 filters become the query when the state has none, so the engine filters what `filterTasks` did. */
export function withFiltersQuery(state: ViewStateV2): ViewStateV2 {
  if (state.query.trim() || !state.filters || !filtersActive(state.filters)) return state;
  return { ...state, query: filtersQueryText(state.filters) };
}

/** The state with `f` as its filters and their query; no active filter clears both. */
export function withFilters(state: ViewStateV2, f: TaskFilters): ViewStateV2 {
  const { filters: _old, ...rest } = state;
  return filtersActive(f) ? { ...rest, filters: { ...f }, query: filtersQueryText(f) } : { ...rest, query: "" };
}

/**
 * The v1 options the Display and Filter menus read, equal to `parseViewOptions(raw)` for v1 data.
 * A manual sort keeps the direction it had through the stored `dir` mirror.
 */
export function legacyOptionsOf(state: ViewStateV2, raw: unknown): ViewOptions {
  const o = toLegacyOptions(state);
  if (!state.sorting.length && isObj(raw) && (raw.dir === "asc" || raw.dir === "desc")) o.dir = raw.dir;
  return o;
}

/** A v1 menu patch applied to a v2 state; only the fields it names change. */
export function applyLegacyPatch(state: ViewStateV2, cur: ViewOptions, patch: Partial<ViewOptions>): { state: ViewStateV2; dir: SortDir } {
  const next = { ...cur, ...patch };
  let s: ViewStateV2 = { ...state };
  if (patch.group !== undefined) s.grouping = [next.group];
  if (patch.sort !== undefined || patch.dir !== undefined) s.sorting = next.sort === "manual" ? [] : [{ by: next.sort, dir: next.dir }];
  if (patch.density !== undefined) s.density = next.density;
  if (patch.filters !== undefined) s = withFilters(s, next.filters);
  return { state: s, dir: next.dir };
}

/** The storage form: `serializeViewState` with `dir` kept for a manual sort. */
export function storedViewState(state: ViewStateV2, dir: SortDir): SerializedViewState {
  const out = serializeViewState(state);
  return state.sorting.length ? out : { ...out, dir };
}
