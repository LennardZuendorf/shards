// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, useEffect, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("sonner", () => {
  const toast = Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn(), info: vi.fn() });
  return { toast, Toaster: () => null };
});
vi.mock("@/lib/hooks", () => ({
  useMe: () => "lennard",
  useMemberMap: () => new Map(),
  useMembers: () => ({ data: [] }),
  useTasks: () => ({ data: [] }),
  useProjects: () => ({ data: [] }),
}));
vi.mock("@/app/detail", () => ({
  openTask: vi.fn(),
  closeDetail: vi.fn(),
  useDetail: () => ({ isOpen: () => false, target: null }),
}));
vi.mock("../TaskMenu", () => ({ TaskMenuItems: () => null }));

import { openTask } from "@/app/detail";
import { TooltipProvider } from "@/components/ui/tooltip";
import { buildViewFixtures, NOW, POOL, type ViewFixture } from "@/lib/golden-fixtures";
import type { Task } from "@/lib/types";
import type { TaskFilters } from "@/lib/ui-contract";
import { DEFAULT_VIEW_STATE, parseViewState, type ViewStateV2 } from "@/lib/view-state";
import { planMove } from "../model";
import { clearMulti, extendSelection, moveSelection, multiIds, rowPlace, select, selectedId, toggleMulti, visibleRowIds } from "../selection";
import type { TaskGroupSpec } from "../TaskList";
import { useTaskViewModel, type ViewStatePatch } from "../useTaskTable";
import { ariaLevels, copyRows, keyboardResize, moveColumn, pinnedOffsets, rollup, rowState } from "./table-state";
import { TaskTable } from "./TaskTable";
import { useViewSignal } from "../signals";
import { viewSignal } from "@/lib/row-signal";
import { openRowPicker } from "../selection";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

const FX = Object.fromEntries(buildViewFixtures().map((f) => [f.id, f])) as Record<ViewFixture["id"], ViewFixture>;

interface Mounted {
  host: HTMLElement;
  readonly state: ViewStateV2;
  rerender: (over: { state?: ViewStateV2; storageKey?: string }) => void;
}

const roots: { root: Root; host: HTMLElement }[] = [];

function mount(opts: { fx?: ViewFixture; state?: Partial<ViewStateV2>; delivered?: TaskGroupSpec[]; tasks?: Task[]; filters?: TaskFilters } = {}): Mounted {
  const fx = opts.fx ?? FX.project;
  const delivered = opts.delivered ?? fx.delivered;
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  roots.push({ root, host });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const out = { state: { ...DEFAULT_VIEW_STATE, ...opts.state } as ViewStateV2 };
  let force: ((s: ViewStateV2) => void) | null = null;

  function Harness({ initial, storageKey }: { initial: ViewStateV2; storageKey: string }) {
    const [state, setState] = useState(initial);
    useEffect(() => {
      force = setState;
      out.state = state;
    }, [state]);
    const model = useTaskViewModel<TaskGroupSpec>({
      delivered,
      tasks: opts.tasks,
      storageKey,
      state,
      setState: (p: ViewStatePatch) => setState((s) => ({ ...s, ...p })),
      ctx: fx.ctx,
    });
    return <TaskTable groups={delivered} model={model} storageKey={storageKey} filters={opts.filters ? { value: opts.filters, onChange: vi.fn() } : undefined} />;
  }
  const draw = (state: ViewStateV2, storageKey: string) =>
    act(() =>
      root.render(
        <QueryClientProvider client={client}>
          <TooltipProvider>
            <Harness key={storageKey} initial={state} storageKey={storageKey} />
          </TooltipProvider>
        </QueryClientProvider>,
      ),
    );
  draw(out.state, "ttv15");
  return {
    host,
    get state() {
      return out.state;
    },
    rerender: ({ state, storageKey }) => {
      if (storageKey) draw(state ?? out.state, storageKey);
      else if (state) act(() => force?.(state));
    },
  };
}

/** A column set as a build before Id and Who stored it. */
const beforeWho = () => {
  const order = ["select", "title", "state", "priority", "owner", "heldBy", "due", "deadline", "labels", "project", "section", "created", "updated"];
  return { order, visibility: {}, sizing: {} };
};

const q = <E extends Element = HTMLElement>(root: ParentNode, sel: string) => root.querySelector<E & HTMLElement>(sel);
const qa = (root: ParentNode, sel: string) => [...root.querySelectorAll<HTMLElement>(sel)];
const rowIds = (host: HTMLElement) => qa(host, "tr[data-task-row]").map((r) => r.dataset.taskRow ?? "");
const th = (host: HTMLElement, id: string) => q(host, `th[data-column="${id}"]`);
const click = (el: Element | null, init: MouseEventInit = {}) => act(() => void el?.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ...init })));
const key = (el: Element | null, k: string, init: KeyboardEventInit = {}) => act(() => void el?.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init })));
const pointer = (el: Element | null, type: string, clientX: number) => {
  // Synthetic events do not register an active hardware pointer in jsdom.
  if (el && type === "pointerdown") {
    Object.defineProperties(el, {
      setPointerCapture: { configurable: true, value: vi.fn() },
      releasePointerCapture: { configurable: true, value: vi.fn() },
    });
  }
  act(() => void el?.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, clientX })));
};
const byText = (root: ParentNode, sel: string, text: string) => qa(root, sel).find((e) => e.textContent?.trim() === text) ?? null;
const sortButton = (host: HTMLElement, id: string) => q(th(host, id) ?? host, "button");

beforeAll(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
});
afterAll(() => {
  vi.useRealTimers();
});
beforeEach(() => {
  window.localStorage.clear();
  clearMulti();
  select(null);
  vi.mocked(openTask).mockClear();
});
afterEach(() => {
  for (const { root, host } of roots.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
  document.body.innerHTML = "";
});

describe("ttv/15 table-state helpers", () => {
  it("names the row state: needs you, working, queued, blocked, ready, done", () => {
    const open = new Set(POOL.filter((t) => t.status !== "done" && t.status !== "cancelled").map((t) => t.id));
    const t = (id: string) => POOL.find((x) => x.id === id) as Task;
    expect(rowState(t("i03"), open).kind).toBe("working");
    expect(rowState(t("i10"), open)).toMatchObject({ kind: "blocked", label: "Blocked", blockers: 1 });
    expect(rowState({ ...t("i11"), blocked_by_unsatisfied: ["outside"] }, new Set())).toMatchObject({ kind: "blocked", blockers: 1 });
    expect(rowState({ ...t("i10"), blocked_by_unsatisfied: [] }, open).kind).toBe("ready");
    expect(rowState(t("i11"), open).kind).toBe("ready");
    const resting = { ...t("i11"), ready: true, available_ready: false, blocked_by_unsatisfied: [] };
    expect(rowState(resting, open)).toMatchObject({ kind: "scheduled", label: "Scheduled" });
    expect(rowState({ ...resting, tags: ["needs-input"] }, open).kind).toBe("needs");
    expect(rowState({ ...resting, available_ready: true }, open).kind).toBe("ready");
    expect(rowState(t("c01"), open).kind).toBe("done");
    expect(rowState({ ...t("i11"), tags: ["needs-input"] }, open).label).toBe("Needs you");
    expect(rowState({ ...t("i11"), owner: "bot" }, open, () => "agent").label).toBe("Queued");
  });

  it("rolls up overdue, working and needs-you over distinct open tasks", () => {
    const t = (id: string) => POOL.find((x) => x.id === id) as Task;
    const r = rollup([t("i01"), t("i01"), t("i03"), t("c02"), { ...t("i11"), tags: ["needs-input"] }], NOW);
    expect(r).toEqual({ overdue: 2, working: 1, needs: 1 });
  });

  it("moves columns past hidden neighbours and never past the title", () => {
    const vis = { ...DEFAULT_VIEW_STATE.columns.visibility };
    const order = [...DEFAULT_VIEW_STATE.columns.order];
    expect(moveColumn(order, vis, "priority", 1)?.slice(6, 9)).toEqual(["labels", "priority", "owner"]);
    expect(moveColumn(order, vis, "id", -1)).toBeNull();
    expect(moveColumn(order, vis, "title", 1)).toBeNull();
  });

  it("resizes by keyboard within the column bounds and offsets the pinned prefix", () => {
    expect(keyboardResize("priority", 100, "ArrowRight", false)).toBe(116);
    expect(keyboardResize("priority", 100, "ArrowLeft", true)).toBe(72);
    expect(keyboardResize("priority", 100, "Tab", false)).toBeNull();
    const m = pinnedOffsets([
      { id: "select", width: 40, pinned: true },
      { id: "title", width: 300, pinned: true },
      { id: "due", width: 90, pinned: false },
    ]);
    expect([...m]).toEqual([
      ["select", 0],
      ["title", 40],
    ]);
  });
});

describe("ttv/15 TaskTable header semantics", () => {
  it("renders native column headers with scope, aria-sort and names for icon-only headers", () => {
    const { host } = mount();
    const table = q(host, "table");
    expect(table?.getAttribute("role")).toBe("treegrid");
    expect(table?.getAttribute("aria-label")).toBe("Tasks");
    const heads = qa(host, "thead th");
    expect(heads.every((h) => h.getAttribute("scope") === "col")).toBe(true);
    expect(heads.map((h) => h.dataset.column).filter(Boolean)).toEqual(["select", "id", "title", "state", "who", "due", "priority", "labels"]);
    expect(heads.map((h) => h.textContent?.trim()).filter(Boolean)).toEqual(["Id", "Title", "State", "Who", "Due", "Priority", "Labels"]);
    expect(th(host, "priority")?.getAttribute("aria-sort")).toBe("none");
    expect(th(host, "labels")?.hasAttribute("aria-sort")).toBe(false);
    expect(q(host, '[aria-label="Select all tasks"]')?.getAttribute("role")).toBe("checkbox");
    expect(q(host, 'thead button[aria-label="Columns"]')).not.toBeNull();
    expect(q(host, '[role="separator"][aria-label="Resize Priority"]')?.getAttribute("tabindex")).toBe("0");
    expect(q(host, "[data-zoom-horizontal-scroll-ok]")?.contains(table ?? null)).toBe(true);
  });

  it("is a plain table without groups or subtasks", () => {
    const flat = POOL.filter((t) => !t.parent && !POOL.some((c) => c.parent === t.id) && t.status === "open");
    const { host } = mount({ delivered: [], tasks: flat });
    expect(q(host, "table")?.hasAttribute("role")).toBe(false);
    expect(qa(host, "tr[aria-level]")).toHaveLength(0);
    expect(rowIds(host)).toHaveLength(flat.length);
  });
});

describe("ttv/15 TaskTable sorting", () => {
  it("cycles asc, desc and off on click and adds keys on Shift-click with index badges", () => {
    const m = mount();
    click(sortButton(m.host, "priority"));
    expect(m.state.sorting).toEqual([{ by: "priority", dir: "asc" }]);
    expect(th(m.host, "priority")?.getAttribute("aria-sort")).toBe("ascending");
    expect(q(m.host, "[data-sort-index]")).toBeNull();

    click(sortButton(m.host, "due"), { shiftKey: true });
    expect(m.state.sorting).toEqual([
      { by: "priority", dir: "asc" },
      { by: "due", dir: "asc" },
    ]);
    expect(q(th(m.host, "priority") ?? m.host, "[data-sort-index]")?.dataset.sortIndex).toBe("1");
    expect(q(th(m.host, "due") ?? m.host, "[data-sort-index]")?.dataset.sortIndex).toBe("2");
    click(sortButton(m.host, "title"), { shiftKey: true });
    expect(q(th(m.host, "title") ?? m.host, "[data-sort-index]")?.dataset.sortIndex).toBe("3");

    click(sortButton(m.host, "priority"));
    expect(m.state.sorting).toEqual([{ by: "priority", dir: "desc" }]);
    expect(th(m.host, "priority")?.getAttribute("aria-sort")).toBe("descending");
    expect(q(m.host, "[data-sort-index]")).toBeNull();
    click(sortButton(m.host, "priority"));
    expect(m.state.sorting).toEqual([]);
    expect(th(m.host, "priority")?.getAttribute("aria-sort")).toBe("none");
    click(sortButton(m.host, "priority"));
    expect(m.state.sorting).toEqual([{ by: "priority", dir: "asc" }]);
  });
});

describe("ttv/15 TaskTable columns", () => {
  const openMenu = (host: HTMLElement) => {
    click(q(host, 'thead button[aria-label="Columns"]'));
    return document.body;
  };

  it("shows, moves, pins and resets columns through the column menu, persisting to state", () => {
    const m = mount();
    const menu = openMenu(m.host);
    click(q(q(menu, '[data-column-option="project"]') ?? menu, '[role="checkbox"]'));
    expect(m.state.columns.visibility.project).toBe(true);
    expect(th(m.host, "project")).not.toBeNull();

    click(q(menu, '[aria-label="Move Priority right"]'));
    expect(m.state.columns.order.indexOf("priority")).toBeGreaterThan(m.state.columns.order.indexOf("labels"));
    expect(q(menu, '[aria-label="Move Task left"]')).toBeNull();
    expect((q(menu, '[aria-label="Move Title left"]') as HTMLButtonElement | null)?.disabled).toBe(true);

    click(byText(menu, "button", "Pin task column"));
    expect(m.state.columns.pinned).toEqual(["select", "id", "title"]);
    expect(th(m.host, "title")?.style.position).toBe("sticky");
    expect(th(m.host, "title")?.style.left).toBe(`${m.state.columns.sizing.select + m.state.columns.sizing.id}px`);

    click(byText(menu, "button", "Reset columns"));
    expect(m.state.columns).toEqual(DEFAULT_VIEW_STATE.columns);
    expect(th(m.host, "project")).toBeNull();
  });

  it("hides a column from the menu", () => {
    const m = mount();
    const menu = openMenu(m.host);
    click(q(q(menu, '[data-column-option="labels"]') ?? menu, '[role="checkbox"]'));
    expect(m.state.columns.visibility.labels).toBe(false);
    expect(th(m.host, "labels")).toBeNull();
    expect((q(q(menu, '[data-column-option="title"]') ?? menu, '[role="checkbox"]') as HTMLButtonElement | null)?.disabled).toBe(true);
  });

  it("resizes with the keyboard and by dragging the handle", () => {
    const m = mount();
    const handle = () => q(m.host, '[data-resize-handle="priority"]');
    const start = m.state.columns.sizing.priority;
    key(handle(), "ArrowRight");
    expect(m.state.columns.sizing.priority).toBe(start + 16);
    key(handle(), "ArrowRight", { shiftKey: true });
    key(handle(), "ArrowLeft");
    expect(m.state.columns.sizing.priority).toBe(start + 64);
    expect(handle()?.getAttribute("aria-valuenow")).toBe(String(start + 64));
    key(handle(), "Home");
    expect(m.state.columns.sizing.priority).toBe(72);

    pointer(handle(), "pointerdown", 100);
    pointer(handle(), "pointermove", 160);
    expect(m.state.columns.sizing.priority).toBe(72);
    expect(handle()?.getAttribute("aria-valuenow")).toBe("132");
    pointer(handle(), "pointerup", 160);
    expect(m.state.columns.sizing.priority).toBe(132);
  });

  it("resizes the title that fills the free room from the width it has on screen", () => {
    const rect = vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ width: 700 } as DOMRect);
    const m = mount();
    const handle = () => q(m.host, '[data-resize-handle="title"]');
    expect(handle()?.getAttribute("aria-valuenow")).toBe("700");
    key(handle(), "ArrowRight");
    expect(m.state.columns.sizing.title).toBe(716);
    const n = mount();
    const other = q(n.host, '[data-resize-handle="title"]');
    pointer(other, "pointerdown", 100);
    pointer(other, "pointermove", 140);
    pointer(other, "pointerup", 140);
    expect(n.state.columns.sizing.title).toBe(740);
    rect.mockRestore();
  });

  it("never shrinks a title wider than the largest column width when asked to grow it", () => {
    const rect = vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ width: 900 } as DOMRect);
    const m = mount();
    const handle = () => q(m.host, '[data-resize-handle="title"]');
    expect(handle()?.getAttribute("aria-valuemax")).toBe("900");
    key(handle(), "ArrowRight");
    key(handle(), "End");
    pointer(handle(), "pointerdown", 100);
    pointer(handle(), "pointermove", 140);
    pointer(handle(), "pointerup", 140);
    expect(m.state.columns.sizing.title).toBe(360);
    key(handle(), "ArrowLeft");
    expect(m.state.columns.sizing.title).toBe(800);
    rect.mockRestore();
  });

  it("keeps the header over its cells when a stored pin gains the Id column", () => {
    const columns = parseViewState({ v: 2, columns: { ...beforeWho(), pinned: ["select", "title"] } }, "inbox").columns;
    const { host } = mount({ state: { columns } });
    const heads = qa(host, "thead th").flatMap((h) => h.dataset.column ?? []);
    const cells = qa(q(host, "tr[data-task-row]") ?? host, "td[data-cell]").map((td) => td.dataset.cell);
    expect(heads.slice(1)).toEqual(cells);
    expect(th(host, "title")?.style.position).toBe("sticky");
  });

  it("keeps widths and visibility per view state (A to B)", () => {
    const a: ViewStateV2 = { ...DEFAULT_VIEW_STATE, columns: { ...DEFAULT_VIEW_STATE.columns, sizing: { ...DEFAULT_VIEW_STATE.columns.sizing, priority: 222 }, visibility: { ...DEFAULT_VIEW_STATE.columns.visibility, project: true } } };
    const m = mount({ state: a });
    const widthOf = (id: string) => {
      const i = qa(m.host, "thead th").findIndex((h) => h.dataset.column === id);
      return qa(m.host, "col")[i]?.style.width;
    };
    expect(widthOf("priority")).toBe("222px");
    expect(th(m.host, "project")).not.toBeNull();
    m.rerender({ state: DEFAULT_VIEW_STATE, storageKey: "ttv15-b" });
    expect(widthOf("priority")).toBe(`${DEFAULT_VIEW_STATE.columns.sizing.priority}px`);
    expect(th(m.host, "project")).toBeNull();
  });
});

describe("ttv/15 TaskTable rows and selection", () => {
  it("tells the view its signal, so the section can say it once", () => {
    const held = mount();
    const host = document.createElement("div");
    const root = createRoot(host);
    roots.push({ root, host });
    function Probe() {
      return <p>{JSON.stringify(useViewSignal())}</p>;
    }
    act(() => root.render(<Probe />));
    const shown = new Set(visibleRowIds());
    const expected = viewSignal(POOL.filter((t) => shown.has(t.id)), NOW);
    expect(expected).not.toBeNull();
    expect(JSON.parse(host.textContent ?? "null")).toEqual(expected);
    expect(held.host.querySelectorAll("tr[data-task-row]").length).toBeGreaterThan(0);
  });

  it("anchors the row picker in the title cell", () => {
    const m = mount();
    const id = rowIds(m.host)[0] ?? "";
    act(() => openRowPicker({ id, kind: "assign" }));
    const anchor = q(m.host, `tr[data-task-row="${id}"] [data-picker-anchor]`);
    expect(anchor?.closest("td")?.dataset.cell).toBe("title");
    act(() => openRowPicker(null));
  });
  it("puts data-task-row on <tr> and registers the visible order", () => {
    const { host } = mount();
    const rows = qa(host, "tbody tr[data-task-row]");
    expect(rows.length).toBeGreaterThan(5);
    expect(rows.every((r) => r.localName === "tr")).toBe(true);
    expect(visibleRowIds()).toEqual(rowIds(host).filter((id, i, all) => all.indexOf(id) === i));
  });

  it("click opens, Cmd-click and x toggle, Shift-click selects a range, the box toggles one row", () => {
    const { host } = mount();
    const ids = visibleRowIds();
    const row = (id: string) => q(host, `tr[data-task-row="${id}"]`);
    click(row(ids[0] as string));
    expect(selectedId()).toBe(ids[0]);
    expect(openTask).toHaveBeenCalledWith(ids[0]);

    click(row(ids[2] as string), { metaKey: true });
    expect(multiIds()).toEqual([ids[0], ids[2]]);
    expect(row(ids[2] as string)?.dataset.picked).toBe("true");

    click(row(ids[3] as string), { shiftKey: true });
    expect(multiIds()).toEqual(ids.slice(2, 4));

    clearMulti();
    select(null);
    act(() => void toggleMulti(ids[1] as string));
    expect(multiIds()).toEqual([ids[1]]);

    clearMulti();
    select(null);
    click(q(row(ids[4] as string) ?? host, '[role="checkbox"][aria-label^="Select"]'));
    expect(multiIds()).toEqual([ids[4]]);
    expect(openTask).toHaveBeenCalledTimes(1);
  });

  it("selects all and none from the header box", () => {
    const { host } = mount();
    const all = q(host, '[aria-label="Select all tasks"]');
    click(all);
    expect(multiIds()).toEqual(visibleRowIds());
    expect(all?.getAttribute("aria-checked")).toBe("true");
    click(all);
    expect(multiIds()).toEqual([]);
  });

  it("j/k and Shift+J/K walk the table's visible order", () => {
    const { host } = mount();
    const ids = visibleRowIds();
    act(() => moveSelection(1));
    expect(selectedId()).toBe(ids[0]);
    act(() => moveSelection(1));
    expect(selectedId()).toBe(ids[1]);
    act(() => extendSelection(1));
    expect(multiIds()).toEqual([ids[1], ids[2]]);
    expect(q(host, `tr[data-task-row="${ids[1]}"]`)?.tabIndex).toBe(-1);
    expect(q(host, `tr[data-task-row="${ids[2]}"]`)?.tabIndex).toBe(0);
  });

  it("Alt+arrow reorder has a manual place only when the model can reorder", () => {
    const m = mount();
    const id = rowIds(m.host).find((x) => (rowPlace(x)?.siblings.findIndex((t) => t.id === x) ?? 0) > 0) as string;
    const place = rowPlace(id);
    expect(place?.manual).toBe(true);
    expect(planMove(place?.siblings ?? [], id, -1)).not.toBeNull();
    m.rerender({ state: { ...m.state, sorting: [{ by: "priority", dir: "asc" }] } });
    expect(rowPlace(id)).toMatchObject({ manual: false, sorted: true });
  });

  it("dedupes label-copy rows for selection and keeps copies off the tab order", () => {
    const { host } = mount({ fx: FX.inbox, state: { grouping: ["label"] } });
    const ids = rowIds(host);
    expect(new Set(ids).size).toBeLessThan(ids.length);
    expect(visibleRowIds()).toEqual([...new Set(ids)]);
    const copies = qa(host, "tr[data-task-row]").filter((r, i, all) => all.findIndex((x) => x.dataset.taskRow === r.dataset.taskRow) !== i);
    expect(copies.length).toBeGreaterThan(0);
    expect(copies.every((r) => r.tabIndex === -1)).toBe(true);
    expect(qa(host, "tr[draggable]")).toHaveLength(0);
  });
});

describe("ttv/15 TaskTable groups, subtasks and density", () => {
  it("collapses a group by id and expands subtasks, with aria-expanded and levels", () => {
    const { host } = mount();
    const groupRow = q(host, 'tr[data-group-row="s:Doing"]');
    expect(groupRow?.getAttribute("aria-level")).toBe("1");
    expect(q(groupRow ?? host, "th")?.getAttribute("scope")).toBe("row");
    const before = rowIds(host);
    expect(before).toContain("a01");
    const toggle = q(groupRow ?? host, "button[aria-expanded]");
    expect(toggle?.getAttribute("aria-expanded")).toBe("true");
    click(toggle);
    expect(q(host, 'tr[data-group-row="s:Doing"] button')?.getAttribute("aria-expanded")).toBe("false");
    expect(rowIds(host)).not.toContain("a01");
    click(q(host, 'tr[data-group-row="s:Doing"] button'));

    const parent = q(host, 'tr[data-task-row="a01"]');
    expect(parent?.getAttribute("aria-expanded")).toBe("true");
    expect(q(host, 'tr[data-task-row="a03"]')?.getAttribute("aria-level")).toBe("3");
    click(q(parent ?? host, 'button[aria-label="Collapse subtasks"]'));
    expect(rowIds(host)).not.toContain("a03");
    expect(q(host, 'tr[data-task-row="a01"]')?.getAttribute("aria-expanded")).toBe("false");
    expect(JSON.parse(window.localStorage.getItem("shards.collapsed.parents") ?? "[]")).toContain("a01");
  });

  it("levels follow shown headers and copies", () => {
    const rows = [
      { kind: "group", id: "group:a", depth: 0, groupPath: ["a"], group: { key: "a" }, collapsed: false },
      { kind: "task", id: "t1", taskId: "t1", depth: 0, groupPath: ["a"] },
      { kind: "task", id: "t2", taskId: "t2", depth: 1, groupPath: ["a"] },
      { kind: "task", id: "t1@b", taskId: "t1", depth: 0, groupPath: ["b"] },
    ] as never[];
    expect(ariaLevels(rows)).toEqual([1, 2, 3, 1]);
    expect([...copyRows(rows)]).toEqual(["t1@b"]);
  });

  it("keeps rows one 36px line at both densities", () => {
    for (const density of ["comfortable", "compact"] as const) {
      const m = mount({ state: { density } });
      expect(q(m.host, "table")?.dataset.density).toBe(density);
      expect(qa(m.host, "tr[data-task-row] td").every((td) => td.className.includes("h-(--task-row-h-compact)") && td.className.includes("border-b"))).toBe(true);
    }
  });

  it("shows the R28 filtered-to-zero state with Clear filters", () => {
    const filters: TaskFilters = { labels: ["no-such-label"] };
    const { host } = mount({ state: { filters }, filters });
    expect(q(host, "table")).toBeNull();
    expect(host.textContent).toContain("No tasks match these filters");
    expect(byText(host, "button", "Clear filters")).not.toBeNull();
  });
});

describe("group roll-up needs you", () => {
  const base = { id: "t-r", type: "task", title: "R", status: "claimed", priority: "normal", owner: "codex", claimed_by: "codex", blocks: [], blocked_by: [], tags: [] } as unknown as Task;

  it("counts a question, also beside an error, and not a task that only waits", () => {
    expect(rollup([{ ...base, blocked_by: ["t-x"], blocked_by_unsatisfied: ["t-x"] }], NOW).needs).toBe(0);
    expect(rollup([{ ...base, tags: ["needs-input", "error"] }], NOW).needs).toBe(1);
  });
});


describe("v5 plain-text rows", () => {
  const base = { id: "t-7QF2", type: "task", title: "Fix flaky test", status: "claimed", priority: "urgent", owner: "lennard", claimed_by: "codex", blocks: [], blocked_by: [], tags: ["ci", "bug"], due: "2030-12-31" } as unknown as Task;
  const cellText = (host: HTMLElement, id: string, col: string) => q(host, `tr[data-task-row="${id}"] td[data-cell="${col}"]`)?.textContent ?? null;

  it("writes every column as words, with who holds it and labels on one line", () => {
    const other = { ...base, id: "t-4XR5", status: "open", priority: "normal", claimed_by: null, tags: [], due: null } as unknown as Task;
    const { host } = mount({ delivered: [], tasks: [base, other] });
    expect(["id", "state", "who", "priority", "labels"].map((c) => cellText(host, "t-7QF2", c))).toEqual(["t-7QF2", "claimed", "codex", "urgent", "ci, bug"]);
    // Nobody holds it: the owner is who. A normal priority and an empty cell stay blank.
    expect(["state", "who", "priority", "labels", "due"].map((c) => cellText(host, "t-4XR5", c))).toEqual(["open", "lennard", "", "", ""]);
    expect(q(host, "tbody [data-slot=avatar], tbody img")).toBeNull();
    expect(qa(host, "tbody td[data-cell] *").filter((e) => /\brounded-full\b.*\bborder\b/.test(e.getAttribute("class") ?? "") && e.getAttribute("role") !== "checkbox")).toEqual([]);
  });

  it("opens the label view from a label without opening the task", () => {
    const { host } = mount({ delivered: [], tasks: [base] });
    click(byText(q(host, 'td[data-cell="labels"]') ?? host, '[role="link"]', "bug"));
    expect(window.location.hash).toBe("#/label/bug");
    expect(openTask).not.toHaveBeenCalled();
    window.location.hash = "";
  });

  it("sorts by who", () => {
    const m = mount();
    click(sortButton(m.host, "who"));
    expect(m.state.sorting).toEqual([{ by: "who", dir: "asc" }]);
  });
});
