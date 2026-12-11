import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import { patchTaskCaches, qk } from "./query";
import type { Task } from "./types";

function task(id: string, extra: Partial<Task> = {}): Task {
  return { id, title: id, status: "open", priority: "normal", tags: [], blocked_by: [], blocks: [], ...extra } as Task;
}

describe("optimistic readiness snapshots", () => {
  it("updates a claimed task while keeping filtered-out blockers authoritative", async () => {
    const client = new QueryClient();
    const blocked = task("blocked", { available_ready: false, effective_blockers: ["outside"], blocked_by_unsatisfied: ["outside"] });
    const ready = task("ready", { available_ready: true, effective_blockers: [], blocked_by_unsatisfied: [] });
    const key = qk.tasks.list();
    client.setQueryData(key, [blocked, ready]);
    await patchTaskCaches(client, "ready", (t) => ({ ...t, status: "claimed", claimed_by: "agent" }));
    expect(client.getQueryData<Task[]>(key)?.[1].available_ready).toBe(false);
    await patchTaskCaches(client, "ready", (t) => ({ ...t, status: "open", claimed_by: null }));
    expect(client.getQueryData<Task[]>(key)?.[1].available_ready).toBe(false);
    await patchTaskCaches(client, "blocked", (t) => ({ ...t, status: "claimed", claimed_by: "agent" }));
    await patchTaskCaches(client, "blocked", (t) => ({ ...t, status: "open", claimed_by: null }));
    expect(client.getQueryData<Task[]>(key)?.[0].available_ready).toBe(false);
  });

  it("preserves recurring and dependent snapshots until authoritative refetch", async () => {
    const client = new QueryClient();
    const blocker = task("blocker", { available_ready: true, effective_blockers: [], blocked_by_unsatisfied: [] });
    const dependent = task("dependent", { available_ready: false, effective_blockers: ["blocker", "outside"], blocked_by_unsatisfied: ["blocker", "outside"] });
    const key = qk.tasks.list();
    client.setQueryData(key, [blocker, dependent]);
    await patchTaskCaches(client, "blocker", (t) => ({ ...t, recur: "FREQ=DAILY", due: "2099-01-01" }));
    expect(client.getQueryData<Task[]>(key)?.[0].available_ready).toBe(true);
    await patchTaskCaches(client, "blocker", (t) => ({ ...t, status: "done" }));
    expect(client.getQueryData<Task[]>(key)?.[1]).toEqual(dependent);
  });
});
