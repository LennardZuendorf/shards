// @vitest-environment jsdom
/**
 * ttv/13: the sidebar "Views" group, rendered from the real `AppSidebar` in jsdom: live counts over the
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
const members: Member[] = [{ id: "lennard", name: "Lennard", kind: "human" }];

vi.mock("@/lib/hooks", () => ({
  useTasks: () => ({ data: tasks.list, isLoading: false, isError: false, error: null, refetch: vi.fn() }),
  useTaskCounts: () => ({ inbox: 0, today: 0, overdue: 0, waiting: counts.waiting }),
  useProjects: () => ({ data: [], isLoading: false, isError: false, error: null }),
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
vi.mock("@/components/task/AddProjectDialog", () => ({ AddProjectDialog: () => null }));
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

const more = () => document.querySelector<HTMLElement>("[data-sidebar-more]");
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
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  window.location.hash = "";
});

describe("ttv/13 sidebar Views group", () => {
  it("keeps New view and Manage views behind More, closed at first, and remembers it", () => {
    render();
    expect(more()).toBeNull();
    expect(rows()).toHaveLength(0);
    click([...document.querySelectorAll("button")].find((b) => b.textContent === "More") as HTMLElement);
    expect(more()?.textContent).toContain("New view");
    expect(more()?.textContent).toContain("Manage views");
    expect(localStorage.getItem("shards.sidebar.more")).toBe("1");
  });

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

  it("New view and Manage views open their dialogs through the store", () => {
    let seen: ReturnType<typeof useSavedViewsDialog> | null = null;
    const Probe = () => {
      const d = useSavedViewsDialog();
      useEffect(() => {
        seen = d;
      });
      return null;
    };
    closeSavedViewsDialog();
    localStorage.setItem("shards.sidebar.more", "1");
    render();
    const probeHost = document.createElement("div");
    const probe = createRoot(probeHost);
    act(() => probe.render(<Probe />));
    click([...(more()?.querySelectorAll("button") ?? [])].find((b) => b.textContent === "New view") as HTMLElement);
    expect(seen).toMatchObject({ kind: "new", fromCurrent: false });
    click(document.querySelector('[aria-label="Manage views"]') as HTMLElement);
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

describe("sidebar Labels and Projects rows", () => {
  beforeEach(() => localStorage.setItem("shards.sidebar.more", "1"));
  const labelsTrigger = () => [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.trim() === "Labels") as HTMLElement;
  const labelRow = () => document.querySelector('a[href="#/label/ops"]');

  it("starts the Labels group collapsed when nothing was saved", () => {
    render();
    expect(labelsTrigger().getAttribute("data-state")).toBe("closed");
    expect(labelRow()).toBeNull();
  });

  it("honours a saved open choice for Labels", () => {
    localStorage.setItem("shards.sidebar.labels", "1");
    render();
    expect(labelsTrigger().getAttribute("data-state")).toBe("open");
    expect(labelRow()).not.toBeNull();
  });

  it("opening Labels persists the choice and it stays open on the next render", () => {
    render();
    click(labelsTrigger());
    expect(labelRow()).not.toBeNull();
    expect(localStorage.getItem("shards.sidebar.labels")).toBe("1");
  });

  it("shows the current label on a label page, and can still be closed there", () => {
    window.location.hash = "#/label/ops";
    render();
    expect(labelRow()).not.toBeNull();
    click(labelsTrigger());
    expect(labelRow()).toBeNull();
    expect(localStorage.getItem("shards.sidebar.labels")).toBeNull();
  });

  it("labels the empty projects row \"Add project\" and no longer says \"Create your first project\"", () => {
    render();
    const text = document.querySelector("[data-sidebar]")?.textContent ?? document.body.textContent ?? "";
    expect(text).toContain("Add project");
    expect(text).not.toContain("Create your first project");
  });
});

describe("sidebar More on a view it holds", () => {
  const more = () => [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "More") as HTMLElement;

  it("closes on request without rewriting the saved choice", () => {
    localStorage.setItem("shards.sidebar.more", "1");
    window.location.hash = "#/completed";
    render();
    expect(document.querySelector("[data-sidebar-more]")).not.toBeNull();
    click(more());
    expect(document.querySelector("[data-sidebar-more]")).toBeNull();
    expect(document.querySelector('[data-slot="motion-highlight"]')).toBeNull();
    expect(localStorage.getItem("shards.sidebar.more")).toBe("1");
    click(more());
    expect(document.querySelector("[data-sidebar-more]")).not.toBeNull();
  });

  it("opens again on the next visit to that view", () => {
    window.location.hash = "#/completed";
    render();
    click(more());
    for (const hash of ["#/today", "#/completed"])
      act(() => {
        window.location.hash = hash;
        window.dispatchEvent(new HashChangeEvent("hashchange"));
      });
    expect(document.querySelector("[data-sidebar-more]")).not.toBeNull();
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
