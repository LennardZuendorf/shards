/**
 * What dropping a task into one group of a grouping level does. Pure: the board and lists decide
 * how to run a plan (a patch is one update, a status plan runs the status-board actions).
 */
import type { BoardStatus } from "@/components/task/model";
import type { TaskUpdateArgs } from "./api";

/** `null` refuses the drop. */
export type DropPlan = { kind: "patch"; args: TaskUpdateArgs } | { kind: "status"; to: BoardStatus; args?: TaskUpdateArgs } | null;

/**
 * Merge the plans of a grouping path (level 0 first) into one drop. Any refusing level refuses the
 * whole drop, as does a second status plan. Patches merge in level order, so on a conflicting key
 * the deeper level wins; a status plan carries the merged patch as its `args`. An empty path
 * refuses: there is nothing to drop into.
 */
export function mergeDrops(path: readonly DropPlan[]): DropPlan {
  if (path.length === 0) return null;
  const args: TaskUpdateArgs = {};
  let to: BoardStatus | null = null;
  for (const plan of path) {
    if (plan === null) return null;
    if (plan.kind === "status") {
      if (to !== null) return null;
      to = plan.to;
    }
    if (plan.args) Object.assign(args, plan.args);
  }
  if (to === null) return { kind: "patch", args };
  return Object.keys(args).length ? { kind: "status", to, args } : { kind: "status", to };
}
