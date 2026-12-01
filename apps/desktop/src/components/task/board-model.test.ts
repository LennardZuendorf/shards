import { describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";
import { DEFAULT_VIEW_STATE, type GroupLevel, type SortLevel } from "@/lib/view-state";
import {
  boardAxis,
  boardCaption,
  boardCollapseKey,
  buildBoard,
  isColumnCollapsed,
  layoutSwitchPatch,
  layoutSwitchValue,
  legacyProjectLayout,
  planBoardDrop,
  projectLayoutState,
  runBoardDrop,
  type BoardDrop,
  type BoardDropEffects,
  type BoardInput,
  type BoardModel,
} from "./board-model";

const task = (id: string, over: Partial<Task> = {}): Task => ({
  id,
  type: "task",
  title: `Task ${id}`,
  tags: [],
  owner: "lennard",
  created: "2026-11-01T00:00:00Z",
  updated: "2026-11-01T00:00:00Z",
  status: "open",
  priority: "normal",
  claimed_by: null,
  project: "n-1",
  blocks: [],
  blocked_by: [],
  ...over,
});

const NOW = new Date(2026, 10, 25, 9, 0);

function board(over: { grouping?: GroupLevel[]; sorting?: SortLevel[]; query?: string } & Partial<Omit<BoardInput, "state">> = {}): BoardModel {
  const { grouping = ["default"], sorting = [], query = "", ...rest } = over;
  const tasks = rest.tasks ?? [];
  return buildBoard({
    project: "n-1",
    completed: [],
    sections: [],
    reorderable: true,
    ...rest,
    tasks,
    state: { grouping, sorting, query },
    ctx: { now: NOW, openIds: new Set(tasks.map((t) => t.id)), ...rest.ctx },
  });
}

const cards = (m: BoardModel) => Object.fromEntries(m.columns.map((c) => [c.key, c.nodes.map((n) => n.task.id)]));
const base = (m: BoardModel) => cards(m);
const taskOf = (list: Task[]) => (id: string) => list.find((t) => t.id === id);

describe("ttv/14 board axis: grouping level 0 is the columns", () => {
  it("maps default to section in a project and status elsewhere", () => {
    expect(boardAxis(["default"], true)).toEqual({ dimension: "section", refused: null, ignored: 0 });
    expect(boardAxis(["default"], false)).toEqual({ dimension: "status", refused: null, ignored: 0 });
  });

  it("uses priority, due, assignee, project, status and none as columns", () => {
    for (const d of ["priority", "due", "assignee", "project", "status", "none"] as const) expect(boardAxis([d], true).dimension).toBe(d);
  });

  it("refuses label as a column dimension and falls back with a caption", () => {
    const axis = boardAxis(["label"], true);
    expect(axis).toEqual({ dimension: "section", refused: "label", ignored: 0 });
    expect(boardCaption(axis)).toMatch(/Labels can’t be board columns.*Section/);
  });

  it("counts levels beyond 0 as ignored and says so", () => {
    const axis = boardAxis(["priority", "label", "due"], true);
    expect(axis).toEqual({ dimension: "priority", refused: null, ignored: 2 });
    expect(boardCaption(axis)).toMatch(/only the first grouping level/);
    expect(boardCaption(boardAxis(["section"], true))).toBeNull();
  });
});

describe("ttv/14 board columns per dimension", () => {
  it("section: No section first, empty known sections always present, task sections appended", () => {
    const tasks = [task("a", { section: "Next", order: 2 }), task("b", { order: 1 }), task("c", { section: "Extra" })];
    const m = board({ tasks, sections: ["Next", "Later"] });
    expect(m.columns.map((c) => [c.key, c.title])).toEqual([
      ["", "No section"],
      ["Next", "Next"],
      ["Later", "Later"],
      ["Extra", "Extra"],
    ]);
    expect(cards(m)).toEqual({ "": ["b"], Next: ["a"], Later: [], Extra: ["c"] });
    expect(m.columns.every((c) => c.accepts && c.reorder)).toBe(true);
    expect(m.columns[2]?.addDefaults).toEqual({ project: "n-1", section: "Later" });
    expect(m.columns[0]?.addDefaults).toEqual({ project: "n-1", section: null });
  });

  it("section: hides No section when every task has one, keeps it when there are no sections", () => {
    expect(board({ tasks: [task("a", { section: "Next" })], sections: ["Next"] }).columns.map((c) => c.key)).toEqual(["Next"]);
    expect(board({ tasks: [], sections: [] }).columns.map((c) => c.key)).toEqual([""]);
  });

  it("section: subtasks fold into their parent's card", () => {
    const tasks = [task("p", { section: "Next" }), task("k", { parent: "p" })];
    const m = board({ tasks, sections: ["Next"] });
    expect(cards(m)).toEqual({ Next: ["p"] });
    expect(m.columns[0]?.nodes[0]?.children.map((n) => n.task.id)).toEqual(["k"]);
  });

  it("status: every column present, blocked refuses, Cancelled folded by default, done tail from completed", () => {
    const tasks = [task("o"), task("w", { status: "claimed", claimed_by: "claude" }), task("b", { blocked_by: ["o"] })];
    const completed = [
      task("d1", { status: "done", completed: "2026-11-02T00:00:00Z" }),
      task("d2", { status: "done", completed: "2026-11-03T00:00:00Z" }),
      task("x", { status: "cancelled", updated: "2026-11-04T00:00:00Z" }),
    ];
    const m = board({ tasks, completed, grouping: ["status"] });
    expect(cards(m)).toEqual({ open: ["o"], progress: ["w"], blocked: ["b"], done: ["d2", "d1"], cancelled: ["x"] });
    expect(m.columns.find((c) => c.key === "blocked")).toMatchObject({ accepts: false, emptyText: "Tasks with open blockers" });
    expect(m.columns.filter((c) => c.defaultCollapsed).map((c) => c.key)).toEqual(["cancelled"]);
    expect(m.columns.map((c) => c.addDefaults)).toEqual([{ project: "n-1" }, null, null, null, null]);
    expect(m.columns.every((c) => !c.reorder)).toBe(true);
  });

  it("status: subtasks are their own cards, as before", () => {
    const m = board({ tasks: [task("p"), task("k", { parent: "p" })], grouping: ["status"] });
    expect([...(cards(m).open ?? [])].sort()).toEqual(["k", "p"]);
  });

  it("section and other dimensions ignore completed tasks", () => {
    const m = board({ tasks: [task("a")], completed: [task("d", { status: "done" })], grouping: ["priority"] });
    expect(Object.values(cards(m)).flat()).toEqual(["a"]);
  });

  it("priority: every priority is a column and takes drops", () => {
    const m = board({ tasks: [task("u", { priority: "urgent" }), task("n")], grouping: ["priority"] });
    expect(m.columns.map((c) => c.key)).toEqual(["urgent", "high", "normal", "low"]);
    expect(cards(m)).toEqual({ urgent: ["u"], high: [], normal: ["n"], low: [] });
    expect(m.columns.find((c) => c.key === "high")?.addDefaults).toEqual({ project: "n-1", priority: "high" });
  });

  it("due: overdue refuses drops, today and no date accept", () => {
    const tasks = [task("late", { due: "2026-11-20" }), task("now", { due: "2026-11-25" }), task("none")];
    const m = board({ tasks, grouping: ["due"] });
    const by = Object.fromEntries(m.columns.map((c) => [c.key, c]));
    expect(by.overdue?.accepts).toBe(false);
    expect(by.overdue?.addDefaults).toBeNull();
    expect(by.today?.accepts).toBe(true);
    expect(by.none?.accepts).toBe(true);
    expect(cards(m)).toMatchObject({ overdue: ["late"], today: ["now"], none: ["none"] });
  });

  it("assignee: named owners take drops, Unassigned refuses; no composer default for owner", () => {
    const m = board({ tasks: [task("a", { owner: "claude" }), task("b", { owner: null })], grouping: ["assignee"], ctx: { memberName: (id) => id.toUpperCase() } });
    expect(m.columns.map((c) => [c.key, c.title, c.accepts])).toEqual([
      ["claude", "CLAUDE", true],
      ["", "Unassigned", false],
    ]);
    expect(m.columns[0]?.addDefaults).toBeNull();
  });

  it("none: one column of every card, no in-column order writes", () => {
    const m = board({ tasks: [task("a", { order: 2 }), task("b", { order: 1 })], grouping: ["none"] });
    expect(m.columns.map((c) => [c.key, c.title, c.accepts, c.reorder])).toEqual([["all", "All tasks", true, false]]);
    expect(cards(m).all).toEqual(["b", "a"]);
  });

  it("label at level 0 renders the default columns instead", () => {
    const m = board({ tasks: [task("a", { tags: ["x", "y"], section: "Next" })], sections: ["Next"], grouping: ["label"] });
    expect(m.dimension).toBe("section");
    expect(m.caption).toMatch(/Labels/);
    expect(cards(m)).toEqual({ Next: ["a"] });
  });
});

describe("ttv/14 board cards follow the shared filter and sort", () => {
  const tasks = [
    task("a", { section: "Next", priority: "urgent", due: "2026-11-30", order: 1 }),
    task("b", { section: "Next", priority: "normal", order: 2 }),
    task("c", { section: "Next", priority: "urgent", due: "2026-11-26", order: 3 }),
    task("d", { section: "Later", priority: "normal", order: 4 }),
  ];

  it("the query narrows the cards but keeps every column", () => {
    const m = board({ tasks, sections: ["Next", "Later"], query: "p1" });
    expect(m.filtered).toBe(true);
    expect(cards(m)).toEqual({ Next: ["a", "c"], Later: [] });
  });

  it("v1 filters apply when the query is empty", () => {
    const m = buildBoard({ project: "n-1", reorderable: true, tasks, completed: [], sections: ["Next", "Later"], state: { grouping: ["default"], sorting: [], query: "", filters: { priority: ["urgent"] } }, ctx: { now: NOW } });
    expect(cards(m)).toEqual({ Next: ["a", "c"], Later: [] });
  });

  it("an invalid query keeps every card and reports the error", () => {
    const m = board({ tasks, sections: ["Next", "Later"], query: "(p1" });
    expect(m.queryError).not.toBeNull();
    expect(cards(m).Next).toEqual(["a", "b", "c"]);
  });

  it("a sort orders the cards and turns in-column reorder off", () => {
    const m = board({ tasks, sections: ["Next", "Later"], sorting: [{ by: "due", dir: "asc" }] });
    expect(m.sorted).toBe(true);
    expect(cards(m).Next).toEqual(["c", "a", "b"]);
    expect(m.columns.every((c) => !c.reorder && c.accepts)).toBe(true);
  });

  it("a sort also orders the status board, done included", () => {
    const completed = [task("d1", { status: "done", title: "B", completed: "2026-11-03T00:00:00Z" }), task("d2", { status: "done", title: "A", completed: "2026-11-02T00:00:00Z" })];
    const m = board({ tasks: [], completed, grouping: ["status"], sorting: [{ by: "title", dir: "asc" }] });
    expect(cards(m).done).toEqual(["d2", "d1"]);
  });

  it("the Board-follows-shared-state scenario: filter p1, sorted by due, columns are the sections", () => {
    const m = board({ tasks, sections: ["Next", "Later"], query: "p1", sorting: [{ by: "due", dir: "asc" }] });
    expect(m.columns.map((c) => c.key)).toEqual(["Next", "Later"]);
    expect(cards(m)).toEqual({ Next: ["c", "a"], Later: [] });
  });
});

describe("ttv/14 board drop planning", () => {
  const next = [task("a", { section: "Next", order: 1000 }), task("b", { section: "Next", order: 2000 })];
  const later = [task("c", { section: "Later", order: 3000 })];
  const all = [...next, ...later];

  it("section move writes {section} plus planReorder, with no toast", () => {
    const m = board({ tasks: all, sections: ["Next", "Later"] });
    const drop = planBoardDrop({ model: m, task: next[0] as Task, from: "Next", to: "Later", ids: ["a", "c"], base: base(m), taskOf: taskOf(all), ctx: {} });
    expect(drop.kind).toBe("patch");
    if (drop.kind !== "patch") return;
    expect(drop.toast).toBeNull();
    const a = drop.items.find((i) => i.task.id === "a");
    expect(a?.args.section).toBe("Later");
    expect(typeof a?.args.order).toBe("number");
    expect((a?.args.order ?? 0) < 3000).toBe(true);
  });

  it("section move to No section writes section null", () => {
    const m = board({ tasks: [...all, task("z")], sections: ["Next", "Later"] });
    const drop = planBoardDrop({ model: m, task: later[0] as Task, from: "Later", to: "", ids: ["z", "c"], base: base(m), taskOf: taskOf(all), ctx: {} });
    expect(drop.kind === "patch" && drop.items.find((i) => i.task.id === "c")?.args.section).toBeNull();
  });

  it("in-column reorder writes order only; an unchanged position writes nothing", () => {
    const m = board({ tasks: all, sections: ["Next", "Later"] });
    const moved = planBoardDrop({ model: m, task: next[0] as Task, from: "Next", to: "Next", ids: ["b", "a"], base: base(m), taskOf: taskOf(all), ctx: {} });
    expect(moved.kind === "patch" && moved.items.map((i) => Object.keys(i.args))).toEqual([["order"]]);
    expect(planBoardDrop({ model: m, task: next[0] as Task, from: "Next", to: "Next", ids: ["a", "b"], base: base(m), taskOf: taskOf(all), ctx: {} })).toEqual({ kind: "none" });
  });

  it("a sort refuses in-column reorder but a cross-column move still writes its field only", () => {
    const m = board({ tasks: all, sections: ["Next", "Later"], sorting: [{ by: "title", dir: "asc" }] });
    expect(planBoardDrop({ model: m, task: next[0] as Task, from: "Next", to: "Next", ids: ["b", "a"], base: base(m), taskOf: taskOf(all), ctx: {} })).toEqual({ kind: "none" });
    const cross = planBoardDrop({ model: m, task: next[0] as Task, from: "Next", to: "Later", ids: ["a", "c"], base: base(m), taskOf: taskOf(all), ctx: {} });
    expect(cross).toEqual({ kind: "patch", items: [{ task: next[0], args: { section: "Later" } }], toast: null });
  });

  it.each([
    ["open → progress claims", task("t"), "open", "progress", "claim"],
    ["progress → open releases", task("t", { status: "claimed", claimed_by: "claude" }), "progress", "open", "release"],
    ["open → done completes", task("t"), "open", "done", "complete"],
    ["open → cancelled cancels", task("t"), "open", "cancelled", "cancel"],
    ["done → open reopens", task("t", { status: "done" }), "done", "open", "reopen"],
    ["done → progress reopens and claims", task("t", { status: "done" }), "done", "progress", "reopen-claim"],
    ["cancelled → done reopens and completes", task("t", { status: "cancelled" }), "cancelled", "done", "reopen-complete"],
    ["done → cancelled reopens and cancels", task("t", { status: "done" }), "done", "cancelled", "reopen-cancel"],
  ] as const)("status: %s", (_name, t, from, to, action) => {
    const m = board({ tasks: [t], grouping: ["status"] });
    expect(planBoardDrop({ model: m, task: t, from, to, ids: ["t"], base: base(m), taskOf: () => t, ctx: {} })).toEqual({ kind: "status", action });
  });

  it("status: blocked refuses, a same-column drop does nothing", () => {
    const t = task("t");
    const m = board({ tasks: [t], grouping: ["status"] });
    expect(planBoardDrop({ model: m, task: t, from: "open", to: "blocked", ids: ["t"], base: base(m), taskOf: () => t, ctx: {} })).toEqual({ kind: "none" });
    expect(planBoardDrop({ model: m, task: t, from: "open", to: "open", ids: ["t"], base: base(m), taskOf: () => t, ctx: {} })).toEqual({ kind: "none" });
  });

  it("priority: the dimension's DropPlan with a Moved toast and an Undo", () => {
    const t = task("t", { priority: "normal", order: 1 });
    const m = board({ tasks: [t], grouping: ["priority"] });
    const drop = planBoardDrop({ model: m, task: t, from: "normal", to: "high", ids: ["t"], base: base(m), taskOf: () => t, ctx: {} });
    expect(drop).toMatchObject({ kind: "patch", toast: { text: "Moved to High", undo: { priority: "normal" } } });
    expect(drop.kind === "patch" && drop.items[0]?.args.priority).toBe("high");
  });

  it("due: a drop on Today keeps the time of day, overdue refuses", () => {
    const t = task("t", { due: "2026-11-28T15:30" });
    const m = board({ tasks: [t], grouping: ["due"] });
    const drop = planBoardDrop({ model: m, task: t, from: "later", to: "today", ids: ["t"], base: base(m), taskOf: () => t, ctx: { now: NOW } });
    expect(drop.kind === "patch" && drop.items[0]?.args.due).toBe("2026-11-25T15:30");
    expect(drop.kind === "patch" && drop.toast?.undo).toEqual({ due: "2026-11-28T15:30" });
    const late = task("l", { due: "2026-11-20" });
    const m2 = board({ tasks: [late, t], grouping: ["due"] });
    expect(planBoardDrop({ model: m2, task: t, from: "week", to: "overdue", ids: ["l", "t"], base: base(m2), taskOf: taskOf([late, t]), ctx: { now: NOW } })).toEqual({ kind: "none" });
  });

  it("assignee: writes owner; Unassigned refuses", () => {
    const a = task("a", { owner: "claude" });
    const b = task("b", { owner: "lennard" });
    const m = board({ tasks: [a, b], grouping: ["assignee"] });
    const drop = planBoardDrop({ model: m, task: a, from: "claude", to: "lennard", ids: ["b", "a"], base: base(m), taskOf: taskOf([a, b]), ctx: {} });
    expect(drop).toMatchObject({ kind: "patch", toast: { text: "Moved to lennard", undo: { owner: "claude" } } });
    const m2 = board({ tasks: [a, task("u", { owner: null })], grouping: ["assignee"] });
    expect(planBoardDrop({ model: m2, task: a, from: "claude", to: "", ids: ["u", "a"], base: base(m2), taskOf: () => a, ctx: {} })).toEqual({ kind: "none" });
  });
});

describe("ttv/14 board drop effects", () => {
  function effects(me: string | null = "lennard") {
    const calls: string[] = [];
    const fx: BoardDropEffects = {
      actions: {
        me,
        complete: vi.fn(() => calls.push("complete")),
        cancel: vi.fn((t: Task, before?: Task) => calls.push(`cancel:${t.status}:${before?.status ?? "-"}`)),
        claim: vi.fn(() => calls.push("claim")),
        release: vi.fn(() => calls.push("release")),
        reopen: vi.fn(() => calls.push("reopen")),
        reopenAndClaim: vi.fn(async () => void calls.push("reopenAndClaim")),
      },
      completeAnimated: vi.fn((t: Task) => void calls.push(`animate:${t.status}`)),
      takeBack: vi.fn(({ task: t }) => void calls.push(`takeBack:${t.claimed_by}`)),
      reopen: vi.fn(async (id: string) => void calls.push(`reopenTask:${id}`)),
      patch: vi.fn((_items, onSuccess) => {
        calls.push("patch");
        onSuccess?.();
      }),
      update: vi.fn(async () => undefined),
      beforeDrop: vi.fn(() => void calls.push("before")),
      info: vi.fn((m: string) => void calls.push(`info:${m}`)),
      error: vi.fn(),
      success: vi.fn((m: string) => void calls.push(`success:${m}`)),
      undoToast: vi.fn((m: string) => void calls.push(`undo:${m}`)),
    };
    return { fx, calls };
  }
  const run = async (drop: BoardDrop, t: Task, me?: string | null) => {
    const { fx, calls } = effects(me);
    runBoardDrop(drop, t, fx);
    await Promise.resolve();
    await Promise.resolve();
    return { fx, calls };
  };

  it("release of the operator's own claim runs at once; another holder asks to take back", async () => {
    expect((await run({ kind: "status", action: "release" }, task("t", { status: "claimed", claimed_by: "lennard" }))).calls).toEqual(["release"]);
    const { calls, fx } = await run({ kind: "status", action: "release" }, task("t", { status: "claimed", claimed_by: "claude" }));
    expect(calls).toEqual(["takeBack:claude"]);
    (fx.takeBack as ReturnType<typeof vi.fn>).mock.calls[0]?.[0].run();
    expect(fx.actions.release).toHaveBeenCalled();
  });

  it("complete animates, claim, cancel, reopen and reopen-claim call their actions", async () => {
    expect((await run({ kind: "status", action: "complete" }, task("t"))).calls).toEqual(["animate:open"]);
    expect((await run({ kind: "status", action: "claim" }, task("t"))).calls).toEqual(["claim"]);
    expect((await run({ kind: "status", action: "cancel" }, task("t"))).calls).toEqual(["cancel:open:-"]);
    expect((await run({ kind: "status", action: "reopen" }, task("t", { status: "done" }))).calls).toEqual(["reopen"]);
    expect((await run({ kind: "status", action: "reopen-claim" }, task("t", { status: "done" }))).calls).toEqual(["reopenAndClaim"]);
  });

  it("reopen-complete and reopen-cancel reopen first, then act on the reopened task", async () => {
    expect((await run({ kind: "status", action: "reopen-complete" }, task("t", { status: "cancelled" }))).calls).toEqual(["reopenTask:t", "animate:open"]);
    expect((await run({ kind: "status", action: "reopen-cancel" }, task("t", { status: "done" }))).calls).toEqual(["reopenTask:t", "cancel:open:done"]);
  });

  it("refuse-blocked explains where blocked comes from", async () => {
    expect((await run({ kind: "status", action: "refuse-blocked" }, task("t"))).calls).toEqual(["info:Blocked comes from open blockers — add one in the task’s details."]);
  });

  it("a patch pins the section order first, then writes, then offers Undo", async () => {
    const t = task("t", { priority: "normal" });
    const { calls, fx } = await run({ kind: "patch", items: [{ task: t, args: { priority: "high" } }], toast: { text: "Moved to High", undo: { priority: "normal" } } }, t);
    expect(calls).toEqual(["before", "patch", "undo:Moved to High"]);
    await (fx.undoToast as ReturnType<typeof vi.fn>).mock.calls[0]?.[1]();
    expect(fx.update).toHaveBeenCalledWith(t, { priority: "normal" });
  });

  it("a patch with no inverse gets a plain toast, a section move none", async () => {
    const t = task("t");
    expect((await run({ kind: "patch", items: [{ task: t, args: { owner: "x" } }], toast: { text: "Moved to x", undo: null } }, t)).calls).toEqual(["before", "patch", "success:Moved to x"]);
    expect((await run({ kind: "patch", items: [{ task: t, args: { section: "Next" } }], toast: null }, t)).calls).toEqual(["before", "patch"]);
    expect((await run({ kind: "none" }, t)).calls).toEqual([]);
  });
});

describe("ttv/14 collapsed columns keep their storage keys", () => {
  it("section and status keep shards.board.<project>.<mode>.collapsed", () => {
    expect(boardCollapseKey("n-1", "section")).toBe("shards.board.n-1.section.collapsed");
    expect(boardCollapseKey("n-1", "status")).toBe("shards.board.n-1.status.collapsed");
  });

  it("a toggle flips the column away from its default", () => {
    expect(isColumnCollapsed(new Set(), { key: "cancelled", defaultCollapsed: true })).toBe(true);
    expect(isColumnCollapsed(new Set(["cancelled"]), { key: "cancelled", defaultCollapsed: true })).toBe(false);
    expect(isColumnCollapsed(new Set(["Next"]), { key: "Next", defaultCollapsed: false })).toBe(true);
  });
});

describe("ttv/14 project layout: v2 state, legacy seed and dual-write", () => {
  const v2 = { ...DEFAULT_VIEW_STATE, layout: "board" as const, grouping: ["priority" as const] };

  it("a stored v2 state owns layout and grouping, whatever the legacy key says", () => {
    expect(projectLayoutState({ v: 2 }, "board-status", v2)).toEqual({ layout: "board", grouping: ["priority"], seeded: false });
  });

  it("without v2 state the legacy key seeds the board", () => {
    expect(projectLayoutState(null, "board-section", DEFAULT_VIEW_STATE)).toEqual({ layout: "board", grouping: ["section"], seeded: true });
    expect(projectLayoutState(null, "board-status", DEFAULT_VIEW_STATE)).toEqual({ layout: "board", grouping: ["status"], seeded: true });
    expect(projectLayoutState({ group: "due" }, "board-status", { layout: "list", grouping: ["default"] })).toEqual({ layout: "board", grouping: ["status"], seeded: true });
    expect(projectLayoutState(null, "list", DEFAULT_VIEW_STATE)).toEqual({ layout: "list", grouping: ["default"], seeded: false });
    expect(projectLayoutState(null, "garbage", DEFAULT_VIEW_STATE).seeded).toBe(false);
  });

  it("the legacy mirror and the switch value follow the board's columns", () => {
    expect(legacyProjectLayout("list", ["status"])).toBe("list");
    expect(legacyProjectLayout("table", ["default"])).toBe("list");
    expect(legacyProjectLayout("board", ["default"])).toBe("board-section");
    expect(legacyProjectLayout("board", ["status", "priority"])).toBe("board-status");
    expect(legacyProjectLayout("board", ["priority"])).toBeNull();
    expect(layoutSwitchValue("board", ["priority"])).toBe("");
    expect(layoutSwitchValue("board", ["status"])).toBe("board-status");
    expect(layoutSwitchValue("list", ["status"])).toBe("list");
  });

  it("the switch replaces level 0 only, and keeps a project's default sections", () => {
    expect(layoutSwitchPatch("board-section", ["default"])).toEqual({ layout: "board", grouping: ["default"] });
    expect(layoutSwitchPatch("board-status", ["default"])).toEqual({ layout: "board", grouping: ["status"] });
    expect(layoutSwitchPatch("board-section", ["status", "priority"])).toEqual({ layout: "board", grouping: ["section", "priority"] });
    expect(layoutSwitchPatch("board-section", ["label"])).toEqual({ layout: "board", grouping: ["section"] });
    expect(layoutSwitchPatch("list", ["status"])).toEqual({ layout: "list", grouping: ["status"] });
  });
});

describe("review-fix board manual order", () => {
  const mk = (id: string, priority: Task["priority"], over: Partial<Task> = {}) => task(id, { priority, project: `p-${id}`, ...over });
  const pool = [mk("a", "normal"), mk("b", "normal"), mk("c", "high"), mk("d", "normal", { order: 5 })];
  const writes = (d: BoardDrop) => (d.kind === "patch" ? d.items.map((i) => [i.task.id, Object.keys(i.args)]) : []);

  it("a non-reorderable priority board (Today, Label, saved view) never writes order in a column", () => {
    const m = board({ project: null, reorderable: false, tasks: pool, grouping: ["priority"] });
    expect(m.columns.every((c) => !c.reorder)).toBe(true);
    const drop = planBoardDrop({ model: m, task: pool[0] as Task, from: "normal", to: "normal", ids: ["b", "a", "d"], base: base(m), taskOf: taskOf(pool), ctx: {} });
    expect(drop).toEqual({ kind: "none" });
  });

  it("a cross-column drop writes the dimension's field only and Undo restores exactly that", () => {
    const m = board({ project: null, reorderable: false, tasks: pool, grouping: ["priority"] });
    const drop = planBoardDrop({ model: m, task: pool[0] as Task, from: "normal", to: "high", ids: ["c", "a"], base: base(m), taskOf: taskOf(pool), ctx: {} });
    expect(writes(drop)).toEqual([["a", ["priority"]]]);
    expect(drop.kind === "patch" && drop.toast?.undo).toEqual({ priority: "normal" });
  });

  it("a project board on a non-section dimension never reorders either", () => {
    const m = board({ tasks: pool, grouping: ["priority"] });
    expect(m.columns.every((c) => !c.reorder)).toBe(true);
    const drop = planBoardDrop({ model: m, task: pool[0] as Task, from: "normal", to: "high", ids: ["c", "a"], base: base(m), taskOf: taskOf(pool), ctx: {} });
    expect(writes(drop)).toEqual([["a", ["priority"]]]);
  });

  it("a section board that does not deliver manual order does not reorder", () => {
    const tasks = [task("a", { section: "Next" }), task("b", { section: "Next" })];
    const m = board({ reorderable: false, tasks, sections: ["Next", "Later"] });
    expect(m.columns.every((c) => !c.reorder)).toBe(true);
    expect(planBoardDrop({ model: m, task: tasks[0] as Task, from: "Next", to: "Next", ids: ["b", "a"], base: base(m), taskOf: taskOf(tasks), ctx: {} })).toEqual({ kind: "none" });
  });

  it("a project section board still reorders and a cross-column move renumbers the destination", () => {
    const tasks = [task("a", { section: "Next", order: 1000 }), task("b", { section: "Next", order: 2000 }), task("c", { section: "Later" })];
    const m = board({ tasks, sections: ["Next", "Later"] });
    expect(m.columns.every((c) => c.reorder)).toBe(true);
    const inColumn = planBoardDrop({ model: m, task: tasks[0] as Task, from: "Next", to: "Next", ids: ["b", "a"], base: base(m), taskOf: taskOf(tasks), ctx: {} });
    expect(writes(inColumn)).toEqual([["a", ["order"]]]);
    const cross = planBoardDrop({ model: m, task: tasks[0] as Task, from: "Next", to: "Later", ids: ["c", "a"], base: base(m), taskOf: taskOf(tasks), ctx: {} });
    expect(cross.kind === "patch" && cross.items.some((i) => i.task.id === "a" && i.args.section === "Later")).toBe(true);
  });
});

describe("re-review project layout seed: the legacy board key is level 0, a stored v1 grouping follows it", () => {
  const v1 = (grouping: GroupLevel[]) => ({ layout: "list" as const, grouping });
  const seed = (legacy: string, group: string, grouping: GroupLevel[]) => projectLayoutState({ group }, legacy, v1(grouping)).grouping;

  it("every legacy board value x v1 grouping combination", () => {
    const cases: [string, string, GroupLevel[], GroupLevel[]][] = [
      ["board-status", "default", ["default"], ["status"]],
      ["board-status", "none", ["none"], ["status"]],
      ["board-status", "label", ["label"], ["status", "label"]],
      ["board-status", "priority", ["priority"], ["status", "priority"]],
      ["board-status", "section", ["section"], ["status", "section"]],
      ["board-status", "due", ["due"], ["status", "due"]],
      ["board-section", "default", ["default"], ["section"]],
      ["board-section", "none", ["none"], ["section"]],
      ["board-section", "label", ["label"], ["section", "label"]],
      ["board-section", "priority", ["priority"], ["section", "priority"]],
      ["board-section", "section", ["section"], ["section"]],
      ["board-section", "due", ["due"], ["section", "due"]],
    ];
    for (const [legacy, group, grouping, want] of cases) {
      expect(projectLayoutState({ group }, legacy, v1(grouping)), `${legacy} x ${group}`).toEqual({ layout: "board", grouping: want, seeded: true });
    }
  });

  it("a stored multi-level v1 grouping keeps its levels after the column, once each, at most three", () => {
    expect(seed("board-status", "x", ["priority", "label"])).toEqual(["status", "priority", "label"]);
    expect(seed("board-status", "x", ["section", "status", "priority"])).toEqual(["status", "section", "priority"]);
    expect(seed("board-section", "x", ["section", "priority", "label"])).toEqual(["section", "priority", "label"]);
    expect(seed("board-section", "x", ["due", "section", "priority"])).toEqual(["section", "due", "priority"]);
    expect(seed("board-status", "x", ["due", "priority", "label"])).toEqual(["status", "due", "priority"]);
  });

  it("the seeded state's mirror never turns a status legacy key into anything else", () => {
    for (const group of ["default", "none", "label", "priority", "section", "due"] as const) {
      const { layout, grouping } = projectLayoutState({ group }, "board-status", v1([group]));
      expect(legacyProjectLayout(layout, grouping), group).toBe("board-status");
    }
    for (const group of ["default", "none", "label", "priority", "section", "due"] as const) {
      const { layout, grouping } = projectLayoutState({ group }, "board-section", v1([group]));
      expect(legacyProjectLayout(layout, grouping), group).toBe("board-section");
    }
  });

  it("a status seed keeps the status axis: no refused label, completed tasks are fetched", () => {
    const { grouping } = projectLayoutState({ group: "label" }, "board-status", v1(["label"]));
    expect(boardAxis(grouping, true)).toEqual({ dimension: "status", refused: null, ignored: 1 });
  });

  it("a list-only or unknown legacy key never touches the v1 grouping", () => {
    expect(projectLayoutState({ group: "priority" }, "list", v1(["priority"]))).toEqual({ layout: "list", grouping: ["priority"], seeded: false });
    expect(projectLayoutState({ group: "label" }, "garbage", v1(["label"]))).toEqual({ layout: "list", grouping: ["label"], seeded: false });
  });

  it("the mirror leaves the legacy key alone when level 0 is another dimension", () => {
    expect(legacyProjectLayout("board", ["label"])).toBeNull();
    expect(legacyProjectLayout("board", ["priority"])).toBeNull();
    expect(legacyProjectLayout("board", ["none"])).toBeNull();
    expect(legacyProjectLayout("board", ["default"])).toBe("board-section");
    expect(legacyProjectLayout("board", ["section", "label"])).toBe("board-section");
    expect(legacyProjectLayout("board", ["status", "label"])).toBe("board-status");
    expect(legacyProjectLayout("table", ["label"])).toBe("list");
  });
});
