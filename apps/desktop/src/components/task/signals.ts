/**
 * The tasks each mounted list or board holds, so a view shows one carnelian signal: the row when
 * one task carries it, the section label when several do.
 */
import { useEffect, useId, useSyncExternalStore } from "react";
import { viewSignal, type ViewSignal } from "@/lib/row-signal";
import type { Task } from "@/lib/types";

const lists = new Map<string, readonly Task[]>();
const listeners = new Set<() => void>();
let current: ViewSignal | null = null;

function publish() {
  const next = viewSignal([...lists.values()].flat(), new Date());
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
  useEffect(() => {
    lists.set(id, tasks);
    publish();
    return () => {
      lists.delete(id);
      publish();
    };
  }, [id, tasks]);
}
