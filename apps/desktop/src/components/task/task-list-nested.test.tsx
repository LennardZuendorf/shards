// @vitest-environment jsdom
/**
 * ttv/11: nested group headers, collapse by group id, merged drops across leaf groups, the
 * status-level decision and the reorder gate, on the real `TaskList` over the engine. dnd-kit's
 * `DndContext` is replaced by a recorder so the drag handlers can be driven with synthetic events
 * (the keyboard-drag path is pinned in `task-list-dnd.test.tsx`).
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

const box = vi.hoisted(() => ({
  writes: [] as [string, Record<string, unknown>][],
  dnd: null as null | Record<string, (e: unknown) => void>,
  toasts: [] as { kind: string; text: string; opts?: { action?: { onClick: () => void } } }[],
}));

vi.mock("@/lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/api")>();
  return {
    ...actual,
    taskUpdate: vi.fn(async (id: string, args: Record<string, unknown>) => {
      box.writes.push([id, args]);
      return { id } as unknown as Task;
    }),
    taskFinish: vi.fn(async () => ({ id: "" }) as unknown as Task),
    taskCancel: vi.fn(async () => ({ id: "" }) as unknown as Task),
    taskGet: vi.fn(async () => ({ id: "" }) as unknown as Task),
  };
});
vi.mock("sonner", () => {
  const rec = (kind: string) => vi.fn((text: string, opts?: { action?: { onClick: () => void } }) => void box.toasts.push({ kind, text, opts }));
  const toast = Object.assign(rec("toast"), { success: rec("success"), error: rec("error"), warning: rec("warning"), info: rec("info"), loading: rec("loading") });
  return { toast, Toaster: () => null };
});
vi.mock("@/lib/hooks", () => ({
  useMe: () => "lennard",
  useMemberMap: () => new Map(),
  useTasks: () => ({ data: [] }),
  useProjects: () => ({ data: [] }),
}));
vi.mock("@/app/detail", () => ({
  openTask: vi.fn(),
  closeDetail: vi.fn(),
  useDetail: () => ({ isOpen: () => false, target: null }),
}));
vi.mock("./TaskMenu", () => ({ TaskMenuItems: () => null, default: () => null }));
vi.mock("./pickers", () => ({
  LabelPickerContent: () => null,
  PriorityItems: () => null,
  ProjectPickerContent: () => null,
  ScheduleContent: () => null,
}));
vi.mock("./TaskComposer", () => ({ TaskComposer: () => null }));
vi.mock("@dnd-kit/core", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@dnd-kit/core")>();
  const React = await import("react");
  const Recorder = (props: Record<string, unknown>) => {
    box.dnd = props as unknown as typeof box.dnd;
    return React.createElement(React.Fragment, null, props.children as never);
  };
  const Overlay = (props: { children?: unknown }) => React.createElement("div", null, props.children as never);
  return { ...actual, DndContext: Recorder, DragOverlay: Overlay };
});

import { TooltipProvider } from "@/components/ui/tooltip";
import { NOW } from "@/lib/golden-fixtures";
import { runPipeline, type PipelineContext } from "@/lib/task-pipeline";
import { DEFAULT_VIEW_STATE, type GroupLevel, type SortLevel, type ViewStateV2 } from "@/lib/view-state";
import { TaskList, STATUS_DROP_MESSAGE, type TaskGroupSpec } from "./TaskList";
import { useTaskViewModel } from "./useTaskTable";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const task = (id: string, over: Partial<Task> = {}): Task => ({
  id,
  type: "task",
  title: id,
  tags: [],
  owner: "ana",
  created: "2026-10-01T00:00:00Z",
  updated: "2026-10-01T00:00:00Z",
  status: "open",
  priority: "normal",
  claimed_by: null,
  project: "p-a",
  blocks: [],
  blocked_by: [],
  ...over,
});

// NOW is Thu 2026-10-15.
const T1 = task("t1", { project: "p-a", due: "2026-10-10", order: 1024, section: "Next" });
const T2 = task("t2", { project: "p-a", due: "2026-10-15", order: 1024 });
const T5 = task("t5", { project: "p-a", due: "2026-10-15", order: 2048 });
const T3 = task("t3", { project: "p-b", due: "2026-10-16", order: 1024 });
const T4 = task("t4", { project: "p-b", order: 2048, owner: null });
const POOL = [T1, T2, T5, T3, T4];

const ctx: PipelineContext = {
  now: NOW,
  projects: [
    { id: "p-a", title: "Alpha" },
    { id: "p-b", title: "Beta" },
  ],
  memberName: (id) => id,
};

const state = (grouping: GroupLevel[], sorting: SortLevel[] = []): ViewStateV2 => ({ ...DEFAULT_VIEW_STATE, grouping, sorting });

function List({ s, tasks = POOL, delivered }: { s: ViewStateV2; tasks?: Task[]; delivered?: TaskGroupSpec[] }) {
  const groups = delivered ?? [{ key: "all", tasks, reorder: true, tone: "danger" }];
  const model = useTaskViewModel({ delivered: groups, storageKey: "nested-test", state: s, ctx });
  return <TaskList groups={groups} model={model} storageKey="nested-test" />;
}

let host: HTMLDivElement | null = null;
let root: Root | null = null;

async function mount(s: ViewStateV2, extra: { tasks?: Task[]; delivered?: TaskGroupSpec[] } = {}) {
  window.localStorage.removeItem("shards.collapsed.nested-test");
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  await act(async () =>
    root?.render(
      <QueryClientProvider client={client}>
        <TooltipProvider>
          <List s={s} {...extra} />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  );
  await act(async () => {
    await new Promise((r) => setTimeout(r, 20));
  });
}

beforeAll(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
});
afterAll(() => {
  vi.useRealTimers();
});
beforeEach(() => {
  box.writes = [];
  box.toasts = [];
  box.dnd = null;
  window.localStorage.clear();
});
afterEach(async () => {
  await act(async () => root?.unmount());
  host?.remove();
  host = root = null;
  window.localStorage.clear();
});

const rows = () => [...document.querySelectorAll<HTMLElement>("[data-task-row]")].map((e) => e.dataset.taskRow);
const headers = () =>
  [...document.querySelectorAll<HTMLElement>("header[data-group-tier]")].map((h) => ({
    tier: h.dataset.groupTier,
    title: h.querySelector("h2,h3,h4")?.textContent,
    count: h.querySelector("span.tabular-nums")?.textContent,
    heading: h.querySelector("h2,h3,h4")?.tagName,
  }));
const byName = (name: string) => document.querySelector<HTMLElement>(`button[aria-label="${name}"]`);
const click = async (el: Element | null) => {
  expect(el, "element exists").not.toBeNull();
  await act(async () => {
    (el as HTMLElement).dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
};

describe("ttv/11 nested group headers", () => {
  it("one level keeps the flat header, several levels nest pill > sub", async () => {
    await mount(state(["project"]));
    expect(headers().map((h) => h.tier)).toEqual(["flat", "flat"]);
    await act(async () => root?.unmount());
    host?.remove();
    await mount(state(["project", "due"]));
    expect(headers()).toEqual([
      { tier: "pill", title: "Alpha", count: "3", heading: "H2" },
      { tier: "sub", title: "Overdue", count: "1", heading: "H3" },
      { tier: "sub", title: "Today", count: "2", heading: "H3" },
      { tier: "pill", title: "Beta", count: "2", heading: "H2" },
      { tier: "sub", title: "Tomorrow", count: "1", heading: "H3" },
      { tier: "sub", title: "No date", count: "1", heading: "H3" },
    ]);
  });

  it("draws rows under their headers in group order", async () => {
    await mount(state(["project", "due"]));
    expect(rows()).toEqual(["t1", "t2", "t5", "t3", "t4"]);
    const sections = [...document.querySelectorAll("section[role=group]")].map((s) => s.getAttribute("aria-label"));
    expect(sections).toEqual(["Alpha", "Alpha › Overdue", "Alpha › Today", "Beta", "Beta › Tomorrow", "Beta › No date"]);
  });

  it("three levels get a third tier with the path in every name", async () => {
    await mount(state(["project", "due", "priority"]));
    const tiers = new Set(headers().map((h) => h.tier));
    expect(tiers).toEqual(new Set(["pill", "sub", "subsub"]));
    expect(byName("Collapse Alpha › Overdue › Normal")).not.toBeNull();
  });

  it("keeps the Overdue heading neutral at every depth", async () => {
    await mount(state(["project", "due"]));
    const overdue = [...document.querySelectorAll("h3")].find((h) => h.textContent === "Overdue");
    // The heading stays neutral: the rows and the signal line carry the one accent.
    expect(overdue?.className).not.toContain("text-due-overdue");
    const today = [...document.querySelectorAll("h3")].find((h) => h.textContent === "Today");
    expect(today?.className).not.toContain("text-due-overdue");
  });

  it("labels the collapse buttons with the path and flips aria-expanded", async () => {
    await mount(state(["project", "due"]));
    expect(byName("Collapse Alpha")?.getAttribute("aria-expanded")).toBe("true");
    expect(byName("Collapse Alpha › Overdue")).not.toBeNull();
    await click(byName("Collapse Alpha › Overdue"));
    expect(byName("Expand Alpha › Overdue")?.getAttribute("aria-expanded")).toBe("false");
  });

  it("collapses by group id into the persisted set, a child alone or a whole parent", async () => {
    await mount(state(["project", "due"]));
    await click(byName("Collapse Alpha › Overdue"));
    expect(rows()).toEqual(["t2", "t5", "t3", "t4"]);
    expect(JSON.parse(window.localStorage.getItem("shards.collapsed.nested-test") ?? "[]")).toEqual(["project:p-a>due:overdue"]);
    await click(byName("Collapse Beta"));
    expect(rows()).toEqual(["t2", "t5"]);
    expect(headers().map((h) => h.title)).toEqual(["Alpha", "Overdue", "Today", "Beta"]);
    expect(JSON.parse(window.localStorage.getItem("shards.collapsed.nested-test") ?? "[]")).toEqual(["project:p-a>due:overdue", "project:p-b"]);
    await click(byName("Expand Beta"));
    expect(rows()).toEqual(["t2", "t5", "t3", "t4"]);
  });

  it("honours a stored group id on first render", async () => {
    window.localStorage.setItem("shards.collapsed.nested-test", JSON.stringify(["project:p-a"]));
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    const client = new QueryClient();
    await act(async () =>
      root?.render(
        <QueryClientProvider client={client}>
          <TooltipProvider>
            <List s={state(["project", "due"])} />
          </TooltipProvider>
        </QueryClientProvider>,
      ),
    );
    expect(rows()).toEqual(["t3", "t4"]);
  });

  it("lets a delivered group keep its header chrome as level one of a nested list", async () => {
    const delivered: TaskGroupSpec[] = [{ key: "s:Next", title: "Next", tasks: [T1, T2], reorder: true, tone: "danger" }];
    await mount(state(["priority", "due"]), { delivered });
    expect(headers()[0]).toMatchObject({ tier: "pill", title: "Normal" });
  });
});

/* ---------------------------------------------------------------- drops */

const start = async (id: string) => act(async () => box.dnd?.onDragStart?.({ active: { id }, activatorEvent: new Event("x") }));
const over = async (id: string, overId: string) =>
  act(async () => box.dnd?.onDragOver?.({ active: { id, rect: { current: { translated: null } } }, over: { id: overId, rect: undefined } }));
const end = async (id: string, overId: string) => {
  await act(async () => {
    box.dnd?.onDragEnd?.({ active: { id }, over: { id: overId } });
    await new Promise((r) => setTimeout(r, 20));
  });
};
/** The writes without the `order` midpoint a manual-order drop adds beside its fields. */
const fields = () => box.writes.map(([id, args]) => [id, Object.fromEntries(Object.entries(args).filter(([k]) => k !== "order"))]);
const drag = async (id: string, overId: string) => {
  await start(id);
  await over(id, overId);
  await end(id, overId);
};

describe("ttv/11 merged drops across leaf groups", () => {
  it("project > due: one drop writes both fields, names the path, and one Undo restores both", async () => {
    await mount(state(["project", "due"]));
    await drag("t1", "group:project:p-b>due:today");
    expect(box.writes).toHaveLength(1);
    expect(fields()).toEqual([["t1", { project: "p-b", section: "", due: "2026-10-15" }]]);
    const moved = box.toasts.find((t) => t.text.startsWith("Moved"));
    expect(moved?.text).toBe("Moved to Beta › Today");
    box.writes = [];
    await act(async () => {
      moved?.opts?.action?.onClick();
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(box.writes).toEqual([["t1", { project: "p-a", section: "Next", due: "2026-10-10" }]]);
  });

  it("keeps the time of day on the date a level writes", async () => {
    const timed = task("tt", { project: "p-a", due: "2026-10-10T14:30", order: 1 });
    await mount(state(["project", "due"]), { tasks: [timed, T3] });
    await drag("tt", "group:project:p-b>due:today");
    expect(fields()).toEqual([["tt", { project: "p-b", section: "", due: "2026-10-15T14:30" }]]);
  });

  it("control: the same group ids accept a drop when no level refuses", async () => {
    await mount(state(["assignee", "due"]));
    await drag("t4", "group:assignee:ana>due:tomorrow");
    expect(fields()).toEqual([["t4", { owner: "ana", due: "2026-10-16" }]]);
  });

  it("a level that refuses refuses the whole drop: nothing is written and no toast", async () => {
    await mount(state(["assignee", "due"]));
    await drag("t3", "group:assignee:>due:today");
    expect(box.writes).toEqual([]);
    expect(box.toasts).toEqual([]);
    box.writes = [];
    await act(async () => root?.unmount());
    host?.remove();
    await mount(state(["priority", "due"]));
    await drag("t1", "group:priority:high>due:overdue");
    expect(box.writes, "overdue refuses").toEqual([]);
  });

  it("a drop into a sibling leaf of the same first level writes only the second level's field", async () => {
    await mount(state(["project", "due"]));
    await drag("t1", "group:project:p-a>due:tomorrow");
    expect(fields()).toEqual([["t1", { project: "p-a", section: "", due: "2026-10-16" }]]);
  });
});

describe("ttv/11 status level in the list", () => {
  const claimed = task("tc", { status: "claimed", claimed_by: "claude", order: 1 });
  const open1 = task("to", { order: 2 });
  const open2 = task("to2", { order: 3, priority: "high" });

  it("refuses a drop that would change status and points at the board", async () => {
    await mount(state(["status"]), { tasks: [open1, claimed] });
    await drag("to", "group:status:progress");
    expect(box.writes).toEqual([]);
    expect(box.toasts).toEqual([expect.objectContaining({ kind: "info", text: STATUS_DROP_MESSAGE })]);
    expect(STATUS_DROP_MESSAGE).toBe("Use the board to change status");
  });

  it("also refuses it when another level would have been writable", async () => {
    await mount(state(["status", "priority"]), { tasks: [open1, claimed, open2] });
    await drag("to", "group:status:progress>priority:high");
    expect(box.writes).toEqual([]);
    expect(box.toasts.map((t) => t.text)).toEqual([STATUS_DROP_MESSAGE]);
  });

  it("writes the other levels when the status level needs no change", async () => {
    await mount(state(["status", "priority"]), { tasks: [open1, open2, claimed] });
    await drag("to", "group:status:open>priority:high");
    expect(fields()).toEqual([["to", { priority: "high" }]]);
    expect(box.toasts.some((t) => t.text === STATUS_DROP_MESSAGE)).toBe(false);
  });

  it("never offers a drop into blocked", async () => {
    await mount(state(["status"]), { tasks: [open1, claimed] });
    await drag("to", "group:status:blocked");
    expect(box.writes).toEqual([]);
  });
});

/* -------------------------------------------------------- reorder gate */

describe("ttv/11 reorder gate", () => {
  const flags = { reorderable: true };
  const gate = (grouping: GroupLevel[], sorting: SortLevel[] = [], f = flags) =>
    runPipeline({ tasks: [], delivered: [{ key: "all", tasks: POOL, reorder: true, tone: "danger" }], state: { grouping, sorting, query: "" }, ctx, collapsed: { groups: new Set(), parents: new Set() }, flags: f });

  it("matrix: reorder needs no sort key, no label level and a reorderable, non-static list", () => {
    const cases: [string, GroupLevel[], SortLevel[], typeof flags & { static?: boolean }, boolean][] = [
      ["none, manual", ["none"], [], flags, true],
      ["project>due, manual", ["project", "due"], [], flags, true],
      ["project>due, one key", ["project", "due"], [{ by: "title", dir: "asc" }], flags, false],
      ["project>due, two keys", ["project", "due"], [{ by: "owner", dir: "desc" }, { by: "deadline", dir: "asc" }], flags, false],
      ["label first", ["label", "due"], [], flags, false],
      ["label second", ["project", "label"], [], flags, false],
      ["label third", ["project", "due", "label"], [], flags, false],
      ["static", ["project", "due"], [], { reorderable: true, static: true }, false],
      ["not reorderable", ["project", "due"], [], { reorderable: false }, false],
      ["status>priority, manual", ["status", "priority"], [], flags, true],
    ];
    for (const [name, g, s, f, want] of cases) {
      const r = gate(g, s, f);
      expect(r.canReorder, name).toBe(want);
      expect(r.leaves.every((l) => l.reorder === want || (!want && !l.reorder)), name).toBe(true);
    }
  });

  it("manual order drags within a nested leaf write an order midpoint", async () => {
    await mount(state(["project", "due"]));
    await drag("t5", "t2");
    expect(box.writes).toHaveLength(1);
    expect(box.writes[0]?.[0]).toBe("t5");
    expect(Object.keys(box.writes[0]?.[1] ?? {})).toEqual(["order"]);
  });

  it("any sort key: the same drag writes nothing", async () => {
    await mount(state(["project", "due"], [{ by: "title", dir: "asc" }]));
    await drag("t5", "t2");
    expect(box.writes).toEqual([]);
  });

  it("any sort key still allows a cross-group drop, writing the fields only", async () => {
    await mount(state(["project", "due"], [{ by: "title", dir: "asc" }]));
    await drag("t1", "group:project:p-b>due:today");
    expect(box.writes).toEqual([["t1", { project: "p-b", section: "", due: "2026-10-15" }]]);
  });

  it("a label level draws no drag and drop at all", async () => {
    await mount(state(["project", "label"]));
    expect(box.dnd).toBeNull();
    expect(rows().length).toBeGreaterThan(0);
  });
});

describe("list row separation", () => {
  it("keeps row spacing outside the interactive target", async () => {
    await mount(state(["project"]));
    const row = document.querySelector<HTMLElement>("[data-task-row]");
    expect(row?.parentElement?.classList.contains("pb-1")).toBe(true);
  });
});
