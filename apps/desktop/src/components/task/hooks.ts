/** Small view-level hooks for the task UI. */
import { useCallback, useMemo, useSyncExternalStore } from "react";
import { guessMemberKind } from "@/lib/api/host";
import { useMe, useMemberMap, useProjects, useTasks } from "@/lib/hooks";
import { useTodayKey } from "@/lib/now";
import type { Project, Task } from "@/lib/types";
import { viewOptionsKey, type SortDir, type TaskFilters, type ViewId, type ViewOptions } from "@/lib/ui-contract";
import type { PipelineContext } from "@/lib/task-pipeline";
import { applyLegacyPatch, filtersOfQuery, legacyOptionsOf, storedViewState, withFiltersQuery } from "@/lib/view-options";
import { parseViewState, type ViewStateV2 } from "@/lib/view-state";
import type { ViewStatePatch } from "./useTaskTable";

/** Ids of every open/claimed task (for "blocked" = a blocker still in this set). */
export function useOpenIds(): ReadonlySet<string> {
  const { data } = useTasks();
  return useMemo(() => new Set((data ?? []).map((t) => t.id)), [data]);
}

/** id → open task, for parent breadcrumbs and blocker titles. */
export function useOpenTaskMap(): ReadonlyMap<string, Task> {
  const { data } = useTasks();
  return useMemo(() => new Map((data ?? []).map((t) => [t.id, t])), [data]);
}

export function useProjectMap(): ReadonlyMap<string, Project> {
  const { data } = useProjects();
  return useMemo(() => new Map((data ?? []).map((p) => [p.id, p])), [data]);
}

export { readStored, usePersistentSet, usePersistentState } from "./persistent";

/**
 * The acting human: `host_status.me`, or (older hosts) the human who owns the most open tasks.
 * Used to hide "assigned to me" avatars and to label claims.
 */
export function useActingMe(): string | null {
  const me = useMe();
  const { data } = useTasks();
  return useMemo(() => {
    if (me) return me;
    const counts = new Map<string, number>();
    for (const t of data ?? []) if (t.owner && guessMemberKind(t.owner) === "human") counts.set(t.owner, (counts.get(t.owner) ?? 0) + 1);
    let best: string | null = null;
    let n = 0;
    for (const [id, c] of counts) if (c > n) [best, n] = [id, c];
    return best;
  }, [me, data]);
}

/* -------------------------------------------------- shared list state */

/** Values a blocked storage refused, kept for the session. */
const memory = new Map<string, string>();
const listeners = new Set<() => void>();

function readRaw(key: string | null): string | null {
  if (key === null) return null;
  if (memory.has(key)) return memory.get(key) ?? null;
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeRaw(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value);
    memory.delete(key);
  } catch {
    memory.set(key, value);
  }
  for (const l of [...listeners]) l();
}

function subscribeRaw(cb: () => void): () => void {
  listeners.add(cb);
  window.addEventListener("storage", cb);
  return () => {
    listeners.delete(cb);
    window.removeEventListener("storage", cb);
  };
}

const parseJson = (raw: string | null): unknown => {
  if (raw === null) return undefined;
  try {
    return JSON.parse(raw) as unknown;
  } catch {
    return undefined;
  }
};

/**
 * One list's working state at `viewOptionsKey(view)`, shared by every hook instance (the view,
 * its query bar and its Filter menu read and write the same value). The stored value is read
 * through `parseViewState`: v1 upgrades field by field and v1 filters migrate into `query`. It is
 * written as `ViewStateV2` with the v1 mirror. A write of `query` folds the v1 filters into it,
 * so the state has one filter source from then on. Re-read synchronously when `view` changes, so
 * nothing leaks from one project to the next. `null` is no list: nothing is read or written.
 */
export function useStoredViewState(view: ViewId | null) {
  const key = view === null ? null : viewOptionsKey(view);
  const raw = useSyncExternalStore(
    subscribeRaw,
    () => readRaw(key),
    () => null,
  );
  const rawValue = useMemo(() => parseJson(raw), [raw]);
  const state = useMemo(() => withFiltersQuery(parseViewState(rawValue, view ?? "today")), [rawValue, view]);
  const options = useMemo(() => {
    const o = legacyOptionsOf(state, rawValue);
    // No v1 filters left: the query stands in for them, so views that test `filtersActive` see it.
    return !state.filters && state.query.trim() ? { ...o, filters: filtersOfQuery(state.query) } : o;
  }, [state, rawValue]);
  const write = useCallback(
    (change: (s: ViewStateV2, o: ViewOptions) => { state: ViewStateV2; dir?: SortDir }) => {
      if (key === null || view === null) return;
      const prev = parseJson(readRaw(key));
      const cur = withFiltersQuery(parseViewState(prev, view));
      const old = legacyOptionsOf(cur, prev);
      const next = change(cur, old);
      writeRaw(key, JSON.stringify(storedViewState(next.state, next.dir ?? old.dir)));
    },
    [key, view],
  );
  const setState = useCallback(
    (patch: ViewStatePatch | ((s: ViewStateV2) => ViewStatePatch)) => write((s) => ({ state: { ...s, ...(typeof patch === "function" ? patch(s) : patch) } })),
    [write],
  );
  const set = useCallback(
    (patch: Partial<ViewOptions> | ((o: ViewOptions) => Partial<ViewOptions>)) => write((s, o) => applyLegacyPatch(s, o, typeof patch === "function" ? patch(o) : patch)),
    [write],
  );
  const setFilters = useCallback((filters: TaskFilters) => set({ filters }), [set]);
  /** Replaces the filter: the v1 filters fold into `query` and go. */
  const setQuery = useCallback(
    (query: string) =>
      write((s) => {
        const { filters: _folded, ...rest } = s;
        return { state: { ...rest, query } };
      }),
    [write],
  );
  return { state, options, set, setState, setFilters, setQuery };
}

/**
 * One view's options (R43, R44), per device, at `viewOptionsKey(view)`: `useStoredViewState` plus
 * `ctx`, what grouping and the query need (sidebar project order and titles, member names, the
 * acting human, now). `options` is the v1 shape the Display menu reads; `state` and `setState`
 * drive the engine.
 */
export function useViewOptions(view: ViewId) {
  const stored = useStoredViewState(view);
  const { data: projects } = useProjects();
  const members = useMemberMap();
  const openIds = useOpenIds();
  const me = useActingMe();
  const todayKey = useTodayKey();
  const ctx: PipelineContext = useMemo(() => {
    const byName = new Map<string, string>();
    for (const m of members.values()) byName.set(m.name.toLowerCase(), m.id);
    return {
      now: new Date(),
      projects: (projects ?? []).map((p) => ({ id: p.id, title: p.title })),
      memberName: (id: string) => members.get(id)?.name ?? id,
      openIds,
      me,
      resolveMember: (name: string) => byName.get(name.toLowerCase()) ?? null,
    };
    // todayKey: a new day re-buckets due groups.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projects, members, openIds, me, todayKey]);
  return { ...stored, ctx };
}
