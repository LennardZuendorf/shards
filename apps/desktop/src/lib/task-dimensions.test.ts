import { beforeEach, describe, expect, it } from "vitest";
import { mergeDrops, type DropPlan } from "./drop-plan";
import { resetLocalePrefs } from "./locale";
import { DIMENSION_IDS, DIMENSIONS, dimensionOf, dropForPath, dropPatch, groupTasks, isValidGrouping } from "./task-dimensions";
import type { Task } from "./types";

beforeEach(() => {
  resetLocalePrefs();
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

/** Thu 15 Oct 2026, 10:00 local. */
const NOW = new Date(2026, 9, 15, 10, 0);
const ids = (ts: readonly Task[]) => ts.map((t) => t.id);

describe("ttv/4 status dimension", () => {
  const ctx = { now: NOW, openIds: new Set(["blocker"]) };
  const pool = [
    task("a"),
    task("b", { status: "claimed", claimed_by: "ana" }),
    task("c", { blocked_by: ["blocker"] }),
    task("d", { status: "done" }),
    task("e", { status: "cancelled" }),
    task("f", { status: "claimed", blocked_by: ["blocker"] }),
    task("g", { blocked_by: ["finished"] }),
  ];

  it("lists every board column, empty ones included, in board order", () => {
    const groups = groupTasks([], "status", ctx);
    expect(groups.map((g) => g.key)).toEqual(["open", "progress", "blocked", "done", "cancelled"]);
    expect(groups.map((g) => g.title)).toEqual(["To do", "In progress", "Blocked", "Done", "Cancelled"]);
    expect(groups.every((g) => g.tasks.length === 0)).toBe(true);
  });

  it("buckets by the board's column precedence and keeps input order", () => {
    const by = Object.fromEntries(groupTasks(pool, "status", ctx).map((g) => [g.key, ids(g.tasks)]));
    expect(by).toEqual({ open: ["a", "g"], progress: ["b"], blocked: ["c", "f"], done: ["d"], cancelled: ["e"] });
  });

  it("treats every blocker as satisfied without openIds", () => {
    const blocked = groupTasks(pool, "status", { now: NOW }).find((g) => g.key === "blocked");
    expect(blocked?.tasks).toEqual([]);
  });

  it("keysOf agrees with groups", () => {
    for (const t of pool) {
      const key = dimensionOf("status").keysOf(t, ctx)[0];
      expect(groupTasks(pool, "status", ctx).find((g) => g.key === key)?.tasks).toContain(t);
    }
  });

  it("drops are status actions; blocked and unknown columns refuse", () => {
    const d = dimensionOf("status");
    expect(d.drop("done", pool[0], ctx)).toEqual({ kind: "status", to: "done" });
    expect(d.drop("progress", undefined, ctx)).toEqual({ kind: "status", to: "progress" });
    expect(d.drop("blocked", pool[0], ctx)).toBeNull();
    expect(d.drop("nope", pool[0], ctx)).toBeNull();
  });

  it("is not a patch for the legacy dropPatch", () => {
    expect(dropPatch("status", "done")).toBeNull();
  });
});

describe("ttv/4 registry", () => {
  it("has one dimension per id, each under its own id", () => {
    expect(DIMENSION_IDS).toHaveLength(9);
    for (const id of DIMENSION_IDS) expect(DIMENSIONS[id].id).toBe(id);
  });

  it("flags only label as multi-key", () => {
    expect(DIMENSION_IDS.filter((id) => DIMENSIONS[id].multi)).toEqual(["label"]);
  });

  it("label keysOf lists each distinct label, or the empty key", () => {
    const d = dimensionOf("label");
    expect(d.keysOf(task("a", { tags: ["x", "y", "x"] }), {})).toEqual(["x", "y"]);
    expect(d.keysOf(task("b"), {})).toEqual([""]);
  });

  it("single-key dimensions return one key", () => {
    const t = task("a", { owner: "ana", project: "p1", priority: "high", due: "2026-10-15", section: "S" });
    expect(dimensionOf("assignee").keysOf(t, {})).toEqual(["ana"]);
    expect(dimensionOf("project").keysOf(t, {})).toEqual(["p1"]);
    expect(dimensionOf("priority").keysOf(t, {})).toEqual(["high"]);
    expect(dimensionOf("due").keysOf(t, { now: NOW })).toEqual(["today"]);
    expect(dimensionOf("section").keysOf(t, {})).toEqual(["S"]);
    expect(dimensionOf("none").keysOf(t, {})).toEqual(["all"]);
  });

  it("default is valid only as level 0", () => {
    expect(isValidGrouping(["default"])).toBe(true);
    expect(isValidGrouping(["default", "due"])).toBe(true);
    expect(isValidGrouping(["due", "default"])).toBe(false);
    expect(isValidGrouping(["due", "priority", "default"])).toBe(false);
    expect(isValidGrouping([])).toBe(true);
    expect(dimensionOf("default").groups([task("a")], {})).toEqual([]);
    expect(dimensionOf("default").drop("x", task("a"), {})).toBeNull();
  });

  it("keeps the always-present drop targets", () => {
    expect(groupTasks([], "due", { now: NOW }).map((g) => g.key)).toEqual(["today", "tomorrow", "week", "none"]);
    expect(groupTasks([], "priority", {}).map((g) => g.key)).toEqual(["urgent", "high", "normal", "low"]);
    expect(groupTasks([], "section", { sections: ["A", "B"] }).map((g) => g.key)).toEqual(["", "A", "B"]);
  });

  it("dropPatch matches the plans of the patch dimensions", () => {
    expect(dropPatch("priority", "high")).toEqual({ priority: "high" });
    expect(dropPatch("priority", "bogus")).toBeNull();
    expect(dropPatch("project", "")).toEqual({ project: "", section: null });
    expect(dropPatch("section", "")).toEqual({ section: null });
    expect(dropPatch("assignee", "")).toBeNull();
    expect(dropPatch("label", "x")).toBeNull();
    expect(dropPatch("none", "all")).toBeNull();
    expect(dropPatch("default", "x")).toBeNull();
    expect(dropPatch("due", "none")).toEqual({ due: null });
    expect(dropPatch("due", "overdue")).toBeNull();
    expect(dropPatch("due", "tomorrow", { now: NOW, task: task("a", { due: "2026-10-01T09:30" }) })).toEqual({ due: "2026-10-16T09:30" });
  });
});

describe("ttv/4 mergeDrops", () => {
  const patch = (args: Record<string, unknown>): DropPlan => ({ kind: "patch", args });

  it("merges patches in level order", () => {
    expect(mergeDrops([patch({ priority: "high" }), patch({ owner: "ana" })])).toEqual({ kind: "patch", args: { priority: "high", owner: "ana" } });
  });

  it("lets the deeper level win a conflicting key", () => {
    expect(mergeDrops([patch({ section: "A" }), patch({ project: "p", section: null })])).toEqual({ kind: "patch", args: { section: null, project: "p" } });
    expect(mergeDrops([patch({ section: null, project: "p" }), patch({ section: "B" })])).toEqual({ kind: "patch", args: { section: "B", project: "p" } });
  });

  it("refuses the whole drop when any level refuses", () => {
    expect(mergeDrops([patch({ priority: "high" }), null])).toBeNull();
    expect(mergeDrops([null, patch({ priority: "high" })])).toBeNull();
    expect(mergeDrops([{ kind: "status", to: "done" }, null])).toBeNull();
  });

  it("refuses an empty path", () => {
    expect(mergeDrops([])).toBeNull();
  });

  it("carries the patch on the status plan", () => {
    expect(mergeDrops([{ kind: "status", to: "done" }, patch({ priority: "low" })])).toEqual({ kind: "status", to: "done", args: { priority: "low" } });
    expect(mergeDrops([patch({ priority: "low" }), { kind: "status", to: "progress" }])).toEqual({ kind: "status", to: "progress", args: { priority: "low" } });
    expect(mergeDrops([{ kind: "status", to: "open" }])).toEqual({ kind: "status", to: "open" });
  });

  it("allows at most one status plan", () => {
    expect(mergeDrops([{ kind: "status", to: "done" }, { kind: "status", to: "done" }])).toBeNull();
    expect(mergeDrops([{ kind: "status", to: "done" }, patch({}), { kind: "status", to: "open" }])).toBeNull();
  });

  it("does not mutate the plans it merges", () => {
    const a = patch({ priority: "high" });
    const b = patch({ priority: "low" });
    mergeDrops([a, b]);
    expect(a).toEqual(patch({ priority: "high" }));
  });

  it("dropForPath merges the plans of a task dropped into one group per level", () => {
    const ctx = { now: NOW };
    const t = task("a");
    expect(dropForPath(["priority", "assignee"], ["high", "ana"], t, ctx)).toEqual({ kind: "patch", args: { priority: "high", owner: "ana" } });
    expect(dropForPath(["status", "priority"], ["done", "low"], t, ctx)).toEqual({ kind: "status", to: "done", args: { priority: "low" } });
    expect(dropForPath(["priority", "label"], ["high", "x"], t, ctx)).toBeNull();
    expect(dropForPath(["priority", "default"], ["high", "x"], t, ctx)).toBeNull();
    expect(dropForPath(["priority"], ["high", "x"], t, ctx)).toBeNull();
  });
});
