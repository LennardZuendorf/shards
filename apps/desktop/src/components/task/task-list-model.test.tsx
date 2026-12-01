// @vitest-environment jsdom
/**
 * ttv/10: the List layout on the engine draws the same rows in the same order as before. For the
 * five golden view fixtures and a grid of option states, the `[data-task-row]` DOM order of the
 * migrated `TaskList` (a `model` from `useTaskViewModel`) equals the order of the legacy path
 * (`TaskList` handed `applyViewOptions` output through the old `groups` prop), equals the walk the
 * pre-change `TaskList` published as its visible order, and, once label copies are folded, equals
 * the pipeline's `visibleTaskIds`.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, useMemo } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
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

import { TooltipProvider } from "@/components/ui/tooltip";
import { buildViewFixtures, FILTER_SETS, NOW, type ViewFixture } from "@/lib/golden-fixtures";
import { runPipeline } from "@/lib/task-pipeline";
import type { GroupBy, SortBy, SortDir, TaskFilters, ViewId, ViewOptions } from "@/lib/ui-contract";
import { applyViewOptions, isStaticGrouping, withFiltersQuery } from "@/lib/view-options";
import { viewStateFromLegacyOptions } from "@/lib/view-state";
import { isGroupCollapsed } from "./group-def";
import { buildTree, compareManual, type TaskNode } from "./model";
import { TaskList, type TaskGroupSpec } from "./TaskList";
import { useTaskViewModel } from "./useTaskTable";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const noop = () => {};
const viewIdOf = (fx: ViewFixture): ViewId => (fx.id === "project" ? "project:p-alpha" : fx.id === "label" ? "label:admin" : fx.id);

function ModelList({ fx, options }: { fx: ViewFixture; options: ViewOptions }) {
  const state = useMemo(() => withFiltersQuery(viewStateFromLegacyOptions(options, viewIdOf(fx))), [fx, options]);
  const model = useTaskViewModel({ delivered: fx.delivered, storageKey: `ttv10.${fx.id}`, state, ctx: fx.ctx });
  return <TaskList groups={fx.delivered} model={model} storageKey={`ttv10.${fx.id}`} filters={{ value: options.filters, onChange: noop }} />;
}

function LegacyList({ fx, options }: { fx: ViewFixture; options: ViewOptions }) {
  const groups = useMemo(() => applyViewOptions(fx.delivered, options, fx.ctx), [fx, options]);
  return (
    <TaskList
      groups={groups}
      storageKey={`ttv10.${fx.id}`}
      sorted={options.sort !== "manual"}
      static={isStaticGrouping(options)}
      filters={{ value: options.filters, onChange: noop }}
    />
  );
}

async function renderedRows(node: React.ReactNode): Promise<string[]> {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <TooltipProvider>{node}</TooltipProvider>
      </QueryClientProvider>,
    ),
  );
  const ids = [...host.querySelectorAll<HTMLElement>("[data-task-row]")].map((e) => e.dataset.taskRow ?? "");
  await act(async () => root.unmount());
  host.remove();
  return ids;
}

/** The visible order the pre-change `TaskList` published (its `setVisibleOrder` walk), frozen here. */
function preChangeOrder(groups: TaskGroupSpec[], collapsedGroups: ReadonlySet<string>, collapsedParents: ReadonlySet<string>): string[] {
  const ids: string[] = [];
  const walk = (n: TaskNode) => {
    ids.push(n.task.id);
    if (!collapsedParents.has(n.task.id)) n.children.forEach(walk);
  };
  for (const spec of groups) {
    if (isGroupCollapsed(spec, collapsedGroups)) continue;
    buildTree(spec.tasks, spec.compare ?? compareManual).forEach(walk);
  }
  return ids;
}

const fold = (ids: readonly string[]) => [...new Set(ids)];

const opts = (group: GroupBy, sort: SortBy, dir: SortDir, filters: TaskFilters = {}): ViewOptions => ({ group, sort, dir, density: "comfortable", filters });

function statesFor(fx: ViewFixture): [string, ViewOptions][] {
  const out: [string, ViewOptions][] = [];
  const groups: GroupBy[] = ["default", "none", "due", "priority", "label", ...(fx.groups.includes("section") ? (["section"] as GroupBy[]) : [])];
  const sorts: [SortBy, SortDir][] = [
    ["manual", "asc"],
    ["due", "desc"],
    ["title", "asc"],
  ];
  for (const g of groups) for (const [s, d] of sorts) out.push([`${g}/${s}-${d}`, opts(g, s, d)]);
  for (const [name, f] of Object.entries(FILTER_SETS)) {
    if (name === "none") continue;
    out.push([`default/manual+${name}`, opts("default", "manual", "asc", f)]);
    out.push([`priority/due-asc+${name}`, opts("priority", "due", "asc", f)]);
  }
  return out;
}

beforeAll(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
});
afterAll(() => {
  vi.useRealTimers();
});
beforeEach(() => {
  window.localStorage.clear();
});
afterEach(() => {
  window.localStorage.clear();
});

const NONE: ReadonlySet<string> = new Set();

describe("ttv/10 List on the engine keeps the row order", () => {
  for (const fx of buildViewFixtures()) {
    it(`${fx.id}: model, legacy prop, pre-change walk and visibleTaskIds agree`, async () => {
      let rowsSeen = 0;
      for (const [name, options] of statesFor(fx)) {
        const model = await renderedRows(<ModelList fx={fx} options={options} />);
        const legacy = await renderedRows(<LegacyList fx={fx} options={options} />);
        const before = preChangeOrder(applyViewOptions(fx.delivered, options, fx.ctx), NONE, NONE);
        const state = withFiltersQuery(viewStateFromLegacyOptions(options, viewIdOf(fx)));
        const reference = runPipeline({ tasks: [], delivered: fx.delivered, state, ctx: fx.ctx, collapsed: { groups: NONE, parents: NONE }, flags: { reorderable: true } }).visibleTaskIds;
        expect(model, name).toEqual(legacy);
        expect(model, name).toEqual(before);
        expect(fold(model), name).toEqual(reference);
        rowsSeen += model.length;
      }
      expect(rowsSeen).toBeGreaterThan(0);
    }, 60_000);
  }

  it("honours stored collapse sets the same way on both paths", async () => {
    const fx = buildViewFixtures().find((f) => f.id === "project") as ViewFixture;
    const options = opts("default", "manual", "asc");
    const groupKey = fx.delivered.find((g) => g.title)?.key as string;
    const parent = fx.delivered.flatMap((g) => g.tasks).find((t: Task) => fx.delivered.some((g) => g.tasks.some((c) => c.parent === t.id)))?.id as string;
    window.localStorage.setItem(`shards.collapsed.ttv10.${fx.id}`, JSON.stringify([groupKey]));
    window.localStorage.setItem("shards.collapsed.parents", JSON.stringify([parent]));
    const model = await renderedRows(<ModelList fx={fx} options={options} />);
    const legacy = await renderedRows(<LegacyList fx={fx} options={options} />);
    expect(model).toEqual(legacy);
    expect(model).toEqual(preChangeOrder(fx.delivered, new Set([groupKey]), new Set([parent])));
    expect(model.length).toBeLessThan(preChangeOrder(fx.delivered, NONE, NONE).length);
  });
});
