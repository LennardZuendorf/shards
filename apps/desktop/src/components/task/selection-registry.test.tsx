// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

vi.mock("sonner", () => {
  const toast = Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn(), info: vi.fn() });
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
  registerDetailRenderer: () => () => {},
  useDetail: () => ({ isOpen: () => false, target: null }),
}));
vi.mock("./TaskMenu", () => ({ TaskMenuItems: () => null, default: () => null }));
type PickerProps = { value: string | null | undefined; onPick: (id: string) => void };
const h = vi.hoisted(() => ({ member: null as PickerProps | null, setOwner: vi.fn() }));
vi.mock("./actions", async (load) => {
  const real = await load<typeof import("./actions")>();
  return { ...real, useTaskActions: () => ({ ...real.useTaskActions(), setOwner: h.setOwner }) };
});
vi.mock("./pickers", () => ({
  LabelPickerContent: () => null,
  MemberPickerContent: (props: PickerProps) => {
    h.member = props;
    return <div data-member-picker="" />;
  },
  PriorityItems: () => null,
  ProjectPickerContent: () => null,
  ScheduleContent: () => null,
}));
vi.mock("./TaskComposer", () => ({ TaskComposer: () => null }));

import { TooltipProvider } from "@/components/ui/tooltip";
import { type TaskGroupSpec, TaskList } from "./TaskList";
import { TaskView } from "./TaskView";
import { TaskTable } from "./table/TaskTable";
import { useTaskViewModel } from "./useTaskTable";
import { DEFAULT_VIEW_STATE } from "@/lib/view-state";
import { clearMulti, extendSelection, moveSelection, multiIds, rowTask, select, selectedId, toggleMulti, visibleRowIds } from "./selection";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const task = (id: string, order: number, extra: Partial<Task> = {}): Task => ({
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
  order,
  ...extra,
});

let host: HTMLDivElement | null = null;
let root: ReturnType<typeof createRoot> | null = null;

/** The table grouped by label, where a task with two labels has one row under each. */
function LabelTable({ groups, storageKey }: { groups: TaskGroupSpec[]; storageKey: string }) {
  const model = useTaskViewModel<TaskGroupSpec>({ delivered: groups, storageKey, state: { ...DEFAULT_VIEW_STATE, grouping: ["label"] }, setState: () => {} });
  return <TaskTable groups={groups} storageKey={storageKey} model={model} />;
}

/** `keys` wraps the list in a TaskView, which registers the task keys. */
function Harness({ groups, keys, table }: { groups: TaskGroupSpec[]; keys?: boolean; table?: boolean }) {
  const List = table ? LabelTable : TaskList;
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return (
    <QueryClientProvider client={client}>
      <TooltipProvider>
        <div id="main">
          {keys ? (
            <TaskView title="t">
              <List groups={groups} storageKey="ttv8" />
            </TaskView>
          ) : (
            <List groups={groups} storageKey="ttv8" />
          )}
        </div>
      </TooltipProvider>
    </QueryClientProvider>
  );
}

async function mount(groups: TaskGroupSpec[], keys = false, table = false) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root!.render(<Harness groups={groups} keys={keys} table={table} />));
}

async function unmount() {
  await act(async () => root?.unmount());
  root = null;
  host?.remove();
  host = null;
}

const rendered = () =>
  [...document.querySelectorAll<HTMLElement>("[data-task-row]")].map((e) => e.dataset.taskRow ?? "");

const group = (key: string, tasks: Task[], extra: Partial<TaskGroupSpec> = {}): TaskGroupSpec => ({
  key,
  title: key,
  tasks,
  ...extra,
});

beforeEach(() => {
  window.localStorage.clear();
  Element.prototype.scrollIntoView = () => {};
  Object.defineProperty(HTMLElement.prototype, "offsetParent", { configurable: true, get: () => document.body });
});

afterEach(async () => {
  await unmount();
  clearMulti();
  select(null);
  window.localStorage.clear();
});

describe("ttv/8 TaskList registers its visible order", () => {
  const p1 = task("p1", 1024);
  const c1 = task("c1", 1024, { parent: "p1" });
  const p2 = task("p2", 2048);
  const q1 = task("q1", 1024);
  const hidden = task("h1", 1024);

  it("matches the rendered rows and drives j/k, Shift range, x and the bulk ids", async () => {
    await mount([group("a", [p1, c1, p2]), group("b", [q1])]);
    expect(rendered()).toEqual(["p1", "c1", "p2", "q1"]);
    expect(visibleRowIds()).toEqual(rendered());

    moveSelection(1);
    expect(selectedId()).toBe("p1");
    moveSelection(1);
    moveSelection(1);
    expect(selectedId()).toBe("p2");
    extendSelection(1);
    expect(multiIds()).toEqual(["p2", "q1"]);
    clearMulti();
    select("c1");
    toggleMulti("c1");
    toggleMulti("q1");
    expect(multiIds()).toEqual(["c1", "q1"]);
    expect(multiIds().map((id) => rowTask(id)?.id)).toEqual(["c1", "q1"]);
  });

  it("skips rows of a collapsed group and of a collapsed parent, still resolving their tasks", async () => {
    window.localStorage.setItem("shards.collapsed.parents", JSON.stringify(["p1"]));
    await mount([group("a", [p1, c1, p2]), group("b", [hidden], { defaultCollapsed: true }), group("c", [q1])]);
    expect(rendered()).toEqual(["p1", "p2", "q1"]);
    expect(visibleRowIds()).toEqual(["p1", "p2", "q1"]);
    expect(rowTask("c1")?.id).toBe("c1");
    expect(rowTask("h1")?.id).toBe("h1");
  });

  it("shows a task once when label grouping lists it under two labels", async () => {
    const m = task("m", 1024, { tags: ["x", "y"] });
    await mount([group("x", [m, q1]), group("y", [m])]);
    expect(rendered()).toEqual(["m", "q1", "m"]);
    expect(visibleRowIds()).toEqual(["m", "q1"]);
  });

  it("follows a changed task set and leaves nothing behind on unmount", async () => {
    await mount([group("a", [p1, p2])]);
    expect(visibleRowIds()).toEqual(["p1", "p2"]);
    await act(async () => root!.render(<Harness groups={[group("a", [p2, q1])]} />));
    expect(rendered()).toEqual(["q1", "p2"]);
    expect(visibleRowIds()).toEqual(rendered());
    expect(rowTask("p1")).toBeNull();

    await unmount();
    expect(visibleRowIds()).toEqual([]);
    expect(rowTask("p2")).toBeNull();
  });

  it("collapsing a group at runtime updates the order", async () => {
    await mount([group("a", [p1, p2]), group("b", [q1])]);
    const toggle = document.querySelector<HTMLButtonElement>('button[aria-label="Collapse a"]');
    expect(toggle).not.toBeNull();
    await act(async () => toggle!.click());
    expect(visibleRowIds()).toEqual(["q1"]);
    expect(rendered()).toEqual(["q1"]);
  });
});

describe("assign key", () => {
  it("opens the member picker on the selected row and assigns the pick", async () => {
    const t = task("p1", 1024);
    await mount([group("a", [t])], true);
    act(() => select("p1"));
    await act(async () => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "a", code: "KeyA", bubbles: true })));
    expect(document.querySelector("[data-member-picker]")).not.toBeNull();
    expect(h.member?.value).toBe("lennard");
    await act(async () => h.member!.onPick("claude"));
    expect(h.setOwner).toHaveBeenCalledWith(t, "claude");
    expect(document.querySelector("[data-member-picker]")).toBeNull();
  });
});

describe("assign key in the table", () => {
  it("opens one member picker, also for a task shown under two labels", async () => {
    h.member = null;
    h.setOwner.mockClear();
    const m = task("m", 1024, { tags: ["x", "y"] });
    await mount([group("a", [m])], true, true);
    expect(rendered()).toEqual(["m", "m"]);
    act(() => select("m"));
    await act(async () => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "a", code: "KeyA", bubbles: true })));
    expect(document.querySelectorAll("[data-member-picker]")).toHaveLength(1);
    // A double-click in the portal picker must not start a title edit on the row behind it.
    await act(async () => void document.querySelector("[data-member-picker]")!.dispatchEvent(new MouseEvent("dblclick", { bubbles: true })));
    expect(document.querySelector('[aria-label="Task name"]')).toBeNull();
    expect(document.querySelectorAll("[data-member-picker]")).toHaveLength(1);
    await act(async () => h.member!.onPick("claude"));
    expect(h.setOwner).toHaveBeenCalledWith(expect.objectContaining({ id: "m" }), "claude");
    expect(document.querySelector("[data-member-picker]")).toBeNull();
  });
});
