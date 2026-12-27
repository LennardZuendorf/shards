/**
 * Pure helpers of the Table layout (task-table-views ttv/15): row state, group roll-ups, column
 * moves and widths, pinned offsets and the treegrid levels. No React.
 */
import { openBlockers } from "../model";
import { isOverdue } from "@/lib/dates";
import { rowSignal } from "@/lib/row-signal";
import { sessionState } from "@/lib/status";
import { columnSpec } from "@/lib/task-columns";
import type { DeliveredGroup, PipelineRow } from "@/lib/task-pipeline";
import type { Member, Task } from "@/lib/types";
import { COLUMN_MAX_WIDTH, COLUMN_MIN_WIDTH, DEFAULT_VIEW_STATE, type ColumnId, type ColumnState } from "@/lib/view-state";

/* ------------------------------------------------------------ row state */

export type RowStateKind = "needs" | "error" | "working" | "queued" | "blocked" | "ready" | "scheduled" | "done";

export interface RowState {
  kind: RowStateKind;
  label: string;
  /** Open blockers (only for `blocked`). */
  blockers: number;
}

const LABEL: Record<RowStateKind, string> = {
  needs: "Needs you",
  error: "Error",
  working: "Working",
  queued: "Queued",
  blocked: "Blocked",
  ready: "Ready",
  scheduled: "Scheduled",
  done: "Done",
};

/** The State column: agent session first, then open blockers, else Ready. */
export function rowState(task: Task, openIds: ReadonlySet<string>, kindOf?: (id: string) => Member["kind"] | undefined): RowState {
  const s = sessionState(task, kindOf);
  const blockers = openBlockers(task, openIds).length;
  const kind: RowStateKind =
    s === "done" ? "done" : s === "error" ? "error" : s === "awaiting" ? "needs" : s === "working" ? "working" : s === "queued" ? "queued" : blockers > 0 ? "blocked" : task.ready === true && task.available_ready === false ? "scheduled" : "ready";
  return { kind, label: task.status === "cancelled" ? "Cancelled" : LABEL[kind], blockers: kind === "blocked" ? blockers : 0 };
}

/* -------------------------------------------------------------- roll-ups */

export interface Rollup {
  overdue: number;
  working: number;
  needs: number;
}

/** A group's roll-up over its distinct open tasks. */
export function rollup(tasks: readonly Task[], now: Date = new Date()): Rollup {
  const out: Rollup = { overdue: 0, working: 0, needs: 0 };
  const seen = new Set<string>();
  for (const t of tasks) {
    if (seen.has(t.id) || t.status === "done" || t.status === "cancelled") continue;
    seen.add(t.id);
    if (isOverdue(t.due, now)) out.overdue++;
    const s = sessionState(t);
    if (s === "working") out.working++;
    // The header counts what the rows say: a question, not a task that only waits on a blocker.
    if (rowSignal(t, now) === "needs-you") out.needs++;
  }
  return out;
}

/* --------------------------------------------------------------- columns */

/** `select` and `title` lead and never move; the others move past visible neighbours only. */
const FIXED: ReadonlySet<ColumnId> = new Set<ColumnId>(["select", "title"]);

export function moveColumn(order: readonly ColumnId[], visibility: Readonly<Record<ColumnId, boolean>>, id: ColumnId, delta: -1 | 1): ColumnId[] | null {
  if (FIXED.has(id)) return null;
  const from = order.indexOf(id);
  if (from < 0) return null;
  let to = from + delta;
  while (to >= 0 && to < order.length && visibility[order[to] as ColumnId] === false) to += delta;
  const target = order[to];
  if (target === undefined || FIXED.has(target)) return null;
  const next = [...order];
  next.splice(from, 1);
  next.splice(to, 0, id);
  return next;
}

export const canMoveColumn = (order: readonly ColumnId[], visibility: Readonly<Record<ColumnId, boolean>>, id: ColumnId, delta: -1 | 1): boolean =>
  moveColumn(order, visibility, id, delta) !== null;

export const minWidthOf = (id: ColumnId): number => Math.max(COLUMN_MIN_WIDTH, columnSpec(id)?.minWidth ?? COLUMN_MIN_WIDTH);

export const clampWidth = (id: ColumnId, width: number): number => Math.round(Math.min(COLUMN_MAX_WIDTH, Math.max(minWidthOf(id), width)));

/** Arrow-key resize step: 16px, 64px with Shift. */
export const RESIZE_STEP = 16;
export const RESIZE_STEP_LARGE = 64;

export function keyboardResize(id: ColumnId, width: number, key: string, shift: boolean): number | null {
  const step = shift ? RESIZE_STEP_LARGE : RESIZE_STEP;
  if (key === "ArrowLeft") return clampWidth(id, width - step);
  if (key === "ArrowRight") return clampWidth(id, width + step);
  if (key === "Home") return minWidthOf(id);
  if (key === "End") return COLUMN_MAX_WIDTH;
  return null;
}

export const defaultColumns = (): ColumnState => {
  const d = DEFAULT_VIEW_STATE.columns;
  return { visibility: { ...d.visibility }, order: [...d.order], sizing: { ...d.sizing } };
};

/** The columns the Table pins with "Pin task column". */
export const PINNED_TITLE: readonly ColumnId[] = ["select", "id", "title"];

/** Left offsets of the pinned prefix of `cols` (shown order); unpinned columns get none. */
export function pinnedOffsets(cols: readonly { id: ColumnId; width: number; pinned: boolean }[]): Map<ColumnId, number> {
  const out = new Map<ColumnId, number>();
  let left = 0;
  for (const c of cols) {
    if (!c.pinned) break;
    out.set(c.id, left);
    left += c.width;
  }
  return out;
}

/* -------------------------------------------------------------- treegrid */

/** Groups or subtasks exist: the table is a treegrid. */
export function needsTreegrid(rows: readonly PipelineRow<DeliveredGroup>[]): boolean {
  return rows.some((r) => r.kind === "group" || r.depth > 0 || r.subtaskCount > 0);
}

/** `aria-level` per row: shown group headers above it, plus its subtask depth, plus one. */
export function ariaLevels(rows: readonly PipelineRow<DeliveredGroup>[]): number[] {
  const shown = new Set<string>();
  for (const r of rows) if (r.kind === "group") shown.add(r.group.key);
  return rows.map((r) => {
    const above = r.groupPath.filter((k) => shown.has(k)).length;
    return r.kind === "group" ? above : above + r.depth + 1;
  });
}

/** Rows that repeat a task already shown above (label copies); they never take the tab stop. */
export function copyRows(rows: readonly PipelineRow<DeliveredGroup>[]): Set<string> {
  const seen = new Set<string>();
  const out = new Set<string>();
  for (const r of rows) {
    if (r.kind !== "task") continue;
    if (seen.has(r.taskId)) out.add(r.id);
    seen.add(r.taskId);
  }
  return out;
}

/** Sticky offsets of group rows: under the header, and under a shown level-1 pill for deeper levels. */
export function groupTops(rows: readonly PipelineRow<DeliveredGroup>[], levels: readonly number[], header: number, outerHeight: number): number[] {
  let outer = false;
  return rows.map((r, i) => {
    if (r.kind !== "group") return 0;
    const level = levels[i] ?? 1;
    if (level <= 1) outer = true;
    return header + (level > 1 && outer ? outerHeight : 0);
  });
}
