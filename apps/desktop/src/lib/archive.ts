/**
 * R35's archive rule, in one place. An archived project's tasks are out of Today, Upcoming,
 * Waiting on me and the label views — and out of every count that badges one of them. Living in
 * its own module keeps the filter importable by `lib/scope` (counts) and `components/task`
 * (grouping) without a layering cycle, and out from under any partial `@/lib/scope` test stub.
 */
import type { Task } from "./types";

/** Ids of archived projects; tolerates "not loaded yet" (undefined -> empty set). */
export function archivedProjectIds(
  projects: ReadonlyArray<{ id: string; archived?: boolean }> | undefined,
): ReadonlySet<string> {
  const ids = new Set<string>();
  for (const p of projects ?? []) if (p.archived) ids.add(p.id);
  return ids;
}

/** True when the task belongs to an archived project. Tasks without a project are never dropped. */
export function inArchivedProject(task: Task, archivedIds: ReadonlySet<string>): boolean {
  return task.project != null && archivedIds.has(task.project);
}
