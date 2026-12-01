// @vitest-environment jsdom
/**
 * ttv/10: `useViewOptions` on `ViewStateV2` and the shared `useTaskViewModel`. The menus still read
 * the v1 options they read before (v1 data upgrades on read, filters migrate into the query, the
 * chips are unchanged); state is re-read synchronously when only the route parameter changes; and
 * the pipeline runs once per change of its inputs, never on an unrelated render.
 */
import { act, useMemo } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

const spy = vi.hoisted(() => ({ runs: 0, members: new Map(), tasks: { data: [] }, projects: { data: [] } }));

vi.mock("@/lib/task-pipeline", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/task-pipeline")>();
  return {
    ...actual,
    runPipeline: (...args: Parameters<typeof actual.runPipeline>) => {
      spy.runs++;
      return actual.runPipeline(...args);
    },
  };
});
// Stable like the real query hooks, so only the harness's own changes reach the pipeline.
vi.mock("@/lib/hooks", () => ({
  useMe: () => "lennard",
  useMemberMap: () => spy.members,
  useTasks: () => spy.tasks,
  useProjects: () => spy.projects,
}));

import { filtersQueryText } from "@/lib/task-pipeline";
import type { TaskFilters, ViewId, ViewOptions } from "@/lib/ui-contract";
import { filterChips, filtersActive, parseViewOptions } from "@/lib/view-options";
import type { ViewStateV2 } from "@/lib/view-state";
import { useViewOptions } from "./hooks";
import type { TaskGroupSpec } from "./TaskList";
import { useTaskViewModel, type TaskViewModel } from "./useTaskTable";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const task = (id: string, over: Partial<Task> = {}): Task => ({
  id,
  type: "task",
  title: id,
  tags: [],
  owner: "lennard",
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

const TASKS = [task("a", { order: 1, priority: "low" }), task("b", { order: 2, priority: "urgent" }), task("c", { order: 3, priority: "high" })];

interface Seen {
  view: ViewId;
  options: ViewOptions;
  state: ViewStateV2;
  model: TaskViewModel<TaskGroupSpec>;
  set: ReturnType<typeof useViewOptions>["set"];
  setState: ReturnType<typeof useViewOptions>["setState"];
}

const seen: Seen[] = [];
/** `tick` is an unrelated prop: a new value re-renders the harness and nothing else. */
function Harness({ view, tick = 0 }: { view: ViewId; tick?: number }) {
  void tick;
  const vo = useViewOptions(view);
  const delivered = useMemo<TaskGroupSpec[]>(() => [{ key: "all", tasks: TASKS, reorder: true }], []);
  const model = useTaskViewModel({ delivered, storageKey: view, state: vo.state, setState: vo.setState, ctx: vo.ctx });
  seen.push({ view, options: vo.options, state: vo.state, model, set: vo.set, setState: vo.setState });
  return null;
}

let root: ReturnType<typeof createRoot> | null = null;
let host: HTMLDivElement | null = null;

async function mount(view: ViewId) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root!.render(<Harness view={view} />));
}

const rerender = (view: ViewId, tick = 0) => act(async () => root!.render(<Harness view={view} tick={tick} />));
const last = () => seen[seen.length - 1] as Seen;
const order = (m: TaskViewModel<TaskGroupSpec>) => m.pipeline.visibleTaskIds;
const stored = (view: ViewId) => JSON.parse(window.localStorage.getItem(`shards.view.${view}`) ?? "null") as Record<string, unknown> | null;

beforeEach(() => {
  window.localStorage.clear();
  seen.length = 0;
  spy.runs = 0;
});

afterEach(async () => {
  await act(async () => root?.unmount());
  root = null;
  host?.remove();
  host = null;
  window.localStorage.clear();
});

describe("ttv/10 useViewOptions reads ViewStateV2 and keeps the v1 menus", () => {
  const V1: unknown[] = [
    { group: "priority", sort: "due", dir: "desc", density: "compact", filters: { priority: ["urgent"], labels: ["ops"] } },
    { group: "section", sort: "manual", dir: "desc", density: "comfortable", filters: {} },
    { group: "label", sort: "bogus", dir: "desc", filters: { assignees: ["", "ana"], blocked: false } },
    { group: "status", sort: "title", dir: "sideways", density: "huge", filters: { hasDeadline: true, due: ["overdue", "nope"] } },
    { sort: "updated" },
    "garbage",
    null,
  ];
  const views: ViewId[] = ["today", "project:p-1"];

  for (const view of views) {
    it(`gives the menus exactly parseViewOptions for v1 data (${view})`, async () => {
      for (const raw of V1) {
        window.localStorage.setItem(`shards.view.${view}`, JSON.stringify(raw));
        seen.length = 0;
        await mount(view);
        const { options, state } = last();
        expect(options).toEqual(parseViewOptions(raw, view));
        expect(filterChips(options.filters).map((c) => c.label)).toEqual(filterChips(parseViewOptions(raw, view).filters).map((c) => c.label));
        expect(state.query).toBe(filtersActive(options.filters) ? filtersQueryText(options.filters) : "");
        await act(async () => root?.unmount());
        host?.remove();
      }
    });
  }

  it("writes v2 with the v1 mirror, and a v1 reader still sees the same options", async () => {
    await mount("today");
    await act(async () => last().set({ group: "priority", sort: "due", dir: "desc" }));
    await act(async () => last().set({ sort: "manual" }));
    const raw = stored("today");
    expect(raw).toMatchObject({ v: 2, grouping: ["priority"], sorting: [], group: "priority", sort: "manual", dir: "desc" });
    expect(parseViewOptions(raw, "today")).toEqual(last().options);
    // A manual sort keeps its direction for the next sort key, as before.
    expect(last().options.dir).toBe("desc");
    await act(async () => last().set({ sort: "title" }));
    expect(last().state.sorting).toEqual([{ by: "title", dir: "desc" }]);
  });

  it("filters migrate into the query and the chips follow the filters", async () => {
    await mount("today");
    const f: TaskFilters = { priority: ["urgent"] };
    await act(async () => last().set({ filters: f }));
    expect(last().options.filters).toEqual(f);
    expect(last().state.query).toBe(filtersQueryText(f));
    expect(order(last().model)).toEqual(["b"]);
    expect(stored("today")).toMatchObject({ filters: f, query: filtersQueryText(f) });
    await act(async () => last().set({ filters: {} }));
    expect(last().state.query).toBe("");
    expect(last().state.filters).toBeUndefined();
    expect(order(last().model)).toEqual(["a", "b", "c"]);
  });

  it("exposes setState for v2 patches", async () => {
    await mount("today");
    await act(async () => last().setState({ sorting: [{ by: "priority", dir: "asc" }] }));
    expect(order(last().model)).toEqual(["b", "c", "a"]);
    expect(last().options.sort).toBe("priority");
    expect(stored("today")).toMatchObject({ sort: "priority", dir: "asc" });
  });
});

describe("ttv/10 parameter-only navigation re-reads state synchronously", () => {
  it("project A to B on the same mounted component leaks nothing", async () => {
    window.localStorage.setItem("shards.view.project:a", JSON.stringify({ group: "priority", sort: "priority", dir: "asc", density: "compact", filters: { priority: ["urgent"] } }));
    window.localStorage.setItem("shards.collapsed.project:a", JSON.stringify(["all"]));
    await mount("project:a");
    expect(last().options).toMatchObject({ group: "priority", sort: "priority", density: "compact" });
    expect(last().model.collapsed.groups.has("all")).toBe(true);

    const from = seen.length;
    await rerender("project:b");
    // The very first render for B already shows B's state, not A's.
    const firstB = seen.slice(from).find((s) => s.view === "project:b") as Seen;
    expect(firstB.options).toEqual(parseViewOptions(undefined, "project:b"));
    expect(firstB.state.grouping).toEqual(["default"]);
    expect(firstB.state.query).toBe("");
    expect(order(firstB.model)).toEqual(["a", "b", "c"]);
    expect(firstB.model.collapsed.groups.size).toBe(0);

    await act(async () => last().set({ density: "compact" }));
    expect(stored("project:b")).toMatchObject({ density: "compact", grouping: ["default"] });
    expect(stored("project:a")).toMatchObject({ group: "priority", filters: { priority: ["urgent"] } });

    await rerender("project:a");
    expect(last().options).toMatchObject({ group: "priority", sort: "priority" });
    expect(order(last().model)).toEqual(["b"]);
  });
});

describe("ttv/10 the pipeline runs only when its inputs change", () => {
  it("counts runPipeline invocations", async () => {
    await mount("today");
    const afterMount = spy.runs;
    expect(afterMount).toBeGreaterThan(0);
    const renders = seen.length;
    for (let i = 1; i <= 5; i++) await rerender("today", i);
    expect(seen.length).toBeGreaterThanOrEqual(renders + 5);
    expect(spy.runs).toBe(afterMount);

    await act(async () => last().set({ sort: "title" }));
    expect(spy.runs).toBe(afterMount + 1);
    await act(async () => last().set({ density: "compact" }));
    expect(spy.runs).toBe(afterMount + 1);
    await act(async () => last().model.toggleParent("a"));
    expect(spy.runs).toBe(afterMount + 2);
    for (let i = 6; i <= 8; i++) await rerender("today", i);
    expect(spy.runs).toBe(afterMount + 2);
  });
});
