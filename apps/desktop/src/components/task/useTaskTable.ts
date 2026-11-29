/**
 * The task table engine (task-table-views ttv/9): one fully controlled TanStack table over the
 * rows of the pure pipeline (`runPipeline`).
 *
 * Variant B, the design's fallback: `manualFiltering/Sorting/Grouping/Expanding`, and `data` is
 * the pipeline's flattened rows (group rows and task rows as typed pseudo-rows). TanStack owns the
 * column and header model, sort state and its header handlers (Shift adds a key), visibility,
 * order, sizing, pinning and row identity; the pipeline owns filter, grouping, the subtask tree,
 * sort and collapse. Variant A (custom stages in `getGroupedRowModel`/`getSortedRowModel`) is not
 * used because the v8 row-model contract fights the pipeline's semantics: a grouped model is
 * built from leaf rows, so empty drop-target groups need fake rows; label copies need synthetic
 * `Row`s whose `original` is shared; the built-in sort re-sorts group rows and subtask children
 * that must stay exempt; and the tree is built per leaf group after filtering, which
 * `getSubRows` cannot express. Every workaround would re-implement the pipeline inside TanStack,
 * so the pipeline stays the single owner of row order and TanStack renders it as given.
 *
 * Every controlled slice is derived from `state` on each render, so switching views (project A to
 * B on the same route) cannot leak sizing, visibility or sort. The pipeline reruns only when its
 * own inputs change; callers memoise `delivered`, `ctx`, `collapsed` and `flags`.
 */
import {
  functionalUpdate,
  getCoreRowModel,
  useReactTable,
  type ColumnDef,
  type ColumnOrderState,
  type ColumnPinningState,
  type ColumnSizingState,
  type SortingState,
  type Table,
  type TableState,
  type Updater,
  type VisibilityState,
} from "@tanstack/react-table";
import { useMemo } from "react";
import { groupCollapseKey, PARENT_COLLAPSE_KEY, type CollapseSets } from "@/lib/collapse";
import { COLUMNS, sortValue, type SortKey as ColumnSortKey } from "@/lib/task-columns";
import { runPipeline, type DeliveredGroup, type PipelineContext, type PipelineFlags, type PipelineResult, type PipelineRow } from "@/lib/task-pipeline";
import type { Task } from "@/lib/types";
import { COLUMN_IDS, COLUMN_MAX_WIDTH, COLUMN_MIN_WIDTH, DEFAULT_VIEW_STATE, isColumnId, type ColumnId, type ColumnState, type SortKey, type SortLevel, type ViewStateV2 } from "@/lib/view-state";
import { usePersistentSet } from "./persistent";

/** The sort keys a `ViewStateV2` can hold; other sortable columns stay unsortable until it can. */
const STORABLE: ReadonlySet<ColumnSortKey> = new Set<SortKey>(["due", "priority", "title", "created", "updated"]);

const SORT_COLUMN = new Map<ColumnSortKey, ColumnId>(COLUMNS.flatMap((c) => (c.sortKey ? [[c.sortKey, c.id] as const] : [])));
const COLUMN_SORT = new Map<string, SortKey>(COLUMNS.flatMap((c) => (c.sortKey && STORABLE.has(c.sortKey) ? [[c.id, c.sortKey as SortKey] as const] : [])));

export type TaskTableRow<D extends DeliveredGroup = DeliveredGroup> = PipelineRow<D>;

function columnDefs<D extends DeliveredGroup>(): ColumnDef<TaskTableRow<D>>[] {
  return COLUMNS.map((spec): ColumnDef<TaskTableRow<D>> => {
    const sortKey = spec.sortKey;
    const sortable = !!sortKey && spec.sortable && STORABLE.has(sortKey);
    return {
      id: spec.id,
      header: spec.label,
      size: spec.defaultWidth,
      minSize: spec.minWidth,
      maxSize: COLUMN_MAX_WIDTH,
      enableSorting: sortable,
      enableHiding: spec.hideable,
      enableResizing: spec.id !== "select",
      enablePinning: true,
      ...(sortKey ? { accessorFn: (row: TaskTableRow<D>) => (row.kind === "task" ? sortValue(row.task, sortKey) : undefined) } : {}),
    };
  });
}

const DEFS = columnDefs<DeliveredGroup>();

/* --------------------------------------------- ViewStateV2 <-> TanStack */

export function toSortingState(sorting: readonly SortLevel[]): SortingState {
  return sorting.flatMap((s) => {
    const id = SORT_COLUMN.get(s.by);
    return id ? [{ id, desc: s.dir === "desc" }] : [];
  });
}

export function fromSortingState(sorting: SortingState): SortLevel[] {
  const seen = new Set<SortKey>();
  const out: SortLevel[] = [];
  for (const s of sorting) {
    const by = COLUMN_SORT.get(s.id);
    if (!by || seen.has(by)) continue;
    seen.add(by);
    out.push({ by, dir: s.desc ? "desc" : "asc" });
  }
  return out;
}

export const toVisibilityState = (c: ColumnState): VisibilityState => ({ ...c.visibility, title: true });

export function fromVisibilityState(c: ColumnState, v: VisibilityState): ColumnState["visibility"] {
  const out = { ...c.visibility };
  for (const id of COLUMN_IDS) {
    const next = v[id];
    if (typeof next === "boolean") out[id] = next;
  }
  out.title = true;
  return out;
}

export function fromOrderState(order: ColumnOrderState): ColumnId[] {
  const known = [...new Set(order.filter(isColumnId))];
  return [...known, ...COLUMN_IDS.filter((id) => !known.includes(id))];
}

export function fromSizingState(c: ColumnState, s: ColumnSizingState): ColumnState["sizing"] {
  const out = { ...c.sizing };
  for (const id of COLUMN_IDS) {
    const w = s[id];
    if (typeof w === "number" && Number.isFinite(w)) out[id] = Math.round(Math.min(COLUMN_MAX_WIDTH, Math.max(COLUMN_MIN_WIDTH, w)));
  }
  return out;
}

export const toPinningState = (c: ColumnState): ColumnPinningState => ({ left: c.pinned ? [...c.pinned] : [], right: [] });

export function fromPinningState(p: ColumnPinningState): ColumnId[] | undefined {
  const left = [...new Set((p.left ?? []).filter(isColumnId))];
  return left.length ? left : undefined;
}

/* ---------------------------------------------------------------- hook */

export type ViewStatePatch = Partial<Omit<ViewStateV2, "v">>;

export interface UseTaskTableArgs<D extends DeliveredGroup = DeliveredGroup> {
  tasks: readonly Task[];
  delivered: readonly D[];
  state: ViewStateV2;
  setState: (patch: ViewStatePatch) => void;
  ctx: PipelineContext;
  collapsed: CollapseSets;
  flags: PipelineFlags;
  /** The multi-selection's task ids; the table mirrors it read-only as `rowSelection`. */
  selection?: ReadonlySet<string>;
}

export interface UseTaskTableResult<D extends DeliveredGroup = DeliveredGroup> {
  table: Table<TaskTableRow<D>>;
  pipeline: PipelineResult<D>;
}

const EMPTY_SELECTION: ReadonlySet<string> = new Set();
const noop = () => {};

export function useTaskTable<D extends DeliveredGroup>(args: UseTaskTableArgs<D>): UseTaskTableResult<D> {
  const { tasks, delivered, state, setState, ctx, collapsed, flags } = args;
  const selection = args.selection ?? EMPTY_SELECTION;
  const { grouping, sorting, query, filters, columns } = state;

  // Keyed by value: a re-parsed state with the same grouping, sort and filter keeps the rows.
  const slicesKey = JSON.stringify([grouping, sorting, query, filters ?? null]);
  const slices = useMemo(
    () => ({ grouping, sorting, query, filters }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [slicesKey],
  );
  const pipeline = useMemo(
    () => runPipeline<D>({ tasks, delivered, state: slices, ctx, collapsed, flags }),
    [tasks, delivered, slices, ctx, collapsed, flags],
  );

  const sortingState = useMemo(() => toSortingState(slices.sorting), [slices]);
  const visibility = useMemo(() => toVisibilityState(columns), [columns]);
  const order = useMemo<ColumnOrderState>(() => [...columns.order], [columns]);
  const sizing = useMemo<ColumnSizingState>(() => ({ ...columns.sizing }), [columns]);
  const pinning = useMemo(() => toPinningState(columns), [columns]);
  const rowSelection = useMemo(() => {
    const out: Record<string, boolean> = {};
    if (selection.size === 0) return out;
    for (const r of pipeline.rows) if (r.kind === "task" && selection.has(r.taskId)) out[r.id] = true;
    return out;
  }, [pipeline.rows, selection]);

  const controlled = useMemo<Partial<TableState>>(
    () => ({ sorting: sortingState, columnVisibility: visibility, columnOrder: order, columnSizing: sizing, columnPinning: pinning, rowSelection, grouping: [], expanded: {} }),
    [sortingState, visibility, order, sizing, pinning, rowSelection],
  );

  // Several updates in one event (a reset, a resize and a hide) compose on the latest pending
  // value rather than on this render's snapshot; a new `state` starts a fresh holder.
  const pending = useMemo(() => ({ sorting, columns }), [sorting, columns]);
  const patchColumns = (next: (c: ColumnState) => Partial<ColumnState>) => {
    const merged: ColumnState = { ...pending.columns, ...next(pending.columns) };
    if (merged.pinned === undefined) delete merged.pinned;
    pending.columns = merged;
    setState({ columns: merged });
  };

  const table = useReactTable<TaskTableRow<D>>({
    data: pipeline.rows,
    columns: DEFS as ColumnDef<TaskTableRow<D>>[],
    state: controlled,
    getRowId: (row) => row.id,
    getCoreRowModel: getCoreRowModel(),
    manualFiltering: true,
    manualSorting: true,
    manualGrouping: true,
    manualExpanding: true,
    manualPagination: true,
    autoResetAll: false,
    autoResetPageIndex: false,
    autoResetExpanded: false,
    sortDescFirst: false,
    enableSortingRemoval: true,
    enableMultiSort: true,
    enableRowSelection: false,
    columnResizeMode: "onChange",
    onSortingChange: (u: Updater<SortingState>) => {
      pending.sorting = fromSortingState(functionalUpdate(u, toSortingState(pending.sorting)));
      setState({ sorting: pending.sorting });
    },
    onColumnVisibilityChange: (u: Updater<VisibilityState>) => patchColumns((c) => ({ visibility: fromVisibilityState(c, functionalUpdate(u, toVisibilityState(c))) })),
    onColumnOrderChange: (u: Updater<ColumnOrderState>) => patchColumns((c) => ({ order: fromOrderState(functionalUpdate(u, [...c.order])) })),
    onColumnSizingChange: (u: Updater<ColumnSizingState>) => patchColumns((c) => ({ sizing: fromSizingState(c, functionalUpdate(u, { ...c.sizing })) })),
    onColumnPinningChange: (u: Updater<ColumnPinningState>) => patchColumns((c) => ({ pinned: fromPinningState(functionalUpdate(u, toPinningState(c))) })),
    onRowSelectionChange: noop,
    onGroupingChange: noop,
    onExpandedChange: noop,
  });

  return { table, pipeline };
}

/* ------------------------------------------------------ the list model */

export interface UseTaskViewModelArgs<D extends DeliveredGroup = DeliveredGroup> {
  /** The view's delivered groups; memoise them, the pipeline reruns when they change. */
  delivered: readonly D[];
  /** The list's collapse key (`shards.collapsed.<storageKey>`). */
  storageKey: string;
  /** Absent: the view's defaults (delivered grouping, manual order, no filter). */
  state?: ViewStateV2;
  setState?: (patch: ViewStatePatch) => void;
  ctx?: PipelineContext;
  /** The pool, used only when `delivered` is empty. */
  tasks?: readonly Task[];
  selection?: ReadonlySet<string>;
}

export interface TaskViewModel<D extends DeliveredGroup = DeliveredGroup> extends UseTaskTableResult<D> {
  state: ViewStateV2;
  collapsed: CollapseSets;
  /** Flip a group key in the stored set (its meaning follows `defaultCollapsed`). */
  toggleGroup: (key: string) => void;
  toggleParent: (taskId: string) => void;
}

const LIST_FLAGS: PipelineFlags = { reorderable: true };
const EMPTY_CTX: PipelineContext = {};
const NO_TASKS: readonly Task[] = [];

/**
 * One list's model (ttv/10): its persisted collapse sets and the engine over its delivered groups.
 * Every list view computes its rows through this hook; `TaskList` renders the result.
 */
export function useTaskViewModel<D extends DeliveredGroup>(args: UseTaskViewModelArgs<D>): TaskViewModel<D> {
  const state = args.state ?? DEFAULT_VIEW_STATE;
  const [groups, toggleGroup] = usePersistentSet(groupCollapseKey(args.storageKey));
  const [parents, toggleParent] = usePersistentSet(PARENT_COLLAPSE_KEY);
  const collapsed = useMemo<CollapseSets>(() => ({ groups, parents }), [groups, parents]);
  const { table, pipeline } = useTaskTable<D>({
    tasks: args.tasks ?? NO_TASKS,
    delivered: args.delivered,
    state,
    setState: args.setState ?? noop,
    ctx: args.ctx ?? EMPTY_CTX,
    collapsed,
    flags: LIST_FLAGS,
    selection: args.selection,
  });
  return useMemo(() => ({ table, pipeline, state, collapsed, toggleGroup, toggleParent }), [table, pipeline, state, collapsed, toggleGroup, toggleParent]);
}
