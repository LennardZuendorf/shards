import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { buildTree, compareManual, type TaskNode } from "@/components/task/model";
import type { TaskGroupSpec } from "@/components/task/TaskList";
import { DIRS, FILTER_SETS, NOW, SORTS, buildViewFixtures, metaOf, treeDigest } from "./golden-fixtures";
import { resetLocalePrefs, setWeekStart } from "./locale";
import { flattenVisible, normalizeGrouping, runPipeline, type DeliveredGroup, type GroupNode, type PipelineInput, type TaskRowItem } from "./task-pipeline";
import type { DropPlan } from "./task-dimensions";
import type { Task } from "./types";
import { applyViewOptions } from "./view-options";
import { DEFAULT_VIEW_OPTIONS } from "./ui-contract";

beforeAll(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
});
afterAll(() => {
  vi.useRealTimers();
});
beforeEach(() => {
  resetLocalePrefs();
  setWeekStart(1);
});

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

const NO_COLLAPSE = { groups: new Set<string>(), parents: new Set<string>() };

function run<D extends DeliveredGroup>(over: Partial<PipelineInput<D>> & { delivered?: readonly D[] }): ReturnType<typeof runPipeline<D>> {
  return runPipeline<D>({
    tasks: [],
    delivered: [] as readonly D[],
    state: { grouping: ["default"], sorting: [], query: "" },
    ctx: { now: NOW },
    collapsed: NO_COLLAPSE,
    flags: { reorderable: true },
    ...over,
  });
}

const planArgs = (p: DropPlan) => (p === null ? null : p.kind === "patch" ? p.args : { status: p.to, ...p.args });

/** A pipeline group as the legacy spec shape, for the golden digest. */
function asSpec(n: GroupNode<TaskGroupSpec>): TaskGroupSpec {
  const d = n.def;
  const drop = n.drop;
  return {
    key: n.key,
    title: d ? d.title : n.title,
    label: d ? d.label : n.label,
    tasks: n.tasks,
    reorder: n.reorder,
    dropArgs: drop ? (t) => planArgs(drop(t)) as never : undefined,
    dropZoneOnly: n.dropZoneOnly,
    fixed: n.fixed,
    collapsible: d?.collapsible,
    defaultCollapsed: d?.defaultCollapsed,
    dim: d?.dim,
    tone: d?.tone,
    addDefaults: d?.addDefaults,
  };
}

/** The recorded digest with booleans normalised (legacy leaves some flags undefined) and the compare marker dropped. */
function normal(meta: Record<string, unknown>): Record<string, unknown> {
  const out: Record<string, unknown> = JSON.parse(JSON.stringify({ ...meta, re: !!meta.re, zo: !!meta.zo, fx: !!meta.fx }));
  delete out.cs;
  return out;
}

interface Recorded {
  meta: Record<string, unknown>[];
  cases: Record<string, { g: number[]; t: string[] }>;
}

const files = import.meta.glob<string>("./__golden__/view-*.json", { eager: true, query: "?raw", import: "default" });
const recorded = (id: string): Recorded => {
  const raw = JSON.parse(files[`./__golden__/view-${id}.json`] ?? "null") as { meta: string[] | Record<string, unknown>[]; cases: Recorded["cases"] };
  return { meta: raw.meta.map((m) => (typeof m === "string" ? JSON.parse(m) : m)), cases: raw.cases };
};

/** TaskList's own derivation of places and containers from legacy specs. */
function legacyPlaces(groups: TaskGroupSpec[], sorted: boolean) {
  const containers: Record<string, string[]> = {};
  const places: [string, { siblings: string; manual: boolean; sorted: boolean; parent: string | null; children: string }][] = [];
  for (const spec of groups) {
    const roots = buildTree(spec.tasks, spec.compare ?? compareManual);
    containers[spec.key] = roots.map((n) => n.task.id);
    const walk = (nodes: TaskNode[], parent: Task | null) => {
      const siblings = nodes.map((n) => n.task.id).join(" ");
      for (const n of nodes) {
        places.push([n.task.id, { siblings, manual: !!spec.reorder, sorted, parent: parent?.id ?? null, children: n.children.map((c) => c.task.id).join(" ") }]);
        walk(n.children, n.task);
      }
    };
    walk(roots, null);
  }
  return { containers, places };
}

describe("ttv/7 pipeline equals the golden oracle (single level)", () => {
  const views = buildViewFixtures();
  let matched = 0;

  afterAll(() => {
    expect(matched).toBe(1728);
  });

  for (const view of views) {
    it(`${view.id}: every recorded case`, () => {
      const rec = recorded(view.id);
      for (const group of view.groups) {
        for (const [fname, filters] of Object.entries(FILTER_SETS)) {
          for (const sort of SORTS) {
            for (const dir of DIRS) {
              const key = `${group}|${fname}|${sort}|${dir}`;
              const want = rec.cases[key];
              expect(want, key).toBeDefined();
              if (!want) continue;
              const sorting = sort === "manual" ? [] : [{ by: sort, dir }];
              const out = run<TaskGroupSpec>({ delivered: view.delivered, state: { grouping: [group], sorting, query: "", filters }, ctx: view.ctx });
              expect(out.groups.every((g) => g.leaf), key).toBe(true);
              const got = out.groups.map((g) => normal(metaOf(asSpec(g))));
              expect(got, key).toEqual(want.g.map((i) => normal(rec.meta[i] ?? {})));
              expect(out.groups.map((g) => treeDigest(g.roots)), key).toEqual(want.t);

              if (group !== "label") {
                const legacy = legacyPlaces(applyViewOptions(view.delivered, { ...DEFAULT_VIEW_OPTIONS, group, sort, dir, filters }, view.ctx), sort !== "manual");
                expect(out.containers, key).toEqual(legacy.containers);
                const places = out.places.map(([id, p]) => [id, { siblings: p.siblings.map((t) => t.id).join(" "), manual: p.manual, sorted: !!p.sorted, parent: p.parent?.id ?? null, children: p.children.map((t) => t.id).join(" ") }]);
                expect(places, key).toEqual(legacy.places);
              }
              matched++;
            }
          }
        }
      }
    });
  }
});

/* ------------------------------------------------------------ new cases */

const projects = [
  { id: "p1", title: "One" },
  { id: "p2", title: "Two" },
];

const POOL: Task[] = [
  task("a", { project: "p1", due: "2026-10-15T10:00", priority: "urgent", order: 1, owner: "ana", tags: ["x"] }),
  task("b", { project: "p1", due: "2026-10-16", priority: "low", order: 2, tags: ["x", "y"] }),
  task("c", { project: "p2", priority: "urgent", order: 3, owner: "bo" }),
  task("d", { project: "p2", due: "2026-10-12", priority: "high", order: 4, section: "S" }),
  task("e", { project: "p1", parent: "a", order: 5, due: "2026-10-15" }),
  task("f", { project: "p1", parent: "zz", order: 6, priority: "urgent" }),
];

const keysOf = (ns: readonly GroupNode[]) => ns.map((n) => n.key);
const find = (ns: readonly GroupNode[], key: string): GroupNode | undefined => {
  for (const n of ns) {
    if (n.key === key) return n;
    const hit = find(n.children, key);
    if (hit) return hit;
  }
  return undefined;
};
const taskRows = (rows: readonly { kind: string }[]) => rows.filter((r): r is TaskRowItem => r.kind === "task");

describe("ttv/7 multi-level grouping", () => {
  it("project > due nests with legacy level-0 keys and parent>child keys", () => {
    const out = run({ tasks: POOL, state: { grouping: ["project", "due"], sorting: [], query: "" }, ctx: { now: NOW, projects } });
    expect(keysOf(out.groups)).toEqual(["project:p1", "project:p2"]);
    const p1 = find(out.groups, "project:p1");
    expect(p1?.leaf).toBe(false);
    expect(p1?.count).toBe(3);
    expect(keysOf(p1?.children ?? [])).toEqual(["project:p1>due:today", "project:p1>due:tomorrow", "project:p1>due:week", "project:p1>due:none"]);
    const today = find(out.groups, "project:p1>due:today");
    expect(today?.depth).toBe(1);
    expect(today?.tasks.map((t) => t.id)).toEqual(["a", "e"]);
    expect(treeDigest(today?.roots ?? [])).toBe("a .e");
    expect(out.containers["project:p1>due:today"]).toEqual(["a"]);
    expect(Object.keys(out.containers)).not.toContain("project:p1");
  });

  it("keeps empty drop targets at deep levels and hides them unless dragging", () => {
    const out = run({ tasks: POOL, state: { grouping: ["project", "due"], sorting: [], query: "" }, ctx: { now: NOW, projects } });
    const week = find(out.groups, "project:p1>due:week");
    expect(week?.tasks).toEqual([]);
    expect(week?.dropZoneOnly).toBe(true);
    expect(out.rows.some((r) => r.id === "group:project:p1>due:week")).toBe(false);
    const dragging = flattenVisible(out.groups, NO_COLLAPSE, { dragging: true });
    expect(dragging.some((r) => r.id === "group:project:p1>due:week")).toBe(true);
  });

  it("due > priority lists every priority under each bucket and merges the drop", () => {
    const out = run({ tasks: POOL, state: { grouping: ["due", "priority"], sorting: [], query: "" } });
    const urgentToday = find(out.groups, "due:today>priority:urgent");
    expect(urgentToday?.tasks.map((t) => t.id)).toEqual(["a"]);
    expect(keysOf(find(out.groups, "due:today")?.children ?? [])).toEqual(["due:today>priority:urgent", "due:today>priority:high", "due:today>priority:normal", "due:today>priority:low"]);
    const lowTomorrow = find(out.groups, "due:tomorrow>priority:low");
    expect(planArgs(lowTomorrow?.drop?.(POOL[0] as Task) ?? null)).toEqual({ due: "2026-10-16T10:00", priority: "low" });
    const overdue = find(out.groups, "due:overdue>priority:high");
    expect(overdue?.drop?.(POOL[0] as Task)).toBeNull();
  });

  it("section > assignee refuses the unassigned group (assignee '' cannot be written)", () => {
    const out = run({ tasks: POOL, state: { grouping: ["section", "assignee"], sorting: [], query: "" }, ctx: { now: NOW, sections: ["S"] } });
    const s = find(out.groups, "section:S");
    expect(keysOf(s?.children ?? [])).toEqual(["section:S>assignee:"]);
    expect(s?.children[0]?.drop?.(POOL[0] as Task)).toBeNull();
    const ana = find(out.groups, "section:>assignee:ana");
    expect(planArgs(ana?.drop?.(POOL[2] as Task) ?? null)).toEqual({ section: null, owner: "ana" });
  });

  it("status > due merges a status plan with the deeper patch; blocked refuses", () => {
    const out = run({ tasks: POOL, state: { grouping: ["status", "due"], sorting: [], query: "" } });
    const prog = find(out.groups, "status:progress>due:today");
    expect(prog?.drop?.(POOL[1] as Task)).toEqual({ kind: "status", to: "progress", args: { due: "2026-10-15" } });
    expect(find(out.groups, "status:blocked>due:today")?.drop?.(POOL[1] as Task)).toBeNull();
  });

  it("default level 0 subgroups each delivered group and keeps its drop in the path", () => {
    const delivered: DeliveredGroup[] = [
      { key: "today", title: "Today", tasks: POOL.slice(0, 3), dropArgs: () => ({ due: "2026-10-15" }), reorder: true },
      { key: "overdue", title: "Overdue", tasks: POOL.slice(3, 4), dropArgs: () => null },
      { key: "none", tasks: [] },
    ];
    const out = run({ delivered, state: { grouping: ["default", "priority"], sorting: [], query: "" } });
    expect(keysOf(out.groups)).toEqual(["today", "overdue", "none"]);
    expect(planArgs(find(out.groups, "today>priority:high")?.drop?.(POOL[0] as Task) ?? null)).toEqual({ due: "2026-10-15", priority: "high" });
    expect(find(out.groups, "overdue>priority:high")?.drop?.(POOL[0] as Task)).toBeNull();
    expect(find(out.groups, "none>priority:high")?.drop?.(POOL[0] as Task)).toBeNull();
    expect(find(out.groups, "today>priority:urgent")?.reorder).toBe(true);
    expect(find(out.groups, "overdue>priority:urgent")?.reorder).toBe(false);
  });

  it("normalises the grouping path", () => {
    expect(normalizeGrouping([])).toEqual(["default"]);
    expect(normalizeGrouping(["due", "default", "due", "none", "priority"])).toEqual(["due", "priority"]);
    expect(normalizeGrouping(["none", "project"])).toEqual(["project"]);
  });
});

describe("ttv/7 sort, orphans, copies and the fixed tail", () => {
  it("sorts roots by two keys with ties in manual order; children stay manual", () => {
    const pool = [
      task("p", { priority: "urgent", title: "b", order: 3 }),
      task("q", { priority: "urgent", title: "a", order: 2 }),
      task("r", { priority: "urgent", title: "a", order: 1 }),
      task("s", { priority: "low", title: "z", order: 0 }),
      task("k2", { parent: "p", order: 2, title: "a" }),
      task("k1", { parent: "p", order: 1, title: "z" }),
    ];
    const out = run({ tasks: pool, state: { grouping: ["none"], sorting: [{ by: "priority", dir: "asc" }, { by: "title", dir: "desc" }], query: "" } });
    expect(treeDigest(out.groups[0]?.roots ?? [])).toBe("p .k1 .k2 r q s");
    expect(out.canReorder).toBe(false);
    expect(out.places.every(([, p]) => p.sorted && !p.manual)).toBe(true);
  });

  it("marks orphan breadcrumbs when the parent is filtered out or absent", () => {
    const out = run({ tasks: POOL, state: { grouping: ["none"], sorting: [], query: "p1" } });
    const rows = taskRows(out.rows);
    expect(rows.map((r) => r.id)).toEqual(["a", "c", "f"]);
    expect(rows.find((r) => r.taskId === "f")?.orphanOf).toBe("zz");
    const parentGone = taskRows(run({ tasks: POOL, state: { grouping: ["none"], sorting: [], query: "p3" } }).rows);
    expect(parentGone.find((r) => r.taskId === "e")).toMatchObject({ depth: 0, orphanOf: "a" });
    const unfiltered = taskRows(run({ tasks: POOL, state: { grouping: ["none"], sorting: [], query: "" } }).rows);
    expect(unfiltered.find((r) => r.taskId === "e")).toMatchObject({ depth: 1, parentId: "a", orphanOf: null });
  });

  it("label levels copy rows per group, dedupe the visible ids and refuse reorder", () => {
    const out = run({ tasks: POOL, state: { grouping: ["project", "label"], sorting: [], query: "" }, ctx: { now: NOW, projects } });
    expect(out.copies).toBe(true);
    expect(out.canReorder).toBe(false);
    const ids = taskRows(out.rows).map((r) => r.id);
    expect(ids).toContain("b@project:p1>label:x");
    expect(ids).toContain("b@project:p1>label:y");
    expect(out.containers["project:p1>label:y"]).toEqual(["b@project:p1>label:y"]);
    expect(new Set(out.visibleTaskIds).size).toBe(out.visibleTaskIds.length);
    expect(out.visibleTaskIds.filter((id) => id === "b")).toHaveLength(1);
    expect(out.leaves.every((l) => !l.reorder)).toBe(true);
  });

  it("filters the fixed tail but never groups or sorts it, and keeps it last", () => {
    const done = [task("z2", { status: "done", priority: "urgent", order: 2 }), task("z1", { status: "done", priority: "low", order: 1, tags: ["x"] })];
    const delivered: DeliveredGroup[] = [
      { key: "live", tasks: POOL.slice(0, 4), reorder: true },
      { key: "completed", title: "Completed", tasks: done, fixed: true, compare: (a, b) => (a.id < b.id ? 1 : -1) },
    ];
    const out = run({ delivered, state: { grouping: ["priority", "due"], sorting: [{ by: "title", dir: "asc" }], query: "" } });
    const tail = out.groups.at(-1);
    expect(tail?.key).toBe("completed");
    expect(tail?.leaf).toBe(true);
    expect(tail?.children).toEqual([]);
    expect(treeDigest(tail?.roots ?? [])).toBe("z2 z1");
    const filtered = run({ delivered, state: { grouping: ["priority"], sorting: [], query: "@x" } });
    expect(filtered.groups.at(-1)?.tasks.map((t) => t.id)).toEqual(["z1"]);
    expect(filtered.filtered).toBe(true);
  });

  it("reports an invalid query and keeps every task", () => {
    const out = run({ tasks: POOL, state: { grouping: ["none"], sorting: [], query: "p1 & (" } });
    expect(out.queryError).not.toBeNull();
    expect(out.filtered).toBe(false);
    expect(out.groups[0]?.tasks).toHaveLength(POOL.length);
  });

  it("uses v1 filters only when the query is empty", () => {
    const out = run({ tasks: POOL, state: { grouping: ["none"], sorting: [], query: "", filters: { priority: ["low"] } } });
    expect(out.groups[0]?.tasks.map((t) => t.id)).toEqual(["b"]);
    const both = run({ tasks: POOL, state: { grouping: ["none"], sorting: [], query: "p2", filters: { priority: ["low"] } } });
    expect(both.groups[0]?.tasks.map((t) => t.id)).toEqual(["d"]);
  });
});

describe("ttv/7 canReorder", () => {
  const delivered: DeliveredGroup[] = [{ key: "g", tasks: POOL, reorder: true }];
  const can = (over: Partial<PipelineInput>) => run({ delivered, ...over }).canReorder;
  const state = (o: Partial<PipelineInput["state"]>) => ({ grouping: ["default" as const], sorting: [], query: "", ...o });

  it("is on only with no sort, no label level, a reorderable view and not static", () => {
    expect(can({})).toBe(true);
    expect(can({ state: state({ grouping: ["priority"] }) })).toBe(true);
    expect(can({ state: state({ sorting: [{ by: "due", dir: "asc" }] }) })).toBe(false);
    expect(can({ state: state({ grouping: ["label"] }) })).toBe(false);
    expect(can({ flags: { reorderable: false } })).toBe(false);
    expect(can({ flags: { reorderable: true, static: true } })).toBe(false);
  });

  it("gates each group and the places it registers", () => {
    const out = run({ delivered, flags: { reorderable: true, static: true } });
    expect(out.groups[0]?.reorder).toBe(false);
    expect(out.places.every(([, p]) => !p.manual)).toBe(true);
  });
});

describe("ttv/7 flattenVisible", () => {
  const delivered: DeliveredGroup[] = [
    { key: "a", title: "A", tasks: POOL.slice(0, 2).concat(POOL[4] as Task) },
    { key: "others", title: "Others", tasks: POOL.slice(2, 3), defaultCollapsed: true },
    { key: "head", tasks: POOL.slice(3, 4) },
  ];

  it("emits header rows, nests task rows and honours both collapse sets", () => {
    const out = run({ delivered });
    expect(out.rows.map((r) => r.id)).toEqual(["group:a", "a", "e", "b", "group:others", "d"]);
    expect(out.rows.find((r) => r.id === "group:others")).toMatchObject({ collapsed: true });
    expect(out.visibleTaskIds).toEqual(["a", "e", "b", "d"]);

    const shut = run({ delivered, collapsed: { groups: new Set(["a", "others"]), parents: new Set(["a"]) } });
    expect(shut.rows.map((r) => r.id)).toEqual(["group:a", "group:others", "c", "d"]);
    const open = run({ delivered, collapsed: { groups: new Set(["others"]), parents: new Set(["a"]) } });
    expect(open.rows.map((r) => r.id)).toEqual(["group:a", "a", "b", "group:others", "c", "d"]);
    expect(taskRows(open.rows).find((r) => r.taskId === "a")).toMatchObject({ collapsed: true, subtaskCount: 1 });
  });

  it("collapses a level-0 group with its subgroups and carries the group path", () => {
    const out = run({ tasks: POOL, state: { grouping: ["project", "priority"], sorting: [], query: "" }, ctx: { now: NOW, projects }, collapsed: { groups: new Set(["project:p2"]), parents: new Set() } });
    const ids = out.rows.map((r) => r.id);
    expect(ids).toContain("group:project:p2");
    expect(ids.some((id) => id.startsWith("group:project:p2>"))).toBe(false);
    const a = taskRows(out.rows).find((r) => r.taskId === "a");
    expect(a?.groupPath).toEqual(["project:p1", "project:p1>priority:urgent"]);
    expect(a?.groupDepth).toBe(1);
  });
});

describe("ttv/7 timing pin (2 levels + 2 sorts + a 4-term query)", () => {
  const pri = ["urgent", "high", "normal", "low", null] as const;
  const make = (n: number) =>
    Array.from({ length: n }, (_, i) =>
      task(`t-${i}`, {
        title: `Task ${(i * 7919) % n}`,
        due: i % 5 === 0 ? null : `2026-10-${String(1 + (i % 28)).padStart(2, "0")}`,
        priority: pri[i % 5],
        order: (i * 31) % 997,
        project: i % 3 ? `p${i % 7}` : null,
        owner: i % 4 ? `m${i % 5}` : null,
        parent: i % 11 === 0 && i > 0 ? `t-${i - 1}` : null,
        tags: i % 4 ? [`l${i % 9}`] : [],
      }),
    );
  const state = { grouping: ["project" as const, "due" as const], sorting: [{ by: "priority" as const, dir: "asc" as const }, { by: "title" as const, dir: "desc" as const }], query: "(p1 | p2) & !@l3 & search: task" };
  const timed = (tasks: Task[]) => {
    const once = () => {
      const t0 = performance.now();
      const out = run({ tasks, state, ctx: { now: NOW, projects } });
      const ms = performance.now() - t0;
      expect(out.rows.length).toBeGreaterThan(0);
      return ms;
    };
    once();
    const times = Array.from({ length: 5 }, once);
    return { min: Math.min(...times), vector: times.map((t) => t.toFixed(2)).join(", ") };
  };

  it("2,000 tasks in < 40 ms", () => {
    const { min, vector } = timed(make(2000));
    console.info(`ttv/7 pipeline 2k (ms): ${vector}`);
    expect(min, vector).toBeLessThan(40);
  });

  it("5,000 tasks in < 100 ms", () => {
    const { min, vector } = timed(make(5000));
    console.info(`ttv/7 pipeline 5k (ms): ${vector}`);
    expect(min, vector).toBeLessThan(100);
  });
});
