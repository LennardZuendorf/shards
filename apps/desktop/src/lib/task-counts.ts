/**
 * Sidebar badge counts: the same sets the views render, so a number never disagrees with its view.
 * Today follows R3's bucket and R35's archive rule, the Inbox counts top-level project-less tasks,
 * and Waiting on me is R39's pure queue — all over the open working set (`OPEN_ARGS`).
 */
import { todayBucket } from "./dates";
import { countTopLevel, isMine, type TaskScope } from "./scope";
import { waitingOnMe } from "./status";
import type { Task } from "./types";

export interface SidebarCounts {
  inbox: number;
  today: number;
  overdue: number;
  waiting: number;
  open: number;
}

/**
 * `archivedIds` is what the views use too (R35): an archived project's task is hidden from Today,
 * Upcoming, labels and the queue, so it must not keep the Today badge lit or tint it overdue.
 */
export function sidebarCounts(
  tasks: readonly Task[],
  now: Date,
  me: string | null,
  scope: TaskScope,
  archivedIds: ReadonlySet<string> = new Set(),
): SidebarCounts {
  const inbox: Task[] = [];
  const today: Task[] = [];
  let overdue = 0;
  for (const t of tasks) {
    if (!t.project) inbox.push(t);
    if (t.project != null && archivedIds.has(t.project)) continue;
    const b = todayBucket(t.due, t.deadline, now);
    if (b && (scope === "everyone" || isMine(t, me))) {
      today.push(t);
      if (b === "overdue") overdue++;
    }
  }
  return {
    inbox: countTopLevel(inbox),
    today: today.length,
    overdue,
    waiting: waitingOnMe(tasks, me, { archived: archivedIds }).length,
    open: tasks.length,
  };
}
