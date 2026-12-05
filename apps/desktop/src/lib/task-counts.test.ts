/** R35: the sidebar's badges count the same set the Today view renders — archived projects included. */
import { describe, expect, it } from "vitest";
import { workingSetOf } from "@/lib/archive";
import type { Task } from "@/lib/types";
import { sidebarCounts } from "./task-counts";

const task = (id: string, over: Partial<Task> = {}): Task => ({
  id,
  type: "task",
  title: `Task ${id}`,
  tags: [],
  owner: null,
  created: "2026-11-01T00:00:00Z",
  updated: "2026-11-01T00:00:00Z",
  status: "open",
  priority: "normal",
  claimed_by: null,
  project: null,
  blocks: [],
  blocked_by: [],
  ...over,
});

const now = new Date(2026, 10, 30, 9, 0, 0);
const projects = [{ id: "p-live" }, { id: "p-old", archived: true }];
/** What `useTaskCounts` passes: the `today` working set. */
const today = (tasks: Task[]) => workingSetOf(tasks, projects, "today").tasks;

describe("sidebarCounts", () => {
  it("does not count an archived project's task due today, which the Today view hides", () => {
    const tasks = [
      task("t-active", { project: "p-live", due: "2026-11-30" }),
      task("t-archived", { project: "p-old", due: "2026-11-30" }),
    ];
    expect(sidebarCounts(today(tasks), now, null, "everyone")).toMatchObject({ today: 1, overdue: 0 });
  });

  it("counts exactly the set it is given: the builder filters nothing (the negative control)", () => {
    const tasks = [task("t-archived", { project: "p-old", due: "2026-11-30" })];
    expect(sidebarCounts(tasks, now, null, "everyone")).toMatchObject({ today: 1 });
    expect(sidebarCounts(today(tasks), now, null, "everyone")).toMatchObject({ today: 0 });
  });

  it("counts an archived-free working set as Today, Waiting on me and the Inbox see it", () => {
    const tasks = [
      task("t-due", { project: "p-live", due: "2026-11-30", owner: "lennard" }),
      task("t-late", { project: "p-live", due: "2026-11-28" }),
      task("t-ask", { project: "p-live", tags: ["needs-input"] }),
      task("t-ask-old", { project: "p-old", tags: ["needs-input"], due: "2026-11-28" }),
      task("t-inbox"),
    ];
    expect(sidebarCounts(today(tasks), now, "lennard", "everyone")).toEqual({ inbox: 1, today: 2, overdue: 1, waiting: 1, open: 4 });
  });

  it("does not tint Today overdue from an archived project's overdue task", () => {
    const tasks = [
      task("t-active", { project: "p-live", deadline: "2026-11-29" }),
      task("t-archived", { project: "p-old", deadline: "2026-11-27" }),
    ];
    expect(sidebarCounts(today(tasks), now, null, "everyone")).toMatchObject({ today: 1, overdue: 1 });
  });

  it("keeps a project-less task in the Inbox count whatever is archived", () => {
    const tasks = [task("t-inbox", { due: "2026-11-30" }), task("t-archived", { project: "p-old", due: "2026-11-30" })];
    expect(sidebarCounts(today(tasks), now, null, "everyone")).toMatchObject({ inbox: 1, today: 1 });
  });
});
