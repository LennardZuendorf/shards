// @vitest-environment jsdom
/** A half-typed answer survives the queue reordering around it. */
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const asks = (id: string): Task =>
  ({ id, type: "task", title: id, tags: ["needs-input"], status: "claimed", priority: "normal", owner: "claude", claimed_by: "claude", project: null, blocks: [], blocked_by: [], created: null, updated: null }) as Task;

const data = vi.hoisted(() => ({ tasks: [] as unknown[], stamps: {} as Record<string, string> }));

vi.mock("@/lib/hooks", async () => ({
  ...(await import("@/lib/working-set-hooks")).workingSetHooks(
    () => ({ data: data.tasks as Task[], isLoading: false, error: null, refetch: vi.fn() }),
    () => ({ data: [], isLoading: false, error: null }),
  ),
  useMemberMap: () => new Map(),
  useMe: () => "lennard",
}));
vi.mock("@tanstack/react-query", () => ({
  useQueries: ({ queries }: { queries: { queryKey: unknown[] }[] }) =>
    queries.map((q) => {
      const id = String(q.queryKey[2]);
      return { data: { body_sha256: data.stamps[id], body: `## Comments\n\n${data.stamps[id]} — claude\nWhich one?\n` } };
    }),
}));
vi.mock("@/lib/now", () => ({ useNow: () => new Date("2026-11-25T10:00:00Z") }));
vi.mock("@/lib/query", () => ({ qk: { tasks: { detail: (id: string) => ["tasks", "detail", id] } }, invalidateSpaces: vi.fn() }));
vi.mock("@/app/detail", () => ({ useDetail: () => ({ openTask: vi.fn() }) }));
vi.mock("@/components/task/TaskView", () => ({
  TaskView: ({ children }: { children: ReactNode }) => <>{children}</>,
  TaskListSkeleton: () => null,
  TaskQueryError: () => null,
}));

import { WaitingView } from "./WaitingView";

describe("Waiting on me answer draft", () => {
  it("stays on its row when an older wait takes the first place", () => {
    data.tasks = [asks("young")];
    data.stamps = { young: "2026-11-25T09:00:00Z" };
    const host = document.createElement("div");
    document.body.append(host);
    const root = createRoot(host);
    act(() => root.render(<WaitingView />));
    const box = () => host.querySelector<HTMLInputElement>('input[aria-label="Answer young"]');
    act(() => {
      box()!.focus();
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(box(), "half");
      box()!.dispatchEvent(new Event("input", { bubbles: true }));
    });
    data.tasks = [asks("young"), asks("old")];
    data.stamps = { ...data.stamps, old: "2026-11-25T08:00:00Z" };
    act(() => root.render(<WaitingView />));
    expect([...host.querySelectorAll("[data-task-row]")].map((r) => r.getAttribute("data-task-row"))).toEqual(["old", "young"]);
    expect(box()?.value).toBe("half");
    act(() => root.unmount());
    host.remove();
  });
});
