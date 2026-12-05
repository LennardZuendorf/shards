/** R35: the working-set selector — drop views lose archived rows, keep views do not. */
import { describe, expect, it } from "vitest";
import type { Task } from "@/lib/types";
import type { ViewId } from "./ui-contract";
import { archivePolicyFor, workingSetOf } from "./archive";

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

const live = task("t-live", { project: "p-live" });
const archived = task("t-archived", { project: "p-old" });
const loose = task("t-loose");
const tasks = [live, archived, loose];
const projects = [
  { id: "p-live", archived: false },
  { id: "p-old", archived: true },
];

const ids = (view: ViewId) => workingSetOf(tasks, projects, view).tasks.map((t) => t.id);

describe("archivePolicyFor", () => {
  it("drops for today, upcoming, waiting and labels (including the bare badge prefix)", () => {
    for (const v of ["today", "upcoming", "waiting", "label:x", "label:"] as const) {
      expect(archivePolicyFor(v), v).toBe("drop");
    }
  });

  it("keeps for inbox, projects and saved views", () => {
    for (const v of ["inbox", "project:p-old", "view:v1"] as const) {
      expect(archivePolicyFor(v), v).toBe("keep");
    }
  });

  it("falls to drop for an id outside the table", () => {
    expect(archivePolicyFor("trash" as ViewId)).toBe("drop");
    expect(archivePolicyFor("constructor" as ViewId)).toBe("drop");
  });
});

describe("workingSetOf", () => {
  it("omits the archived-project row from drop views", () => {
    for (const v of ["today", "upcoming", "waiting", "label:x"] as const) {
      expect(ids(v), v).toEqual(["t-live", "t-loose"]);
    }
  });

  it("keeps the archived-project row in keep views", () => {
    for (const v of ["inbox", "project:p-old", "view:v1"] as const) {
      expect(ids(v), v).toEqual(["t-live", "t-archived", "t-loose"]);
    }
  });

  it("flags only the archived-project task; a task with no project is never archived", () => {
    const ws = workingSetOf(tasks, projects, "inbox");
    expect(ws.isArchived(archived)).toBe(true);
    expect(ws.isArchived(live)).toBe(false);
    expect(ws.isArchived(loose)).toBe(false);
    expect([...ws.archivedIds]).toEqual(["p-old"]);
  });

  it("is not ready while projects are undefined, and a drop view then returns no rows", () => {
    const drop = workingSetOf(tasks, undefined, "today");
    expect(drop.ready).toBe(false);
    expect(drop.tasks).toEqual([]);
    expect(drop.archivedIds.size).toBe(0);

    const keep = workingSetOf(tasks, undefined, "project:p-old");
    expect(keep.ready).toBe(false);
    expect(keep.tasks.map((t) => t.id)).toEqual(["t-live", "t-archived", "t-loose"]);
  });

  it("is ready once projects load, even when none is archived", () => {
    const ws = workingSetOf(tasks, [], "today");
    expect(ws.ready).toBe(true);
    expect(ws.tasks).toHaveLength(3);
  });

  it("treats undefined tasks as an empty pool", () => {
    expect(workingSetOf(undefined, projects, "today").tasks).toEqual([]);
    expect(workingSetOf(undefined, projects, "inbox").tasks).toEqual([]);
  });

  it("does not mutate its inputs", () => {
    const pool = [...tasks];
    const ws = workingSetOf(pool, projects, "inbox");
    expect(ws.tasks).not.toBe(pool);
    workingSetOf(pool, projects, "today");
    expect(pool).toEqual(tasks);
  });
});
