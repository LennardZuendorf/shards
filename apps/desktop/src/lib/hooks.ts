/**
 * Shared data hooks over the API + query keys. Views should prefer these so caches are shared
 * (and invalidated by vault events) across the sidebar, palette and views.
 */
import { withProjectColors } from "./color";
import { useQuery, type UseQueryResult } from "@tanstack/react-query";
import { useEffect, useMemo } from "react";
import {
  hostProjectUpdateSupported,
  hostNoteRead,
  hostNotesBrowse,
  hostStatus,
  membersSafe,
  noteList,
  projectsSafe,
  taskGet,
  taskList,
  todoistStatusSafe,
  type NoteListArgs,
  type TaskListArgs,
} from "./api";
import { archivedProjectIds, workingSetOf, type WorkingSet } from "./archive";
import { todayBucket } from "./dates";
import { useNow } from "./now";
import { qk } from "./query";
import { labelCounts, projectCounts, useTaskScope } from "./scope";
import { sidebarCounts } from "./task-counts";
import type { TodoistStatusResult } from "./api";
import type { HostStatus, Member, Project, Task } from "./types";
import type { ViewId } from "./ui-contract";

/** Open + claimed tasks: the working set most views filter client-side. */
export const OPEN_ARGS: TaskListArgs = { status: "open,claimed" };

export function useTasks(args: TaskListArgs = OPEN_ARGS, opts: { enabled?: boolean } = {}) {
  return useQuery({ queryKey: qk.tasks.list(args), queryFn: () => taskList(args), enabled: opts.enabled });
}

export function useTask(id: string | null | undefined) {
  return useQuery({
    queryKey: qk.tasks.detail(id ?? ""),
    queryFn: () => taskGet(id ?? ""),
    enabled: !!id,
  });
}

export function useNotes(args: NoteListArgs = {}) {
  return useQuery({ queryKey: qk.notes.list(args), queryFn: () => noteList(args) });
}

/** Every Markdown file in the notes space (read-only browser). */
export function useNoteFiles() {
  return useQuery({ queryKey: qk.notes.files, queryFn: hostNotesBrowse, staleTime: 30_000 });
}

/** One browsed file with its body. */
export function useNoteFile(path: string | null | undefined) {
  return useQuery({ queryKey: qk.notes.file(path ?? ""), queryFn: () => hostNoteRead(path ?? ""), enabled: !!path });
}

/** `host_status`, or `null` when the host does not implement it yet. */
export function useHostStatus() {
  return useQuery<HostStatus | null>({
    queryKey: qk.host.status,
    queryFn: () => hostStatus().catch(() => null),
    staleTime: 60_000,
  });
}

/** How often the Todoist status is re-read. The status file is written by other processes. */
export const TODOIST_POLL_MS = 10_000;

/**
 * `host_todoist_status`, polled every 10 s while the window is visible and read again whenever
 * it gains focus. A failure is data (`{ok: false, ...}`), never a thrown error. The focus read
 * is unconditional: unlike tasks, the status file does not ride the vault change stream, so a
 * live stream is no reason to skip it.
 */
export function useTodoistStatus() {
  const query = useQuery<TodoistStatusResult>({
    queryKey: qk.todoist.status,
    queryFn: todoistStatusSafe,
    refetchInterval: TODOIST_POLL_MS,
    refetchOnWindowFocus: "always",
    staleTime: 0,
  });
  const { refetch } = query;
  useEffect(() => {
    const onFocus = () => void refetch({ cancelRefetch: false });
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [refetch]);
  return query;
}

/** The acting human identity (`[core].me`), when known. */
export function useMe(): string | null {
  return useHostStatus().data?.me ?? null;
}

export function useProjects() {
  const open = useTasks();
  return useQuery<Project[]>({
    queryKey: qk.host.projects,
    // A project id kept only by done tasks (its note deleted) comes back titled with its raw id
    // and no open tasks: hide it rather than resurrect a deleted project.
    queryFn: async () => withProjectColors((await projectsSafe(open.data)).filter((p) => !(p.title === p.id && p.open_count === 0))),
    enabled: !open.isLoading,
  });
}

/** Can project title, color and sections be written (`host_project_update`)? `false` until known. */
export function useProjectMetaSupported(): boolean {
  return (
    useQuery({
      queryKey: [...qk.host.caps, "project_update"],
      queryFn: hostProjectUpdateSupported,
      staleTime: 5 * 60_000,
    }).data ?? false
  );
}

export function useMembers() {
  const me = useMe();
  const open = useTasks();
  return useQuery<Member[]>({
    queryKey: qk.host.members,
    queryFn: () => membersSafe(me, open.data),
    enabled: !open.isLoading,
  });
}

/** Lookup helper: id → member (falls back to a synthesized human/agent entry). */
export function useMemberMap() {
  const { data } = useMembers();
  return useMemo(() => new Map((data ?? []).map((m) => [m.id, m])), [data]);
}

export interface LabelInfo {
  name: string;
  count: number;
}

/**
 * Labels = distinct tags across open tasks, most used first. The archived filter is R35's: an
 * archived project's task is in no label view, so it must not badge one (or offer the label in a
 * picker) — otherwise the sidebar reads "launch 3" over a view that says "No open tasks".
 */
export function useLabels(): LabelInfo[] {
  const { data } = useTasks();
  const projects = useProjects();
  const archived = useMemo(() => archivedProjectIds(projects.data), [projects.data]);
  return useMemo(() => {
    const counts = labelCounts(data ?? [], archived);
    return [...counts.entries()]
      .map(([name, count]) => ({ name, count }))
      .sort((a, b) => b.count - a.count || a.name.localeCompare(b.name, "en"));
  }, [data, archived]);
}

/** Today = due today, deadline today, or either already past (R3) — the view's own rule. */
export const isTodayTask = (t: Task, now = new Date()) => todayBucket(t.due, t.deadline, now) !== null;

/**
 * Sidebar counts derived from the open working set, by the same rules the views render:
 * top-level tasks only (an orphaned subtask is a root, so it counts), and Today follows the
 * view's Mine/Everyone scope.
 */
export function useTaskCounts() {
  const { data } = useTasks();
  const projects = useProjects();
  const now = useNow();
  const me = useMe();
  const [scope] = useTaskScope("today");
  // Archived projects never reach Today or Waiting on me (R35), so their rows never count either.
  const archived = useMemo(
    () => new Set((projects.data ?? []).filter((p) => p.archived).map((p) => p.id)),
    [projects.data],
  );
  return useMemo(
    () => sidebarCounts(data ?? [], now, me, scope, archived),
    [data, now, me, scope, archived],
  );
}

/** Open top-level task count per project: one number for the sidebar, palette and headers. */
export function useProjectCounts(): Map<string, number> | null {
  const { data } = useTasks();
  return useMemo(() => (data ? projectCounts(data) : null), [data]);
}

export interface ViewWorkingSet extends WorkingSet {
  /** The underlying `OPEN_ARGS` query: isLoading, error and refetch, for the view's chrome. */
  query: UseQueryResult<Task[]>;
  /** The `host_projects` query behind `ready`. While `ready` is false, a drop view must render this query's error branch rather than a loading state. */
  projects: UseQueryResult<Project[]>;
}

/**
 * The one React binding of the working set (R35): loads, memoizes and delegates to
 * `workingSetOf`; it never filters on its own. `useProjects` shares the `useTasks` query key, so
 * one fetch backs both.
 */
export function useWorkingSet(view: ViewId): ViewWorkingSet {
  const query = useTasks();
  const projects = useProjects();
  const set = useMemo(() => workingSetOf(query.data, projects.data, view), [query.data, projects.data, view]);
  return useMemo(() => ({ ...set, query, projects }), [set, query, projects]);
}
