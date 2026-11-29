/**
 * Golden oracle for the task view pipeline (ttv/1). Freezes what `applyViewOptions`, `filterTasks`,
 * `sortTasks`, `groupTasks`, `dropPatch` and `buildTree` return TODAY, over the five view
 * fixtures in `golden-fixtures.ts`, so the table-views rework (ttv/3 onwards) can prove equivalence.
 *
 * Baseline commit: a0e4d97cdf3b7ba1434fc8aead89739c9a4f37e0 (branch claude/great-goodall-f3l2yg).
 *
 * The recorded files in `__golden__/` are compared byte for byte (`toMatchFileSnapshot`). Never
 * regenerate them to make a refactor pass: a diff here is a behaviour change to review. A
 * deliberate change updates them with `vitest run -u` and says why in the commit.
 *
 * pinned: results are recorded exactly as the current code returns them, odd or not. Each
 * quirk below is called out where it shows up.
 */
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { dropPatch, filterTasks, groupTasks, sortTasks, applyViewOptions } from "./view-options";
import { resetLocalePrefs, setWeekStart } from "./locale";
import { DEFAULT_VIEW_OPTIONS, type GroupBy } from "./ui-contract";
import { buildTree, compareByDue, compareByToday, compareManual, type TaskNode } from "@/components/task/model";
import type { TaskGroupSpec } from "@/components/task/TaskList";
import type { Task } from "./types";
import { ALL_GROUPS, ALPHA_SECTIONS, DIRS, FILTER_SETS, NOW, OPEN_IDS, POOL, REP_NONE, REP_TIMED, SORTS, buildViewFixtures, memberName, SIDEBAR_PROJECTS, type ViewFixture } from "./golden-fixtures";

// pinned: the Today view's "today" group builds its drop patch from the real clock
// (`startOfDay(new Date())` in group-specs.ts), not from the `now` it is given. Freezing `Date`
// makes the recorded patches reproducible; no other source of time or randomness is used.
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

const ids = (ts: readonly Task[]) => ts.map((t) => t.id).join(" ");

/** Depth-first tree as one string: `.` per depth, `^parent` marks a subtask whose parent is not in the list. */
function treeString(g: TaskGroupSpec): string {
  const out: string[] = [];
  const walk = (ns: TaskNode[], depth: number) => {
    for (const n of ns) {
      out.push(`${".".repeat(depth)}${n.task.id}${n.orphanOf ? `^${n.orphanOf}` : ""}`);
      walk(n.children, depth + 1);
    }
  };
  walk(buildTree(g.tasks, g.compare ?? compareManual), 0);
  return out.join(" ");
}

/** What a drop of the two representative tasks writes: `-` no `dropArgs`, `null` refused, else the patch. */
const dropDigest = (g: TaskGroupSpec): string => [REP_TIMED, REP_NONE].map((t) => (g.dropArgs ? JSON.stringify(g.dropArgs(t)) : "-")).join("|");

/** Everything about a group except its (compare-ordered) tree and the function identities. */
function metaOf(g: TaskGroupSpec): Record<string, unknown> {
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
    to: g.tone,
    ad: g.addDefaults ? JSON.stringify(g.addDefaults) : undefined,
    cs: g.compare ? "y" : "n",
  };
}

/** One line per entry, so a changed case shows as one changed line in the diff. */
const line = (v: unknown) => JSON.stringify(v);

interface ViewGolden {
  meta: string[];
  cases: Record<string, unknown>;
}

function recordView(view: ViewFixture): ViewGolden {
  const meta: string[] = [];
  const metaIndex = new Map<string, number>();
  const intern = (g: TaskGroupSpec): number => {
    const s = line(metaOf(g));
    let i = metaIndex.get(s);
    if (i === undefined) {
      i = meta.length;
      meta.push(s);
      metaIndex.set(s, i);
    }
    return i;
  };
  const cases: Record<string, unknown> = {};
  for (const group of view.groups) {
    for (const [fname, filters] of Object.entries(FILTER_SETS)) {
      for (const sort of SORTS) {
        for (const dir of DIRS) {
          const out = applyViewOptions(view.delivered, { ...DEFAULT_VIEW_OPTIONS, group, sort, dir, filters }, view.ctx);
          cases[`${group}|${fname}|${sort}|${dir}`] = {
            // pinned: `default` + `manual` + no filter returns the delivered array itself.
            same: out === view.delivered ? true : undefined,
            g: out.map(intern),
            t: out.map(treeString),
          };
        }
      }
    }
  }
  return { meta, cases };
}

function serialize(g: ViewGolden): string {
  const metas = g.meta.map((m) => `    ${m}`).join(",\n");
  const cases = Object.entries(g.cases)
    .map(([k, v]) => `    ${JSON.stringify(k)}: ${line(v)}`)
    .join(",\n");
  return `{\n  "meta": [\n${metas}\n  ],\n  "cases": {\n${cases}\n  }\n}\n`;
}

const views = buildViewFixtures();
const caseCount = (v: ViewFixture) => v.groups.length * Object.keys(FILTER_SETS).length * SORTS.length * DIRS.length;

describe("golden fixtures", () => {
  it("are a realistic, calibrated pool", () => {
    expect(POOL).toHaveLength(43);
    expect(new Set(POOL.map((t) => t.id)).size).toBe(43);
    // Every view still has rows after each filter set, so no digest is trivially empty.
    for (const v of views) {
      const pool = v.delivered.filter((s) => !s.fixed).flatMap((s) => s.tasks);
      for (const [name, f] of Object.entries(FILTER_SETS)) {
        expect(filterTasks(pool, f, { now: NOW, openIds: OPEN_IDS }).length, `${v.id} ${name}`).toBeGreaterThan(0);
      }
    }
  });

  it("rebuild identically (deterministic)", () => {
    const again = buildViewFixtures();
    for (const [i, v] of views.entries()) {
      expect(again[i].delivered.map((g) => [g.key, ids(g.tasks)])).toEqual(v.delivered.map((g) => [g.key, ids(g.tasks)]));
    }
  });
});

describe("applyViewOptions golden (view x group x filter x sort x dir)", () => {
  for (const view of views) {
    it(`${view.id}: ${caseCount(view)} cases`, async () => {
      const first = recordView(view);
      expect(Object.keys(first.cases)).toHaveLength(caseCount(view));
      const text = serialize(first);
      // Determinism inside one run: recording twice gives the same bytes.
      expect(serialize(recordView(view))).toBe(text);
      await expect(text).toMatchFileSnapshot(`./__golden__/view-${view.id}.json`);
    });
  }

  it("pinned: sorting keeps each view's groups; grouping other than default keeps the first live compare", () => {
    // Today delivers compareByToday; regrouping with a manual sort keeps it as the root order.
    const today = views.find((v) => v.id === "today");
    const grouped = applyViewOptions(today!.delivered, { ...DEFAULT_VIEW_OPTIONS, group: "priority" }, today!.ctx);
    expect(grouped.slice(0, 4).every((g) => g.compare === today!.delivered[0].compare)).toBe(true);
    // A sort turns reorder off even for the delivered (default) groups of a sectioned list.
    const project = views.find((v) => v.id === "project");
    const sorted = applyViewOptions(project!.delivered, { ...DEFAULT_VIEW_OPTIONS, sort: "title" }, project!.ctx);
    expect(sorted.filter((g) => !g.fixed).every((g) => g.reorder === false)).toBe(true);
    expect(sorted.at(-1)?.key).toBe("completed");
  });
});

/* ------------------------------------------------------------ pure functions */

const ctx = { now: NOW, openIds: OPEN_IDS };
const projects = SIDEBAR_PROJECTS.map((p) => ({ id: p.id, title: p.title }));

function recordPure(): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const sort of SORTS) for (const dir of DIRS) out[`sortTasks|${sort}|${dir}`] = ids(sortTasks(POOL, sort, dir));

  for (const [name, f] of Object.entries(FILTER_SETS)) out[`filterTasks|${name}`] = ids(filterTasks(POOL, f, ctx));
  const single: Record<string, (typeof FILTER_SETS)[string]> = {
    "priority=normal": { priority: ["normal"] },
    "priority=low,urgent": { priority: ["low", "urgent"] },
    "due=later,none": { due: ["later", "none"] },
    "due=overdue": { due: ["overdue"] },
    "labels=ops": { labels: ["ops"] },
    "labels=nobody": { labels: ["nobody"] },
    "assignees=''": { assignees: [""] },
    "assignees=zed,lennard": { assignees: ["zed", "lennard"] },
    "hasDeadline=true": { hasDeadline: true },
    "hasDeadline=false": { hasDeadline: false },
    "blocked=true": { blocked: true },
    "blocked=false": { blocked: false },
    "empty-lists": { priority: [], due: [], labels: [], assignees: [] },
  };
  for (const [name, f] of Object.entries(single)) out[`filterTasks|single|${name}`] = ids(filterTasks(POOL, f, ctx));
  // pinned: `assignees` matches `owner` only; a task held by an agent through `claimed_by` alone has no assignee here.
  // pinned: without `openIds` nothing counts as blocked, so `blocked: true` is empty.
  out["filterTasks|no-openIds|blocked=true"] = ids(filterTasks(POOL, { blocked: true }));
  expect(out["filterTasks|no-openIds|blocked=true"]).toBe("");
  expect(ids(filterTasks(POOL, { assignees: ["codex"] }, ctx))).not.toContain("i08");
  expect(ids(filterTasks(POOL, { assignees: [""] }, ctx))).toContain("i08");

  const full = { now: NOW, projects, sections: [...ALPHA_SECTIONS], memberName };
  for (const g of ALL_GROUPS.filter((x): x is Exclude<GroupBy, "default"> => x !== "default")) {
    out[`groupTasks|${g}`] = groupTasks(POOL, g, full).map((x) => `${x.key}=${JSON.stringify(x.title)}:${ids(x.tasks)}`);
    // pinned: with no context, project titles fall back to the id, member names to the id, and now to the clock.
    out[`groupTasks|bare|${g}`] = groupTasks(POOL, g, {}).map((x) => `${x.key}=${JSON.stringify(x.title)}:${ids(x.tasks)}`);
  }

  const whole = (compare: (a: Task, b: Task) => number) => {
    const roots = buildTree([...POOL], compare);
    const lines: string[] = [];
    const walk = (ns: TaskNode[], d: number) =>
      ns.forEach((n) => {
        lines.push(`${".".repeat(d)}${n.task.id}${n.orphanOf ? `^${n.orphanOf}` : ""}`);
        walk(n.children, d + 1);
      });
    walk(roots, 0);
    return lines.join(" ");
  };
  // pinned: tasks in a parent cycle (a08, a09) have no root, so no tree contains them; a self-parent is a root.
  const manualTree = whole(compareManual);
  expect(manualTree).not.toMatch(/\ba0[89]\b/);
  expect(manualTree).toMatch(/\ba10\b/);
  out["buildTree|manual"] = manualTree;
  out["buildTree|byDue"] = whole(compareByDue);
  out["buildTree|byToday"] = whole(compareByToday);
  return out;
}

/** `dropPatch` over every grouping and key, for two representative tasks, on days either side of a week boundary and both week starts. */
function recordDrops(): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  const keys: Record<string, string[]> = {
    default: ["x"],
    none: ["all"],
    due: ["overdue", "today", "tomorrow", "week", "later", "none", "bogus"],
    priority: ["urgent", "high", "normal", "low", "bogus"],
    project: ["p-alpha", ""],
    section: ["Doing", ""],
    assignee: ["claude", ""],
    label: ["admin", ""],
  };
  // Mon 12, Thu 15, Sat 17, Sun 18 Oct 2026, 09:00 local.
  const days = [12, 15, 17, 18].map((d) => new Date(2026, 9, d, 9, 0));
  for (const weekStart of [0, 1] as const) {
    setWeekStart(weekStart);
    for (const [group, ks] of Object.entries(keys)) {
      for (const key of ks) {
        for (const now of days) {
          const res = [REP_TIMED, REP_NONE, undefined].map((task) => JSON.stringify(dropPatch(group as GroupBy, key, { task, now })));
          out[`ws${weekStart}|${group}|${key}|${now.getDate()}`] = res.join("|");
        }
      }
    }
    // pinned: with no `now`, the patch uses the clock (frozen here at NOW).
    out[`ws${weekStart}|clock|due|today`] = JSON.stringify(dropPatch("due", "today", { task: REP_TIMED }));
    out[`ws${weekStart}|clock|due|week`] = JSON.stringify(dropPatch("due", "week", { task: REP_NONE }));
  }
  setWeekStart(1);
  return out;
}

function serializeMap(m: Record<string, unknown>): string {
  return `{\n${Object.entries(m)
    .map(([k, v]) => `  ${JSON.stringify(k)}: ${line(v)}`)
    .join(",\n")}\n}\n`;
}

describe("pure functions golden", () => {
  it("sortTasks, filterTasks, groupTasks and buildTree", async () => {
    const rec = recordPure();
    // 12 sorts + 4 filter sets + 13 single + 1 + 14 groupings + 3 trees
    expect(Object.keys(rec)).toHaveLength(12 + 4 + 13 + 1 + 14 + 3);
    const text = serializeMap(rec);
    expect(serializeMap(recordPure())).toBe(text);
    await expect(text).toMatchFileSnapshot("./__golden__/pure.json");
  });

  it("dropPatch over groupings, keys, weekdays and week starts", async () => {
    const rec = recordDrops();
    const text = serializeMap(rec);
    expect(serializeMap(recordDrops())).toBe(text);
    await expect(text).toMatchFileSnapshot("./__golden__/drops.json");
  });
});
