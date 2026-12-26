/** What on a task asks for attention, and which one signal a view shows in carnelian. */
import { isOverdue } from "./dates";
import { ERROR_LABELS, NEEDS_INPUT_LABELS } from "./status";
import type { Task } from "./types";

export type Signal = "needs-you" | "error" | "overdue";

/** Strongest first: a view shows only the first kind it has. */
const ORDER: readonly Signal[] = ["needs-you", "error", "overdue"];

export function rowSignal(task: Task, now: Date): Signal | null {
  if (task.status === "done" || task.status === "cancelled") return null;
  if (task.tags.some((x) => NEEDS_INPUT_LABELS.includes(x))) return "needs-you";
  if (task.sync_state === "conflict" || task.tags.some((x) => ERROR_LABELS.includes(x))) return "error";
  return isOverdue(task.due, now) || isOverdue(task.deadline, now) ? "overdue" : null;
}

export interface ViewSignal {
  kind: Signal;
  count: number;
}

/** The strongest signal among the tasks, with how many carry it. A task counts once. */
export function viewSignal(tasks: Iterable<Task>, now: Date): ViewSignal | null {
  const found = new Map<string, Signal>();
  for (const t of tasks) {
    const s = rowSignal(t, now);
    if (s) found.set(t.id, s);
  }
  const kinds = [...found.values()];
  const kind = ORDER.find((k) => kinds.includes(k));
  return kind ? { kind, count: kinds.filter((k) => k === kind).length } : null;
}

export function signalSummary({ kind, count }: ViewSignal): string {
  if (kind === "needs-you") return `${count} need you`;
  if (kind === "error") return `${count} ${count === 1 ? "error" : "errors"}`;
  return `${count} overdue`;
}
