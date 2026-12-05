/**
 * Sidebar badge counts: the same sets the views render, so a number never disagrees with its view.
 * Today follows R3's bucket, the Inbox counts top-level project-less tasks, and Waiting on me is
 * R39's pure queue — all over the working set the caller passes (`useWorkingSet("today")`, which
 * has already dropped archived projects' tasks under R35).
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

export function sidebarCounts(tasks: readonly Task[], now: Date, me: string | null, scope: TaskScope): SidebarCounts {
  const inbox: Task[] = [];
  const today: Task[] = [];
  let overdue = 0;
  for (const t of tasks) {
    if (!t.project) inbox.push(t);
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
    waiting: waitingOnMe(tasks, me).length,
    open: tasks.length,
  };
}
