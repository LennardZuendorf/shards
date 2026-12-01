/**
 * View options for task lists (R43, R44; tech.md § Planned "View options"): pure group, sort,
 * drop and parse helpers over the loaded active set. No React, no I/O. Every sort is stable and
 * total: ties fall back to manual order, then id, so a list never jitters between refetches.
 */
import type { TaskGroupSpec } from "@/components/task/TaskList";
import { compareManual } from "@/components/task/model";
import { BUCKET_LABEL, BUCKET_ORDER, type DueBucket } from "./dates";
import { PRIORITY_META, asPriority } from "./priority";
import { mergeQueries } from "./saved-views";
import { sortTasksMulti } from "./task-columns";
import { dropPatch, dueBucketMemo, groupTasks, type GroupContext } from "./task-dimensions";
import { filtersQueryText, queryPredicate } from "./task-pipeline";
import { filtersToQuery, parseQuery, printQuery, queryToChips, type AssigneeWho, type QueryChip, type QueryNode, type QueryTerm } from "./task-query";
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

/**
 * A query in the v1 `filters` slot. Views that only ask `filtersActive` (the R28 check in
 * `TaskList`) then see a list narrowed by a query, whatever shape that query has.
 */
const STAND_IN = "__query";
type QueryStandIn = TaskFilters & { [STAND_IN]?: string };

/** The `filters` value that stands for `query`: empty for no query. */
export function filtersOfQuery(query: string): TaskFilters {
  return query.trim() ? ({ [STAND_IN]: query } as QueryStandIn) : {};
}

/** The query a stand-in carries, or `null` for real v1 filters. */
export function standInQuery(f: TaskFilters): string | null {
  const q = (f as QueryStandIn)[STAND_IN];
  return typeof q === "string" && q.trim() ? q : null;
}

/** Whether any filter narrows the list (an empty value list does not). */
export function filtersActive(f: TaskFilters): boolean {
  return (
    hasValues(f.priority) || hasValues(f.due) || hasValues(f.labels) || hasValues(f.assignees) || f.hasDeadline !== undefined || f.blocked !== undefined || standInQuery(f) !== null
  );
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

/* ------------------------------------------------- query chips and menu */

const LEVEL_PRIORITY: readonly Priority[] = ["urgent", "high", "normal", "low"];

function termsOf(node: QueryNode): QueryTerm[] {
  if (node.kind === "not") return termsOf(node.arg);
  if (node.kind === "term") return [node.term];
  if (node.kind === "or") return node.args.flatMap(termsOf);
  return [];
}

const whoLabel = (who: AssigneeWho, memberName: (name: string) => string) => ("name" in who ? memberName(who.name) : who.kind === "me" ? "Me" : "Unassigned");

/** The chip text people already know ("Priority: Urgent", "Blocked"), for a query chip. */
export function chipLabel(chip: QueryChip, memberName: (name: string) => string = (n) => n, projectName: (name: string) => string = (n) => n): string {
  const terms = termsOf(chip.node);
  const prefix = chip.negated ? "Not " : "";
  switch (chip.field) {
    case "priority":
      return `${prefix}Priority: ${terms.map((t) => (t.type === "priority" ? PRIORITY_META[LEVEL_PRIORITY[t.level - 1]].label : "")).join(", ")}`;
    case "due":
      return `${prefix}Due: ${terms.map((t) => (t.type === "due" ? BUCKET_LABEL[t.bucket] : "")).join(", ")}`;
    case "label":
      return `${prefix}Label: ${terms.map((t) => (t.type === "label" ? t.name : "")).join(", ")}`;
    case "assignee":
      return `${prefix}Assignee: ${terms.map((t) => (t.type === "assignee" ? whoLabel(t.who, memberName) : "")).join(", ")}`;
    case "heldBy":
      return `${prefix}Held by: ${terms.map((t) => (t.type === "heldBy" ? ("name" in t.who ? memberName(t.who.name) : t.who.kind === "any" ? "Anyone" : "Nobody") : "")).join(", ")}`;
    case "project":
      return `${prefix}Project: ${terms.map((t) => (t.type === "project" ? projectName(t.name) : "")).join(", ")}`;
    case "deadline":
      if (!chip.negated && terms[0]?.type === "deadline") return terms[0].has ? "Has deadline" : "No deadline";
      return chip.label;
    case "status":
      if (terms[0]?.type === "status" && terms[0].status === "blocked") return chip.negated ? "Not blocked" : "Blocked";
      return chip.label;
    default:
      return chip.label;
  }
}

/** Chip texts for a stand-in query or real v1 filters (the R28 state names them). */
export function activeFilterLabels(f: TaskFilters, memberName: (id: string) => string = (id) => id): string[] {
  const text = standInQuery(f);
  if (text === null) return filterChips(f, memberName).map((c) => c.label);
  const parsed = parseQuery(text);
  const chips = parsed.ok ? queryToChips(parsed.ast) : null;
  return chips ? chips.map((c) => chipLabel(c, memberName)) : ["Custom query"];
}

export interface MenuQueryContext {
  /** The acting human's member id: `assigned to: me` is that checkbox. */
  me?: string | null;
  /** Display name to member id; `null` for a name nobody has (it is then taken as an id). */
  resolveMember?: (name: string) => string | null;
  /** Display name for a member id. */
  memberName?: (id: string) => string;
  /** What a member prints as in the query text (the id when the name is ambiguous). */
  memberRef?: (id: string) => string;
}

/**
 * The part of a query the Filter menu owns, as `TaskFilters`, and the conjuncts it does not
 * (`#Project`, `search:`, `due before:`, anything negated or custom), kept as text. A field that
 * appears twice is owned once; the second conjunct stays in `rest`.
 */
export function splitMenuFilters(query: string, ctx: MenuQueryContext = {}): { filters: TaskFilters; rest: string[] } {
  const parsed = parseQuery(query);
  if (!parsed.ok) return { filters: {}, rest: query.trim() ? [query.trim()] : [] };
  const ast = parsed.ast;
  const conjuncts = ast.kind === "all" ? [] : ast.kind === "and" ? ast.args : [ast];
  const filters: TaskFilters = {};
  const rest: string[] = [];
  const memberId = (name: string) => (ctx.resolveMember?.(name) ?? name).toLowerCase();
  for (const c of conjuncts) {
    if (!takeMenuConjunct(c, filters, ctx, memberId)) rest.push(printQuery(c));
  }
  return { filters, rest };
}

function takeMenuConjunct(c: QueryNode, filters: TaskFilters, ctx: MenuQueryContext, memberId: (name: string) => string): boolean {
  if (c.kind === "not") {
    const t = c.arg.kind === "term" ? c.arg.term : null;
    if (t?.type === "status" && t.status === "blocked" && filters.blocked === undefined) {
      filters.blocked = false;
      return true;
    }
    return false;
  }
  const terms = c.kind === "term" ? [c.term] : c.kind === "or" && c.args.every((a) => a.kind === "term") ? c.args.flatMap((a) => (a.kind === "term" ? [a.term] : [])) : null;
  if (!terms || terms.length === 0) return false;
  const field = terms[0].type;
  if (terms.some((t) => t.type !== field)) return false;
  switch (field) {
    case "priority":
      if (filters.priority) return false;
      filters.priority = terms.flatMap((t) => (t.type === "priority" ? [LEVEL_PRIORITY[t.level - 1]] : []));
      return true;
    case "due":
      if (filters.due) return false;
      filters.due = terms.flatMap((t) => (t.type === "due" ? [t.bucket] : []));
      return true;
    case "label":
      if (filters.labels) return false;
      filters.labels = terms.flatMap((t) => (t.type === "label" ? [t.name] : []));
      return true;
    case "assignee": {
      if (filters.assignees) return false;
      const ids: string[] = [];
      for (const t of terms) {
        if (t.type !== "assignee") return false;
        if ("name" in t.who) ids.push(memberId(t.who.name));
        else if (t.who.kind === "none") ids.push("");
        else if (ctx.me) ids.push(ctx.me);
        else return false;
      }
      filters.assignees = ids;
      return true;
    }
    case "deadline":
      if (terms.length !== 1 || filters.hasDeadline !== undefined || terms[0].type !== "deadline") return false;
      filters.hasDeadline = terms[0].has;
      return true;
    case "status":
      if (terms.length !== 1 || filters.blocked !== undefined || terms[0].type !== "status" || terms[0].status !== "blocked") return false;
      filters.blocked = true;
      return true;
    default:
      return false;
  }
}

/** The query for menu `filters` plus the `rest` conjuncts the menu leaves alone. */
export function composeMenuQuery(filters: TaskFilters, rest: readonly string[], ctx: MenuQueryContext = {}): string {
  return mergeQueries(filtersToQuery(filters, { me: ctx.me, memberName: ctx.memberName, memberRef: ctx.memberRef }), ...rest);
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
