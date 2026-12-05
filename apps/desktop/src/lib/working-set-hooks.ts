/**
 * Test support: the `useWorkingSet` an `@/lib/hooks` mock exposes, backed by the real
 * `workingSetOf` over the mock's own `useTasks` / `useProjects`, so a view test measures the real
 * R35 selection rather than a stub. Not imported by production code.
 */
import { workingSetOf } from "./archive";
import type { Task } from "./types";
import type { ViewId } from "./ui-contract";

type Projects = ReadonlyArray<{ id: string; archived?: boolean }>;

/** `useTasks`, `useProjects` and a `useWorkingSet` over them, for a `vi.mock("@/lib/hooks")` factory. */
export function workingSetHooks<Q extends { data?: unknown }, P extends { data?: unknown }>(useTasks: () => Q, useProjects: () => P) {
  const useWorkingSet = (view: ViewId) => {
    const query = useTasks();
    const projects = useProjects();
    // Mocks type their fixtures loosely; the selector only reads ids, projects and the archived flag.
    const set = workingSetOf(query.data as readonly Task[] | undefined, projects.data as Projects | undefined, view);
    return { ...set, query, projects };
  };
  return { useTasks, useProjects, useWorkingSet };
}
