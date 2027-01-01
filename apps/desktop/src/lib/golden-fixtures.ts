/**
 * Test support for the task-view golden oracle (`view-options.golden.test.ts`, ttv/1). A fixed
 * `now`, fixed ids and one pool of 43 tasks, so every recorded digest is reproducible. The five
 * view fixtures build their delivered groups through the real `group-specs` functions, the same
 * way the views do. Not imported by production code.
 */
import { toDateKey } from "@/lib/dates";
import type { GroupBy, TaskFilters } from "@/lib/ui-contract";
import type { Task } from "@/lib/types";
import { inboxTasks, labelGroups, labelViewTasks, sectionGroups, todayGroups, todaySets, upcomingGroups, upcomingRange } from "@/components/task/group-specs";
import { workingSetOf } from "@/lib/archive";
import type { TaskGroupSpec } from "@/components/task/TaskList";
import { compareByDue, type TaskNode } from "@/components/task/model";
import type { GroupContext } from "./view-options";

/** Thu 15 Oct 2026, 09:00 local. */
export const NOW = new Date(2026, 9, 15, 9, 0);
export const TODAY_KEY = toDateKey(NOW);
/** The acting human (`[core].me`). */
export const ME = "lennard";

/** Member ids to display names; `zed` sorts first by name and last by id on purpose. */
const NAMES: Record<string, string> = { lennard: "Lennard", ana: "Ana", claude: "Claude", codex: "Codex", zed: "Aaron" };
export const memberName = (id: string): string => NAMES[id] ?? id;

/** Sidebar project order; `p-ghost` is deliberately absent (unknown id), `p-old` is archived. */
export const SIDEBAR_PROJECTS = [
  { id: "p-beta", title: "Beta" },
  { id: "p-alpha", title: "Alpha" },
  { id: "p-gamma", title: "Gamma" },
  { id: "p-old", title: "Old", archived: true },
] as const;

export const ALPHA_SECTIONS = ["Backlog", "Doing", "Review", "Empty"] as const;
export const INBOX_SECTIONS = ["Errands", "Waiting"] as const;

function task(id: string, over: Partial<Task> = {}): Task {
  return {
    id,
    type: "task",
    title: `Task ${id}`,
    tags: [],
    owner: null,
    created: "2026-10-01T00:00:00Z",
    updated: "2026-10-01T00:00:00Z",
    status: "open",
    priority: "normal",
    claimed_by: null,
    project: null,
    blocks: [],
    blocked_by: [],
    ...over,
  };
}

const RAW: Task[] = [
  /* inbox (no project) */
  task("i01", { title: "Task 10 draft", priority: "high", due: "2026-10-13", tags: ["admin"], owner: "lennard", section: "Errands", order: 1024, created: "2026-09-01T08:00:00Z", updated: "2026-10-10T10:00:00Z" }),
  task("i02", { title: "task 2 review", priority: null, tags: ["ops"], due: "2026-10-15", order: 2048, created: "2026-09-02T08:00:00Z", updated: "2026-10-12T10:00:00Z" }),
  task("i03", { title: "Task 1 plan", priority: "urgent", due: "2026-10-15T14:30", tags: ["ops", "admin"], owner: "claude", claimed_by: "claude", status: "claimed", section: "Errands", order: 3072, created: "2026-09-03T08:00:00Z", updated: "2026-10-14T10:00:00Z" }),
  task("i04", { title: "Ärger zero", priority: "low", due: "2026-10-16", deadline: "2026-10-20", owner: "ana", section: "Waiting", order: 512, tags: ["home"] }),
  task("i05", { title: "Zebra", tags: ["admin"], parent: "i01", order: 2048, owner: "lennard", created: "2026-09-04T08:00:00Z" }),
  task("i06", { title: "apple", priority: "high", due: "2026-10-19", tags: ["ops"], owner: "zed", parent: "i03", section: "Waiting", order: 1024 }),
  task("i07", { title: "Banana 100", due: "2026-11-20", owner: "lennard", order: null, created: "2026-09-05T08:00:00Z" }),
  task("i08", { title: "banana 9", tags: ["ops", "ops"], status: "claimed", claimed_by: "codex", order: null, created: "2026-09-05T08:00:00Z", updated: "2026-10-13T10:00:00Z" }),
  task("i09", { title: "Orphan child", parent: "a01", due: "2026-10-17", priority: "urgent", order: 4096 }),
  task("i10", { title: "Blocked deadline", priority: "urgent", due: "2026-10-15", deadline: "2026-10-14", blocked_by: ["a02", "c01"], owner: "lennard", tags: ["ops"], order: 256 }),
  task("i11", { title: "Closed blocker only", due: "2026-10-15T08:00", blocked_by: ["c01"], deadline: "2026-10-22", order: 128 }),
  task("i12", { title: "Alpha", order: 512, due: "2026-10-16T09:30", tags: ["home"], created: null, updated: null }),
  task("i13", { title: "Task 3", due: "2026-10-17", order: 6000, priority: "low" }),
  task("i14", { title: "task 3", due: "2026-10-17", order: 6000, priority: "low", owner: "ana" }),
  task("n01", { title: "No date a", priority: "high", owner: "ana", tags: ["home"], order: 7000, created: "2026-08-30T08:00:00Z" }),
  /* project Alpha (sections Backlog, Doing, Review, Empty; "Shipped" is not a known section) */
  task("a01", { title: "Design API", project: "p-alpha", section: "Doing", order: 1024, priority: "urgent", due: "2026-10-15", deadline: "2026-10-16", tags: ["admin", "api"], owner: "lennard" }),
  task("a02", { title: "Write docs", project: "p-alpha", section: "Backlog", order: 2048, priority: "low", due: "2026-10-18", tags: ["docs"], owner: "ana", blocks: ["i10"], blocked_by: ["a06"] }),
  task("a03", { title: "Review PR 12", project: "p-alpha", section: "Review", parent: "a01", order: 1024, tags: ["api"], owner: "claude", claimed_by: "claude", status: "claimed", due: "2026-10-16" }),
  task("a04", { title: "Review PR 2", project: "p-alpha", section: "Review", order: 512, due: "2026-10-14", priority: "high", owner: "codex", tags: ["ops"] }),
  task("a05", { title: "Ship", project: "p-alpha", section: "Shipped", order: 3072, due: "2026-10-21", deadline: "2026-10-21", tags: ["admin"], blocked_by: ["a02"], owner: "lennard" }),
  task("a06", { title: "Plan Q4", project: "p-alpha", order: null, priority: null, tags: ["ops"] }),
  task("a07", { title: "Grandchild", project: "p-alpha", parent: "a03", section: "Backlog", due: "2026-10-16T10:00", deadline: "2026-10-20", blocked_by: ["a05"], order: 100 }),
  task("a08", { title: "Cycle A", project: "p-alpha", section: "Doing", parent: "a09", order: 9000 }),
  task("a09", { title: "Cycle B", project: "p-alpha", section: "Doing", parent: "a08", order: 9001 }),
  task("a10", { title: "Self parent", project: "p-alpha", parent: "a10", order: 9002, due: "2026-10-15" }),
  /* project Beta */
  task("b01", { title: "Beta kickoff", project: "p-beta", due: "2026-10-15", priority: "high", tags: ["ops"], owner: "zed" }),
  task("b02", { title: "Beta tests", project: "p-beta", due: "2026-10-22", tags: ["admin", "ops"], owner: "lennard", deadline: "2026-10-15" }),
  task("b03", { title: "beta cleanup", project: "p-beta", due: "2026-10-12", priority: "low", owner: "claude", claimed_by: "claude", status: "claimed", tags: ["ops"] }),
  task("b04", { title: "Beta 20", project: "p-beta", due: "2026-10-30", blocked_by: ["b03"], tags: ["docs"], owner: "ana", deadline: "2026-11-02" }),
  task("b05", { title: "Beta 3", project: "p-beta", due: "2026-10-16T18:00", parent: "b01", priority: "urgent", owner: "ana" }),
  /* project Gamma, an unknown project and an archived one */
  task("g01", { title: "Gamma one", project: "p-gamma", due: "2026-10-23", tags: ["admin"], owner: "lennard" }),
  task("g02", { title: "Gamma two", project: "p-gamma", due: "2026-10-15", priority: "low", deadline: "2026-10-15", owner: "codex", claimed_by: "codex", status: "claimed" }),
  task("g03", { title: "Gamma three", project: "p-gamma", priority: "urgent" }),
  task("h01", { title: "Ghost project task", project: "p-ghost", due: "2026-10-16", tags: ["admin"] }),
  task("x01", { title: "Archived today", project: "p-old", due: "2026-10-15", tags: ["admin"], priority: "high" }),
  task("x02", { title: "Archived later", project: "p-old", due: "2026-10-17" }),
  /* closed */
  task("c01", { title: "Done thing", status: "done", project: "p-alpha", completed: "2026-10-10T12:00:00Z", updated: "2026-10-10T12:00:00Z" }),
  task("c02", { title: "Done admin", status: "done", project: "p-alpha", tags: ["admin"], completed: "2026-10-12T08:00:00Z", updated: "2026-10-12T08:00:00Z", due: "2026-10-15" }),
  task("c03", { title: "Cancelled", status: "cancelled", project: "p-alpha", completed: null, updated: "2026-10-11T09:00:00Z" }),
  task("c04", { title: "Done loose", status: "done", completed: "2026-10-09T08:00:00Z" }),
  /* date edges: last range day, just past it, and far away */
  task("l01", { title: "Far future", project: "p-beta", due: "2026-12-01", tags: ["admin"] }),
  task("l02", { title: "Last range day", due: "2026-10-28T23:00", owner: "lennard" }),
  task("l03", { title: "Just past range", due: "2026-10-29" }),
];

/** 43 tasks in a fixed interleaved order, so delivery order is not sorted by id. */
export const POOL: readonly Task[] = RAW.map((_, i) => RAW[(i * 17) % RAW.length]);

export const OPEN_IDS: ReadonlySet<string> = new Set(POOL.filter((t) => t.status === "open" || t.status === "claimed").map((t) => t.id));

/** Two representative tasks for `dropArgs`: one with a time of day, one with no date. */
export const REP_TIMED = task("rep1", { due: "2026-10-20T14:30" });
export const REP_NONE = task("rep2");

export const FILTER_SETS: Record<string, TaskFilters> = {
  none: {},
  "priority+due": { priority: ["urgent", "high"], due: ["overdue", "today", "tomorrow", "week"] },
  "labels+assignees": { labels: ["admin", "ops"], assignees: ["claude", "ana", ""] },
  "deadline+blocked": { hasDeadline: true, blocked: true },
};

export const SORTS = ["manual", "due", "priority", "title", "created", "updated"] as const;
export const DIRS = ["asc", "desc"] as const;
export const ALL_GROUPS: readonly GroupBy[] = ["default", "none", "due", "priority", "project", "section", "assignee", "label"];

export interface ViewFixture {
  id: "inbox" | "today" | "upcoming" | "label" | "project";
  /** The delivered groups, as the view hands them to `applyViewOptions`. */
  delivered: TaskGroupSpec[];
  ctx: GroupContext;
  /** Every `GroupBy` the view's Display menu offers (`section` only in project views). */
  groups: GroupBy[];
}

const baseCtx = (): GroupContext => ({
  now: NOW,
  projects: SIDEBAR_PROJECTS.map((p) => ({ id: p.id, title: p.title })),
  memberName,
  openIds: OPEN_IDS,
});

const noSection = ALL_GROUPS.filter((g) => g !== "section");

/** The "Agents & others" group the Today and Upcoming views append (`useOthersGroup`). */
function othersGroup(others: Task[]): TaskGroupSpec[] {
  if (!others.length) return [];
  return [{ key: "others", title: "Agents & others", label: "Delegated to agents and others", tasks: others, compare: compareByDue, defaultCollapsed: true, dropArgs: () => null, fixed: true }];
}

/** Each drop view's rows, as `useWorkingSet` hands them to the view. */
const workingSet = (view: "today" | "upcoming" | "label:admin") => workingSetOf(POOL, SIDEBAR_PROJECTS, view).tasks;

export function buildViewFixtures(): ViewFixture[] {
  const inbox: ViewFixture = {
    id: "inbox",
    delivered: sectionGroups(inboxTasks(POOL), [...INBOX_SECTIONS], null, null),
    ctx: { ...baseCtx(), sections: [...INBOX_SECTIONS] },
    groups: noSection,
  };

  const sets = todaySets(workingSet("today"), NOW, "mine", ME);
  const today: ViewFixture = {
    id: "today",
    delivered: [...todayGroups(sets, NOW), ...othersGroup(sets.others)],
    ctx: baseCtx(),
    groups: noSection,
  };

  const days = upcomingRange(TODAY_KEY, 0, 1);
  // The recorded Upcoming headers use plain dates, with no Today or Tomorrow suffix.
  const headerClock = new Date(2026, 9, 12);
  const up = upcomingGroups(workingSet("upcoming"), days, "mine", ME, headerClock);
  const upcoming: ViewFixture = {
    id: "upcoming",
    delivered: [...up.groups, ...othersGroup(up.others)],
    ctx: baseCtx(),
    groups: noSection,
  };

  const labelTasks = labelViewTasks(workingSet("label:admin"), "admin");
  const title = (id: string | null) => (id ? (SIDEBAR_PROJECTS.find((p) => p.id === id)?.title ?? id) : "Inbox");
  const label: ViewFixture = {
    id: "label",
    delivered: labelGroups(
      labelTasks,
      SIDEBAR_PROJECTS.map((p) => p.id),
      title,
      "admin",
    ),
    ctx: baseCtx(),
    groups: noSection,
  };

  const alphaOpen = POOL.filter((t) => t.project === "p-alpha" && (t.status === "open" || t.status === "claimed"));
  const alphaDone = POOL.filter((t) => t.project === "p-alpha" && (t.status === "done" || t.status === "cancelled"));
  const project: ViewFixture = {
    id: "project",
    delivered: sectionGroups(alphaOpen, [...ALPHA_SECTIONS], "p-alpha", alphaDone),
    ctx: { ...baseCtx(), sections: [...ALPHA_SECTIONS] },
    groups: [...ALL_GROUPS],
  };

  return [inbox, today, upcoming, label, project];
}

/* -------------------------------------------------------------- digests */

export const ids = (ts: readonly Task[]) => ts.map((t) => t.id).join(" ");

/** One line per entry, so a changed case shows as one changed line in the diff. */
export const line = (v: unknown) => JSON.stringify(v);

/** Depth-first tree as one string: `.` per depth, `^parent` marks a subtask whose parent is not in the list. */
export function treeDigest(roots: readonly TaskNode[]): string {
  const out: string[] = [];
  const walk = (ns: readonly TaskNode[], depth: number) => {
    for (const n of ns) {
      out.push(`${".".repeat(depth)}${n.task.id}${n.orphanOf ? `^${n.orphanOf}` : ""}`);
      walk(n.children, depth + 1);
    }
  };
  walk(roots, 0);
  return out.join(" ");
}

/** What a drop of the two representative tasks writes: `-` no `dropArgs`, `null` refused, else the patch. */
export const dropDigest = (g: Pick<TaskGroupSpec, "dropArgs">): string => [REP_TIMED, REP_NONE].map((t) => (g.dropArgs ? JSON.stringify(g.dropArgs(t)) : "-")).join("|");

/** Everything about a group except its (compare-ordered) tree and the function identities. */
export function metaOf(g: TaskGroupSpec): Record<string, unknown> {
  const text = (v: unknown) => (v === undefined || typeof v === "string" ? v : "<node>");
  return {
    k: g.key,
    ti: text(g.title),
    la: g.label,
    ids: ids(g.tasks),
    re: g.reorder,
    dr: dropDigest(g),
    zo: g.dropZoneOnly,
    fx: g.fixed,
    co: g.collapsible,
    dc: g.defaultCollapsed,
    dm: g.dim,
    ad: g.addDefaults ? JSON.stringify(g.addDefaults) : undefined,
    cs: g.compare ? "y" : "n",
  };
}
