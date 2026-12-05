// @vitest-environment jsdom
/**
 * R35's ready gate on the drop views. Today, Upcoming, a label view and Waiting on me drop an
 * archived project's tasks, and the archived set lives in the project metadata: until it loads a
 * drop view shows its skeleton (never the rows it would take back), and when \`host_projects\`
 * fails it shows that query's error with a retry, not an endless skeleton.
 *
 * The views are mounted for real over \`useWorkingSet\` backed by the real selector; only the
 * two queries behind it are stubbed.
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { format } from "date-fns";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mk = (id: string, over: Partial<Task>): Task =>
  ({ id, type: "task", title: id, tags: [], status: "open", priority: "normal", owner: "lennard", claimed_by: null, project: null, blocks: [], blocked_by: [], created: "2026-11-01T00:00:00Z", updated: "2026-11-01T00:00:00Z", ...over }) as Task;

const env = vi.hoisted(() => ({
  tasks: [] as unknown[],
  projects: { data: undefined as unknown[] | undefined, isError: false, error: null as unknown, refetch: (() => {}) as () => void },
}));

vi.mock("@/lib/hooks", async () => ({
  ...(await import("@/lib/working-set-hooks")).workingSetHooks(
    () => ({ data: env.tasks, isLoading: false, error: null, refetch: vi.fn() }),
    () => env.projects,
  ),
  useMemberMap: () => new Map([["lennard", { id: "lennard", name: "Lennard" }]]),
  useMembers: () => ({ data: [{ id: "lennard", name: "Lennard" }] }),
  useLabels: () => [{ name: "ops", count: 1 }],
  useMe: () => "lennard",
}));
vi.mock("@/lib/router", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/router")>()),
  useRouteParams: () => ({ name: "ops" }),
}));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
vi.mock("@/lib/api", () => ({ taskUpdate: vi.fn(), taskCreate: vi.fn(), taskAppend: vi.fn(), taskGet: vi.fn(async () => ({ body: "" })) }));
vi.mock("@/components/task/actions", () => ({ useTaskActions: () => ({}), usePatchMany: () => ({ mutate: vi.fn() }) }));

import { TooltipProvider } from "@/components/ui/tooltip";
import { LabelView } from "@/views/tasks/LabelView";
import { TodayView } from "@/views/tasks/TodayView";
import { UpcomingView } from "@/views/tasks/UpcomingView";
import { WaitingView } from "@/views/tasks/WaitingView";

const today = format(new Date(), "yyyy-MM-dd");
const PROJECTS = [
  { id: "n-1", title: "Shards launch", color: null, sections: [], open_count: 1 },
  { id: "n-old", title: "Old launch", color: null, sections: [], open_count: 1, archived: true },
];

let root: Root;
let host: HTMLDivElement;
let client: QueryClient;
const draw = (node: ReactNode) =>
  act(() =>
    root.render(
      <QueryClientProvider client={client}>
        <TooltipProvider>{node}</TooltipProvider>
      </QueryClientProvider>,
    ),
  );
const rows = () => [...document.querySelectorAll("[data-task-row]")].map((e) => e.getAttribute("data-task-row"));
const skeleton = () => document.querySelector('[aria-label="Loading tasks"]');
const retry = () => [...document.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Retry") ?? null;

beforeEach(() => {
  globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} } as typeof ResizeObserver;
  localStorage.clear();
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  env.tasks = [
    mk("live", { title: "Live work", due: today, tags: ["ops", "needs-input"], project: "n-1" }),
    mk("old", { title: "Archived work", due: today, tags: ["ops", "needs-input"], project: "n-old" }),
  ];
  env.projects = { data: undefined, isError: false, error: null, refetch: vi.fn() };
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  document.body.innerHTML = "";
});

const views: [string, string, () => ReactNode][] = [
  ["today", "#/today", () => <TodayView />],
  ["upcoming", "#/upcoming", () => <UpcomingView />],
  ["label:ops", "#/label/ops", () => <LabelView />],
  ["waiting", "#/waiting", () => <WaitingView />],
];

describe.each(views)("the %s drop view waits for project metadata (R35)", (_view, hash, view) => {
  beforeEach(() => {
    window.location.hash = hash;
  });

  it("renders no rows and no counts while the projects are loading, only its skeleton", () => {
    draw(view());
    expect(rows()).toEqual([]);
    expect(skeleton()).not.toBeNull();
    expect(retry()).toBeNull();
    // The archived row must not flash in any part of the view, the subtitle included.
    expect(host.textContent).not.toContain("Archived work");
    expect(host.textContent).not.toMatch(/\b1 (open )?task|waiting · longest first/);
  });

  it("shows the projects error with a retry when host_projects fails, not a skeleton", () => {
    env.projects = { data: undefined, isError: true, error: new Error("host_projects failed"), refetch: vi.fn() };
    draw(view());
    expect(rows()).toEqual([]);
    expect(skeleton()).toBeNull();
    const button = retry();
    expect(button).not.toBeNull();
    act(() => void button?.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(env.projects.refetch).toHaveBeenCalledTimes(1);
  });

  it("renders only the live row once the projects arrive", () => {
    env.projects = { data: PROJECTS, isError: false, error: null, refetch: vi.fn() };
    draw(view());
    expect(rows()).toEqual(["live"]);
    expect(skeleton()).toBeNull();
  });
});
