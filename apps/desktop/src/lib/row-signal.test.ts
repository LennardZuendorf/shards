import { describe, expect, it } from "vitest";
import { rowSignal, signalSummary, viewSignal } from "./row-signal";
import type { Task } from "./types";

const now = new Date("2026-12-26T12:00:00");
const task = (id: string, over: Partial<Task> = {}): Task =>
  ({ id, type: "task", title: id, tags: [], status: "open", owner: null, claimed_by: null, blocks: [], blocked_by: [], ...over }) as Task;

describe("one signal per view", () => {
  const late = task("late", { due: "2026-12-20" });
  const asks = task("asks", { tags: ["needs-input"], due: "2026-12-20" });

  it("ranks needs-you over error over overdue", () => {
    expect(rowSignal(asks, now)).toBe("needs-you");
    expect(rowSignal(task("e", { tags: ["agent-error"] }), now)).toBe("error");
    expect(rowSignal(late, now)).toBe("overdue");
    expect(rowSignal(task("d", { status: "done", due: "2026-12-20" }), now)).toBeNull();
    expect(viewSignal([late, asks], now)).toEqual({ kind: "needs-you", count: 1 });
  });

  it("counts each task once and words the section label", () => {
    const view = viewSignal([late, late, task("late2", { deadline: "2026-12-01" })], now);
    expect(view).toEqual({ kind: "overdue", count: 2 });
    expect(signalSummary(view!)).toBe("2 overdue");
  });
});
