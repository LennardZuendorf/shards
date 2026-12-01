/**
 * The pure task-view pipeline (task-table-views ttv/7): filter flat, pool and dedupe, multi-level
 * grouping with the fixed tail, a subtask tree per leaf group, multi-sort, then the visible rows,
 * the row places and the drag containers a list renders from. No React, no I/O. Every ordering is
 * a stable composition; ties fall back to manual order, then id.
 */
import { isCollapsible, isGroupCollapsed, type GroupDef } from "@/components/task/group-def";
import { buildTree, compareManual, countTopLevel, descendantCount, type TaskNode } from "@/components/task/model";
import type { CollapseSets } from "./collapse";
import { sortTasksMulti, type SortingKey } from "./task-columns";
import { DIMENSIONS, mergeDrops, type DimensionId, type DropPlan, type GroupContext } from "./task-dimensions";
import { compileQuery, filtersToQuery, parseQuery, type ParseResult, type QueryContext, type QueryError } from "./task-query";
import type { Task } from "./types";
import type { TaskFilters } from "./ui-contract";
import type { ViewStateV2 } from "./view-state";

/* --------------------------------------------------------------- types */

/** A view's delivered group; the title may be a rendered node (only a string becomes `title`). */
export type DeliveredGroup = Omit<GroupDef, "title"> & { title?: unknown };

export interface PipelineContext extends GroupContext {
  /** The acting human, for `assigned to: me`. */
  me?: string | null;
  /** Display name to member id, for query names. */
  resolveMember?: (name: string) => string | null;
}

export interface PipelineFlags {
  /** No drag and drop at all (search results). */
  static?: boolean;
  /** The view allows manual order. */
  reorderable: boolean;
}

export interface PipelineInput<D extends DeliveredGroup = DeliveredGroup> {
  /** The pool; used as one headerless `all` group when the view delivers no groups. */
  tasks: readonly Task[];
  /** The view's delivered groups, fixed tail included. */
  delivered: readonly D[];
  /** `filters` are v1 filters, used when `query` is empty. */
  state: Pick<ViewStateV2, "grouping" | "sorting" | "query"> & { filters?: TaskFilters };
  ctx: PipelineContext;
  collapsed: CollapseSets;
  flags: PipelineFlags;
}

export interface GroupNode<D extends DeliveredGroup = DeliveredGroup> {
  /** Level 0: the legacy key (`<delivered key>` or `<dimension>:<value>`); deeper: `<parent>><dimension>:<value>`. */
  key: string;
  dimension: DimensionId;
  /** The dimension's own group key (the delivered key for `default`). */
  value: string;
  title?: string;
  label?: string;
  depth: number;
  /** Members in grouping order (a label level repeats a task across groups). */
  tasks: Task[];
  /** Top-level count (`countTopLevel`). */
  count: number;
  /** The merged drop plan along the path; `null` when the group takes no drops at all. */
  drop: ((task: Task) => DropPlan) | null;
  /** Dragging inside the group writes `order`. */
  reorder: boolean;
  dropZoneOnly: boolean;
  fixed: boolean;
  collapsible: boolean;
  defaultCollapsed: boolean;
  leaf: boolean;
  /** The delivered group this node is (`default` level 0 and the fixed tail). */
  def?: D;
  children: GroupNode<D>[];
  /** The subtask tree; leaves only. */
  roots: TaskNode[];
}

export interface GroupRow<D extends DeliveredGroup = DeliveredGroup> {
  kind: "group";
  /** `group:<key>`, the list's droppable id. */
  id: string;
  depth: number;
  groupPath: readonly string[];
  group: GroupNode<D>;
  collapsed: boolean;
}

export interface TaskRowItem {
  kind: "task";
  /** The task id, or `<taskId>@<groupKey>` for the copies a label level makes. */
  id: string;
  taskId: string;
  task: Task;
  node: TaskNode;
  /** Subtask depth inside its group (0 is a root). */
  depth: number;
  groupKey: string;
  groupDepth: number;
  groupPath: readonly string[];
  orphanOf: string | null;
  parentId: string | null;
  subtaskCount: number;
  collapsed: boolean;
}

export type PipelineRow<D extends DeliveredGroup = DeliveredGroup> = GroupRow<D> | TaskRowItem;

/** A row's place for the keyboard structure edits; compatible with `selection.RowPlace`. */
export interface PipelinePlace {
  siblings: Task[];
  manual: boolean;
  sorted?: boolean;
  parent: Task | null;
  children: Task[];
}

export interface PipelineResult<D extends DeliveredGroup = DeliveredGroup> {
  groups: GroupNode<D>[];
  /** Every leaf group in display order. */
  leaves: GroupNode<D>[];
  rows: PipelineRow<D>[];
  visibleTaskIds: string[];
  /** Registration entries in walk order, as `registerPlaces` takes them. */
  places: [string, PipelinePlace][];
  /** Leaf group key to its root row ids. */
  containers: Record<string, string[]>;
  canReorder: boolean;
  /** A label level is on: rows are per-group copies. */
  copies: boolean;
  /** A filter narrowed the pool. */
  filtered: boolean;
  queryError: QueryError | null;
}

/* -------------------------------------------------------------- filter */

const CACHE_MAX = 64;
const parseCache = new Map<string, ParseResult>();
const filterTextCache = new Map<string, string>();

function remember<V>(cache: Map<string, V>, key: string, make: () => V): V {
  let v = cache.get(key);
  if (v === undefined) {
    if (cache.size >= CACHE_MAX) cache.clear();
    v = make();
    cache.set(key, v);
  }
  return v;
}

const sortedList = (v: readonly string[] | undefined) => (v?.length ? [...v] : null);

/** A key that is equal for filters with the same meaning, whatever their key order. */
export function filtersKey(f: TaskFilters): string {
  return JSON.stringify([sortedList(f.priority), sortedList(f.due), sortedList(f.labels), sortedList(f.assignees), f.hasDeadline ?? null, f.blocked ?? null]);
}

/** The query text of v1 filters, cached by `filtersKey`. */
export const filtersQueryText = (f: TaskFilters): string => remember(filterTextCache, filtersKey(f), () => filtersToQuery(f));

export interface CompiledFilter {
  /** `null` keeps every task. */
  predicate: ((t: Task) => boolean) | null;
  error: QueryError | null;
}

/** The predicate of a query text; an invalid query keeps every task and reports its error. */
export function queryPredicate(text: string, ctx: QueryContext = {}): CompiledFilter {
  if (!text.trim()) return { predicate: null, error: null };
  const parsed = remember(parseCache, text, () => parseQuery(text));
  if (!parsed.ok) return { predicate: null, error: parsed.error };
  if (parsed.ast.kind === "all") return { predicate: null, error: null };
  return { predicate: compileQuery(parsed.ast, ctx), error: null };
}

/** The compiled filter of a view state: its query, else its v1 filters. */
export function pipelineFilter(state: Pick<PipelineInput["state"], "query" | "filters">, ctx: PipelineContext): CompiledFilter {
  const qctx: QueryContext = { now: ctx.now, me: ctx.me, openIds: ctx.openIds, projects: ctx.projects, resolveMember: ctx.resolveMember };
  if (state.query.trim()) return queryPredicate(state.query, qctx);
  return state.filters ? queryPredicate(filtersQueryText(state.filters), qctx) : { predicate: null, error: null };
}

/* ---------------------------------------------------------------- sort */

/** Root order for `sorting` over `pool`: the rank `sortTasksMulti` gives, ties by manual order. */
export function rankCompare(pool: readonly Task[], sorting: readonly SortingKey[]): (a: Task, b: Task) => number {
  const rank = new Map(sortTasksMulti(pool, sorting).map((t, i) => [t.id, i]));
  const at = (t: Task) => rank.get(t.id) ?? Number.MAX_SAFE_INTEGER;
  return (a, b) => at(a) - at(b) || compareManual(a, b);
}

/* ------------------------------------------------------------ grouping */

/** `default` only leads; `none` only stands alone; a dimension appears once. */
export function normalizeGrouping(grouping: readonly DimensionId[]): DimensionId[] {
  const out: DimensionId[] = [];
  for (const id of grouping) {
    if (!(id in DIMENSIONS) || out.includes(id)) continue;
    if (out.length > 0 && (id === "default" || id === "none")) continue;
    out.push(id);
  }
  if (out.length > 1 && out[0] === "none") out.shift();
  return out.length ? out : ["default"];
}

type DropFn = ((t: Task) => DropPlan) | null;

const counts = new WeakMap<readonly Task[], number>();

/** `countTopLevel`, computed on a node's first read: renderers read it only for the groups they show. */
function topLevelCount(tasks: readonly Task[]): number {
  let n = counts.get(tasks);
  if (n === undefined) {
    n = countTopLevel(tasks);
    counts.set(tasks, n);
  }
  return n;
}

const patchDrop = (dropArgs: DeliveredGroup["dropArgs"]): DropFn =>
  dropArgs
    ? (t) => {
        const args = dropArgs(t);
        return args ? { kind: "patch", args } : null;
      }
    : null;

const pathDrop = (fns: readonly DropFn[]): DropFn => (fns.length === 1 ? (fns[0] ?? null) : (t) => mergeDrops(fns.map((f) => (f ? f(t) : null))));

interface Source<D> {
  def: D | undefined;
  g: DeliveredGroup;
  tasks: Task[];
  index: number;
}

/* ---------------------------------------------------------------- run */

export function runPipeline<D extends DeliveredGroup>(input: PipelineInput<D>): PipelineResult<D> {
  const { state, ctx, flags, collapsed } = input;
  const isStatic = !!flags.static;
  const filter = pipelineFilter(state, ctx);
  const keep = filter.predicate;
  const memo = new Map<Task, boolean>();
  const pass = keep
    ? (t: Task) => {
        let v = memo.get(t);
        if (v === undefined) {
          v = keep(t);
          memo.set(t, v);
        }
        return v;
      }
    : null;

  const delivered: { def: D | undefined; g: DeliveredGroup }[] = input.delivered.length
    ? input.delivered.map((d) => ({ def: d, g: d }))
    : [{ def: undefined, g: { key: "all", tasks: [...input.tasks], reorder: true } }];
  const sources: Source<D>[] = delivered.map((s, index) => ({ ...s, tasks: pass ? s.g.tasks.filter(pass) : s.g.tasks, index }));
  const live = sources.filter((s) => !s.g.fixed);
  const fixed = sources.filter((s) => s.g.fixed);

  const seen = new Set<string>();
  const pool: Task[] = [];
  for (const s of live) {
    for (const t of s.tasks) {
      if (seen.has(t.id)) continue;
      seen.add(t.id);
      pool.push(t);
    }
  }

  const levels = normalizeGrouping(state.grouping);
  const sorting: readonly SortingKey[] = state.sorting;
  const sorted = sorting.length > 0;
  const copies = levels.some((l) => DIMENSIONS[l].multi);
  const canReorder = !sorted && !copies && flags.reorderable && !isStatic;
  const rank = sorted ? rankCompare(pool, sorting) : null;
  const dimCtx: GroupContext = ctx;

  const expand = (node: GroupNode<D>, level: number, fns: readonly DropFn[], compare: (a: Task, b: Task) => number): GroupNode<D> => {
    if (level >= levels.length) {
      node.leaf = true;
      node.roots = buildTree(node.tasks, compare);
      return node;
    }
    const dim = levels[level] as DimensionId;
    node.children = DIMENSIONS[dim].groups(node.tasks, dimCtx).map((g) => {
      const fn: DropFn = (t) => DIMENSIONS[dim].drop(g.key, t, dimCtx);
      const path = [...fns, fn];
      const title = g.title || undefined;
      const child: GroupNode<D> = {
        key: `${node.key}>${dim}:${g.key}`,
        dimension: dim,
        value: g.key,
        title,
        label: title,
        depth: node.depth + 1,
        tasks: g.tasks,
        get count() {
          return topLevelCount(this.tasks);
        },
        drop: pathDrop(path),
        reorder: node.reorder,
        dropZoneOnly: g.tasks.length === 0,
        fixed: false,
        collapsible: !!title,
        defaultCollapsed: false,
        leaf: false,
        children: [],
        roots: [],
      };
      return expand(child, level + 1, path, compare);
    });
    return node;
  };

  const sourceNode = (s: Source<D>, reorder: boolean): GroupNode<D> => ({
    key: s.g.key,
    dimension: "default",
    value: s.g.key,
    title: typeof s.g.title === "string" ? s.g.title : undefined,
    label: s.g.label,
    depth: 0,
    tasks: s.tasks,
    get count() {
      return topLevelCount(this.tasks);
    },
    drop: patchDrop(s.g.dropArgs),
    reorder,
    dropZoneOnly: !!s.g.dropZoneOnly,
    fixed: !!s.g.fixed,
    collapsible: isCollapsible(s.g),
    defaultCollapsed: !!s.g.defaultCollapsed,
    leaf: false,
    def: s.def,
    children: [],
    roots: [],
  });

  const tail = fixed.map((s) => expand(sourceNode(s, !isStatic && !!s.g.reorder), levels.length, [], s.g.compare ?? compareManual));

  let groups: GroupNode<D>[];
  const first = levels[0] as DimensionId;
  if (first === "default") {
    const heads = live.map((s) => {
      const node = sourceNode(s, canReorder && !!s.g.reorder);
      return { index: s.index, node: expand(node, 1, [node.drop], rank ?? s.g.compare ?? compareManual) };
    });
    if (sorted) groups = [...heads.map((h) => h.node), ...tail];
    else {
      const all = [...heads, ...fixed.map((s, i) => ({ index: s.index, node: tail[i] as GroupNode<D> }))];
      all.sort((a, b) => a.index - b.index);
      groups = all.map((h) => h.node);
    }
  } else {
    const base = live.find((s) => s.g.compare)?.g.compare ?? compareManual;
    const reorder = canReorder && live.some((s) => s.g.reorder);
    const heads = DIMENSIONS[first].groups(pool, dimCtx).map((g) => {
      const fn: DropFn = (t) => DIMENSIONS[first].drop(g.key, t, dimCtx);
      const title = g.title || undefined;
      const node: GroupNode<D> = {
        key: `${first}:${g.key}`,
        dimension: first,
        value: g.key,
        title,
        label: title,
        depth: 0,
        tasks: g.tasks,
        get count() {
          return topLevelCount(this.tasks);
        },
        drop: fn,
        reorder,
        dropZoneOnly: g.tasks.length === 0,
        fixed: false,
        collapsible: !!title,
        defaultCollapsed: false,
        leaf: false,
        children: [],
        roots: [],
      };
      return expand(node, 1, [fn], rank ?? base);
    });
    groups = [...heads, ...tail];
  }

  const leaves: GroupNode<D>[] = [];
  const collect = (ns: readonly GroupNode<D>[]) => {
    for (const n of ns) {
      if (n.leaf) leaves.push(n);
      else collect(n.children);
    }
  };
  collect(groups);

  const rowId = (taskId: string, groupKey: string) => (copies ? `${taskId}@${groupKey}` : taskId);
  const containers: Record<string, string[]> = {};
  const places: [string, PipelinePlace][] = [];
  for (const leaf of leaves) {
    containers[leaf.key] = leaf.roots.map((n) => rowId(n.task.id, leaf.key));
    const manual = leaf.reorder && !isStatic;
    const walk = (nodes: readonly TaskNode[], parent: Task | null) => {
      const siblings = nodes.map((n) => n.task);
      for (const n of nodes) {
        places.push([n.task.id, { siblings, manual, sorted, parent, children: n.children.map((c) => c.task) }]);
        walk(n.children, n.task);
      }
    };
    walk(leaf.roots, null);
  }

  const rows = flattenVisible(groups, collapsed, { copies });
  return {
    groups,
    leaves,
    rows,
    visibleTaskIds: visibleTaskIds(rows),
    places,
    containers,
    canReorder,
    copies,
    filtered: keep !== null,
    queryError: filter.error,
  };
}

/* ------------------------------------------------------------- flatten */

const hasHeader = (n: GroupNode<DeliveredGroup>): boolean => (n.def ? !!n.def.title : !!n.title);

/**
 * The rows a list shows: a header row per titled group, then its subgroups or its task tree.
 * A collapsed group shows its header only; a collapsed parent hides its subtasks. Empty
 * drop-zone groups appear only while `dragging`.
 */
export function flattenVisible<D extends DeliveredGroup>(groups: readonly GroupNode<D>[], collapsed: CollapseSets, opts: { copies?: boolean; dragging?: boolean } = {}): PipelineRow<D>[] {
  const out: PipelineRow<D>[] = [];
  const walkTasks = (leaf: GroupNode<D>, path: readonly string[], nodes: readonly TaskNode[], depth: number, parentId: string | null) => {
    for (const n of nodes) {
      const id = n.task.id;
      const shut = collapsed.parents.has(id);
      out.push({
        kind: "task",
        id: opts.copies ? `${id}@${leaf.key}` : id,
        taskId: id,
        task: n.task,
        node: n,
        depth,
        groupKey: leaf.key,
        groupDepth: leaf.depth,
        groupPath: path,
        orphanOf: n.orphanOf,
        parentId,
        subtaskCount: descendantCount(n),
        collapsed: shut,
      });
      if (!shut) walkTasks(leaf, path, n.children, depth + 1, id);
    }
  };
  const walkGroups = (ns: readonly GroupNode<D>[], parentPath: readonly string[]) => {
    for (const g of ns) {
      if (g.dropZoneOnly && g.tasks.length === 0 && !opts.dragging) continue;
      const path = [...parentPath, g.key];
      const shut = isGroupCollapsed(g, collapsed.groups);
      if (hasHeader(g)) out.push({ kind: "group", id: `group:${g.key}`, depth: g.depth, groupPath: path, group: g, collapsed: shut });
      if (shut) continue;
      if (g.leaf) walkTasks(g, path, g.roots, 0, null);
      else walkGroups(g.children, path);
    }
  };
  walkGroups(groups, []);
  return out;
}

/** Task ids of the rows in order, one per task (a label copy resolves to its first row). */
export function visibleTaskIds(rows: readonly PipelineRow<DeliveredGroup>[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const r of rows) {
    if (r.kind !== "task" || seen.has(r.taskId)) continue;
    seen.add(r.taskId);
    out.push(r.taskId);
  }
  return out;
}
