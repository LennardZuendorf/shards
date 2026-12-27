// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { CollapseSets } from "@/lib/collapse";
import { NOW, POOL, buildViewFixtures } from "@/lib/golden-fixtures";
import { resetLocalePrefs, setWeekStart } from "@/lib/locale";
import type { DeliveredGroup, PipelineContext, PipelineFlags } from "@/lib/task-pipeline";
import * as pipelineModule from "@/lib/task-pipeline";
import type { Task } from "@/lib/types";
import { DEFAULT_VIEW_STATE, parseViewState, serializeViewState, type ViewStateV2 } from "@/lib/view-state";
import { useTaskTable, type UseTaskTableArgs, type UseTaskTableResult, type ViewStatePatch } from "./useTaskTable";

vi.mock("@/lib/task-pipeline", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/task-pipeline")>();
  return { ...actual, runPipeline: vi.fn(actual.runPipeline) };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const runSpy = vi.mocked(pipelineModule.runPipeline);

beforeAll(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
});
afterAll(() => {
  vi.useRealTimers();
});
beforeEach(() => {
  resetLocalePrefs();
  setWeekStart(1);
});

const NO_COLLAPSE: CollapseSets = { groups: new Set(), parents: new Set() };
const FLAGS: PipelineFlags = { reorderable: true };

function Harness({ args, onResult }: { args: UseTaskTableArgs<DeliveredGroup>; onResult: (r: UseTaskTableResult<DeliveredGroup>) => void }) {
  onResult(useTaskTable(args));
  return null;
}

interface Mounted {
  state: ViewStateV2;
  patches: ViewStatePatch[];
  readonly result: UseTaskTableResult<DeliveredGroup>;
  render: (over?: Partial<UseTaskTableArgs<DeliveredGroup>>) => void;
  /** Apply the recorded patches to `state` and render. */
  commit: () => void;
}

const roots: Root[] = [];
afterEach(() => {
  for (const r of roots.splice(0)) act(() => r.unmount());
});

function mount(initial: Partial<UseTaskTableArgs<DeliveredGroup>> & { state?: ViewStateV2 } = {}): Mounted {
  const root = createRoot(document.createElement("div"));
  roots.push(root);
  const out: { current: UseTaskTableResult<DeliveredGroup> | null } = { current: null };
  let base: Omit<UseTaskTableArgs<DeliveredGroup>, "state" | "setState"> = {
    tasks: POOL,
    delivered: [],
    ctx: { now: NOW },
    collapsed: NO_COLLAPSE,
    flags: FLAGS,
    ...initial,
  };
  const m: Mounted = {
    state: initial.state ?? DEFAULT_VIEW_STATE,
    patches: [],
    get result() {
      if (!out.current) throw new Error("not rendered");
      return out.current;
    },
    render(over = {}) {
      base = { ...base, ...over };
      if (over.state) m.state = over.state;
      act(() => root.render(<Harness args={{ ...base, state: m.state, setState: (p) => m.patches.push(p) }} onResult={(r) => (out.current = r)} />));
    },
    commit() {
      for (const p of m.patches.splice(0)) m.state = { ...m.state, ...p };
      m.render();
    },
  };
  m.render();
  return m;
}

const tableTaskIds = (r: UseTaskTableResult<DeliveredGroup>): string[] => {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const row of r.table.getRowModel().rows) {
    const o = row.original;
    if (o.kind !== "task" || seen.has(o.taskId)) continue;
    seen.add(o.taskId);
    out.push(o.taskId);
  }
  return out;
};

const withState = (over: Partial<ViewStateV2>): ViewStateV2 => ({ ...DEFAULT_VIEW_STATE, ...over });

describe("ttv/9 useTaskTable rows equal the pure pipeline (differential)", () => {
  const views = buildViewFixtures();
  const cases: { name: string; state: ViewStateV2 }[] = [
    { name: "default", state: withState({}) },
    { name: "priority, sorted by due", state: withState({ grouping: ["priority"], sorting: [{ by: "due", dir: "asc" }] }) },
    { name: "due > label copies, two keys", state: withState({ grouping: ["due", "label"], sorting: [{ by: "priority", dir: "desc" }, { by: "title", dir: "asc" }] }) },
    { name: "none, title desc", state: withState({ grouping: ["none"], sorting: [{ by: "title", dir: "desc" }] }) },
    { name: "assignee > priority, v1 filters", state: withState({ grouping: ["assignee", "priority"], filters: { priority: ["urgent", "high"] } }) },
    { name: "status", state: withState({ grouping: ["status"], sorting: [{ by: "updated", dir: "desc" }] }) },
  ];

  for (const view of views) {
    it(`${view.id}: every state`, () => {
      const ctx: PipelineContext = view.ctx;
      const m = mount({ delivered: view.delivered, ctx });
      for (const c of cases) {
        m.render({ state: c.state });
        const { table, pipeline } = m.result;
        const fresh = pipelineModule.runPipeline({ tasks: POOL, delivered: view.delivered, state: c.state, ctx, collapsed: NO_COLLAPSE, flags: FLAGS });
        expect(tableTaskIds(m.result), c.name).toEqual(pipeline.visibleTaskIds);
        expect(pipeline.visibleTaskIds, c.name).toEqual(fresh.visibleTaskIds);
        expect(table.getRowModel().rows.map((r) => r.id), c.name).toEqual(fresh.rows.map((r) => r.id));
        expect(pipeline.visibleTaskIds.length, c.name).toBeGreaterThan(0);
      }
    });
  }

  it("group rows, label copies and collapse sets come through as typed rows", () => {
    const m = mount({ state: withState({ grouping: ["label"] }) });
    const rows = m.result.table.getRowModel().rows;
    expect(rows.some((r) => r.original.kind === "group" && r.id.startsWith("group:"))).toBe(true);
    const copies = rows.filter((r) => r.original.kind === "task" && r.id.includes("@"));
    expect(copies.length).toBeGreaterThan(0);
    expect(new Set(rows.map((r) => r.id)).size).toBe(rows.length);

    const first = rows.find((r) => r.original.kind === "group");
    if (!first || first.original.kind !== "group") throw new Error("no group row");
    m.render({ collapsed: { groups: new Set([first.original.group.key]), parents: new Set() } });
    const after = m.result.table.getRowModel().rows;
    expect(after.length).toBeLessThan(rows.length);
    expect(tableTaskIds(m.result)).toEqual(m.result.pipeline.visibleTaskIds);
  });
});

describe("ttv/9 header sort toggling writes the multi-sort state", () => {
  const click = (m: Mounted, id: string, shiftKey = false) => {
    const col = m.result.table.getColumn(id);
    if (!col) throw new Error(id);
    col.getToggleSortingHandler()?.({ shiftKey });
    m.commit();
  };

  it("click asc, desc, then clears; shift adds a key", () => {
    const m = mount();
    click(m, "due");
    expect(m.state.sorting).toEqual([{ by: "due", dir: "asc" }]);
    click(m, "due");
    expect(m.state.sorting).toEqual([{ by: "due", dir: "desc" }]);
    click(m, "due");
    expect(m.state.sorting).toEqual([]);

    click(m, "due");
    click(m, "priority", true);
    expect(m.state.sorting).toEqual([
      { by: "due", dir: "asc" },
      { by: "priority", dir: "asc" },
    ]);
    click(m, "priority", true);
    expect(m.state.sorting).toEqual([
      { by: "due", dir: "asc" },
      { by: "priority", dir: "desc" },
    ]);
    click(m, "priority", true);
    expect(m.state.sorting).toEqual([{ by: "due", dir: "asc" }]);
    expect(m.result.table.getColumn("due")?.getSortIndex()).toBe(0);
    click(m, "title");
    expect(m.state.sorting).toEqual([{ by: "title", dir: "asc" }]);
  });

  it("sorting reorders the rows through the pipeline, and columns without a sort key do not sort", () => {
    const m = mount({ state: withState({ grouping: ["none"] }) });
    const manual = tableTaskIds(m.result);
    click(m, "title");
    const byTitle = tableTaskIds(m.result);
    expect(byTitle).not.toEqual(manual);
    expect(byTitle).toEqual(m.result.pipeline.visibleTaskIds);
    for (const id of ["labels", "select", "project", "state"]) expect(m.result.table.getColumn(id)?.getCanSort(), id).toBe(false);
    for (const id of ["title", "priority", "owner", "heldBy", "due", "deadline", "section", "created", "updated"]) expect(m.result.table.getColumn(id)?.getCanSort(), id).toBe(true);
  });
});

describe("ttv/9 column state round-trips through ViewStateV2", () => {
  const roundTrip = (s: ViewStateV2) => parseViewState(serializeViewState(s), "project:p-alpha");

  it("visibility: hide and show, title stays visible", () => {
    const m = mount();
    const owner = m.result.table.getColumn("owner");
    owner?.toggleVisibility(false);
    m.result.table.getColumn("title")?.toggleVisibility(false);
    m.commit();
    expect(m.state.columns.visibility.owner).toBe(false);
    expect(m.state.columns.visibility.title).toBe(true);
    expect(m.result.table.getColumn("owner")?.getIsVisible()).toBe(false);
    expect(m.result.table.getVisibleLeafColumns().map((c) => c.id)).not.toContain("owner");
    expect(roundTrip(m.state).columns).toEqual(m.state.columns);
  });

  it("order: a partial order is completed with every column once", () => {
    const m = mount();
    m.result.table.setColumnOrder(["due", "title"]);
    m.commit();
    expect(m.state.columns.order.slice(0, 3)).toEqual(["due", "title", "select"]);
    expect(new Set(m.state.columns.order).size).toBe(15);
    expect(m.result.table.getAllLeafColumns()[0]?.id).toBe("due");
    expect(roundTrip(m.state).columns.order).toEqual(m.state.columns.order);
  });

  it("sizing: clamped to the state bounds; the column size reads it back", () => {
    const m = mount();
    m.result.table.setColumnSizing((old) => ({ ...old, title: 2000, due: 10, owner: 222.4 }));
    m.commit();
    expect(m.state.columns.sizing.title).toBe(800);
    expect(m.state.columns.sizing.due).toBe(40);
    expect(m.state.columns.sizing.owner).toBe(222);
    expect(m.result.table.getColumn("owner")?.getSize()).toBe(222);
    expect(m.result.table.getColumn("due")?.getSize()).toBe(80);
    expect(roundTrip(m.state).columns.sizing).toEqual(m.state.columns.sizing);
  });

  it("pinning: left pins map to `pinned`, unpinning drops the field", () => {
    const m = mount();
    m.result.table.getColumn("title")?.pin("left");
    m.commit();
    expect(m.state.columns.pinned).toEqual(["title"]);
    expect(m.result.table.getColumn("title")?.getIsPinned()).toBe("left");
    expect(roundTrip(m.state).columns.pinned).toEqual(["title"]);
    m.result.table.getColumn("title")?.pin(false);
    m.commit();
    expect("pinned" in m.state.columns).toBe(false);
  });

  it("rowSelection mirrors the selection set read-only", () => {
    const m = mount({ selection: new Set(["i01", "a02"]) });
    const selected = m.result.table.getSelectedRowModel().rows.map((r) => r.id);
    expect(selected.sort()).toEqual(["a02", "i01"]);
    m.result.table.toggleAllRowsSelected(true);
    m.commit();
    expect(m.patches).toEqual([]);
    expect(m.result.table.getSelectedRowModel().rows).toHaveLength(2);
  });
});

describe("ttv/9 view switch and memoisation", () => {
  it("project A to B re-derives every slice without leaking", () => {
    const a = withState({
      sorting: [{ by: "due", dir: "desc" }],
      columns: { ...DEFAULT_VIEW_STATE.columns, visibility: { ...DEFAULT_VIEW_STATE.columns.visibility, labels: false }, sizing: { ...DEFAULT_VIEW_STATE.columns.sizing, title: 520 }, order: ["due", ...DEFAULT_VIEW_STATE.columns.order.filter((c) => c !== "due")], pinned: ["title"] },
    });
    const m = mount({ state: a });
    expect(m.result.table.getColumn("title")?.getSize()).toBe(520);
    expect(m.result.table.getColumn("labels")?.getIsVisible()).toBe(false);
    const tableA = m.result.table;

    m.render({ state: DEFAULT_VIEW_STATE });
    const t = m.result.table;
    expect(t).toBe(tableA);
    expect(t.getColumn("title")?.getSize()).toBe(360);
    expect(t.getColumn("labels")?.getIsVisible()).toBe(true);
    expect(t.getState().sorting).toEqual([]);
    expect(t.getAllLeafColumns()[0]?.id).toBe("select");
    expect(t.getColumn("title")?.getIsPinned()).toBe(false);
    expect(m.patches).toEqual([]);
  });

  it("column-only changes neither rerun the pipeline nor rebuild the rows", () => {
    const m = mount({ state: withState({ grouping: ["priority"] }) });
    const rows = m.result.table.getRowModel().rows;
    const calls = runSpy.mock.calls.length;

    m.result.table.setColumnSizing((old) => ({ ...old, title: 400 }));
    m.result.table.getColumn("owner")?.toggleVisibility(false);
    m.commit();
    m.render();
    expect(runSpy.mock.calls.length).toBe(calls);
    expect(m.result.table.getRowModel().rows).toBe(rows);
    expect(m.result.table.getColumn("title")?.getSize()).toBe(400);

    m.render({ state: { ...m.state, sorting: [{ by: "title", dir: "asc" }] } });
    expect(runSpy.mock.calls.length).toBe(calls + 1);
    expect(m.result.table.getRowModel().rows).not.toBe(rows);
  });

  it("new data does not auto-reset the controlled state", () => {
    const state = withState({ sorting: [{ by: "priority", dir: "asc" }], columns: { ...DEFAULT_VIEW_STATE.columns, sizing: { ...DEFAULT_VIEW_STATE.columns.sizing, due: 222 } } });
    const m = mount({ state });
    const next: Task[] = [...POOL.slice(5), { ...(POOL[0] as Task), id: "new1", title: "Fresh" }];
    m.render({ tasks: next });
    m.render({ tasks: POOL.slice(10) });
    expect(m.patches).toEqual([]);
    expect(m.result.table.getState().sorting).toEqual([{ id: "priority", desc: false }]);
    expect(m.result.table.getColumn("due")?.getSize()).toBe(222);
    expect(tableTaskIds(m.result)).toEqual(m.result.pipeline.visibleTaskIds);
  });
});
