/** Data for the delegation board: tasks, readiness, activity, memory + scratch footprints. */
import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { useAllMemories } from "@/components/memory/hooks";
import { useScratchList } from "@/components/scratch/hooks";
import { isSpaceDisabled } from "./host-safe";
import { recentActivity } from "@/lib/api";
import { useMe, useMembers, useTasks } from "@/lib/hooks";
import { qk } from "@/lib/query";
import { buildBoard } from "./agent-utils";

export const DONE_ARGS = { status: "done", since: "2d" } as const;
export const READY_ARGS = { status: "open", ready: true } as const;
const ACTIVITY_ARGS = { limit: 300, since: "7d" };

export function useActivity() {
  return useQuery({ queryKey: qk.activity(ACTIVITY_ARGS), queryFn: () => recentActivity(ACTIVITY_ARGS), staleTime: 15_000 });
}

export type BoardFailure = { error: unknown; what: "tasks" | "members" | "memories" | "scratchpads" | "activity"; retry: () => void };

type Read = { data: unknown; error: unknown; refetch: () => unknown };

/** The first read that failed with nothing to show for it. */
function failure(reads: [BoardFailure["what"], Read][], skip: (e: unknown) => boolean = () => false): BoardFailure | null {
  const found = reads.find(([, q]) => q.error && !q.data && !skip(q.error));
  return found ? { error: found[1].error, what: found[0], retry: () => void found[1].refetch() } : null;
}

/** Reads behind the board's counts and timelines; a failed one is unknown, not empty. */
export type Unread = ReadonlySet<"memories" | "scratch" | "activity" | "done">;

/** Nothing to show and a failure behind it, retries included (a retry clears `error`). */
function unreadable(q: { data: unknown; error: unknown; errorUpdateCount?: number }): boolean {
  if (q.data) return false;
  return q.error ? !isSpaceDisabled(q.error) : (q.errorUpdateCount ?? 0) > 0;
}

const firstLoad = (q: { isLoading: boolean; errorUpdateCount?: number }) => q.isLoading && !q.errorUpdateCount;

export function useBoard(now: Date) {
  const me = useMe();
  const members = useMembers();
  const open = useTasks();
  const done = useTasks({ ...DONE_ARGS });
  const ready = useTasks({ ...READY_ARGS });
  const activity = useActivity();
  const memories = useAllMemories();
  const scratch = useScratchList();

  const board = useMemo(
    () =>
      buildBoard({
        members: members.data ?? [],
        me,
        open: open.data ?? [],
        done: done.data ?? [],
        readyIds: ready.data ? new Set(ready.data.map((t) => t.id)) : undefined,
        activity: activity.data ?? [],
        // Memory/scratch failures (space disabled) must not break the board.
        memories: memories.data ?? [],
        scratch: scratch.data ?? [],
        now,
      }),
    [members.data, me, open.data, done.data, ready.data, activity.data, memories.data, scratch.data, now],
  );

  return {
    board,
    me,
    unread: new Set(
      ([["memories", memories], ["scratch", scratch], ["activity", activity], ["done", done]] as const).filter(([, q]) => unreadable(q)).map(([k]) => k),
    ) as Unread,
    memories: memories.data ?? [],
    // A retried side read keeps the board; only its first load holds it back.
    loading: open.isLoading || members.isLoading || firstLoad(memories) || firstLoad(scratch),
    error: failure([["tasks", open], ["members", members]]),
    partial: failure([["memories", memories], ["scratchpads", scratch], ["activity", activity], ["tasks", done], ["tasks", ready]], isSpaceDisabled),
  };
}
