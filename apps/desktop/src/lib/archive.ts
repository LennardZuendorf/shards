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

/**
 * The other half of R35: an archived project is never OFFERED again ("hide the project from the
 * sidebar and the pickers"). `current` is the id already selected — it stays in the list, because a
 * task or memory that still points at an archived project must render and keep its value; only
 * choosing an archived project for something else is refused. Resolution of the title keeps using
 * the full list.
 */
export function selectableProjects<T extends { id: string; archived?: boolean }>(
  projects: ReadonlyArray<T> | undefined,
  current?: string | null,
): T[] {
  return (projects ?? []).filter((p) => !p.archived || p.id === current);
}
