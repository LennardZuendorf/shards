// @vitest-environment jsdom
/** The view's one signal follows the same clock as the rows, so a passing time moves both. */
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";
import { useCarriesOverdue, useSignalSource, useViewSignal } from "./signals";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const task = (id: string, due: string): Task =>
  ({ id, type: "task", title: id, tags: [], status: "open", owner: null, claimed_by: null, blocks: [], blocked_by: [], due }) as unknown as Task;

function Probe({ tasks }: { tasks: Task[] }) {
  useSignalSource(tasks);
  const view = useViewSignal();
  const carries = useCarriesOverdue(tasks[0]);
  return <p>{`${view?.kind ?? "none"}:${view?.count ?? 0}:${carries}`}</p>;
}

afterEach(() => void vi.useRealTimers());

describe("view signal", () => {
  it("counts tasks that become overdue while the list stays open, and mutes each one", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-26T09:59:00"));
    const tasks = [task("a", "2026-12-26T10:00"), task("b", "2026-12-26T10:00")];
    const host = document.createElement("div");
    const root = createRoot(host);
    act(() => root.render(<Probe tasks={tasks} />));
    expect(host.textContent).toBe("none:0:false");
    act(() => void vi.advanceTimersByTime(120_000));
    expect(host.textContent).toBe("overdue:2:false");
    act(() => root.unmount());
  });
});
