/**
 * Column model for the task views (task-table-views, ttv/5): the column registry, the sort keys
 * and one comparator builder. Pure, no React. The sort semantics are the ones `sortTasks` has
 * always had: stable and total (manual order, then id), a missing value sorts last in both
 * directions, `desc` reverses only its own key, several keys compare lexicographically.
 */
import { compareManual } from "@/components/task/model";
import { dueSortKey } from "./dates";
import { priorityRank } from "./priority";
import type { Task } from "./types";
import type { GroupBy, SortDir } from "./ui-contract";

export type ColumnId = "select" | "id" | "title" | "state" | "who" | "due" | "priority" | "labels" | "owner" | "heldBy" | "deadline" | "project" | "section" | "created" | "updated";

export type SortKey = "due" | "deadline" | "priority" | "title" | "who" | "owner" | "heldBy" | "section" | "created" | "updated";

export interface SortingKey {
  by: SortKey;
  dir: SortDir;
}

export interface ColumnSpec {
  id: ColumnId;
  label: string;
  sortable: boolean;
  /** The grouping this column offers, or `null` when it cannot be grouped by. */
  groupable: GroupBy | null;
  hideable: boolean;
  defaultWidth: number;
  minWidth: number;
  align: "left" | "center" | "right";
  /** The sort key a header click selects; present exactly when `sortable`. */
  sortKey?: SortKey;
}

const col = (id: ColumnId, label: string, width: number, min: number, o: Partial<Omit<ColumnSpec, "id" | "label" | "defaultWidth" | "minWidth">> = {}): ColumnSpec => ({
  id,
  label,
  sortable: false,
  groupable: null,
  hideable: true,
  align: "left",
  defaultWidth: width,
  minWidth: min,
  ...o,
});

/** Every column, in default order. `select` and `title` are always shown. */
export const COLUMNS: readonly ColumnSpec[] = [
  col("select", "Select", 36, 36, { hideable: false, align: "center" }),
  col("id", "Id", 80, 64),
  col("title", "Title", 360, 160, { hideable: false, sortable: true, sortKey: "title" }),
  col("state", "State", 92, 80),
  col("who", "Who", 112, 80, { sortable: true, sortKey: "who" }),
  col("due", "Due", 136, 80, { sortable: true, sortKey: "due", groupable: "due" }),
  col("priority", "Priority", 80, 72, { sortable: true, sortKey: "priority", groupable: "priority" }),
  col("labels", "Labels", 140, 80, { groupable: "label" }),
  col("owner", "Owner", 130, 80, { sortable: true, sortKey: "owner", groupable: "assignee" }),
  col("heldBy", "Held by", 130, 80, { sortable: true, sortKey: "heldBy" }),
  col("deadline", "Deadline", 120, 80, { sortable: true, sortKey: "deadline" }),
  col("project", "Project", 140, 80, { groupable: "project" }),
  col("section", "Section", 130, 80, { sortable: true, sortKey: "section", groupable: "section" }),
  col("created", "Created", 110, 80, { sortable: true, sortKey: "created", align: "right" }),
  col("updated", "Updated", 110, 80, { sortable: true, sortKey: "updated", align: "right" }),
];

const BY_ID: ReadonlyMap<ColumnId, ColumnSpec> = new Map(COLUMNS.map((c) => [c.id, c]));

export const columnSpec = (id: ColumnId): ColumnSpec | undefined => BY_ID.get(id);

export const SORT_KEYS: readonly SortKey[] = COLUMNS.flatMap((c) => (c.sortKey ? [c.sortKey] : []));

/** Sort value of a task for a key; `undefined` means missing and sorts last in both directions. */
export type SortValue = number | string | undefined;

const present = (s: string | null | undefined): string | undefined => s || undefined;

const finiteDue = (due: string | null | undefined): number | undefined => {
  const k = dueSortKey(due);
  return Number.isFinite(k) ? k : undefined;
};

const ACCESSORS: Record<SortKey, (t: Task) => SortValue> = {
  due: (t) => finiteDue(t.due),
  deadline: (t) => finiteDue(t.deadline),
  priority: (t) => priorityRank(t.priority),
  title: (t) => t.title,
  who: (t) => present(t.claimed_by) ?? present(t.owner),
  owner: (t) => present(t.owner),
  heldBy: (t) => present(t.claimed_by),
  section: (t) => present(t.section),
  created: (t) => present(t.created),
  updated: (t) => present(t.updated),
};

export const sortValue = (t: Task, by: SortKey): SortValue => ACCESSORS[by](t);

/** Text keys compare with the shared numeric collator, the others as numbers or ISO strings. */
const TEXT_KEYS: ReadonlySet<SortKey> = new Set<SortKey>(["title", "who", "owner", "heldBy", "section"]);

export const collator = new Intl.Collator("en", { sensitivity: "base", numeric: true });

function compareValues(a: SortValue, b: SortValue, text: boolean, sign: 1 | -1): number {
  if (a === b) return 0;
  if (a === undefined) return 1;
  if (b === undefined) return -1;
  const c = text ? collator.compare(a as string, b as string) : a < b ? -1 : a > b ? 1 : 0;
  return c * sign;
}

interface Plan {
  by: SortKey;
  text: boolean;
  sign: 1 | -1;
}

const plan = (sorting: readonly SortingKey[]): Plan[] => sorting.map((s) => ({ by: s.by, text: TEXT_KEYS.has(s.by), sign: s.dir === "desc" ? -1 : 1 }));

function compareKeys(plans: readonly Plan[], a: readonly SortValue[], b: readonly SortValue[]): number {
  for (let i = 0; i < plans.length; i++) {
    const p = plans[i];
    if (!p) continue;
    const c = compareValues(a[i], b[i], p.text, p.sign);
    if (c) return c;
  }
  return 0;
}

/**
 * Comparator for `sorting`. Ties fall back to manual order, then id, so it is total. Keys are
 * computed once per task object for the lifetime of the comparator. No keys is manual order.
 */
export function compareTasksBy(sorting: readonly SortingKey[]): (a: Task, b: Task) => number {
  if (sorting.length === 0) return compareManual;
  const plans = plan(sorting);
  const cache = new WeakMap<Task, SortValue[]>();
  const keys = (t: Task): SortValue[] => {
    let k = cache.get(t);
    if (!k) {
      k = plans.map((p) => ACCESSORS[p.by](t));
      cache.set(t, k);
    }
    return k;
  };
  return (a, b) => compareKeys(plans, keys(a), keys(b)) || compareManual(a, b);
}

/** A new array of `tasks` ordered by `sorting`; the input is not mutated. */
export function sortTasksMulti(tasks: readonly Task[], sorting: readonly SortingKey[]): Task[] {
  const manual = [...tasks].sort(compareManual);
  if (sorting.length === 0) return manual;
  const plans = plan(sorting);
  const rows = manual.map((t, i) => ({ t, i, k: plans.map((p) => ACCESSORS[p.by](t)) }));
  rows.sort((a, b) => compareKeys(plans, a.k, b.k) || a.i - b.i);
  return rows.map((r) => r.t);
}
