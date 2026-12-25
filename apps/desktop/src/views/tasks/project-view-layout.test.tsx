// @vitest-environment jsdom
/**
 * P15, ttv/14 and ttv/16 — the project's layout switch on the shared view state.
 *
 * The layout and the board's columns live in `ViewStateV2` (`layout`, `grouping`) at
 * `shards.view.project:<id>`. The legacy `shards.project.<id>.layout` key seeds them when no v2
 * state exists and is dual-written for one release, so the a11y seeds and a downgrade keep
 * working. The view mounts in jsdom (effects run: the seed and the mirror are effects) with its
 * data hooks stubbed; the board, the list, the menus and `TaskView` record what they were handed.
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => {
  const task = (id: string, over: Record<string, unknown>) => ({
    id,
    type: "task",
    title: `Task ${id}`,
    tags: [],
    owner: "lennard",
    status: "open",
    priority: "normal",
    claimed_by: null,
    project: "n-1",
    created: "2026-11-01T00:00:00Z",
    updated: "2026-11-01T00:00:00Z",
    blocks: [],
    blocked_by: [],
    ...over,
  });
  return {
    route: { id: "n-1" },
    navigate: vi.fn(),
    open: [task("t-a", { section: "Next", order: 1 }), task("t-b", { section: "Later", order: 2, status: "claimed" }), task("t-c", { project: "n-2" })],
    done: [task("t-old", { status: "done", completed: "2026-11-01T09:00:00Z" })],
    boards: [] as Record<string, unknown>[],
    tables: [] as Record<string, unknown>[],
    lists: [] as Record<string, unknown>[],
    views: [] as Record<string, unknown>[],
    menus: [] as string[],
    displays: [] as { setState: (patch: Record<string, unknown>) => void; children?: ReactNode }[],
    groups: [] as { value: string; onValueChange: (v: string) => void; "aria-label": string }[],
  };
});

vi.mock("@/lib/hooks", () => ({
  useTasks: (args?: { status?: string }) => ({ data: args?.status ? h.done : h.open, isLoading: false, error: null, refetch: vi.fn() }),
  useProjects: () => ({ data: [{ id: "n-1", title: "Launch", color: null, sections: [], open_count: 2 }], isLoading: false }),
  useMemberMap: () => new Map(),
  useMe: () => "lennard",
}));

vi.mock("@/lib/router", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/router")>();
  return { ...actual, useRouteParams: () => ({ id: h.route.id }), navigate: h.navigate };
});

vi.mock("@/app/header", () => ({ useHeaderTitle: () => {}, HEADER_ACTIONS_ID: "x" }));
vi.mock("@/components/task/TaskComposer", () => ({ TaskComposer: () => null }));
vi.mock("@/components/task/DisplayMenu", () => ({ DisplayMenu: (props: { setState: (patch: Record<string, unknown>) => void; children?: ReactNode }) => {
    h.menus.push("display");
    h.displays.push(props);
    return props.children;
  } }));
vi.mock("@/components/task/FilterChips", () => ({ FilterChips: () => {
    h.menus.push("chips");
    return null;
  } }));
vi.mock("@/components/task/FilterMenu", () => ({ FilterMenu: () => {
    h.menus.push("filter");
    return null;
  } }));
vi.mock("@/components/task/ProjectMenu", () => ({ ProjectDialogs: () => null, ProjectMenuItems: () => null }));
vi.mock("@/components/task/project-actions", () => ({ useArchiveProject: () => vi.fn() }));
vi.mock("@/components/task/section-store", () => ({
  useSectionStore: () => ({ sections: ["Next", "Later"], setOrder: vi.fn(), ensurePersisted: vi.fn() }),
}));
vi.mock("@/components/ui/dropdown-menu", () => ({
  DropdownMenu: ({ children }: { children: unknown }) => <>{children}</>,
  DropdownMenuTrigger: ({ children }: { children: unknown }) => <>{children}</>,
  DropdownMenuContent: ({ children }: { children: unknown }) => <>{children}</>,
  DropdownMenuSeparator: () => null,
  DropdownMenuCheckboxItem: ({ children, checked, onCheckedChange, ...props }: { children: React.ReactNode; checked: boolean; onCheckedChange: (value: boolean) => void; "aria-label": string }) => <button role="menuitemcheckbox" aria-checked={checked} onClick={() => onCheckedChange(!checked)} {...props}>{children}</button>,
}));

vi.mock("@/components/ui/toggle-group", () => ({
  // The real group is an animate-ui primitive with a motion projection node. The switch's own
  // binding is ProjectView's: the current value and the change handler.
  ToggleGroup: (props: { value: string; onValueChange: (v: string) => void; "aria-label": string; children: ReactNode }) => {
    h.groups.push(props);
    return (
      <div role="group" aria-label={props["aria-label"]} data-layout={props.value}>
        {props.children}
      </div>
    );
  },
  ToggleGroupItem: (props: { value: string; "aria-label": string; title: string; children: ReactNode }) => (
    <button type="button" data-value={props.value} aria-label={props["aria-label"]} title={props.title}>
      {props.children}
    </button>
  ),
}));

vi.mock("@/components/task/TaskBoard", () => ({
  TaskBoard: (props: Record<string, unknown>) => {
    h.boards.push(props);
    return <span>board</span>;
  },
}));

vi.mock("@/components/task/table/TaskTable", () => ({
  TaskTable: (props: Record<string, unknown>) => {
    h.tables.push(props);
    return <span>table</span>;
  },
}));

vi.mock("@/components/task/SectionedList", () => ({
  SectionedList: (props: Record<string, unknown>) => {
    h.lists.push(props);
    return <span>list</span>;
  },
}));

vi.mock("@/components/task/TaskView", () => ({
  TaskView: (props: { children: unknown; toolbar: unknown; below?: unknown; wide?: boolean }) => {
    h.views.push(props);
    return (
      <>
        {props.toolbar as ReactNode}
        {props.below as ReactNode}
        {props.children as ReactNode}
      </>
    );
  },
  TaskListSkeleton: () => null,
  TaskQueryError: () => null,
}));

import { TooltipProvider } from "@/components/ui/tooltip";
import { viewStorage } from "@/lib/view-storage";
import { ProjectView } from "./ProjectView";

const LEGACY = (id = "n-1") => `shards.project.${id}.layout`;
const V2 = (id = "n-1") => `shards.view.project:${id}`;

let root: Root | null = null;
let host: HTMLElement;

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  localStorage.clear();
  h.route.id = "n-1";
  host = document.createElement("div");
  document.body.append(host);
});

afterEach(() => {
  vi.restoreAllMocks();
  for (const id of ["n-1", "n-2"]) viewStorage.remove(V2(id));
  act(() => root?.unmount());
  root = null;
  host.remove();
});

const stored = (key: string) => {
  const raw = localStorage.getItem(key);
  return raw === null ? null : (JSON.parse(raw) as unknown);
};

/** Mount (or re-render after navigation) with `seed` written to storage first (values JSON-encoded). */
function render(seed: Record<string, unknown> = {}) {
  for (const [k, v] of Object.entries(seed)) localStorage.setItem(k, JSON.stringify(v));
  h.boards.length = 0;
  h.tables.length = 0;
  h.lists.length = 0;
  h.views.length = 0;
  h.menus.length = 0;
  h.displays.length = 0;
  h.groups.length = 0;
  act(() => {
    root ??= createRoot(host);
    root.render(
      <TooltipProvider>
        <ProjectView />
      </TooltipProvider>,
    );
  });
  return last();
}

const last = () => ({
  html: host.innerHTML,
  board: h.boards.at(-1) as { state: { layout: string; grouping: string[]; query: string; sorting: unknown[] }; completed: { id: string }[]; tasks: { id: string }[] } | undefined,
  list: h.lists.at(-1),
  table: h.tables.at(-1) as { groups: { key: string; tasks: { id: string }[] }[]; storageKey: string } | undefined,
  switch: group("Layout"),
  view: h.views.at(-1),
});

function group(label: string) {
  for (let i = h.groups.length - 1; i >= 0; i--) if (h.groups[i]["aria-label"] === label) return h.groups[i];
  return undefined;
}

/** Press an item of the Layout switch (list, table, board) or of the board's Columns control (section, status). */
const flip = (value: string) => {
  act(() => {
    if (value === "section" || value === "status") h.displays.at(-1)?.setState({ grouping: [value] });
    else group("Layout")?.onValueChange(value);
  });
  return last();
};

describe("project layout switch (P15, ttv/14, ttv/16: List | Table | Board, Columns on the board)", () => {
  it("renders the list by default, with the layout switch offering list, table and board and no Columns control", () => {
    const { html, board, list, switch: control } = render();
    expect(list?.project).toBe("n-1");
    expect(board).toBeUndefined();
    expect(control?.value).toBe("list");
    expect(group("Board columns")).toBeUndefined();
    expect(html).toContain('aria-label="Layout"');
    expect([...html.matchAll(/data-value="([^"]+)"/g)].map((m) => m[1])).toEqual(["list", "table", "board"]);
    for (const label of ["List", "Table", "Board"]) expect(html).toContain(`aria-label="${label}"`);
    expect(stored(V2())).toBeNull();
    expect(stored(LEGACY())).toBeNull();
  });

  it("seeds the section board from the legacy key when no v2 state exists, and stores the seed", () => {
    const { board, list, switch: control } = render({ [LEGACY()]: "board-section" });
    expect(list).toBeUndefined();
    expect(control?.value).toBe("board");
    expect(board?.state).toMatchObject({ layout: "board", grouping: ["section"] });
    expect(board?.completed).toEqual([]);
    expect(stored(V2())).toMatchObject({ v: 2, layout: "board", grouping: ["section"] });
    expect(stored(LEGACY())).toBe("board-section");
  });

  it("seeds the status board, with the completed tail, from the legacy key", () => {
    const { board } = render({ [LEGACY()]: "board-status" });
    expect(board?.state.grouping).toEqual(["status"]);
    expect(board?.completed.map((t) => t.id)).toEqual(["t-old"]);
    expect(stored(V2())).toMatchObject({ v: 2, layout: "board", grouping: ["status"] });
  });

  it("a legacy seed keeps the v1 filters and sort already stored for the project", () => {
    const { board } = render({ [LEGACY()]: "board-section", [V2()]: { group: "default", sort: "due", dir: "desc", density: "compact", filters: { priority: ["urgent"] } } });
    expect(board?.state).toMatchObject({ layout: "board", sorting: [{ by: "due", dir: "desc" }], query: expect.stringContaining("p1") });
  });

  it("a stored v2 state owns the layout, and the legacy key is rewritten to match it", () => {
    const { list, board } = render({ [LEGACY()]: "board-status", [V2()]: { v: 2, layout: "list", grouping: ["default"] } });
    expect(board).toBeUndefined();
    expect(list).toBeTruthy();
    expect(stored(LEGACY())).toBe("list");
  });

  it("passes the shared query, sort and grouping to the board; other dimensions remain selectable", () => {
    const { board } = render({ [V2()]: { v: 2, layout: "board", grouping: ["priority", "label"], sorting: [{ by: "title", dir: "asc" }], query: "p1" } });
    expect(board?.state).toMatchObject({ layout: "board", grouping: ["priority", "label"], sorting: [{ by: "title", dir: "asc" }], query: "p1" });
    expect(board?.tasks.map((t) => t.id)).toEqual(["t-a", "t-b"]);
    expect(localStorage.getItem(LEGACY())).toBeNull();
  });

  it("dual-writes the switch: v2 state and the legacy key move together", () => {
    render();
    let r = flip("board");
    expect(r.board?.state.grouping).toEqual(["default"]);
    expect(stored(V2())).toMatchObject({ v: 2, layout: "board" });
    expect(stored(LEGACY())).toBe("board-section");
    r = flip("status");
    expect(r.board?.state.grouping).toEqual(["status"]);
    expect(stored(V2())).toMatchObject({ v: 2, layout: "board", grouping: ["status"] });
    expect(stored(LEGACY())).toBe("board-status");
    r = flip("section");
    expect(r.board?.state.grouping).toEqual(["section"]);
    expect(stored(LEGACY())).toBe("board-section");
    r = flip("table");
    expect(r.table?.storageKey).toBe("project.n-1");
    expect(r.html).toContain("table");
    expect(r.html).not.toContain("board<");
    expect(stored(V2())).toMatchObject({ layout: "table", grouping: ["section"] });
    expect(stored(LEGACY())).toBe("list");
    r = flip("list");
    expect(r.list).toBeTruthy();
    expect(stored(V2())).toMatchObject({ layout: "list", grouping: ["section"] });
    expect(stored(LEGACY())).toBe("list");
  });

  it("the table gets the project's sections and the same tasks as the list and the board", () => {
    const t = render({ [V2()]: { v: 2, layout: "table", grouping: ["default"] } }).table;
    const ids = (groups: { tasks: { id: string }[] }[] | undefined) => (groups ?? []).flatMap((g) => g.tasks.map((x) => x.id)).sort();
    expect(t?.groups.map((g) => g.key)).toEqual(expect.arrayContaining(["s:Next", "s:Later"]));
    expect(ids(t?.groups)).toEqual(["t-a", "t-b"]);
    const b = render({ [V2()]: { v: 2, layout: "board", grouping: ["default"] } }).board;
    expect(b?.tasks.map((x) => x.id).sort()).toEqual(["t-a", "t-b"]);
    const l = render({ [V2()]: { v: 2, layout: "list", grouping: ["default"] } }).list as { tasks: { id: string }[] };
    expect(l.tasks.map((x) => x.id).sort()).toEqual(["t-a", "t-b"]);
  });

  it("shows the Filter and Display menus and the chips in every layout", () => {
    for (const layout of ["list", "table", "board"]) {
      render({ [V2()]: { v: 2, layout, grouping: ["default"] } });
      expect(h.menus).toEqual(expect.arrayContaining(["filter", "display", "chips"]));
    }
  });

  it("keeps Focus ineligible on the table and the board: TaskView is told the layout", () => {
    expect(render({ [LEGACY()]: "board-status" }).view).toMatchObject({ wide: true, layout: "board" });
    expect(render({ [V2()]: { v: 2, layout: "table" } }).view).toMatchObject({ wide: true, layout: "table" });
    act(() => root?.unmount());
    root = null;
    localStorage.clear();
    expect(render().view).toMatchObject({ wide: false, layout: "list" });
  });

  it("navigating project A to B re-reads B's state without leaking A's layout or writing B's keys", () => {
    render({ [V2("n-1")]: { v: 2, layout: "board", grouping: ["status"] } });
    expect(h.boards.at(-1)).toBeTruthy();
    h.route.id = "n-2";
    const b = render();
    expect(b.board).toBeUndefined();
    expect(b.list?.project).toBe("n-2");
    expect(b.switch?.value).toBe("list");
    expect(stored(V2("n-2"))).toBeNull();
    expect(stored(LEGACY("n-2"))).toBeNull();
    h.route.id = "n-1";
    const a = render();
    expect(a.switch?.value).toBe("board");
    expect(stored(LEGACY("n-1"))).toBe("board-status");
  });

  it("per-list memory: a table on A and a list on B stay put across A to B to A", () => {
    render();
    flip("table");
    h.route.id = "n-2";
    expect(render().switch?.value).toBe("list");
    h.route.id = "n-1";
    const a = render();
    expect(a.switch?.value).toBe("table");
    expect(a.table).toBeTruthy();
  });

  it("a legacy board on B seeds B alone", () => {
    render();
    h.route.id = "n-2";
    const b = render({ [LEGACY("n-2")]: "board-status" });
    expect(b.board?.state.grouping).toEqual(["status"]);
    expect(stored(V2("n-1"))).toBeNull();
    expect(stored(V2("n-2"))).toMatchObject({ layout: "board", grouping: ["status"] });
  });
});

describe("re-review: the legacy board key is level 0 of the seeded grouping", () => {
  it("a status board survives a stored v1 grouping: columns, completed tail and legacy key", () => {
    for (const group of ["default", "none", "label", "priority", "section", "due"]) {
      localStorage.clear();
      viewStorage.remove(V2());
      act(() => root?.unmount());
      root = null;
      const { board } = render({ [LEGACY()]: "board-status", [V2()]: { group } });
      expect(board?.state.grouping[0], group).toBe("status");
      expect(board?.completed.map((t) => t.id), group).toEqual(["t-old"]);
      expect(stored(LEGACY()), group).toBe("board-status");
      expect(stored(V2()), group).toMatchObject({ v: 2, layout: "board", grouping: group === "default" || group === "none" ? ["status"] : ["status", group] });
    }
  });

  it("a section board keeps the v1 grouping as the following level and the legacy key stays", () => {
    for (const group of ["default", "none", "label", "priority", "section", "due"]) {
      localStorage.clear();
      viewStorage.remove(V2());
      act(() => root?.unmount());
      root = null;
      const { board } = render({ [LEGACY()]: "board-section", [V2()]: { group } });
      expect(stored(LEGACY()), group).toBe("board-section");
      expect(board?.state.grouping, group).toEqual(group === "default" || group === "none" || group === "section" ? ["section"] : ["section", group]);
    }
  });

  it("a list legacy key with a v1 grouping stays a list with that grouping", () => {
    const { list, board } = render({ [LEGACY()]: "list", [V2()]: { group: "label" } });
    expect(board).toBeUndefined();
    expect(list?.state).toMatchObject({ grouping: ["label"] });
    expect(stored(LEGACY())).toBe("list");
  });

  it("a stored v2 board on another dimension leaves the legacy key untouched", () => {
    render({ [LEGACY()]: "board-status", [V2()]: { v: 2, layout: "board", grouping: ["priority"] } });
    expect(stored(LEGACY())).toBe("board-status");
    render({ [V2()]: { v: 2, layout: "board", grouping: ["label"] } });
    expect(stored(LEGACY())).toBe("board-status");
  });

  it("navigating A to B to A keeps A's seeded status board and leaves B a list", () => {
    render({ [LEGACY("n-1")]: "board-status", [V2("n-1")]: { group: "label" } });
    h.route.id = "n-2";
    const b = render();
    expect(b.switch?.value).toBe("list");
    expect(stored(V2("n-2"))).toBeNull();
    h.route.id = "n-1";
    const a = render();
    expect(a.board?.state.grouping).toEqual(["status", "label"]);
    expect(stored(LEGACY("n-1"))).toBe("board-status");
  });
});

describe("re-review: ProjectView reads the view state through the shared storage adapter", () => {
  it("with storage that refuses writes, changing the columns on a seeded status board stays", () => {
    localStorage.setItem(LEGACY(), JSON.stringify("board-status"));
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("full", "QuotaExceededError");
    });
    let r = render();
    act(() => h.displays.at(-1)?.setState({ grouping: ["section"] }));
    r = last();
    expect(r.board?.state.grouping).toEqual(["section"]);
    act(() => h.displays.at(-1)?.setState({ grouping: ["priority", "label"] }));
    expect(last().board?.state.grouping).toEqual(["priority", "label"]);
    act(() => h.displays.at(-1)?.setState({ grouping: ["status", "priority"] }));
    expect(last().board?.state.grouping).toEqual(["status", "priority"]);
    act(() => h.displays.at(-1)?.setState({ grouping: ["section"] }));
    expect(last().board?.state.grouping).toEqual(["section"]);
  });
});

describe("project actions", () => {
  it("keeps completed task visibility in the project menu", () => {
    render();
    expect(host.querySelector('[role="menuitemcheckbox"][aria-label="Show completed tasks"]')).not.toBeNull();
  });
});

describe("a missing project", () => {
  it("says so once, never shows the raw id and only offers the Inbox", () => {
    h.route.id = "n-missing";
    render();
    expect(host.textContent!.split("Project not found")).toHaveLength(2);
    expect(host.textContent).not.toContain("n-missing");
    expect(host.textContent).not.toContain("No such project");
    const buttons = [...host.querySelectorAll("button")];
    expect(buttons.map((b) => b.textContent)).toEqual(["Go to Inbox"]);
    act(() => buttons[0]!.click());
    expect(h.navigate).toHaveBeenCalledWith("/inbox");
    expect(h.views).toEqual([]);
  });
});
