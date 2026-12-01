/** R35: the sidebar's badges count the same set the Today view renders — archived projects included. */
import { describe, expect, it } from "vitest";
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
const archived = new Set(["p-old"]);

describe("sidebarCounts", () => {
  it("does not count an archived project's task due today, which the Today view hides", () => {
    const tasks = [
      task("t-active", { project: "p-live", due: "2026-11-30" }),
      task("t-archived", { project: "p-old", due: "2026-11-30" }),
    ];
    expect(sidebarCounts(tasks, now, null, "everyone", archived)).toMatchObject({ today: 1, overdue: 0 });
  });

  it("counts the same task when the project is not archived (the negative control)", () => {
    const tasks = [task("t-archived", { project: "p-old", due: "2026-11-30" })];
    expect(sidebarCounts(tasks, now, null, "everyone", new Set())).toMatchObject({ today: 1 });
  });

  it("does not tint Today overdue from an archived project's overdue task", () => {
    const tasks = [
      task("t-active", { project: "p-live", deadline: "2026-11-29" }),
      task("t-archived", { project: "p-old", deadline: "2026-11-27" }),
    ];
    expect(sidebarCounts(tasks, now, null, "everyone", archived)).toMatchObject({ today: 1, overdue: 1 });
  });

  it("keeps a project-less task in the Inbox count whatever is archived", () => {
    const tasks = [task("t-inbox", { due: "2026-11-30" }), task("t-archived", { project: "p-old", due: "2026-11-30" })];
    expect(sidebarCounts(tasks, now, null, "everyone", archived)).toMatchObject({ inbox: 1, today: 1 });
  });
});
