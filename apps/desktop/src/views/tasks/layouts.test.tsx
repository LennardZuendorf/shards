// @vitest-environment jsdom
/**
 * ttv/16 — List | Table | Board on Inbox, Today and Label. The data hooks are stubbed and the
 * renderers record what they are handed; the views, their view state and the engine model are the
 * shipped code on jsdom's localStorage.
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ViewStateV2 } from "@/lib/view-state";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

interface Model {
  pipeline: { visibleTaskIds: readonly string[]; leaves: { key: string; tasks: { id: string }[] }[] };
}

const h = vi.hoisted(() => {
  const today = new Date();
  const key = `${today.getFullYear()}-${String(today.getMonth() + 1).padStart(2, "0")}-${String(today.getDate()).padStart(2, "0")}`;
  const task = (id: string, over: Record<string, unknown>) => ({
    id,
    type: "task",
    title: `Task ${id}`,
    tags: ["ops"],
    owner: "lennard",
    status: "open",
    priority: "normal",
    claimed_by: null,
    project: null,
    due: key,
    created: "2026-11-01T00:00:00Z",
    updated: "2026-11-01T00:00:00Z",
    blocks: [],
    blocked_by: [],
    ...over,
  });
  return {
    label: "ops",
    tasks: [task("t-a", { priority: "urgent" }), task("t-b", { priority: "low", tags: ["ops", "ui"] }), task("t-c", { status: "claimed", claimed_by: "lennard" })],
    lists: [] as { model?: Model; groups: { tasks: { id: string }[] }[]; storageKey?: string }[],
    sectioned: [] as { state?: ViewStateV2; tasks: { id: string }[] }[],
    tables: [] as { model?: Model; groups: { tasks: { id: string }[] }[]; storageKey: string }[],
    boards: [] as { state: ViewStateV2; tasks: { id: string }[]; project: string | null; storageKey?: string }[],
    displays: [] as { state?: ViewStateV2; setState?: (p: Partial<ViewStateV2>) => void }[],
    toggles: [] as { value: string; onValueChange: (v: string) => void; "aria-label": string }[],
    views: [] as { wide?: boolean; layout?: string }[],
  };
});

vi.mock("@/lib/hooks", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/hooks")>()),
  ...(await import("@/lib/working-set-hooks")).workingSetHooks(
    () => ({ data: h.tasks, isLoading: false, error: null, refetch: vi.fn() }),
    () => ({ data: [], isLoading: false }),
  ),
  useHostStatus: () => ({ data: { counts: { tasks: 3 } } }),
  useMemberMap: () => new Map(),
  useMe: () => "lennard",
}));
vi.mock("@/lib/router", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/router")>()),
  useRouteParams: () => ({ name: h.label }),
}));
vi.mock("@/components/task/section-store", () => ({
  useSectionStore: () => ({ sections: [], setOrder: vi.fn(), ensurePersisted: vi.fn() }),
}));
vi.mock("@/components/ui/toggle-group", () => ({
  ToggleGroup: (props: { value: string; onValueChange: (v: string) => void; "aria-label": string; children: ReactNode }) => {
    h.toggles.push(props);
    return (
      <div role="group" aria-label={props["aria-label"]}>
        {props.children}
      </div>
    );
  },
  ToggleGroupItem: (props: { value: string; "aria-label"?: string; children: ReactNode }) => (
    <button type="button" data-value={props.value} aria-label={props["aria-label"]}>
      {props.children}
    </button>
  ),
}));
vi.mock("@/components/task/TaskList", () => ({
  TaskList: (props: (typeof h.lists)[number]) => {
    h.lists.push(props);
    return <span data-list="" />;
  },
}));
vi.mock("@/components/task/SectionedList", () => ({
  SectionedList: (props: (typeof h.sectioned)[number]) => {
    h.sectioned.push(props);
    return <span data-list="" />;
  },
}));
vi.mock("@/components/task/table/TaskTable", () => ({
  TaskTable: (props: (typeof h.tables)[number]) => {
    h.tables.push(props);
    return <span data-table="" />;
  },
}));
vi.mock("@/components/task/TaskBoard", () => ({
  TaskBoard: (props: (typeof h.boards)[number]) => {
    h.boards.push(props);
    return <span data-board="" />;
  },
}));
vi.mock("@/components/task/DisplayMenu", () => ({
  DisplayMenu: (props: (typeof h.displays)[number] & { children?: ReactNode }) => {
    h.displays.push(props);
    return props.children;
  },
}));
vi.mock("@/components/task/FilterMenu", () => ({ FilterMenu: () => null }));
vi.mock("@/components/task/FilterChips", () => ({ FilterChips: () => null }));
vi.mock("@/components/task/TaskComposer", () => ({ TaskComposer: () => <button>Add task</button> }));
vi.mock("@/components/task/GettingStarted", () => ({ GettingStarted: () => null }));
vi.mock("@/components/task/LabelMenu", () => ({ LabelMenuItems: () => null, LabelDialogs: () => null }));
vi.mock("@/components/ui/dropdown-menu", () => ({
  DropdownMenu: ({ children }: { children: ReactNode }) => <>{children}</>,
  DropdownMenuTrigger: ({ children }: { children: ReactNode }) => <>{children}</>,
  DropdownMenuContent: () => null,
}));
vi.mock("@/components/task/TaskView", () => ({
  TaskView: (props: { toolbar?: ReactNode; children: ReactNode; wide?: boolean; layout?: string }) => {
    h.views.push(props);
    return (
      <>
        {props.toolbar}
        {props.children}
      </>
    );
  },
  TaskListSkeleton: () => null,
  TaskQueryError: () => null,
}));

import { InboxView } from "./InboxView";
import { LabelView } from "./LabelView";
import { TodayView } from "./TodayView";

const VIEWS = {
  inbox: { View: InboxView, key: "shards.view.inbox" },
  today: { View: TodayView, key: "shards.view.today" },
  label: { View: LabelView, key: "shards.view.label:ops" },
} as const;
type Name = keyof typeof VIEWS;

let root: Root | null = null;
let host: HTMLElement;

beforeEach(() => {
  localStorage.clear();
  h.label = "ops";
  host = document.createElement("div");
  document.body.append(host);
});

afterEach(() => {
  act(() => root?.unmount());
  root = null;
  host.remove();
});

function render(name: Name) {
  for (const list of [h.lists, h.sectioned, h.tables, h.boards, h.displays, h.toggles, h.views]) list.length = 0;
  const { View } = VIEWS[name];
  act(() => {
    root ??= createRoot(host);
    root.render(<View key={name} />);
  });
  return {
    layout: [...h.toggles].reverse().find((t) => t["aria-label"] === "Layout"),
    display: h.displays.at(-1),
    view: h.views.at(-1),
    list: h.lists.at(-1),
    sectioned: h.sectioned.at(-1),
    table: h.tables.at(-1),
    board: h.boards.at(-1),
  };
}

const press = (name: Name, value: string) => {
  const t = render(name).layout;
  act(() => t?.onValueChange(value));
  return render(name);
};

const stored = (name: Name) => JSON.parse(localStorage.getItem(VIEWS[name].key) ?? "null") as Partial<ViewStateV2> | null;
const sorted = (ids: readonly string[] | undefined) => [...(ids ?? [])].sort();

describe("ttv/16 layout toggle on eligible lists", () => {
  for (const name of Object.keys(VIEWS) as Name[]) {
    it(`${name}: offers List, Table and Board and mounts the matching renderer`, () => {
      const r = render(name);
      expect(r.layout?.value).toBe("list");
      expect([...host.querySelectorAll('[aria-label="Layout"] [data-value]')].map((b) => b.getAttribute("data-value"))).toEqual(["list", "table", "board"]);
      expect(r.view).toMatchObject({ wide: false, layout: "list" });
      expect(host.querySelector("[data-list]")).not.toBeNull();

      const t = press(name, "table");
      expect(host.querySelector("[data-table]")).not.toBeNull();
      expect(host.querySelector("[data-list], [data-board]")).toBeNull();
      expect(t.view).toMatchObject({ wide: true, layout: "table" });
      expect(stored(name)).toMatchObject({ v: 2, layout: "table" });

      const b = press(name, "board");
      expect(host.querySelector("[data-board]")).not.toBeNull();
      expect(b.view).toMatchObject({ wide: true, layout: "board" });
      expect(b.board?.project).toBeNull();
      // Off a project the board's default columns are status.
      expect(b.board?.state.grouping).toEqual(["default"]);
    });

    it(`${name}: Table, Board and List show the same task ids`, () => {
      const listIds = (r: ReturnType<typeof render>) => (name === "inbox" ? r.sectioned?.tasks.map((t) => t.id) : r.list?.model?.pipeline.visibleTaskIds);
      const fromList = sorted(listIds(render(name)));
      expect(fromList.length).toBeGreaterThan(0);
      expect(sorted(press(name, "table").table?.model?.pipeline.visibleTaskIds)).toEqual(fromList);
      expect(sorted(press(name, "board").board?.tasks.map((t) => t.id))).toEqual(fromList);
    });

    it(`${name}: the Display menu gets the view state, and a multi-level edit reaches every layout`, () => {
      const r = render(name);
      expect(r.display?.state).toBeTruthy();
      expect(typeof r.display?.setState).toBe("function");
      act(() => r.display?.setState?.({ grouping: ["priority", "label"], sorting: [{ by: "title", dir: "desc" }] }));
      expect(stored(name)).toMatchObject({ grouping: ["priority", "label"], sorting: [{ by: "title", dir: "desc" }] });
      const nested = ["priority:urgent>label:ops", "priority:normal>label:ops", "priority:low>label:ops", "priority:low>label:ui"];
      if (name === "inbox") expect(render(name).sectioned?.state?.grouping).toEqual(["priority", "label"]);
      else expect(render(name).list?.model?.pipeline.leaves.map((l) => l.key)).toEqual(nested);
      expect(press(name, "table").table?.model?.pipeline.leaves.map((l) => l.key)).toEqual(nested);
      expect(press(name, "board").board?.state.grouping).toEqual(["priority", "label"]);
    });
  }

  it("per-list memory: table on Inbox, board on a label, list on Today, kept across navigation", () => {
    press("inbox", "table");
    press("label", "board");
    expect(render("today").layout?.value).toBe("list");
    expect(render("inbox").layout?.value).toBe("table");
    expect(render("label").layout?.value).toBe("board");
    expect(render("today").layout?.value).toBe("list");
    expect(stored("today")).toBeNull();
  });

  it("label A to label B: B starts from its own layout", () => {
    press("label", "table");
    h.label = "ui";
    act(() => root?.unmount());
    root = null;
    const b = render("label");
    expect(b.layout?.value).toBe("list");
    expect(localStorage.getItem("shards.view.label:ui")).toBeNull();
    h.label = "ops";
    act(() => root?.unmount());
    root = null;
    expect(render("label").layout?.value).toBe("table");
  });
});

describe("ttv/16 List-only lists", () => {
  const sources = import.meta.glob<string>(["./UpcomingView.tsx", "./WaitingView.tsx", "./SearchView.tsx", "./CompletedView.tsx"], { eager: true, query: "?raw", import: "default" });
  it("Upcoming, Waiting, Search and Completed render no layout toggle, table or board", () => {
    expect(Object.keys(sources)).toHaveLength(4);
    for (const [file, src] of Object.entries(sources)) {
      for (const name of ["LayoutToggle", "TaskTable", "TaskBoard"]) expect(new RegExp(`(?<![\\w])${name}\\b`).test(src), `${file} uses ${name}`).toBe(false);
    }
  });
});



describe("empty Inbox", () => {
  it("offers one Add task action", () => {
    const original = h.tasks.splice(0);
    try {
      render("inbox");
      expect([...host.querySelectorAll("button")].filter((button) => button.textContent?.includes("Add task"))).toHaveLength(1);
    } finally {
      h.tasks.push(...original);
    }
  });
});
