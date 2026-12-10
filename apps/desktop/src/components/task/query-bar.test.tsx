// @vitest-environment jsdom
/**
 * ttv/12: the query bar, chips, Filter menu, Save view and the modified strip on the real stores
 * and jsdom. A mounted TaskView carries the strip under its header; a probe beside it reads the
 * rows the engine computes from the same stored state, so what the bar writes is what the list shows.
 */
import { act, useMemo } from "react";
import { createRoot, type Root } from "react-dom/client";
import { format, subDays } from "date-fns";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mk = (id: string, over: Partial<Task>): Task =>
  ({ id, type: "task", title: id, tags: [], status: "open", priority: "normal", owner: "lennard", claimed_by: null, project: null, blocks: [], blocked_by: [], created: "2026-11-01T00:00:00Z", updated: "2026-11-01T00:00:00Z", ...over }) as Task;

const env = vi.hoisted(() => ({ navigate: vi.fn(), tasks: [] as unknown[] }));

vi.mock("@/lib/hooks", async () => ({
  ...(await import("@/lib/working-set-hooks")).workingSetHooks(
    () => ({ data: env.tasks, isLoading: false, error: null }),
    () => ({ data: [{ id: "n-1", title: "Shards launch" }] }),
  ),
  useMemberMap: () => new Map([["lennard", { id: "lennard", name: "Lennard" }], ["maya", { id: "maya", name: "Maya" }]]),
  useMembers: () => ({ data: [{ id: "lennard", name: "Lennard" }, { id: "maya", name: "Maya" }] }),
  useLabels: () => [{ name: "ops", count: 1 }, { name: "admin", count: 1 }],
  useMe: () => "lennard",
}));
vi.mock("@/lib/router", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/router")>();
  return { ...actual, navigate: env.navigate };
});
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
vi.mock("@/components/task/actions", () => ({ useTaskActions: () => ({}), usePatchMany: () => ({ mutate: vi.fn() }) }));
vi.mock("@/components/task/BulkBar", () => ({ BulkBar: () => null }));
vi.mock("@/app/FocusControls", () => ({ FocusToggle: () => null }));

import { savedViews } from "@/lib/saved-views";
import { filtersActive } from "@/lib/view-options";
import { DEFAULT_VIEW_STATE } from "@/lib/view-state";
import { FilteredToZero, FilterChips } from "./FilterChips";
import { FilterMenu } from "./FilterMenu";
import { useViewOptions } from "./hooks";
import { TaskView } from "./TaskView";
import type { TaskGroupSpec } from "./TaskList";
import { useTaskViewModel } from "./useTaskTable";

const TODAY = format(new Date(), "yyyy-MM-dd");
const LAST_WEEK = format(subDays(new Date(), 10), "yyyy-MM-dd");

const TASKS = [
  mk("a", { title: "Alpha", priority: "urgent", due: TODAY, tags: ["ops"] }),
  mk("b", { title: "Bravo", priority: "urgent", owner: "maya", tags: ["admin"] }),
  mk("c", { title: "Charlie", priority: "low", project: "n-1" }),
  mk("d", { title: "Delta", priority: "high", due: LAST_WEEK, tags: ["ops"] }),
];

function Page() {
  const vo = useViewOptions("today");
  const delivered = useMemo<TaskGroupSpec[]>(() => [{ key: "all", tasks: TASKS, reorder: true }], []);
  const model = useTaskViewModel({ delivered, storageKey: "today", state: vo.state, setState: vo.setState, ctx: vo.ctx });
  const ids = model.pipeline.visibleTaskIds;
  return (
    <TaskView title="Today" below={<FilterChips filters={vo.options.filters} onChange={vo.setFilters} />} toolbar={<FilterMenu filters={vo.options.filters} onChange={vo.setFilters} />}>
      <div data-rows="">{ids.join(",")}</div>
      {ids.length === 0 && filtersActive(vo.options.filters) && <FilteredToZero filters={vo.options.filters} onChange={vo.setFilters} />}
    </TaskView>
  );
}

let root: Root;
let host: HTMLDivElement;

const draw = (node: React.ReactNode = <Page />) => act(() => root.render(node));
const q = <T extends Element = HTMLElement>(sel: string) => document.querySelector<T>(sel);
const rows = () => q("[data-rows]")?.textContent ?? "";
const stored = (key = "shards.view.today") => JSON.parse(localStorage.getItem(key) ?? "null") as Record<string, unknown> | null;
const click = (el: Element | null | undefined) => act(() => void el?.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const byText = (sel: string, text: string) => [...document.querySelectorAll<HTMLElement>(sel)].find((e) => e.textContent?.trim() === text) ?? null;
const chipLabels = () => [...document.querySelectorAll("[data-filter-chip]")].map((c) => c.textContent?.trim());
const input = () => q<HTMLInputElement>('input[aria-label="Filter query"]') as HTMLInputElement;
const key = (el: Element, k: string) => act(() => void el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true })));
function type(el: HTMLInputElement, value: string, caret = value.length) {
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(el, value);
    el.setSelectionRange(caret, caret);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
const focus = (el: HTMLElement) => act(() => el.focus());
const mode = (m: "Chips" | "Query") => click(byText("button", m));
const editQuery = () => {
  click(q("[data-filter-trigger]"));
  click(byText("button", "Edit query"));
};

beforeEach(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as typeof ResizeObserver;
  localStorage.clear();
  window.location.hash = "#/today";
  env.navigate.mockClear();
  env.tasks = TASKS;
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  document.body.innerHTML = "";
});

describe("ttv/12 query bar", () => {
  it("shows an empty query only on demand and keeps a draft until the editor is closed", () => {
    draw();
    expect(q("[data-query-bar]")).toBeNull();
    editQuery();
    expect(input()).toBe(document.activeElement);
    type(input(), "(");
    expect(q("[data-query-error]")).not.toBeNull();
    type(input(), "p1");
    expect(rows()).toBe("a,b");
    type(input(), "");
    expect(input()).toBe(document.activeElement);
    click(q('button[aria-label="Close query editor"]'));
    expect(q("[data-query-bar]")).toBeNull();
    expect(q("[data-filter-trigger]")).toBe(document.activeElement);
  });

  it("does not carry an open editor across two label destinations", () => {
    window.location.hash = "#/label/ops";
    draw();
    editQuery();
    type(input(), "(");
    window.location.hash = "#/label/admin";
    act(() => window.dispatchEvent(new HashChangeEvent("hashchange")));
    expect(q("[data-query-bar]")).toBeNull();
    window.location.hash = "#/label/ops";
    act(() => window.dispatchEvent(new HashChangeEvent("hashchange")));
    expect(q("[data-query-bar]")).toBeNull();
  });

  it("applies a valid query as it is typed: the rows, the stored state and the count follow", () => {
    draw();
    expect(rows()).toBe("a,b,c,d");
    editQuery();
    type(input(), "p1 & @ops");
    expect(rows()).toBe("a");
    expect(stored()).toMatchObject({ v: 2, query: "p1 & @ops" });
    expect(q("[data-query-count]")?.textContent).toContain("1 of 2");
  });

  it("highlights tokens: operators, terms, names, and the overdue term in its own tone", () => {
    draw();
    editQuery();
    type(input(), "(today | overdue) & @ops");
    const kinds = [...document.querySelectorAll("[data-view-query] [data-token]")].map((e) => [e.getAttribute("data-token"), e.textContent]);
    expect(kinds).toEqual([["operator", "("], ["term", "today"], ["operator", "|"], ["term", "overdue"], ["operator", ")"], ["operator", "&"], ["term", "@"], ["name", "ops"]]);
    expect(q("[data-view-query]")?.textContent).toBe("(today | overdue) & @ops");
    expect(byText("[data-token]", "overdue")?.className).toContain("text-warning");
  });

  it("an invalid query keeps the last valid result and shows the message and position", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "p1 & today" }));
    draw();
    expect(rows()).toBe("a");
    mode("Query");
    type(input(), "p1 & (today");
    expect(rows()).toBe("a");
    expect(stored()?.query).toBe("p1 & today");
    const err = q("[data-query-error]");
    expect(err?.textContent).toContain("Missing closing parenthesis");
    expect(err?.textContent).toContain("character 6");
    expect(err?.textContent).toContain("last valid results");
    expect(input().getAttribute("aria-invalid")).toBe("true");
    expect(q('[data-token="error"]')?.textContent).toBe("(");
    // Fixing the text applies it and clears the message.
    type(input(), "p1 & (today)");
    expect(q("[data-query-error]")).toBeNull();
    expect(stored()?.query).toBe("p1 & (today)");
  });

  it("suggests terms: arrows then Enter accept, Tab accepts a typed prefix, Esc closes", () => {
    draw();
    editQuery();
    focus(input());
    type(input(), "ov");
    expect(input().getAttribute("aria-expanded")).toBe("true");
    const options = [...document.querySelectorAll('[role="option"]')];
    expect(options.map((o) => o.textContent)).toEqual(expect.arrayContaining(["overdueterm"]));
    key(input(), "Escape");
    expect(q('[role="listbox"]')).toBeNull();
    type(input(), "o");
    type(input(), "ov");
    key(input(), "ArrowDown");
    expect(input().getAttribute("aria-activedescendant")).toMatch(/-opt-0$/);
    key(input(), "Enter");
    expect(input().value).toBe("overdue");
    expect(stored()?.query).toBe("overdue");

    type(input(), "overdue & assigned t");
    key(input(), "Tab");
    expect(input().value).toBe("overdue & assigned to: ");
    // The value list for the key opens next: members and `me`.
    expect([...document.querySelectorAll('[role="option"]')].map((o) => o.textContent)).toEqual(expect.arrayContaining(["memember", "Mayamember"]));
  });

  it("Tab leaves the field when nothing was typed to complete", () => {
    draw();
    editQuery();
    focus(input());
    key(input(), "ArrowDown");
    const tab = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true });
    act(() => void input().dispatchEvent(tab));
    expect(tab.defaultPrevented).toBe(false);
    expect(input().value).toBe("");
  });

  it("names the field and the listbox for assistive tech", () => {
    draw();
    editQuery();
    focus(input());
    type(input(), "p");
    expect(input().getAttribute("role")).toBe("combobox");
    expect(input().getAttribute("aria-controls")).toBe(q('[role="listbox"]')?.id);
    expect(q('[role="listbox"]')?.getAttribute("aria-label")).toBe("Filter suggestions");
    expect(byText("button", "Query")?.getAttribute("aria-pressed")).toBe("true");
  });
});

describe("ttv/12 chips", () => {
  it("shows the friendly chips of a simple query and rewrites the text when one is removed", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "(today | overdue) & p1" }));
    draw();
    expect(chipLabels()).toEqual(["Due: Today, Overdue", "Priority: Urgent"]);
    click(q('button[aria-label="Remove filter Priority: Urgent"]'));
    expect(stored()?.query).toBe("today | overdue");
    expect(chipLabels()).toEqual(["Due: Today, Overdue"]);
  });

  it("typing a negation turns the chips into one Custom query chip that opens the editor", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "today | overdue" }));
    draw();
    editQuery();
    type(input(), "(today | overdue) & !@admin");
    mode("Chips");
    expect(chipLabels()).toEqual(["Due: Today, Overdue", "Not Label: admin"]);
    mode("Query");
    type(input(), "p1 | @admin");
    mode("Chips");
    expect(chipLabels()).toEqual(["Custom query"]);
    click(q('[data-filter-chip="custom"]'));
    expect(q('input[aria-label="Filter query"]')).not.toBeNull();
    expect(document.activeElement).toBe(input());
    expect(input().value).toBe("p1 | @admin");
  });

  it("legacy v1 filters show the chips they always did, and filter the same rows", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ group: "default", sort: "manual", dir: "asc", density: "comfortable", filters: { priority: ["urgent"], labels: ["ops"], assignees: ["lennard"] } }));
    draw();
    expect(chipLabels()).toEqual(["Priority: Urgent", "Label: ops", "Assignee: Lennard"]);
    expect(rows()).toBe("a");
  });

  it("the first edit folds the v1 filters into the query: one source of truth", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ group: "priority", sort: "manual", dir: "asc", filters: { priority: ["urgent"], labels: ["ops"] } }));
    draw();
    click(q('button[aria-label="Remove filter Label: ops"]'));
    const raw = stored();
    expect(raw?.query).toBe("p1");
    expect(raw).not.toHaveProperty("filters");
    expect(raw).toMatchObject({ group: "priority" });
    expect(rows()).toBe("a,b");
    expect(chipLabels()).toEqual(["Priority: Urgent"]);
  });

  it("R28: a query that leaves no row shows the filtered-to-zero state, and Clear filters empties the query", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "p4 & @ops" }));
    draw();
    expect(rows()).toBe("");
    expect(host.textContent).toContain("No tasks match these filters");
    expect(host.textContent).toContain("Priority: Low · Label: ops");
    // The empty state owns the only Clear filters button.
    expect(document.querySelectorAll("button")).toBeDefined();
    expect([...host.querySelectorAll("button")].filter((b) => b.textContent?.trim() === "Clear filters")).toHaveLength(1);
    click(byText("button", "Clear filters"));
    expect(stored()?.query).toBe("");
    expect(rows()).toBe("a,b,c,d");
  });

  it("R28 names a custom query as such", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "(p4 | p3) & (@ops | @admin)" }));
    draw();
    expect(rows()).toBe("");
    expect(host.textContent).toContain("Priority: Low, Normal · Label: ops, admin");
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "p4 | (p3 & @ops)" }));
    act(() => window.dispatchEvent(new Event("storage")));
    expect(host.textContent).toContain("Custom query");
  });
});

describe("ttv/12 Filter menu", () => {
  it("edits the query text and keeps the parts it does not own", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "#Shards launch" }));
    draw();
    click(q("[data-filter-trigger]"));
    const urgent = byText("[data-filter-menu] label", "Urgent")?.querySelector("button") as HTMLElement;
    click(urgent);
    expect(stored()?.query).toBe("p1 & #Shards launch");
    click(byText("[data-filter-menu] label", "@ops")?.querySelector("button"));
    expect(stored()?.query).toBe("p1 & @ops & #Shards launch");
    expect(chipLabels()).toEqual(["Priority: Urgent", "Label: ops", "Project: Shards launch"]);
    // Unchecking removes only its own clause.
    click(byText("[data-filter-menu] label", "Urgent")?.querySelector("button"));
    expect(stored()?.query).toBe("@ops & #Shards launch");
  });

  it("checks a label selected with different casing and clears it in one click", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "@OPS" }));
    draw();
    click(q("[data-filter-trigger]"));
    const options = [...document.querySelectorAll("[data-filter-menu] label")].filter(el => el.textContent?.toLowerCase() === "@ops");
    expect(options).toHaveLength(1);
    expect(options[0].querySelector("button")?.getAttribute("aria-checked")).toBe("true");
    click(options[0].querySelector("button"));
    expect(stored()?.query).toBe("");
  });

  it("checks Assignee boxes from `assigned to:` terms, including me", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "assigned to: me | assigned to: Maya" }));
    draw();
    click(q("[data-filter-trigger]"));
    const box = (label: string) => byText("[data-filter-menu] label", label)?.querySelector("button")?.getAttribute("aria-checked");
    expect(box("Lennard")).toBe("true");
    expect(box("Maya")).toBe("true");
    expect(box("Unassigned")).toBe("false");
    click(byText("[data-filter-menu] label", "Maya")?.querySelector("button"));
    expect(stored()?.query).toBe("assigned to: me");
  });
});

describe("ttv/12 Save view", () => {
  it("saves the list as a view with its scope baked into the query, and keeps only the checked parts", () => {
    localStorage.setItem("shards.view.today", JSON.stringify({ v: 2, query: "p1", grouping: ["priority"], sorting: [{ by: "title", dir: "desc" }], density: "compact" }));
    draw();
    click(q("[data-filter-trigger]"));
    click(q("[data-save-view]"));
    const popover = q("[data-save-view-popover]") as HTMLElement;
    expect(popover.textContent).toContain("(overdue | today) & p1");
    expect(popover.textContent).toContain("1 Title ↓");
    expect((popover.querySelector("input") as HTMLInputElement).value).toBe("Today");
    click(popover.querySelector('button[role="checkbox"][id$="-sorting"]'));
    type(popover.querySelector("input") as HTMLInputElement, "Mine, urgent");
    act(() => void popover.querySelector("form")?.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
    const [view] = savedViews.snapshot().views;
    expect(view.name).toBe("Mine, urgent");
    expect(view.state).toMatchObject({ query: "(overdue | today) & p1", grouping: ["priority"], sorting: [], density: "compact" });
    expect(env.navigate).toHaveBeenCalledWith(`/view/${view.id}`);
  });

  it("needs a name, and the list itself is untouched by saving", () => {
    draw();
    click(q("[data-filter-trigger]"));
    click(q("[data-save-view]"));
    const popover = q("[data-save-view-popover]") as HTMLElement;
    type(popover.querySelector("input") as HTMLInputElement, "   ");
    const submit = [...popover.querySelectorAll("button")].find((b) => b.getAttribute("type") === "submit") as HTMLButtonElement;
    expect(submit.disabled).toBe(true);
    expect(savedViews.snapshot().views).toHaveLength(0);
  });

  it("is offered on a regular list and not on a saved view", () => {
    draw();
    click(q("[data-filter-trigger]"));
    expect(q("[data-save-view]")).not.toBeNull();
    const id = savedViews.create("Open", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    window.location.hash = `#/view/${id}`;
    act(() => window.dispatchEvent(new HashChangeEvent("hashchange")));
    expect(q("[data-save-view]")).toBeNull();
  });
});
