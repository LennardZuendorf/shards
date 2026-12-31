// @vitest-environment jsdom
/**
 * ttv/13: the sidebar groups and "Views", rendered from the real `AppSidebar` in jsdom: live counts over the
 * loaded tasks, the modified dot, the hover menu's actions, the empty state and collapsing.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Member, Task } from "@/lib/types";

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

const tasks = vi.hoisted(() => ({ list: [] as unknown[] }));
const counts = vi.hoisted(() => ({ waiting: 0 }));
const labels = vi.hoisted(() => ({ list: [] as { name: string; count: number }[] }));
const fake = vi.hoisted(() => ({ projects: [] as unknown[], tasksError: null as Error | null, projectsError: null as Error | null, refetch: () => {} }));
const members: Member[] = [{ id: "lennard", name: "Lennard", kind: "human" }];

vi.mock("@/lib/hooks", () => ({
  useTasks: () =>
    fake.tasksError
      ? { data: undefined, isLoading: false, isError: true, error: fake.tasksError, refetch: fake.refetch }
      : { data: tasks.list, isLoading: false, isError: false, error: null, refetch: fake.refetch },
  useTaskCounts: () => ({ inbox: 0, today: 0, overdue: 0, waiting: counts.waiting }),
  useProjects: () =>
    fake.projectsError
      ? { data: undefined, isLoading: false, isError: true, error: fake.projectsError, refetch: () => {} }
      : { data: fake.projects, isLoading: false, isError: false, error: null },
  useProjectCounts: () => null,
  useLabels: () => labels.list,
  useHostStatus: () => ({ data: { me: "lennard", vault: "/v" } }),
  useMembers: () => ({ data: members, isFetched: true }),
  useMemberMap: () => new Map(members.map((m) => [m.id, m])),
  useMe: () => "lennard",
  // The footer's Todoist row hides itself until a status arrives, so these tests never see it.
  useTodoistStatus: () => ({ data: undefined }),
}));
vi.mock("@/lib/query", () => ({ useConnection: () => "live" }));
vi.mock("@/components/ui/tooltip", () => ({
  Tooltip: ({ children }: { children?: unknown }) => <>{children}</>,
  TooltipTrigger: ({ children }: { children?: unknown }) => <>{children}</>,
  TooltipContent: () => null,
}));
vi.mock("@/app/routes", () => ({
  ROUTES: new Proxy({}, { get: (_t, name) => ({ title: String(name), icon: () => null, view: { preload: () => Promise.resolve() } }) }),
  preloadRoute: () => {},
}));
vi.mock("@/app/ThemeControls", () => ({ ThemeToggle: () => null }));
vi.mock("@/components/task/AddProjectDialog", () => ({ AddProjectDialog: ({ open }: { open: boolean }) => (open ? <div data-add-project="" /> : null) }));
vi.mock("@/components/task/ProjectMenu", () => ({ ProjectDialogs: () => null, ProjectMenuItems: () => null }));
vi.mock("@/components/task/LabelMenu", () => ({ LabelDialogs: () => null, LabelMenuItems: () => null }));
vi.mock("@/components/task/label-actions", () => ({ useFavoriteLabels: () => [] }));
vi.mock("@/components/task/project-actions", () => ({ useReorderProjects: () => ({ mutate: vi.fn() }) }));
vi.mock("@/components/views/SavedViewsHost", () => ({ SavedViewsHost: () => null }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { SidebarProvider } from "@/components/ui/sidebar";
import { closeSavedViewsDialog, useSavedViewsDialog } from "@/components/views/dialog-store";
import { savedViews } from "@/lib/saved-views";
import { DEFAULT_VIEW_STATE } from "@/lib/view-state";
import { useSignalSource } from "@/components/task/signals";
import { AppSidebar } from "./Sidebar";

let root: Root;
let host: HTMLDivElement;

function render() {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  act(() => {
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <SidebarProvider>
          <AppSidebar />
        </SidebarProvider>
      </QueryClientProvider>,
    );
  });
}

const buttons = () => [...document.querySelectorAll<HTMLButtonElement>("button")];
const heading = (name: string) => buttons().find((b) => b.textContent?.trim() === name) as HTMLButtonElement;
const byLabel = (label: string) => document.querySelector<HTMLElement>(`[aria-label="${label}"]`) as HTMLElement;
const links = () => [...document.querySelectorAll<HTMLAnchorElement>("[data-sidebar=content] a")].map((a) => a.getAttribute("href"));
async function openViewsMenu() {
  const trigger = byLabel("Views actions");
  await act(async () => {
    trigger.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, ctrlKey: false }));
    trigger.click();
  });
}
const menuItem = (text: string) => [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((i) => i.textContent?.trim() === text) as HTMLElement;
async function choose(text: string) {
  const item = menuItem(text);
  await act(async () => {
    item.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
    item.click();
  });
}
const go = (hash: string) =>
  act(() => {
    window.location.hash = hash;
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  });
const rows = () => [...document.querySelectorAll<HTMLElement>("[data-view-row]")];
const click = (el: Element) => act(() => void el.dispatchEvent(new MouseEvent("click", { bubbles: true })));

beforeEach(() => {
  localStorage.clear();
  // Reduced motion: the counts render as plain numbers instead of rolling digits.
  window.matchMedia = ((q: string) => ({ matches: q.includes("reduce"), media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false, onchange: null })) as typeof window.matchMedia;
  globalThis.IntersectionObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  } as unknown as typeof IntersectionObserver;
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as typeof ResizeObserver;
  tasks.list = [mk("a", { priority: "urgent" }), mk("b", { priority: "urgent", status: "claimed", claimed_by: "claude" }), mk("c", { priority: "low" }), mk("d", { priority: "urgent", status: "done" })];
  labels.list = [{ name: "ops", count: 1 }];
  fake.projects = [];
  fake.tasksError = null;
  fake.projectsError = null;
  fake.refetch = () => {};
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  window.location.hash = "";
});

describe("ttv/13 sidebar Views group", () => {
  it("lists views in order with live counts over the loaded open and claimed tasks", () => {
    savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" });
    savedViews.create("Everything");
    savedViews.create("Broken", { ...DEFAULT_VIEW_STATE, query: "p1 &" });
    render();
    const r = rows();
    expect(r.map((x) => x.querySelector("a")?.textContent?.replace(/\d+$/, ""))).toEqual(["Urgent", "Everything", "Broken"]);
    expect(r[0].textContent).toContain("2");
    expect(r[1].textContent).toContain("3");
    // An invalid query has no honest count, so none is drawn.
    expect(r[2].textContent).not.toMatch(/\d/);
    expect(r[0].querySelector("a")?.getAttribute("href")).toMatch(/^#\/view\/v-/);
  });

  it("recounts when the tasks change", () => {
    savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" });
    render();
    expect(rows()[0].textContent).toContain("2");
    tasks.list = [mk("z", { priority: "urgent" })];
    act(() => root.render(
      <QueryClientProvider client={new QueryClient()}>
        <SidebarProvider>
          <AppSidebar />
        </SidebarProvider>
      </QueryClientProvider>,
    ));
    expect(rows()[0].textContent).toContain("1");
  });

  it("marks a modified view with a dot and says so to assistive tech, then clears it on reset", () => {
    const id = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    savedViews.create("Calm");
    render();
    expect(document.querySelectorAll("[data-view-modified-dot]")).toHaveLength(0);
    act(() => savedViews.writeWorking(id, { ...DEFAULT_VIEW_STATE, query: "p1", density: "compact" }));
    expect(rows()[0].querySelector("[data-view-modified-dot]")).not.toBeNull();
    expect(rows()[0].textContent).toContain("(modified)");
    expect(rows()[1].querySelector("[data-view-modified-dot]")).toBeNull();
    // The count follows the working query, not the saved one.
    act(() => void savedViews.setQuery(id, "p4", "working"));
    expect(rows()[0].textContent).toContain("1");
    act(() => void savedViews.resetWorking(id));
    expect(document.querySelectorAll("[data-view-modified-dot]")).toHaveLength(0);
  });

  it("highlights the view on screen", () => {
    const id = savedViews.create("Urgent") as string;
    window.location.hash = `#/view/${id}`;
    render();
    expect(rows()[0].querySelector("a")?.getAttribute("data-active")).toBe("true");
  });

  it("opens the hover menu with the view actions and runs them", async () => {
    const [a, b] = ["A", "B"].map((n) => savedViews.create(n) as string);
    render();
    const trigger = () => document.querySelector<HTMLElement>(`[data-view-row="${a}"] [aria-label="A actions"]`) as HTMLElement;
    await act(async () => {
      trigger().dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, ctrlKey: false }));
      trigger().click();
    });
    const menu = document.querySelector('[role="menu"]');
    expect(menu).not.toBeNull();
    const items = [...document.querySelectorAll('[role="menuitem"]')].map((i) => i.textContent?.trim());
    expect(items).toEqual(["Rename…", "Duplicate", "Edit query…", "Move up", "Move down", "Delete view…"]);
    // First view: Move up is disabled.
    expect(document.querySelectorAll('[role="menuitem"]')[3].getAttribute("aria-disabled")).toBe("true");
    const move = document.querySelectorAll('[role="menuitem"]')[4] as HTMLElement;
    await act(async () => {
      move.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
      move.click();
    });
    expect(savedViews.snapshot().views.map((v) => v.id)).toEqual([b, a]);
  });

  it.each([[false], [true]])("New view and Manage views open their dialogs from the Views menu (saved views: %s)", async (withView) => {
    if (withView) savedViews.create("One");
    let seen: ReturnType<typeof useSavedViewsDialog> | null = null;
    const Probe = () => {
      const d = useSavedViewsDialog();
      useEffect(() => {
        seen = d;
      });
      return null;
    };
    closeSavedViewsDialog();
    render();
    const probe = createRoot(document.createElement("div"));
    act(() => probe.render(<Probe />));
    await openViewsMenu();
    await choose("New view");
    expect(seen).toMatchObject({ kind: "new", fromCurrent: false });
    act(() => closeSavedViewsDialog());
    await openViewsMenu();
    await choose("Manage views");
    expect((seen as unknown as { kind: string }).kind).toBe("manage");
    act(() => probe.unmount());
    closeSavedViewsDialog();
  });

  it("g v jumps to the first view, or opens Manage views when there are none", () => {
    const press = (key: string) => act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key, code: `Key${key.toUpperCase()}`, bubbles: true })));
    let seen: ReturnType<typeof useSavedViewsDialog> | null = null;
    const Probe = () => {
      const d = useSavedViewsDialog();
      useEffect(() => {
        seen = d;
      });
      return null;
    };
    closeSavedViewsDialog();
    render();
    const probe = createRoot(document.createElement("div"));
    act(() => probe.render(<Probe />));
    press("g");
    press("v");
    expect((seen as unknown as { kind: string }).kind).toBe("manage");
    closeSavedViewsDialog();

    let first = "";
    act(() => {
      first = savedViews.create("First") as string;
      savedViews.create("Second");
    });
    press("g");
    press("v");
    expect(window.location.hash).toBe(`#/view/${first}`);
    act(() => probe.unmount());
  });
});

const project = (id: string, over: Record<string, unknown> = {}) => ({ id, title: id, archived: false, open_count: 0, ...over });

describe("the sidebar groups", () => {
  const labelRow = () => document.querySelector('a[href="#/label/ops"]');
  const projectRow = (id: string) => document.querySelector(`a[href="#/project/${id}"]`);

  it("puts every destination in its own group, with no More row", () => {
    render();
    expect(heading("More")).toBeUndefined();
    expect(links()).toEqual(["search", "inbox", "today", "upcoming", "waiting", "completed", "agents", "notes", "memories", "scratch"].map((r) => `#/${r}`));
    expect(["Projects", "Views", "Labels"].map((n) => heading(n)?.getAttribute("aria-expanded"))).toEqual(["true", "true", "false"]);
    expect(byLabel("Views actions")).not.toBeNull();
  });

  it("ignores what the old More row saved", () => {
    localStorage.setItem("shards.sidebar.more", "0");
    render();
    expect(links()).toContain("#/completed");
  });

  it("adds a project from the Projects heading, with or without projects", () => {
    render();
    expect(document.querySelector("[data-add-project]")).toBeNull();
    click(byLabel("Add project"));
    expect(document.querySelector("[data-add-project]")).not.toBeNull();
    act(() => root.unmount());
    host.remove();
    fake.projects = [project("n-1")];
    render();
    click(byLabel("Add project"));
    expect(document.querySelector("[data-add-project]")).not.toBeNull();
  });

  it("labels the empty projects row \"Add project\" and no longer says \"Create your first project\"", () => {
    render();
    const text = document.querySelector("[data-sidebar=content]")?.textContent ?? "";
    expect(text).toContain("Add project");
    expect(text).not.toContain("Create your first project");
  });

  it("remembers a closed or opened group", () => {
    fake.projects = [project("n-1")];
    savedViews.create("Urgent");
    render();
    click(heading("Projects"));
    click(heading("Views"));
    click(heading("Labels"));
    expect(projectRow("n-1")).toBeNull();
    expect(rows()).toHaveLength(0);
    expect(labelRow()).not.toBeNull();
    act(() => root.unmount());
    host.remove();
    render();
    expect(projectRow("n-1")).toBeNull();
    expect(rows()).toHaveLength(0);
    expect(labelRow()).not.toBeNull();
    // The heading actions stay while the group is closed.
    expect(byLabel("Add project")).not.toBeNull();
    expect(byLabel("Views actions")).not.toBeNull();
  });

  it("opens the group that holds the current view, for that visit only when closed", () => {
    fake.projects = [project("n-1")];
    localStorage.setItem("shards.sidebar.projects", "0");
    window.location.hash = "#/project/n-1";
    render();
    expect(projectRow("n-1")).not.toBeNull();
    click(heading("Projects"));
    expect(projectRow("n-1")).toBeNull();
    go("#/today");
    go("#/project/n-1");
    expect(projectRow("n-1")).not.toBeNull();
    expect(localStorage.getItem("shards.sidebar.projects")).toBe("0");
  });

  it("opens Views on a saved view even when the group was closed", () => {
    const id = savedViews.create("Urgent") as string;
    localStorage.setItem("shards.sidebar.views", "0");
    window.location.hash = `#/view/${id}`;
    render();
    expect(rows()).toHaveLength(1);
  });

  it("shows the current project while archived projects are hidden", () => {
    fake.projects = [project("n-old", { archived: true })];
    window.location.hash = "#/project/n-old";
    render();
    expect(projectRow("n-old")).not.toBeNull();
  });

  it("shows the current label on a label page, and can still be closed there", () => {
    window.location.hash = "#/label/ops";
    render();
    expect(labelRow()).not.toBeNull();
    click(heading("Labels"));
    expect(labelRow()).toBeNull();
    expect(localStorage.getItem("shards.sidebar.labels")).toBeNull();
  });

  it("shows the current label when it is past the first eight, or has no open task", () => {
    labels.list = Array.from({ length: 12 }, (_, i) => ({ name: `l${i}`, count: 1 }));
    window.location.hash = "#/label/l11";
    render();
    expect(document.querySelector('a[href="#/label/l11"]')).not.toBeNull();
    labels.list = [];
    go("#/label/gone");
    expect(document.querySelector('a[href="#/label/gone"]')).not.toBeNull();
  });

  it("shows the projects load error even while the group is closed", () => {
    fake.projectsError = new Error("boom");
    localStorage.setItem("shards.sidebar.projects", "0");
    render();
    expect(document.body.textContent).toContain("Couldn’t load projects");
  });

  it("shows the labels load error and its retry under Labels, even while the group is closed", () => {
    let retried = 0;
    fake.tasksError = new Error("boom");
    fake.refetch = () => void retried++;
    labels.list = [];
    render();
    expect(document.body.textContent).toContain("Couldn’t load labels");
    click(heading("Retry"));
    expect(retried).toBe(1);
  });
});

describe("the Waiting on me dot", () => {
  const overdue = [mk("late", { due: "2000-01-01" })];
  function Source() {
    useSignalSource(overdue);
    return null;
  }

  it("gives way while the open view shows its own signal", () => {
    counts.waiting = 1;
    try {
      render();
      expect(host.querySelector("[data-nav-dot]")).not.toBeNull();
      const other = createRoot(document.createElement("div"));
      act(() => other.render(<Source />));
      expect(host.querySelector("[data-nav-dot]")).toBeNull();
      act(() => other.unmount());
    } finally {
      counts.waiting = 0;
    }
  });
});
