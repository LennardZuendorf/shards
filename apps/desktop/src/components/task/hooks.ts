/** Small view-level hooks for the task UI. */
import { useCallback, useMemo } from "react";
import { guessMemberKind } from "@/lib/api/host";
import { useMe, useMemberMap, useProjects, useTasks } from "@/lib/hooks";
import { useTodayKey } from "@/lib/now";
import type { Project, Task } from "@/lib/types";
import { DEFAULT_VIEW_OPTIONS, viewOptionsKey, type SortDir, type TaskFilters, type ViewId, type ViewOptions } from "@/lib/ui-contract";
import { applyLegacyPatch, legacyOptionsOf, storedViewState, withFiltersQuery, type GroupContext } from "@/lib/view-options";
import { parseViewState, type ViewStateV2 } from "@/lib/view-state";
import { usePersistentState } from "./persistent";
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

/**
 * One view's options (R43, R44), per device, at `viewOptionsKey(view)`. The stored value is read
 * through `parseViewState` (v1 upgrades field by field, v1 filters migrate into `query`) and
 * written as `ViewStateV2` with the v1 mirror (ttv/10). `options` is the v1 shape the Display and
 * Filter menus read; `state` and `setState` drive the engine. Re-read synchronously when `view`
 * changes, so nothing leaks from one project to the next. `ctx` carries what grouping needs
 * (sidebar project order and titles, member names, now).
 */
export function useViewOptions(view: ViewId) {
  const [raw, setRaw] = usePersistentState<unknown>(viewOptionsKey(view), DEFAULT_VIEW_OPTIONS);
  const state = useMemo(() => withFiltersQuery(parseViewState(raw, view)), [raw, view]);
  const options = useMemo(() => legacyOptionsOf(state, raw), [state, raw]);
  const write = useCallback(
    (change: (s: ViewStateV2, o: ViewOptions) => { state: ViewStateV2; dir?: SortDir }) =>
      setRaw((prev: unknown) => {
        const cur = withFiltersQuery(parseViewState(prev, view));
        const old = legacyOptionsOf(cur, prev);
        const next = change(cur, old);
        return storedViewState(next.state, next.dir ?? old.dir);
      }),
    [setRaw, view],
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
  const { data: projects } = useProjects();
  const members = useMemberMap();
  const openIds = useOpenIds();
  const todayKey = useTodayKey();
  const ctx: GroupContext = useMemo(
    () => ({
      now: new Date(),
      projects: (projects ?? []).map((p) => ({ id: p.id, title: p.title })),
      memberName: (id: string) => members.get(id)?.name ?? id,
      openIds,
    }),
    // todayKey: a new day re-buckets due groups.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [projects, members, openIds, todayKey],
  );
  return { options, set, setFilters, ctx, state, setState };
}
