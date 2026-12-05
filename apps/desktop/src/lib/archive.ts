/**
 * R35's archive rule, in one place. An archived project's tasks are out of Today, Upcoming,
 * Waiting on me and the label views — and out of every count that badges one of them. Living in
 * its own module keeps the filter importable by `lib/scope` (counts) and `components/task`
 * (grouping) without a layering cycle, and out from under any partial `@/lib/scope` test stub.
 */
import type { Task } from "./types";
import type { VIEW_ID_PREFIXES, VIEW_IDS, ViewId } from "./ui-contract";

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

/* ---------------------------------------------------------------- the working set */

/** Does a view drop an archived project's rows, or keep them? */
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

/**
 * ARCHIVE_POLICY: the contract table (docs/design/archive-working-set.md § 4). Keyed by the
 * `ui-contract` manifest, so a new literal view id or prefix family fails `tsc` here until it
 * gets a row.
 */
const ARCHIVE_POLICY: {
  readonly ids: Readonly<Record<(typeof VIEW_IDS)[number], ArchivePolicy>>;
  readonly prefixes: Readonly<Record<(typeof VIEW_ID_PREFIXES)[number], ArchivePolicy>>;
} = {
  ids: { inbox: "keep", today: "drop", upcoming: "drop", waiting: "drop" },
  prefixes: { "project:": "keep", "label:": "drop", "view:": "keep" },
};

/** The one place a view id's R35 policy is decided. Unknown ids fall to "drop", the safe side. */
export function archivePolicyFor(view: ViewId): ArchivePolicy {
  if (Object.hasOwn(ARCHIVE_POLICY.ids, view)) return ARCHIVE_POLICY.ids[view as keyof typeof ARCHIVE_POLICY.ids];
  for (const [prefix, policy] of Object.entries(ARCHIVE_POLICY.prefixes)) {
    if (view.startsWith(prefix)) return policy;
  }
  return "drop";
}

// Keyed by the projects array itself: React Query hands every subscriber the same array, so all
// surfaces share one archived set per projects change instead of deriving it per view.
const archivedIdsCache = new WeakMap<object, ReadonlySet<string>>();

function archivedIdsOf(
  projects: ReadonlyArray<{ id: string; archived?: boolean }> | undefined,
): ReadonlySet<string> {
  if (!projects) return archivedProjectIds(undefined);
  let ids = archivedIdsCache.get(projects);
  if (!ids) {
    ids = archivedProjectIds(projects);
    archivedIdsCache.set(projects, ids);
  }
  return ids;
}

/** Pure selector: policy lookup + one filter pass. No React, no I/O, no mutation. */
export function workingSetOf(
  tasks: readonly Task[] | undefined,
  projects: ReadonlyArray<{ id: string; archived?: boolean }> | undefined,
  view: ViewId,
): WorkingSet {
  const archivedIds = archivedIdsOf(projects);
  const isArchived = (task: Task) => inArchivedProject(task, archivedIds);
  const ready = projects !== undefined;
  const pool = tasks ?? [];
  let rows: Task[];
  if (archivePolicyFor(view) === "keep") rows = pool.slice();
  else rows = ready ? pool.filter((t) => !isArchived(t)) : [];
  return { tasks: rows, archivedIds, isArchived, ready };
}
