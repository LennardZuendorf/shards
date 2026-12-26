// @vitest-environment jsdom
/** The view's one signal follows the same clock as the rows, so a passing time moves both. */
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";
import { useCarriedSignal, useSignalSource, useViewSignal } from "./signals";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const task = (id: string, due: string): Task =>
  ({ id, type: "task", title: id, tags: [], status: "open", owner: null, claimed_by: null, blocks: [], blocked_by: [], due }) as unknown as Task;

function Probe({ tasks }: { tasks: Task[] }) {
  useSignalSource(tasks);
  const view = useViewSignal();
  const carries = useCarriedSignal(tasks[0]) !== null;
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

  it("gives the carnelian to the one task that asks, and to none of two", () => {
    const asks = (id: string) => ({ ...task(id, "2099-01-01"), tags: ["needs-input"] });
    const host = document.createElement("div");
    const root = createRoot(host);
    const one = [asks("a")];
    act(() => root.render(<Probe tasks={one} />));
    expect(host.textContent).toBe("needs-you:1:true");
    const two = [asks("a"), asks("b")];
    act(() => root.render(<Probe tasks={two} />));
    expect(host.textContent).toBe("needs-you:2:false");
    act(() => root.unmount());
  });
});
