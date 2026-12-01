// @vitest-environment jsdom
/**
 * ttv/16 — switching layouts re-registers the selection order: the list and the table publish the
 * engine's visible order, unmounting one drops its order, so the next layout never navigates a
 * stale one.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";

vi.mock("sonner", () => {
  const toast = Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn(), info: vi.fn() });
  return { toast, Toaster: () => null };
});
vi.mock("@/lib/hooks", () => ({
  useMe: () => "lennard",
  useMemberMap: () => new Map(),
  useMembers: () => ({ data: [] }),
  useTasks: () => ({ data: [] }),
  useProjects: () => ({ data: [] }),
}));
vi.mock("@/app/detail", () => ({
  openTask: vi.fn(),
  closeDetail: vi.fn(),
  useDetail: () => ({ isOpen: () => false, target: null }),
}));
vi.mock("@/components/task/TaskMenu", () => ({ TaskMenuItems: () => null }));

import { TooltipProvider } from "@/components/ui/tooltip";
import { TaskTable } from "@/components/task/table/TaskTable";
import { TaskList, type TaskGroupSpec } from "@/components/task/TaskList";
import { clearMulti, select, visibleRowIds } from "@/components/task/selection";
import { useTaskViewModel, type TaskViewModel, type ViewStatePatch } from "@/components/task/useTaskTable";
import { buildViewFixtures, NOW } from "@/lib/golden-fixtures";
import { DEFAULT_VIEW_STATE, type ViewLayout, type ViewStateV2 } from "@/lib/view-state";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const fx = buildViewFixtures().find((f) => f.id === "project") ?? buildViewFixtures()[0];

let root: Root | null = null;
let host: HTMLElement;
let latest: TaskViewModel<TaskGroupSpec> | null = null;
let setLayout: (l: ViewLayout) => void = () => {};
let setSorting: (s: ViewStateV2["sorting"]) => void = () => {};

function Harness() {
  const [state, setState] = useState<ViewStateV2>(DEFAULT_VIEW_STATE);
  setLayout = (layout) => setState((s) => ({ ...s, layout }));
  setSorting = (sorting) => setState((s) => ({ ...s, grouping: ["none"], sorting }));
  const model = useTaskViewModel<TaskGroupSpec>({ delivered: fx.delivered as TaskGroupSpec[], storageKey: "ttv16", state, setState: (p: ViewStatePatch) => setState((s) => ({ ...s, ...p })), ctx: fx.ctx });
  latest = model;
  if (state.layout === "table") return <TaskTable groups={fx.delivered as TaskGroupSpec[]} model={model} storageKey="ttv16" />;
  if (state.layout === "board") return <div data-board="" />;
  return <TaskList groups={fx.delivered as TaskGroupSpec[]} model={model} storageKey="ttv16" />;
}

beforeAll(() => vi.useFakeTimers({ toFake: ["Date"], now: NOW }));
afterAll(() => vi.useRealTimers());
afterEach(() => {
  act(() => root?.unmount());
  root = null;
  host?.remove();
  window.localStorage.clear();
});

function mount() {
  clearMulti();
  select(null);
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  act(() =>
    root?.render(
      <QueryClientProvider client={client}>
        <TooltipProvider>
          <Harness />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  );
}

const engineOrder = () => [...new Set(latest?.pipeline.visibleTaskIds ?? [])];

describe("ttv/16 selection order across layout switches", () => {
  it("list, table and board each leave the selection store with their own order", () => {
    mount();
    const listOrder = visibleRowIds();
    expect(listOrder.length).toBeGreaterThan(1);
    expect(listOrder).toEqual(engineOrder());

    act(() => setLayout("table"));
    expect(host.querySelector("[data-task-table]")).not.toBeNull();
    expect(visibleRowIds()).toEqual(engineOrder());

    act(() => setSorting([{ by: "title", dir: "desc" }]));
    const sortedOrder = visibleRowIds();
    expect(sortedOrder).toEqual(engineOrder());
    expect(sortedOrder).not.toEqual(listOrder);

    // The stub board publishes nothing: no list or table order may linger.
    act(() => setLayout("board"));
    expect(visibleRowIds()).toEqual([]);

    act(() => setLayout("list"));
    expect(visibleRowIds()).toEqual(sortedOrder);
  });
});
