// @vitest-environment jsdom
/**
 * P15 and ttv/14 — the project's layout switch on the shared view state.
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
    open: [task("t-a", { section: "Next", order: 1 }), task("t-b", { section: "Later", order: 2, status: "claimed" }), task("t-c", { project: "n-2" })],
    done: [task("t-old", { status: "done", completed: "2026-11-01T09:00:00Z" })],
    boards: [] as Record<string, unknown>[],
    lists: [] as Record<string, unknown>[],
    views: [] as Record<string, unknown>[],
    menus: [] as string[],
    groups: [] as { value: string; onValueChange: (v: string) => void }[],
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
  return { ...actual, useRouteParams: () => ({ id: h.route.id }) };
});

vi.mock("@/app/header", () => ({ useHeaderTitle: () => {}, HEADER_ACTIONS_ID: "x" }));
vi.mock("@/components/task/TaskComposer", () => ({ TaskComposer: () => null }));
vi.mock("@/components/task/DisplayMenu", () => ({ DisplayMenu: () => {
    h.menus.push("display");
    return null;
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
  h.lists.length = 0;
  h.views.length = 0;
  h.menus.length = 0;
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
  switch: h.groups.at(-1),
  view: h.views.at(-1),
});

const flip = (value: string) => {
  act(() => h.groups.at(-1)?.onValueChange(value));
  return last();
};

describe("project layout switch (P15, ttv/14: layout key moved into ViewStateV2)", () => {
  it("renders the list by default, with the layout switch offering list, board and status", () => {
    const { html, board, list, switch: control } = render();
    expect(list?.project).toBe("n-1");
    expect(board).toBeUndefined();
    expect(control?.value).toBe("list");
    expect(html).toContain('aria-label="Layout"');
    expect([...html.matchAll(/data-value="([^"]+)"/g)].map((m) => m[1])).toEqual(["list", "board-section", "board-status"]);
    for (const label of ["List", "Board by section", "Board by status"]) expect(html).toContain(`aria-label="${label}"`);
    expect(stored(V2())).toBeNull();
    expect(stored(LEGACY())).toBeNull();
  });

  it("seeds the section board from the legacy key when no v2 state exists, and stores the seed", () => {
    const { board, list, switch: control } = render({ [LEGACY()]: "board-section" });
    expect(list).toBeUndefined();
    expect(control?.value).toBe("board-section");
    expect(board?.state).toMatchObject({ layout: "board", grouping: ["default"] });
    // Completed tasks stay off until the Completed toggle is on.
    expect(board?.completed).toEqual([]);
    expect(stored(V2())).toMatchObject({ v: 2, layout: "board", grouping: ["default"] });
    expect(stored(LEGACY())).toBe("board-section");
  });

  it("seeds the status board, with the completed tail, from the legacy key", () => {
    const { board, switch: control } = render({ [LEGACY()]: "board-status" });
    expect(control?.value).toBe("board-status");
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

  it("passes the shared query, sort and grouping to the board; another dimension presses no switch item", () => {
    const { board, switch: control } = render({ [V2()]: { v: 2, layout: "board", grouping: ["priority", "label"], sorting: [{ by: "title", dir: "asc" }], query: "p1" } });
    expect(board?.state).toMatchObject({ layout: "board", grouping: ["priority", "label"], sorting: [{ by: "title", dir: "asc" }], query: "p1" });
    expect(board?.tasks.map((t) => t.id)).toEqual(["t-a", "t-b"]);
    expect(control?.value).toBe("");
    expect(stored(LEGACY())).toBe("board-section");
  });

  it("dual-writes the switch: v2 state and the legacy key move together", () => {
    render();
    let r = flip("board-status");
    expect(r.board?.state.grouping).toEqual(["status"]);
    expect(stored(V2())).toMatchObject({ v: 2, layout: "board", grouping: ["status"] });
    expect(stored(LEGACY())).toBe("board-status");
    r = flip("board-section");
    expect(r.board?.state.grouping).toEqual(["section"]);
    expect(stored(LEGACY())).toBe("board-section");
    r = flip("list");
    expect(r.list).toBeTruthy();
    expect(stored(V2())).toMatchObject({ layout: "list", grouping: ["section"] });
    expect(stored(LEGACY())).toBe("list");
  });

  it("shows the Filter and Display menus and the chips on the board as well as the list", () => {
    render({ [LEGACY()]: "board-section" });
    expect(h.menus).toEqual(expect.arrayContaining(["filter", "display", "chips"]));
    render({ [V2()]: { v: 2, layout: "list", grouping: ["default"] } });
    expect(h.menus).toEqual(expect.arrayContaining(["filter", "display", "chips"]));
  });

  it("keeps Focus ineligible on the board: TaskView is told the layout is wide", () => {
    expect(render({ [LEGACY()]: "board-status" }).view?.wide).toBe(true);
    act(() => root?.unmount());
    root = null;
    localStorage.clear();
    expect(render().view?.wide).toBe(false);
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
    expect(render().switch?.value).toBe("board-status");
    expect(stored(LEGACY("n-1"))).toBe("board-status");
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
