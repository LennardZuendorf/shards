// @vitest-environment jsdom
/**
 * The query bar's count is the list's own pool (R28: a count the rows do not back is a lie).
 * Today, Upcoming and the label views drop an archived project's tasks (R35), so the strip must
 * not count them — and while the project list is still loading it must not guess.
 *
 * The view is mounted for real: the rows are the ones TodayView computes and the strip counts
 * the same loaded tasks, so a disagreement cannot hide behind a fixture.
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { format, subDays } from "date-fns";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mk = (id: string, over: Partial<Task>): Task =>
  ({ id, type: "task", title: id, tags: [], status: "open", priority: "normal", owner: "lennard", claimed_by: null, project: null, blocks: [], blocked_by: [], created: "2026-11-01T00:00:00Z", updated: "2026-11-01T00:00:00Z", ...over }) as Task;

const env = vi.hoisted(() => ({ tasks: [] as unknown[], projects: undefined as unknown[] | undefined }));

vi.mock("@/lib/hooks", async () => ({
  ...(await import("@/lib/working-set-hooks")).workingSetHooks(
    () => ({ data: env.tasks, isLoading: false, error: null }),
    () => ({ data: env.projects }),
  ),
  useMemberMap: () => new Map([["lennard", { id: "lennard", name: "Lennard" }]]),
  useMembers: () => ({ data: [{ id: "lennard", name: "Lennard" }] }),
  useLabels: () => [{ name: "ops", count: 2 }],
  useMe: () => "lennard",
}));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
vi.mock("@/lib/api", () => ({ taskUpdate: vi.fn(), taskCreate: vi.fn() }));
vi.mock("@/components/task/actions", () => ({ useTaskActions: () => ({}), usePatchMany: () => ({ mutate: vi.fn() }) }));

import { TooltipProvider } from "@/components/ui/tooltip";
import { FilterChips } from "@/components/task/FilterChips";
import { TodayView } from "@/views/tasks/TodayView";

const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
const today = format(new Date(), "yyyy-MM-dd");
const yesterday = format(subDays(new Date(), 1), "yyyy-MM-dd");

let root: Root;
let host: HTMLDivElement;
const q = <T extends Element = HTMLElement>(sel: string) => document.querySelector<T>(sel);
const wrap = (node: React.ReactNode) => (
  <QueryClientProvider client={client}>
    <TooltipProvider>{node}</TooltipProvider>
  </QueryClientProvider>
);
const draw = (node: React.ReactNode) => act(() => root.render(wrap(node)));
const visibleRows = () => [...document.querySelectorAll("[data-task-row]")].map((e) => e.getAttribute("data-task-row"));
const countText = () => q("[data-query-count]")?.textContent?.replace(/\s+/g, " ").trim() ?? null;
const input = () => q<HTMLInputElement>('input[aria-label="Filter query"]') as HTMLInputElement;
const byText = (sel: string, text: string) => [...document.querySelectorAll<HTMLElement>(sel)].find((e) => e.textContent?.trim() === text) ?? null;
const click = (el: Element | null | undefined) => act(() => void el?.dispatchEvent(new MouseEvent("click", { bubbles: true })));
function type(el: HTMLInputElement, value: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(el, value);
    el.setSelectionRange(value.length, value.length);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
/** Open the empty list's editor through its Filter menu. */
const ask = (text: string) => {
  click(q("[data-filter-trigger]"));
  click(byText("button", "Edit query"));
  type(input(), text);
};

beforeEach(() => {
  globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} } as typeof ResizeObserver;
  localStorage.clear();
  window.location.hash = "#/today";
  env.projects = [
    { id: "n-1", title: "Shards launch", color: null, sections: [], open_count: 1 },
    { id: "n-old", title: "Old launch", color: null, sections: [], open_count: 1, archived: true },
  ];
  env.tasks = [
    mk("a", { title: "Alpha", priority: "urgent", due: today }),
    mk("d", { title: "Delta", due: yesterday }),
    mk("e", { title: "Echo", priority: "urgent", due: today, project: "n-old" }),
  ];
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  document.body.innerHTML = "";
});

describe("the query count is the list's pool", () => {
  it("clicking a label narrows Today and includes deadline-only matches in its count", () => {
    env.tasks = [
      mk("due", { due: today }),
      mk("deadline", { deadline: today, tags: ["ops"] }),
      mk("overdue", { due: yesterday, tags: ["ops"] }),
    ];
    draw(<TodayView />);
    click(q("[data-filter-trigger]"));
    click(byText("[data-filter-menu] label span", "@ops"));
    expect(q('[data-filter-menu] label:has([aria-checked="true"])')?.textContent).toBe("@ops");
    expect(JSON.parse(localStorage.getItem("shards.view.today") ?? "{}").query).toBe("@ops");
    expect(visibleRows()).toEqual(["overdue", "deadline"]);
    expect(countText()).toBe("2 of 3 tasks match");
    expect(byText("span", "2 tasks(1 overdue)")).toBeTruthy();
  });

  it("Today: the overdue number appears once, counted the way the rows say it", () => {
    env.tasks = [mk("y", { due: yesterday }), mk("t", { due: `${today}T00:00` })];
    draw(<TodayView />);
    // A time that has passed counts too, and the signal line carries the number.
    expect(q("[data-view-signal]")?.textContent).toBe("2 overdue");
    expect(document.body.textContent).not.toContain("overdue)");
    env.tasks = [mk("t", { due: `${today}T00:00` })];
    draw(<TodayView />);
    expect(document.body.textContent).toContain("(1 overdue)");
  });

  it("Today: an archived project's task is in neither the rows nor the count", () => {
    draw(<TodayView />);
    expect(visibleRows()).toEqual(["d", "a"]);
    ask("p1");
    // One urgent row is on screen (Alpha); Echo is archived, so it is not one of the two.
    expect(countText()).toBe("1 of 2 tasks match");
  });

  it("Today: while the projects are loading the count waits rather than counting archived work", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "p1" }));
    env.projects = undefined;
    draw(<TodayView />);
    // No metadata, no archived set: the strip says nothing rather than a number it will retract.
    expect(countText()).toBeNull();
    // The metadata arrives: the count appears and already excludes Echo.
    env.projects = [
      { id: "n-1", title: "Shards launch", color: null, sections: [], open_count: 1 },
      { id: "n-old", title: "Old launch", color: null, sections: [], open_count: 1, archived: true },
    ];
    draw(<TodayView />);
    expect(countText()).toBe("1 of 2 tasks match");
  });

  it("a label view counts the rows it shows: the archived project's task stays out", () => {
    const ops = [
      mk("l1", { title: "Label one", tags: ["ops"] }),
      mk("l2", { title: "Label two", tags: ["ops"], project: "n-old" }),
    ];
    env.tasks = ops;
    localStorage.setItem("shards.view.label:ops", JSON.stringify({ v: 2, query: "assigned to: me" }));
    draw(<FilterChips view="label:ops" />);
    expect(countText()).toBe("1 of 1 tasks match");
  });
});
