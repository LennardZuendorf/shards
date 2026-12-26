/**
 * The tasks each mounted list or board holds, so a view shows one carnelian signal: the row when
 * one task carries it, the section label when several do.
 */
import { useEffect, useId, useSyncExternalStore } from "react";
import { useNow } from "@/lib/now";
import { rowSignal, viewSignal, type Signal, type ViewSignal } from "@/lib/row-signal";
import type { Task } from "@/lib/types";

const lists = new Map<string, readonly Task[]>();
const listeners = new Set<() => void>();
let current: ViewSignal | null = null;

function publish(now: Date) {
  const next = viewSignal([...lists.values()].flat(), now);
  if (next?.kind === current?.kind && next?.count === current?.count) return;
  current = next;
  for (const l of listeners) l();
}

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => void listeners.delete(l);
};

export function useViewSignal(): ViewSignal | null {
  return useSyncExternalStore(subscribe, () => current, () => null);
}

export function useSignalSource(tasks: readonly Task[]) {
  const id = useId();
  // The same clock the rows read, so a date that passes moves rows and view together.
  const now = useNow();
  useEffect(() => {
    lists.set(id, tasks);
    publish(now);
  }, [id, tasks, now]);
  // Leaving the view is its own effect: an update must not publish the list's absence first, or a
  // view that reads the signal and rebuilds its list would never settle.
  useEffect(
    () => () => {
      lists.delete(id);
      publish(new Date());
    },
    [id],
  );
}

/** The signal this task may draw in carnelian: its own, only when it alone holds the view's. */
export function useCarriedSignal(task: Task): Signal | null {
  const view = useViewSignal();
  const now = useNow();
  const own = rowSignal(task, now);
  return own && (!view || (view.kind === own && view.count === 1)) ? own : null;
}
