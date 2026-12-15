// @vitest-environment jsdom
/**
 * ttv/13: the saved-view page. The data hooks and the list it hands rows to are stubbed (the
 * assertions read the groups the page passes on); the store, the query engine and the page body
 * are the shipped code, on jsdom's localStorage.
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";
import type { ViewOptions } from "@/lib/ui-contract";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mk = (id: string, over: Partial<Task>): Task =>
  ({
    id,
    type: "task",
    title: id,
    tags: [],
    status: "open",
    priority: "normal",
    owner: "lennard",
    claimed_by: null,
    project: null,
    blocks: [],
    blocked_by: [],
    created: "2026-11-01T00:00:00Z",
    updated: "2026-11-01T00:00:00Z",
    ...over,
  }) as Task;

const env = vi.hoisted(() => ({
  tasks: [] as unknown[],
  id: "",
  navigate: vi.fn(),
  lists: [] as { groups: { tasks: { id: string }[] }[]; storageKey: string; sorted?: boolean }[],
  display: null as null | ((patch: Partial<ViewOptions>) => void),
  displayOptions: null as null | ViewOptions,
  headerTitle: null as string | null,
}));

vi.mock("@/lib/hooks", async () => ({
  ...(await import("@/lib/working-set-hooks")).workingSetHooks(
    () => ({ data: env.tasks, isLoading: false, error: null, refetch: vi.fn() }),
    () => ({ data: [] }),
  ),
  useMemberMap: () => new Map(),
  useMe: () => "lennard",
}));
vi.mock("@/lib/router", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/router")>();
  return { ...actual, navigate: env.navigate, useRouteParams: () => ({ id: env.id }) };
});
vi.mock("@/app/header", () => ({ useHeaderTitle: (t: string | null) => void (env.headerTitle = t) }));
vi.mock("@/components/task/TaskList", () => ({
  TaskList: (props: (typeof env.lists)[number]) => {
    env.lists.push(props);
    return <div data-list={props.storageKey} />;
  },
}));
vi.mock("@/components/task/table/TaskTable", () => ({
  TaskTable: (props: { storageKey: string }) => <div data-table={props.storageKey} />,
}));
vi.mock("@/components/task/TaskBoard", () => ({
  TaskBoard: (props: { storageKey: string; tasks: { id: string }[] }) => <div data-board={props.storageKey} data-ids={props.tasks.map((t) => t.id).join(",")} />,
}));
vi.mock("@/components/task/TaskView", () => ({
  TaskView: ({ title, icon, subtitle, toolbar, below, children }: { title: ReactNode; icon?: ReactNode; subtitle?: ReactNode; toolbar?: ReactNode; below?: ReactNode; children: ReactNode }) => (
    <section>
      <h1>{icon}{title}</h1>
      <div data-subtitle="">{subtitle}</div>
      <div data-toolbar="">{toolbar}</div>
      {below}
      {children}
    </section>
  ),
  TaskListSkeleton: () => null,
  TaskQueryError: () => null,
}));
vi.mock("@/components/task/DisplayMenu", () => ({
  DisplayMenu: ({ options, onChange, children }: { children?: ReactNode; options: ViewOptions; onChange: (p: Partial<ViewOptions>) => void }) => {
    env.display = onChange;
    env.displayOptions = options;
    return children;
  },
}));
vi.mock("@/components/views/ViewMenu", () => ({ ViewMenuItems: () => null, ViewDialogs: () => null }));
vi.mock("@/components/ui/dropdown-menu", () => ({
  DropdownMenu: ({ children }: { children?: ReactNode }) => <>{children}</>,
  DropdownMenuTrigger: ({ children }: { children?: ReactNode }) => <>{children}</>,
  DropdownMenuContent: () => null,
}));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { savedViews } from "@/lib/saved-views";
import { DEFAULT_VIEW_STATE } from "@/lib/view-state";
import { SavedViewPage } from "./SavedViewPage";

let root: Root;
let host: HTMLDivElement;

const draw = () => act(() => root.render(<SavedViewPage />));
const lastList = () => env.lists[env.lists.length - 1];
const ids = () => lastList().groups.flatMap((g) => g.tasks.map((t) => t.id));
const strip = () => host.querySelector("[data-view-modified]");
const button = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === label) as HTMLButtonElement;
const click = (el: Element) => act(() => void el.dispatchEvent(new MouseEvent("click", { bubbles: true })));

beforeEach(() => {
  localStorage.clear();
  env.lists.length = 0;
  env.navigate.mockClear();
  env.display = null;
  env.headerTitle = null;
  env.tasks = [
    mk("a", { priority: "urgent", title: "Alpha" }),
    mk("b", { priority: "urgent", status: "claimed", claimed_by: "claude", title: "Bravo" }),
    mk("c", { priority: "low", title: "Charlie", tags: ["ui"] }),
    mk("d", { priority: "urgent", status: "done", title: "Delta" }),
  ];
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("ttv/13 SavedViewPage", () => {
  it("shows a calm not-found state with a way back when the id is gone", () => {
    env.id = "v-gone";
    draw();
    expect(host.querySelector("h1")?.textContent).toBe("View not found");
    expect(host.querySelector('a[href="#/today"]')).not.toBeNull();
    expect(host.querySelector("[data-list]")).toBeNull();
    expect(env.headerTitle).toBeNull();
  });

  it("shows every open and claimed task the query matches, with the view name as title and the count", () => {
    env.id = savedViews.create("Urgent work", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    draw();
    expect(host.querySelector("h1")?.textContent).toBe("Urgent work");
    expect(env.headerTitle).toBe("Urgent work");
    expect(host.querySelector("[data-subtitle]")?.textContent).toBe("2 open tasks");
    expect(ids().sort()).toEqual(["a", "b"]);
    expect(lastList().storageKey).toBe(`view.${env.id}`);
    expect(host.querySelector("[data-view-query]")?.textContent).toBe("p1");
    expect(strip()).toBeNull();
  });

  it("a view without a filter lists every open task, and an empty match says so", () => {
    env.id = savedViews.create("All") as string;
    draw();
    expect(ids().sort()).toEqual(["a", "b", "c"]);
    env.id = savedViews.create("None", { ...DEFAULT_VIEW_STATE, query: "@nothing" }) as string;
    draw();
    expect(host.textContent).toContain("Nothing matches this view");
    expect(host.querySelector("[data-subtitle]")?.textContent).toBe("No open tasks");
  });

  it("shows the chosen shard and switches to the default icon with the destination", () => {
    env.id = savedViews.create("Facet view", DEFAULT_VIEW_STATE, "facet") as string;
    draw();
    expect(host.querySelector('h1 [data-shard="facet"]')).not.toBeNull();
    env.id = savedViews.create("Plain view") as string;
    draw();
    expect(host.querySelector("h1")?.textContent).toBe("Plain view");
    expect(host.querySelector('h1 [data-icon="view"]')).not.toBeNull();
  });

  it("explains an unreadable query instead of throwing", () => {
    env.id = savedViews.create("Broken", { ...DEFAULT_VIEW_STATE, query: "p1 &" }) as string;
    draw();
    expect(host.textContent).toContain("can’t be read");
    expect(host.querySelector("[data-list]")).toBeNull();
  });

  it("a Display change marks the view modified; Reset restores it", () => {
    env.id = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    draw();
    act(() => env.display?.({ sort: "due" }));
    expect(strip()).not.toBeNull();
    expect(lastList().sorted).toBe(true);
    expect(env.displayOptions?.sort).toBe("due");
    click(button("Reset"));
    expect(strip()).toBeNull();
    expect(lastList().sorted).toBe(false);
    expect(savedViews.isModified(env.id)).toBe(false);
  });

  it("Update view saves what is on screen into the saved view", () => {
    env.id = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    draw();
    act(() => env.display?.({ group: "priority", density: "compact" }));
    click(button("Update view"));
    expect(strip()).toBeNull();
    expect(savedViews.snapshot().byId.get(env.id)?.state).toMatchObject({ grouping: ["priority"], density: "compact", query: "p1" });
  });

  it("Save as new copies the working state into a new view and opens it, leaving the original alone", () => {
    env.id = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    const original = env.id;
    draw();
    act(() => env.display?.({ sort: "title" }));
    click(button("Save as new"));
    const views = savedViews.snapshot().views;
    expect(views).toHaveLength(2);
    const copy = views[1];
    expect(copy.name).toBe("Urgent copy");
    expect(copy.state.sorting).toEqual([{ by: "title", dir: "asc" }]);
    expect(env.navigate).toHaveBeenCalledWith(`/view/${copy.id}`);
    expect(savedViews.snapshot().byId.get(original)?.state.sorting).toEqual([]);
    expect(savedViews.isModified(original)).toBe(true);
  });

  it("parameter-only navigation A to B shows B's own state and leaks nothing", () => {
    const a = savedViews.create("A", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    const b = savedViews.create("B", { ...DEFAULT_VIEW_STATE, query: "p4" }) as string;
    env.id = a;
    draw();
    act(() => env.display?.({ sort: "due", group: "project" }));
    expect(strip()).not.toBeNull();
    expect(ids().sort()).toEqual(["a", "b"]);

    env.id = b;
    draw();
    expect(host.querySelector("h1")?.textContent).toBe("B");
    expect(env.headerTitle).toBe("B");
    expect(strip()).toBeNull();
    expect(ids()).toEqual(["c"]);
    expect(env.displayOptions).toMatchObject({ sort: "manual", group: "default" });
    expect(lastList().storageKey).toBe(`view.${b}`);

    // Editing B must not touch A, and coming back finds A's own working state.
    act(() => env.display?.({ density: "compact" }));
    expect(savedViews.working(a)).toMatchObject({ density: "comfortable", sorting: [{ by: "due", dir: "asc" }], grouping: ["project"] });
    expect(savedViews.working(b)).toMatchObject({ density: "compact", sorting: [], grouping: ["default"] });
    env.id = a;
    draw();
    expect(strip()).not.toBeNull();
    expect(env.displayOptions).toMatchObject({ sort: "due", group: "project", density: "comfortable" });
  });

  it("a view deleted while open turns into the not-found state", () => {
    env.id = savedViews.create("Soon gone") as string;
    draw();
    expect(host.querySelector("[data-list]")).not.toBeNull();
    act(() => void savedViews.remove(env.id));
    expect(host.querySelector("h1")?.textContent).toBe("View not found");
  });

  it("works with blocked storage: the view and its edits live for the session", () => {
    const spy = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("denied");
    });
    try {
      env.id = savedViews.create("Session", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
      draw();
      expect(ids().sort()).toEqual(["a", "b"]);
      act(() => env.display?.({ sort: "due" }));
      expect(strip()).not.toBeNull();
      click(button("Update view"));
      expect(strip()).toBeNull();
    } finally {
      spy.mockRestore();
      act(() => void savedViews.remove(env.id));
    }
  });
});

describe("ttv/12 SavedViewPage query bar and modified strip", () => {
  const input = () => host.querySelector<HTMLInputElement>('input[aria-label="Filter query"]') as HTMLInputElement;
  function type(el: HTMLInputElement, value: string) {
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(el, value);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    });
  }

  it("shows the saved query in the bar, and editing it filters the list and marks the view modified", () => {
    env.id = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    draw();
    expect(input().value).toBe("p1");
    expect(strip()).toBeNull();
    type(input(), "p1 & @ui");
    expect(host.textContent).toContain("Nothing matches this view");
    type(input(), "p1 & status: claimed");
    expect(ids()).toEqual(["b"]);
    expect(strip()).not.toBeNull();
    expect(savedViews.snapshot().byId.get(env.id)?.state.query).toBe("p1");
    expect(savedViews.working(env.id)?.query).toBe("p1 & status: claimed");
  });

  it("an invalid query keeps the last valid result and leaves the saved view alone", () => {
    env.id = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    draw();
    type(input(), "p1 &");
    expect(ids().sort()).toEqual(["a", "b"]);
    expect(host.querySelector("[data-query-error]")?.textContent).toContain("Expected a term");
    expect(strip()).toBeNull();
  });

  it("Reset restores the saved query and clears the marker; Update view stores the edit", () => {
    env.id = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    draw();
    type(input(), "p1 & status: claimed");
    click(button("Reset"));
    expect(strip()).toBeNull();
    expect(input().value).toBe("p1");
    expect(ids().sort()).toEqual(["a", "b"]);
    expect(button("Reset")).toBeUndefined();

    type(input(), "p1 & status: claimed");
    click(button("Update view"));
    expect(strip()).toBeNull();
    expect(savedViews.snapshot().byId.get(env.id)?.state.query).toBe("p1 & status: claimed");
    act(() => env.display?.({ sort: "title" }));
    click(button("Save as new"));
    expect(savedViews.snapshot().views[1].state).toMatchObject({ query: "p1 & status: claimed", sorting: [{ by: "title", dir: "asc" }] });
  });

  it("the Reset button says what it resets", () => {
    env.id = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    draw();
    act(() => env.display?.({ sort: "due" }));
    expect(button("Reset").getAttribute("aria-label")).toBe("Reset to saved view");
  });
});

describe("ttv/16 saved view layouts", () => {
  const layoutItem = (label: string) => host.querySelector(`[aria-label="Layout"] [aria-label="${label}"]`) as HTMLElement;

  it("switches List, Table and Board from the toggle, per view, as part of the working state", () => {
    const a = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    const b = savedViews.create("All") as string;
    env.id = a;
    draw();
    expect(layoutItem("Table")).not.toBeNull();
    click(layoutItem("Table"));
    expect(host.querySelector(`[data-table="view.${a}"]`)).not.toBeNull();
    expect(host.querySelector("[data-list]")).toBeNull();
    expect(savedViews.working(a)?.layout).toBe("table");
    expect(strip()).not.toBeNull();
    click(layoutItem("Board"));
    expect(host.querySelector(`[data-board="view.${a}"]`)?.getAttribute("data-ids")?.split(",").sort()).toEqual(["a", "b"]);
    env.id = b;
    draw();
    expect(host.querySelector("[data-list]")).not.toBeNull();
    expect(savedViews.working(b)?.layout ?? "list").toBe("list");
    env.id = a;
    draw();
    expect(host.querySelector("[data-board]")).not.toBeNull();
  });

  it("a saved table opens as a table", () => {
    env.id = savedViews.create("Grid", { ...DEFAULT_VIEW_STATE, layout: "table" }) as string;
    draw();
    expect(host.querySelector(`[data-table="view.${env.id}"]`)).not.toBeNull();
    expect(strip()).toBeNull();
  });
});
