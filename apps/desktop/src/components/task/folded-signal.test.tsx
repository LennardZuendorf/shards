// @vitest-environment jsdom
/** A folded group draws no row, so its tasks cannot take the view's one signal. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

vi.mock("@/lib/hooks", () => ({ useMe: () => "lennard", useMemberMap: () => new Map(), useTasks: () => ({ data: [] }), useProjects: () => ({ data: [] }) }));
vi.mock("@/app/detail", () => ({ openTask: vi.fn(), closeDetail: vi.fn(), useDetail: () => ({ isOpen: () => false, target: null }) }));
vi.mock("./TaskMenu", () => ({ TaskMenuItems: () => null, default: () => null }));
vi.mock("./TaskComposer", () => ({ TaskComposer: () => null }));

import { TooltipProvider } from "@/components/ui/tooltip";
import { useViewSignal } from "./signals";
import { TaskList, type TaskGroupSpec } from "./TaskList";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const asks = { id: "t-asks", type: "task", title: "Asks", tags: ["needs-input"], status: "claimed", priority: "normal", owner: "codex", claimed_by: "codex", project: null, blocks: [], blocked_by: [], created: null, updated: null } as Task;

function Signal() {
  const view = useViewSignal();
  return <p data-signal="">{view?.kind ?? "none"}</p>;
}

async function signalFor(defaultCollapsed: boolean) {
  const group: TaskGroupSpec = { key: "others", title: "Agents", label: "Agents", tasks: [asks], defaultCollapsed, dropArgs: () => null, fixed: true };
  const host = document.createElement("div");
  const root = createRoot(host);
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <TooltipProvider>
          <Signal />
          <TaskList groups={[group]} storageKey={`folded.${defaultCollapsed}`} />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  );
  const seen = host.querySelector("[data-signal]")?.textContent;
  await act(async () => root.unmount());
  return seen;
}

describe("view signal and folded groups", () => {
  it("counts a task only while its row is shown", async () => {
    expect(await signalFor(false)).toBe("needs-you");
    expect(await signalFor(true)).toBe("none");
  });
});
