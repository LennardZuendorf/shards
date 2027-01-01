import { describe, expect, it } from "vitest";
import { workingSetOf } from "@/lib/archive";
import { DEFAULT_VIEW_OPTIONS, type ViewId } from "@/lib/ui-contract";
import type { Task } from "@/lib/types";
import { applyViewOptions } from "@/lib/view-options";
import {
  labelGroups,
  labelViewTasks,
  sectionGroups,
  todayGroups,
  todaySets,
  upcomingRange,
  upcomingGroups,
} from "./group-specs";
import type { TaskGroupSpec } from "./TaskList";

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

/** Group keys and the ids in each group, in shown order (roots sorted by the group's compare). */
const shape = (groups: TaskGroupSpec[]) => groups.map((g) => [g.key, [...g.tasks].sort(g.compare).map((t) => t.id)]);

const ALL = [
  task("o2", { due: "2026-10-13", priority: "high" }),
  task("o1", { due: "2026-10-13", priority: "urgent" }),
  task("t1", { due: "2026-10-15T09:00" }),
  task("t2", { due: "2026-10-15", owner: "claude" }),
  task("u1", { due: "2026-10-17", tags: ["admin"], project: "p2" }),
  task("u2", { due: "2026-11-30", tags: ["admin"] }),
  task("n1", { project: "p1", section: "Next", order: 2, tags: ["admin"] }),
  task("n2", { project: "p1", order: 1 }),
  task("n3", { project: "p1", section: "Later", order: 3 }),
  task("d1", { status: "done" }),
];

describe("delivered groupings (snapshot of group keys per view)", () => {
  it("Today: Overdue then Today, Mine hides delegated work", () => {
    const sets = todaySets(ALL, NOW, "mine", "lennard");
    expect(shape(todayGroups(sets, NOW))).toEqual([
      ["overdue", ["o1", "o2"]],
      ["today", ["t1"]],
    ]);
    expect(sets.others.map((t) => t.id)).toEqual(["t2"]);
  });

  it("Upcoming: Overdue, one group per day from today, then Later", () => {
    const days = upcomingRange("2026-10-15", 0);
    expect(days).toHaveLength(14);
    const g = upcomingGroups(ALL, days, "everyone", null, NOW);
    const s = shape(g.groups);
    expect(s[0]).toEqual(["overdue", ["o1", "o2"]]);
    expect(s[1]).toEqual(["day:2026-10-15", ["t1", "t2"]]);
    expect(s[3]).toEqual(["day:2026-10-17", ["u1"]]);
    expect(s.map((x) => x[0]).slice(1, 15)).toEqual(days.map((d) => `day:${d.key}`));
    expect(s[15]).toEqual(["later", ["u2"]]);
    expect(s).toHaveLength(16);
  });

  it("runs the day range to the end of the strip's week, so the week start moves it (R38)", () => {
    // From Thursday 2026-10-15 two weeks out, a Sunday week ends 10-31 and a Monday week 11-01.
    expect(upcomingRange("2026-10-15", 2, 0).at(-1)?.key).toBe("2026-10-31");
    expect(upcomingRange("2026-10-15", 2, 1).at(-1)?.key).toBe("2026-11-01");
    expect(upcomingRange("2026-10-15", 2, 0)).toHaveLength(17);
    expect(upcomingRange("2026-10-15", 2, 1)).toHaveLength(18);
  });

  it("Label: grouped by project, Inbox first, then sidebar order", () => {
    const tasks = ALL.filter((t) => t.tags.includes("admin"));
    expect(shape(labelGroups(tasks, ["p1", "p2"], (id) => id ?? "Inbox", "admin"))).toEqual([
      ["p:", ["u2"]],
      ["p:p1", ["n1"]],
      ["p:p2", ["u1"]],
    ]);
  });

  it("Project and Inbox: unsectioned head, then known sections, manual order", () => {
    const tasks = ALL.filter((t) => t.project === "p1");
    expect(shape(sectionGroups(tasks, ["Next", "Later", "Empty"], "p1", null))).toEqual([
      ["s:", ["n2"]],
      ["s:Next", ["n1"]],
      ["s:Later", ["n3"]],
      ["s:Empty", []],
    ]);
  });

  it("default options return every view's delivered groups unchanged", () => {
    const sets = todaySets(ALL, NOW, "everyone", null);
    const views = [
      todayGroups(sets, NOW),
      upcomingGroups(ALL, upcomingRange("2026-10-15", 0), "everyone", null, NOW).groups,
      labelGroups(ALL, ["p1"], (id) => id ?? "Inbox", "admin"),
      sectionGroups(ALL.filter((t) => t.project === "p1"), ["Next"], "p1", [task("d1", { status: "done" })]),
    ];
    for (const groups of views) expect(applyViewOptions(groups, DEFAULT_VIEW_OPTIONS, { now: NOW })).toBe(groups);
  });

  it("marks the completed tail as fixed so view options leave it alone", () => {
    const g = sectionGroups([task("a", { project: "p1" })], [], "p1", [task("d1", { status: "done" })]);
    expect(g.at(-1)).toMatchObject({ key: "completed", fixed: true });
  });
});

// The archive contract itself is `lib/archive.test.ts`; here the builders run over the set
// `useWorkingSet` hands the view, and filter nothing on their own.
describe("builders over the working set (R35)", () => {
  const projects = [
    { id: "old", archived: true },
    { id: "live", archived: false },
    { id: "plain" },
  ];
  const ws = (tasks: Task[], view: ViewId) => workingSetOf(tasks, projects, view).tasks;

  const due = [
    task("arch", { due: "2026-10-15", project: "old" }),
    task("live", { due: "2026-10-15", project: "live" }),
    task("none", { due: "2026-10-15" }),
  ];

  it("Today shows its working set: archived projects' tasks never reach it", () => {
    expect(todaySets(ws(due, "today"), NOW, "everyone", null).today.map((t) => t.id)).toEqual(["live", "none"]);
    // The builder filters nothing: the caller's set decides.
    expect(todaySets(due, NOW, "everyone", null).today.map((t) => t.id)).toEqual(["arch", "live", "none"]);
  });

  it("Upcoming shows its working set: archived projects' tasks never reach it", () => {
    const days = upcomingRange("2026-10-15", 0);
    const shown = (tasks: Task[]) => upcomingGroups(tasks, days, "everyone", null, NOW).groups.flatMap((g) => g.tasks.map((t) => t.id));
    expect(shown(ws(due, "upcoming"))).toEqual(["live", "none"]);
    expect(shown(due)).toEqual(["arch", "live", "none"]);
  });

  const tagged = [
    task("arch", { tags: ["admin"], project: "old" }),
    task("live", { tags: ["admin"], project: "live" }),
    task("none", { tags: ["admin"] }),
  ];

  it("Label groups its working set: an archived project gets no group", () => {
    const order = ["old", "live"];
    const title = (id: string | null) => id ?? "Inbox";
    expect(shape(labelGroups(ws(tagged, "label:admin"), order, title, "admin"))).toEqual([
      ["p:", ["none"]],
      ["p:live", ["live"]],
    ]);
    expect(shape(labelGroups(tagged, order, title, "admin"))).toEqual([
      ["p:", ["none"]],
      ["p:old", ["arch"]],
      ["p:live", ["live"]],
    ]);
  });

  it("Label view's list is the label's open tasks in the set it is given", () => {
    const pool = [...tagged, task("other", { tags: ["ops"] }), task("done", { tags: ["admin"], status: "done" })];
    expect(labelViewTasks(ws(pool, "label:admin"), "admin").map((t) => t.id)).toEqual(["live", "none"]);
    expect(labelViewTasks(pool, "admin").map((t) => t.id)).toEqual(["arch", "live", "none"]);
  });
});
