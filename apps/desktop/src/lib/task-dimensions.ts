/**
 * The dimension registry (ttv/4): every way a task list can be grouped, with the groups it shows
 * and the drop each group accepts. Pure, no React, no I/O. Groups keep input order inside a
 * bucket and every ordering here is a stable composition.
 */
import { addDays, startOfDay } from "date-fns";
import { BOARD_STATUSES, BOARD_STATUS_LABEL, boardStatusOf, groupByProject, groupBySection, type BoardStatus } from "@/components/task/model";
import type { TaskUpdateArgs } from "./api";
import { BUCKET_LABEL, BUCKET_ORDER, dueBucket, moveDueToDay, weekStartsOn, type DueBucket } from "./dates";
import { mergeDrops, type DropPlan } from "./drop-plan";
import { PRIORITY_META, asPriority } from "./priority";
import { PRIORITIES, type Priority, type Task } from "./types";
import type { GroupBy } from "./ui-contract";

export { BOARD_STATUSES, BOARD_STATUS_LABEL, boardStatusOf, statusDrop, type BoardStatus, type StatusDrop } from "@/components/task/model";
export { mergeDrops, type DropPlan };

export type DimensionId = GroupBy | "status";

export interface GroupContext {
  now?: Date;
  /** Projects in sidebar order. */
  projects?: readonly { id: string; title: string }[];
  /** Known section names (project views), in order. */
  sections?: readonly string[];
  /** Display name for a member id. */
  memberName?: (id: string) => string;
  /** Ids of every open task, for the derived "blocked" state the rows show. */
  openIds?: ReadonlySet<string>;
}

export interface TaskGroup {
  key: string;
  title: string;
  tasks: Task[];
}

export interface Dimension {
  id: DimensionId;
  label: string;
  /** A task can sit in several groups (label): such a list cannot be reordered. */
  multi: boolean;
  /** The group keys the task's own fields put it in; empty for `default`. */
  keysOf: (task: Task, ctx: GroupContext) => string[];
  /** Groups for a pool, including the empty ones that are drop targets. Empty for `default`. */
  groups: (pool: readonly Task[], ctx: GroupContext) => TaskGroup[];
  /** The plan for dropping `task` into the group `groupKey`; `task` may be unknown. */
  drop: (groupKey: string, task: Task | undefined, ctx: GroupContext) => DropPlan;
}

/* -------------------------------------------------------------- helpers */

const collator = new Intl.Collator("en", { sensitivity: "base", numeric: true });
const byTitle = (a: TaskGroup, b: TaskGroup) => collator.compare(a.title, b.title) || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0);
const NO_OPEN_IDS: ReadonlySet<string> = new Set();

/** `dueBucket` memoised per due string for one pass (date-fns day maths is the hot path). */
export function dueBucketMemo(now: Date): (due: string | null | undefined) => DueBucket {
  const memo = new Map<string, DueBucket>();
  return (due) => {
    if (!due) return "none";
    let b = memo.get(due);
    if (b === undefined) {
      b = dueBucket(due, now);
      memo.set(due, b);
    }
    return b;
  };
}

/** Bucket a list by one key per task, keeping input order inside each bucket. */
function bucket(tasks: readonly Task[], keyOfTask: (t: Task) => string): Map<string, Task[]> {
  const map = new Map<string, Task[]>();
  for (const t of tasks) {
    const k = keyOfTask(t);
    const list = map.get(k);
    if (list) list.push(t);
    else map.set(k, [t]);
  }
  return map;
}

/** Named groups sorted by title, then the unnamed (`""`) group last. */
function namedThenRest(map: ReadonlyMap<string, Task[]>, title: (key: string) => string, rest: string): TaskGroup[] {
  const named = [...map.keys()].filter(Boolean).map((key) => ({ key, title: title(key), tasks: map.get(key) ?? [] }));
  named.sort(byTitle);
  return map.has("") ? [...named, { key: "", title: rest, tasks: map.get("") ?? [] }] : named;
}

const labelsOf = (t: Task): string[] => (t.tags.length ? [...new Set(t.tags)] : [""]);

/** Buckets a drop can give a date to (overdue and later are refused). */
const DUE_TARGETS: readonly DueBucket[] = ["today", "tomorrow", "week", "none"];

/**
 * "Next 7 days": the first day of the next week unless that falls outside the bucket (on the
 * week's last day it is tomorrow, on its first a week away); then the day after tomorrow.
 */
export function weekTarget(today: Date): Date {
  const toNextWeek = (7 - today.getDay() + weekStartsOn()) % 7 || 7;
  return addDays(today, toNextWeek >= 2 && toNextWeek <= 6 ? toNextWeek : 2);
}

const patch = (args: TaskUpdateArgs): DropPlan => ({ kind: "patch", args });

/* ------------------------------------------------------------- registry */

const DEFAULT: Dimension = {
  id: "default",
  label: "Default",
  multi: false,
  keysOf: () => [],
  groups: () => [],
  drop: () => null,
};

const NONE: Dimension = {
  id: "none",
  label: "None",
  multi: false,
  keysOf: () => ["all"],
  groups: (pool) => [{ key: "all", title: "", tasks: [...pool] }],
  drop: () => null,
};

const DUE: Dimension = {
  id: "due",
  label: "Due date",
  multi: false,
  keysOf: (t, ctx) => [dueBucket(t.due, ctx.now ?? new Date())],
  groups: (pool, ctx) => {
    const bucketOf = dueBucketMemo(ctx.now ?? new Date());
    const map = bucket(pool, (t) => bucketOf(t.due));
    return BUCKET_ORDER.filter((b) => map.has(b) || DUE_TARGETS.includes(b)).map((b) => ({ key: b, title: BUCKET_LABEL[b], tasks: map.get(b) ?? [] }));
  },
  drop: (key, task, ctx) => {
    const today = startOfDay(ctx.now ?? new Date());
    const day = key === "today" ? today : key === "tomorrow" ? addDays(today, 1) : key === "week" ? weekTarget(today) : null;
    if (key === "none") return patch({ due: null });
    return day ? patch({ due: moveDueToDay(task?.due, day) }) : null;
  },
};

const PRIORITY: Dimension = {
  id: "priority",
  label: "Priority",
  multi: false,
  keysOf: (t) => [asPriority(t.priority)],
  groups: (pool) => {
    const map = bucket(pool, (t) => asPriority(t.priority));
    return PRIORITIES.map((p) => ({ key: p, title: PRIORITY_META[p].label, tasks: map.get(p) ?? [] }));
  },
  drop: (key) => ((PRIORITIES as readonly string[]).includes(key) ? patch({ priority: key as Priority }) : null),
};

const PROJECT: Dimension = {
  id: "project",
  label: "Project",
  multi: false,
  keysOf: (t) => [t.project || ""],
  groups: (pool, ctx) => {
    const list = ctx.projects ?? [];
    const title = (id: string | null) => (id ? (list.find((p) => p.id === id)?.title ?? id) : "Inbox");
    return groupByProject(
      pool,
      list.map((p) => p.id),
    ).map((g) => ({ key: g.project ?? "", title: title(g.project), tasks: g.tasks }));
  },
  drop: (key) => patch({ project: key, section: null }),
};

const SECTION: Dimension = {
  id: "section",
  label: "Section",
  multi: false,
  // A subtask's own key; `groups` keeps a subtask with its parent when the parent is in the pool.
  keysOf: (t) => [t.section ?? ""],
  groups: (pool, ctx) => groupBySection([...pool], [...(ctx.sections ?? [])]).map((g) => ({ key: g.section, title: g.section || "No section", tasks: g.tasks })),
  drop: (key) => patch({ section: key || null }),
};

const ASSIGNEE: Dimension = {
  id: "assignee",
  label: "Assignee",
  multi: false,
  keysOf: (t) => [t.owner ?? ""],
  groups: (pool, ctx) => {
    const name = ctx.memberName ?? ((id: string) => id);
    return namedThenRest(
      bucket(pool, (t) => t.owner ?? ""),
      name,
      "Unassigned",
    );
  },
  drop: (key) => (key ? patch({ owner: key }) : null),
};

const LABEL: Dimension = {
  id: "label",
  label: "Label",
  multi: true,
  keysOf: labelsOf,
  groups: (pool) => {
    const map = new Map<string, Task[]>();
    for (const t of pool) {
      for (const k of labelsOf(t)) {
        const list = map.get(k);
        if (list) list.push(t);
        else map.set(k, [t]);
      }
    }
    return namedThenRest(map, (k) => `@${k}`, "No label");
  },
  drop: () => null,
};

const STATUS: Dimension = {
  id: "status",
  label: "Status",
  multi: false,
  keysOf: (t, ctx) => [boardStatusOf(t, ctx.openIds ?? NO_OPEN_IDS)],
  groups: (pool, ctx) => {
    const openIds = ctx.openIds ?? NO_OPEN_IDS;
    const map = bucket(pool, (t) => boardStatusOf(t, openIds));
    return BOARD_STATUSES.map((s) => ({ key: s, title: BOARD_STATUS_LABEL[s], tasks: map.get(s) ?? [] }));
  },
  // Blocked is derived from open blockers and cannot be dropped into. Whether the move is a
  // no-op, or what it runs, is `statusDrop`'s call.
  drop: (key) => ((BOARD_STATUSES as readonly string[]).includes(key) && key !== "blocked" ? { kind: "status", to: key as BoardStatus } : null),
};

export const DIMENSIONS: Readonly<Record<DimensionId, Dimension>> = {
  default: DEFAULT,
  none: NONE,
  due: DUE,
  priority: PRIORITY,
  project: PROJECT,
  section: SECTION,
  assignee: ASSIGNEE,
  label: LABEL,
  status: STATUS,
};

export const DIMENSION_IDS: readonly DimensionId[] = ["default", "none", "due", "priority", "project", "section", "assignee", "label", "status"];

export const dimensionOf = (id: DimensionId): Dimension => DIMENSIONS[id];

/** `default` is the view's delivered grouping, so it can only be the first level. */
export function isValidGrouping(path: readonly DimensionId[]): boolean {
  return path.every((id, level) => id in DIMENSIONS && (id !== "default" || level === 0));
}

/** The merged drop of a task into one group per level of `path` (`keys[i]` is level `i`'s group). */
export function dropForPath(path: readonly DimensionId[], keys: readonly string[], task: Task | undefined, ctx: GroupContext): DropPlan {
  if (path.length !== keys.length || !isValidGrouping(path)) return null;
  return mergeDrops(path.map((id, level) => DIMENSIONS[id].drop(keys[level] ?? "", task, ctx)));
}

/* ------------------------------------------------------ legacy surface */

/**
 * Groups for a grouping other than `default`. Priority lists every priority and due lists every
 * bucket a drop can date (empty ones are drop targets only); status lists every board column; the
 * other groupings list what is there. A task carrying several labels is in each of its label groups.
 */
export function groupTasks(tasks: readonly Task[], group: Exclude<DimensionId, "default">, ctx: GroupContext): TaskGroup[] {
  return DIMENSIONS[group].groups(tasks, ctx);
}

/**
 * The update a drop into group `key` of grouping `group` writes, or `null` to refuse it.
 * Label groups refuse: a task may carry several labels. Assignee "" refuses: the core cannot
 * clear an owner. A due drop keeps the task's time of day. Status drops are actions, not
 * patches, so they return `null` here: use the dimension's `drop` for those.
 */
export function dropPatch(group: DimensionId, key: string, opts: { task?: Task; now?: Date } = {}): TaskUpdateArgs | null {
  const plan = DIMENSIONS[group].drop(key, opts.task, { now: opts.now });
  return plan?.kind === "patch" ? plan.args : null;
}
