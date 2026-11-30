/**
 * The Board as a projection of the shared view state (task-table-views ttv/14). Pure: columns are
 * grouping level 0, the query and the sort apply to the cards, and a drop is planned here and run
 * by `runBoardDrop` with injected effects, so `TaskBoard` only renders and drags.
 *
 * Label cannot be a column dimension: a task may carry several labels, so a card would sit in
 * several columns and a drop between them has no meaning. A label level 0 falls back to the
 * view's default columns and the board says so.
 */
import type { TaskUpdateArgs } from "@/lib/api";
import { DIMENSIONS, type DimensionId, type GroupContext } from "@/lib/task-dimensions";
import { normalizeGrouping, pipelineFilter, rankCompare, type PipelineContext, type PipelineInput } from "@/lib/task-pipeline";
import { undoFor } from "@/lib/patch";
import type { Task } from "@/lib/types";
import { layoutFromLegacyProjectLayout, MAX_GROUP_LEVELS, type GroupLevel, type ViewLayout, type ViewStateV2 } from "@/lib/view-state";
import type { useTaskActions } from "./actions";
import { BOARD_STATUSES, BOARD_STATUS_LABEL, boardStatusOf, buildTree, compareManual, needsTakeBack, planReorder, statusDrop, type BoardStatus, type StatusDrop, type TaskNode } from "./model";
import type { ComposerDefaults } from "./TaskComposer";

/* ------------------------------------------------------------- the axis */

export type BoardDimension = Exclude<DimensionId, "default" | "label">;

export interface BoardAxis {
  dimension: BoardDimension;
  /** Level 0 asked for a dimension the board cannot use as columns. */
  refused: DimensionId | null;
  /** Grouping levels after level 0, which the board does not show. */
  ignored: number;
}

/** The column dimension for a grouping: level 0, `default` meaning section in a project and status elsewhere. */
export function boardAxis(grouping: readonly DimensionId[], inProject: boolean): BoardAxis {
  const levels = normalizeGrouping(grouping);
  const first = levels[0] ?? "default";
  const fallback: BoardDimension = inProject ? "section" : "status";
  const ignored = levels.length - 1;
  if (first === "default") return { dimension: fallback, refused: null, ignored };
  if (first === "label" || (first === "section" && !inProject)) return { dimension: fallback, refused: first, ignored };
  return { dimension: first, refused: null, ignored };
}

/** The muted note the board shows when it does not show the whole grouping. */
export function boardCaption(axis: BoardAxis): string | null {
  const parts: string[] = [];
  const shown = DIMENSIONS[axis.dimension].label;
  if (axis.refused === "label") parts.push(`Labels can’t be board columns, because a task can carry several. Columns show ${shown}.`);
  else if (axis.refused) parts.push(`${DIMENSIONS[axis.refused].label} can’t be board columns here. Columns show ${shown}.`);
  if (axis.ignored > 0) parts.push("The board uses only the first grouping level; the other levels apply to List and Table.");
  return parts.length ? parts.join(" ") : null;
}

/* ---------------------------------------------------------- the columns */

export interface BoardColumn {
  key: string;
  title: string;
  /** Cards: root tasks with their subtasks folded in, or every task flat on the status board. */
  nodes: TaskNode[];
  /** Cards from other columns may be dropped here. */
  accepts: boolean;
  /** Dragging inside the column writes `order`. */
  reorder: boolean;
  addDefaults: ComposerDefaults | null;
  defaultCollapsed: boolean;
  emptyText: string;
}

export interface BoardModel {
  axis: BoardAxis;
  dimension: BoardDimension;
  columns: BoardColumn[];
  sorted: boolean;
  /** A filter narrowed the cards. */
  filtered: boolean;
  queryError: { message: string } | null;
  caption: string | null;
}

export interface BoardInput {
  /** The project the board belongs to; `null` outside a project. */
  project: string | null;
  /** The view delivers manual order: only then can a section board's drag write `order`. */
  reorderable: boolean;
  /** Open and claimed tasks. */
  tasks: readonly Task[];
  /** Done and cancelled tasks; only the status board shows them. */
  completed: readonly Task[];
  /** Known section names in order (project boards). */
  sections: readonly string[];
  state: Pick<ViewStateV2, "grouping" | "sorting" | "query"> & Pick<PipelineInput["state"], "filters">;
  ctx: PipelineContext;
}

const NO_OPEN_IDS: ReadonlySet<string> = new Set();
const COMPOSER_FIELDS = new Set(["project", "section", "due", "priority"]);

const byFinishedDesc = (a: Task, b: Task) => (b.completed ?? b.updated ?? "").localeCompare(a.completed ?? a.updated ?? "");
const flat = (tasks: readonly Task[]): TaskNode[] => tasks.map((task) => ({ task, children: [], orphanOf: null }));

/** What a new task added to a column starts with, or `null` when the column's field has no composer default. */
function composerDefaults(project: string | null, args: TaskUpdateArgs | null): ComposerDefaults | null {
  if (!args || Object.keys(args).some((k) => !COMPOSER_FIELDS.has(k))) return null;
  return { ...(project ? { project } : {}), ...(args as ComposerDefaults) };
}

function sectionColumns(input: BoardInput, pool: readonly Task[], cards: readonly Task[], compare: (a: Task, b: Task) => number, reorder: boolean): BoardColumn[] {
  const names = ["", ...input.sections.filter(Boolean)];
  for (const t of pool) if (t.section && !names.includes(t.section)) names.push(t.section);
  // "No section" shows when there is no named section or some task has none; a filter only empties it.
  const unsectioned = buildTree([...pool]).some((r) => !r.task.section);
  const roots = buildTree([...cards], compare);
  return names
    .filter((n) => n !== "" || names.length === 1 || unsectioned)
    .map((name) => ({
      key: name,
      title: name || "No section",
      nodes: roots.filter((n) => (n.task.section ?? "") === name),
      accepts: true,
      reorder,
      addDefaults: { ...(input.project ? { project: input.project } : {}), section: name || null },
      defaultCollapsed: false,
      emptyText: "No tasks",
    }));
}

function statusColumns(input: BoardInput, cards: readonly Task[], openIds: ReadonlySet<string>, compare: ((a: Task, b: Task) => number) | null): BoardColumn[] {
  const by = new Map<BoardStatus, Task[]>(BOARD_STATUSES.map((s) => [s, []]));
  for (const t of cards) by.get(boardStatusOf(t, openIds))?.push(t);
  return BOARD_STATUSES.map((s) => ({
    key: s,
    title: BOARD_STATUS_LABEL[s],
    nodes: flat([...(by.get(s) ?? [])].sort(compare ?? (s === "done" || s === "cancelled" ? byFinishedDesc : compareManual))),
    accepts: s !== "blocked",
    reorder: false,
    addDefaults: s === "open" ? (input.project ? { project: input.project } : {}) : null,
    defaultCollapsed: s === "cancelled",
    emptyText: s === "blocked" ? "Tasks with open blockers" : "No tasks",
  }));
}

function dimensionColumns(input: BoardInput, dim: BoardDimension, pool: readonly Task[], cards: readonly Task[], compare: (a: Task, b: Task) => number): BoardColumn[] {
  const d = DIMENSIONS[dim];
  const ctx: GroupContext = input.ctx;
  const shown = new Map(d.groups(cards, ctx).map((g) => [g.key, g.tasks]));
  // Columns come from the whole pool, so a filter empties a column instead of removing it.
  return d.groups(pool, ctx).map((g) => {
    const plan = d.drop(g.key, undefined, ctx);
    const accepts = dim === "none" || plan !== null;
    const args = dim === "none" ? {} : plan?.kind === "patch" ? plan.args : null;
    return {
      key: g.key,
      title: g.title || (dim === "none" ? "All tasks" : g.key),
      nodes: buildTree([...(shown.get(g.key) ?? [])], compare),
      accepts,
      reorder: false,
      addDefaults: accepts ? composerDefaults(input.project, args) : null,
      defaultCollapsed: false,
      emptyText: accepts ? "No tasks" : "Can’t drop here",
    };
  });
}

export function buildBoard(input: BoardInput): BoardModel {
  const axis = boardAxis(input.state.grouping, input.project !== null);
  const dim = axis.dimension;
  const openIds = input.ctx.openIds ?? NO_OPEN_IDS;
  const pool: Task[] = dim === "status" ? [...input.tasks, ...input.completed.filter((t) => !input.tasks.some((o) => o.id === t.id))] : [...input.tasks];
  const filter = pipelineFilter(input.state, input.ctx);
  const keep = filter.predicate;
  const cards = keep ? pool.filter(keep) : pool;
  const sorted = input.state.sorting.length > 0;
  const rank = sorted ? rankCompare(cards, input.state.sorting) : null;
  const compare = rank ?? compareManual;
  const reorder = input.reorderable && !sorted;
  const columns =
    dim === "status"
      ? statusColumns(input, cards, openIds, rank)
      : dim === "section"
        ? sectionColumns(input, pool, cards, compare, reorder)
        : dimensionColumns(input, dim, pool, cards, compare);
  return { axis, dimension: dim, columns, sorted, filtered: keep !== null, queryError: filter.error, caption: boardCaption(axis) };
}

/** Collapsed columns live at `shards.board.<project>.<dimension>.collapsed` (section and status keep their keys). */
export const boardCollapseKey = (project: string, dimension: BoardDimension) => `shards.board.${project}.${dimension}.collapsed`;

/** `toggled` holds the columns flipped away from their default (Cancelled starts folded). */
export const isColumnCollapsed = (toggled: ReadonlySet<string>, column: Pick<BoardColumn, "key" | "defaultCollapsed">) => toggled.has(column.key) !== column.defaultCollapsed;

/* ------------------------------------------------------------- the drop */

export type BoardDrop =
  | { kind: "none" }
  | { kind: "status"; action: StatusDrop }
  | { kind: "patch"; items: { task: Task; args: TaskUpdateArgs }[]; toast: { text: string; undo: TaskUpdateArgs | null } | null };

export interface BoardDropInput {
  model: Pick<BoardModel, "dimension" | "columns">;
  task: Task;
  /** The column the drag started in. */
  from: string;
  /** The column it ends in. */
  to: string;
  /** The destination's card ids in their final order, the dragged card included. */
  ids: readonly string[];
  /** Each column's card ids before the drag. */
  base: Readonly<Record<string, readonly string[]>>;
  taskOf: (id: string) => Task | undefined;
  ctx: GroupContext;
}

const NONE: BoardDrop = { kind: "none" };

/**
 * The writes a drop makes. Section: `{section}` plus `planReorder` where the view delivers manual
 * order, no toast. Status: the `statusDrop` action, never an order. Other dimensions: the
 * dimension's drop plan only, with a "Moved to" toast and its Undo; they never write `order`. A
 * sort turns in-column reorder off; a column that refuses drops takes nothing.
 */
export function planBoardDrop({ model, task, from, to, ids, base, taskOf, ctx }: BoardDropInput): BoardDrop {
  const col = model.columns.find((c) => c.key === to);
  if (!col?.accepts) return NONE;
  const moved = to !== from;
  if (model.dimension === "status") {
    if (!moved) return NONE;
    const action = statusDrop(task, to as BoardStatus);
    return action ? { kind: "status", action } : NONE;
  }
  const index = ids.indexOf(task.id);
  if (!moved && (!col.reorder || (base[to] ?? []).indexOf(task.id) === index)) return NONE;
  let dropArgs: TaskUpdateArgs = {};
  if (moved) {
    if (model.dimension === "section") dropArgs = { section: to || null };
    else {
      const plan = DIMENSIONS[model.dimension].drop(to, task, ctx);
      if (plan?.kind !== "patch") return NONE;
      dropArgs = plan.args;
    }
  }
  const writes = new Map<string, TaskUpdateArgs>();
  if (moved) writes.set(task.id, { ...dropArgs });
  if (col.reorder) {
    const group = ids.filter((x) => x !== task.id).map((x) => ({ id: x, order: taskOf(x)?.order ?? null }));
    for (const w of planReorder(group, task.id, index)) writes.set(w.id, { ...(writes.get(w.id) ?? {}), order: w.order });
  }
  const items = [...writes.entries()].flatMap(([id, args]) => {
    const t = id === task.id ? task : taskOf(id);
    return t && Object.keys(args).length ? [{ task: t, args }] : [];
  });
  if (!items.length) return NONE;
  const toast = moved && model.dimension !== "section" && Object.keys(dropArgs).length ? { text: `Moved to ${col.title}`, undo: undoFor(task, dropArgs) } : null;
  return { kind: "patch", items, toast };
}

type Actions = Pick<ReturnType<typeof useTaskActions>, "me" | "complete" | "cancel" | "claim" | "release" | "reopen" | "reopenAndClaim">;

export interface BoardDropEffects {
  actions: Actions;
  completeAnimated: (task: Task, complete: Actions["complete"]) => void;
  /** Ask "Take back from <agent>?" and run `run` on confirmation. */
  takeBack: (request: { task: Task; run: () => void }) => void;
  reopen: (id: string) => Promise<unknown>;
  patch: (items: { task: Task; args: TaskUpdateArgs }[], onSuccess?: () => void) => void;
  /** Writes an Undo's inverse. */
  update: (task: Task, args: TaskUpdateArgs) => Promise<unknown>;
  beforeDrop?: () => void;
  info: (message: string) => void;
  error: (error: unknown) => void;
  success: (message: string) => void;
  undoToast: (message: string, undo: () => Promise<unknown>) => void;
}

export function runBoardDrop(drop: BoardDrop, task: Task, fx: BoardDropEffects): void {
  if (drop.kind === "none") return;
  if (drop.kind === "patch") {
    fx.beforeDrop?.();
    const t = drop.toast;
    fx.patch(
      drop.items,
      t
        ? () => {
            const undo = t.undo;
            if (undo) fx.undoToast(t.text, () => fx.update(task, undo));
            else fx.success(t.text);
          }
        : undefined,
    );
    return;
  }
  const { actions } = fx;
  const reopened: Task = { ...task, status: "open", completed: null };
  const thenReopen = async (next: () => void) => {
    try {
      await fx.reopen(task.id);
      next();
    } catch (e) {
      fx.error(e);
    }
  };
  switch (drop.action) {
    case "refuse-blocked":
      fx.info("Blocked comes from open blockers — add one in the task’s details.");
      break;
    case "complete":
      fx.completeAnimated(task, actions.complete);
      break;
    case "cancel":
      actions.cancel(task);
      break;
    case "claim":
      actions.claim(task);
      break;
    case "release":
      if (needsTakeBack(task, actions.me)) fx.takeBack({ task, run: () => actions.release(task) });
      else actions.release(task);
      break;
    case "reopen":
      actions.reopen(task);
      break;
    case "reopen-claim":
      void actions.reopenAndClaim(task);
      break;
    case "reopen-complete":
      void thenReopen(() => fx.completeAnimated(reopened, actions.complete));
      break;
    case "reopen-cancel":
      void thenReopen(() => actions.cancel(reopened, task));
      break;
  }
}

/* ---------------------------------------------------- project layout state */

export type LegacyProjectLayout = "list" | "board-section" | "board-status";

/**
 * The value dual-written to `shards.project.<id>.layout` so the a11y seeds and a downgrade keep
 * working. `null` when the board's level 0 is a dimension the legacy key cannot name: the key then
 * stays as it was.
 */
export function legacyProjectLayout(layout: ViewLayout, grouping: readonly GroupLevel[]): LegacyProjectLayout | null {
  if (layout !== "board") return "list";
  const axis = boardAxis(grouping, true);
  if (axis.refused) return null;
  return axis.dimension === "status" ? "board-status" : axis.dimension === "section" ? "board-section" : null;
}

const isV2 = (raw: unknown) => typeof raw === "object" && raw !== null && (raw as { v?: unknown }).v === 2;

/**
 * A project's layout and grouping. A stored v2 state owns them; without one, a board in the legacy
 * key seeds `layout: board` and always takes its columns as grouping level 0 (`section` or
 * `status`). The stored v1 grouping, when it is a real one (not default or none), follows as the
 * next levels, once each and at most three in all; the List keeps it and the board shows only
 * level 0. A legacy `list` key never changes the grouping.
 */
export function projectLayoutState(stored: unknown, legacy: unknown, state: Pick<ViewStateV2, "layout" | "grouping">): { layout: ViewLayout; grouping: GroupLevel[]; seeded: boolean } {
  if (isV2(stored)) return { layout: state.layout, grouping: [...state.grouping], seeded: false };
  const seed = layoutFromLegacyProjectLayout(legacy);
  if (seed.layout !== "board") return { layout: state.layout, grouping: [...state.grouping], seeded: false };
  const column: GroupLevel = seed.grouping[0] === "status" ? "status" : "section";
  const rest: GroupLevel[] = [];
  for (const level of state.grouping) if (level !== "default" && level !== "none" && level !== column && !rest.includes(level)) rest.push(level);
  return { layout: "board", grouping: [column, ...rest].slice(0, MAX_GROUP_LEVELS), seeded: true };
}

/** `grouping` whose board columns are `columns`; a project's default grouping already is its sections. */
function columnsGrouping(grouping: readonly GroupLevel[], columns: "section" | "status"): GroupLevel[] {
  return boardAxis(grouping, true).dimension === columns && !boardAxis(grouping, true).refused ? [...grouping] : withColumns(grouping, columns);
}

/** `grouping` with `dimension` as level 0 (the board's columns); deeper levels stay. */
export function withColumns(grouping: readonly GroupLevel[], dimension: GroupLevel): GroupLevel[] {
  const rest = grouping.slice(1).filter((l) => l !== dimension && l !== "default" && l !== "none");
  return [dimension, ...rest];
}

/** The layout switch's value for a state; a board on another dimension presses no item. */
export function layoutSwitchValue(layout: ViewLayout, grouping: readonly GroupLevel[]): LegacyProjectLayout | "" {
  if (layout !== "board") return "list";
  const dim = boardAxis(grouping, true).dimension;
  return dim === "status" ? "board-status" : dim === "section" ? "board-section" : "";
}

/** The state patch the layout switch writes. */
export function layoutSwitchPatch(value: LegacyProjectLayout, grouping: readonly GroupLevel[]): { layout: ViewLayout; grouping: GroupLevel[] } {
  if (value === "list") return { layout: "list", grouping: [...grouping] };
  return { layout: "board", grouping: columnsGrouping(grouping, value === "board-status" ? "status" : "section") };
}
