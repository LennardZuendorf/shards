// @vitest-environment jsdom
/**
 * ttv/13: the New view dialog (live query validation, start from the current list), the manager
 * (list, export, import) and the rename, edit-query and delete dialogs, on the real store and jsdom.
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";
import { hasUnsaved, resetUnsaved } from "@/lib/unsaved";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mk = (id: string, over: Partial<Task>): Task =>
  ({ id, type: "task", title: id, tags: [], status: "open", priority: "normal", owner: "lennard", claimed_by: null, project: null, blocks: [], blocked_by: [], created: "2026-11-01T00:00:00Z", updated: "2026-11-01T00:00:00Z", ...over }) as Task;

const env = vi.hoisted(() => ({
  route: { name: "inbox", path: "/inbox", params: {} as Record<string, string>, query: new URLSearchParams() },
  navigate: vi.fn(),
}));

vi.mock("@/lib/hooks", () => ({
  useTasks: () => ({ data: [mk("a", { priority: "urgent" }), mk("b", { priority: "low" }), mk("c", { priority: "urgent", status: "claimed" })] }),
  useProjects: () => ({ data: [{ id: "n-1", title: "Shards launch" }] }),
  useMemberMap: () => new Map(),
  useMe: () => "lennard",
}));
vi.mock("@/lib/router", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/router")>();
  return { ...actual, navigate: env.navigate, useRoute: () => env.route };
});
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { savedViews } from "@/lib/saved-views";
import { DEFAULT_VIEW_STATE } from "@/lib/view-state";
import { ManageViewsDialog } from "./ManageViewsDialog";
import { NewViewDialog } from "./NewViewDialog";
import { ViewDialogs, type ViewDialog } from "./ViewMenu";

let root: Root;
let host: HTMLDivElement;

const draw = (node: React.ReactNode) => act(() => root.render(node));
const q = <T extends Element = HTMLElement>(sel: string) => document.querySelector<T>(sel);
const byText = (sel: string, text: string) => [...document.querySelectorAll<HTMLElement>(sel)].find((e) => e.textContent?.trim() === text) as HTMLElement;
const click = (el: Element | null | undefined) => act(() => void el?.dispatchEvent(new MouseEvent("click", { bubbles: true })));
function type(el: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  act(() => {
    Object.getOwnPropertyDescriptor(proto, "value")?.set?.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
const submit = (form: HTMLFormElement) => act(() => void form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));

beforeEach(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as typeof ResizeObserver;
  localStorage.clear();
  env.navigate.mockClear();
  env.route = { name: "inbox", path: "/inbox", params: {}, query: new URLSearchParams() };
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  document.body.innerHTML = "";
});

describe("ttv/13 New view dialog", () => {
  it("is labelled, validates the query live and creates the view", () => {
    const onOpenChange = vi.fn();
    draw(<NewViewDialog open onOpenChange={onOpenChange} />);
    expect(q('[role="dialog"]')?.getAttribute("aria-labelledby")).toBeTruthy();
    const name = q<HTMLInputElement>("#new-view-name") as HTMLInputElement;
    const query = q<HTMLInputElement>('input[placeholder^="(today"]') as HTMLInputElement;
    const create = byText("button", "Create view") as HTMLButtonElement;
    expect(create.disabled).toBe(true);

    type(name, "Urgent");
    expect(create.disabled).toBe(false);
    type(query, "p1 &");
    expect(query.getAttribute("aria-invalid")).toBe("true");
    expect(document.body.textContent).toMatch(/at character \d+/);
    expect(create.disabled).toBe(true);

    type(query, "p1");
    expect(query.getAttribute("aria-invalid")).toBe("false");
    expect(document.body.textContent).toContain("2 open tasks match now.");
    expect(create.disabled).toBe(false);

    submit(q<HTMLFormElement>("form") as HTMLFormElement);
    const [view] = savedViews.snapshot().views;
    expect(view).toMatchObject({ name: "Urgent", state: { query: "p1", layout: "list" } });
    expect(env.navigate).toHaveBeenCalledWith(`/view/${view.id}`);
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("does not offer 'start from' on routes that are not lists", () => {
    env.route = { name: "notes", path: "/notes", params: {}, query: new URLSearchParams() };
    draw(<NewViewDialog open onOpenChange={() => {}} />);
    expect(q("#new-view-current")).toBeNull();
  });

  it("starts from the current list: bakes its scope into the query and keeps its grouping and sort", () => {
    env.route = { name: "project", path: "/project/n-1", params: { id: "n-1" }, query: new URLSearchParams() };
    localStorage.setItem("shards.view.project:n-1", JSON.stringify({ v: 2, layout: "table", grouping: ["due"], sorting: [{ by: "priority", dir: "asc" }], query: "p1", density: "comfortable" }));
    draw(<NewViewDialog open fromCurrent onOpenChange={() => {}} />);
    const query = q<HTMLInputElement>('input[placeholder^="(today"]') as HTMLInputElement;
    expect(query.value).toBe("#n-1 & p1");
    expect(q("#new-view-current")?.getAttribute("aria-checked")).toBe("true");

    click(q("#new-view-current"));
    expect(query.value).toBe("");
    click(q("#new-view-current"));
    expect(query.value).toBe("#n-1 & p1");

    type(q<HTMLInputElement>("#new-view-name") as HTMLInputElement, "Launch urgent");
    submit(q<HTMLFormElement>("form") as HTMLFormElement);
    expect(savedViews.snapshot().views[0]).toMatchObject({
      name: "Launch urgent",
      state: { query: "#n-1 & p1", layout: "table", grouping: ["due"], sorting: [{ by: "priority", dir: "asc" }] },
    });
  });

  it("keeps a hand-edited query when 'start from' is switched off", () => {
    draw(<NewViewDialog open fromCurrent onOpenChange={() => {}} />);
    const query = q<HTMLInputElement>('input[placeholder^="(today"]') as HTMLInputElement;
    expect(query.value).toBe("#Inbox");
    type(query, "#Inbox & p1");
    click(q("#new-view-current"));
    expect(query.value).toBe("#Inbox & p1");
  });
});

describe("re-review project ids stay readable", () => {
  it("the manager previews a baked project id as its title and keeps the id in the tooltip", () => {
    savedViews.create("Launch", { ...DEFAULT_VIEW_STATE, query: "#n-1 & p1" });
    draw(<ManageViewsDialog open onOpenChange={() => {}} />);
    const code = q("[data-view-manage-row] code") as HTMLElement;
    expect(code.textContent).toBe('#Shards launch & p1');
    expect(code.getAttribute("title")).toBe("#n-1 & p1");
  });

  it("the query field keeps the editable id text and explains each id under it", () => {
    draw(<NewViewDialog open onOpenChange={() => {}} />);
    const query = q<HTMLInputElement>('input[placeholder^="(today"]') as HTMLInputElement;
    type(query, "#n-1 & p1");
    expect(query.value).toBe("#n-1 & p1");
    expect(q("[data-query-project-hint]")?.textContent).toContain("n-1 = Shards launch");
    type(query, "#Inbox");
    expect(q("[data-query-project-hint]")).toBeNull();
  });
});

describe("ttv/13 Manage views dialog", () => {
  it("lists every view with its query, layout and live count, and its menu offers the actions", () => {
    savedViews.create("Open work", { ...DEFAULT_VIEW_STATE, query: "p1", layout: "table" });
    savedViews.create("Everything");
    draw(<ManageViewsDialog open onOpenChange={() => {}} />);
    expect(q('[role="dialog"]')?.getAttribute("aria-labelledby")).toBeTruthy();
    const rows = [...document.querySelectorAll("[data-view-manage-row]")];
    expect(rows.map((r) => r.querySelector("a")?.textContent)).toEqual(["Open work", "Everything"]);
    expect(rows[0].textContent).toContain("p1");
    expect(rows[0].textContent).toContain("2 open");
    expect(rows[1].textContent).toContain("No filter");
    expect(rows[1].textContent).toContain("3 open");
    expect(rows[0].querySelector('[aria-label="table layout"]')).not.toBeNull();
    expect(rows[0].querySelector('button[aria-label="Open work actions"]')).not.toBeNull();
  });

  it("shows the empty state", () => {
    draw(<ManageViewsDialog open onOpenChange={() => {}} />);
    expect(document.body.textContent).toContain("No saved views yet");
    expect((byText("button", "Export JSON") as HTMLButtonElement).disabled).toBe(true);
  });

  it("exports the document as JSON and imports it back, reporting the counts", () => {
    savedViews.create("Open work", { ...DEFAULT_VIEW_STATE, query: "p1" });
    draw(<ManageViewsDialog open onOpenChange={() => {}} />);
    click(byText("button", "Export JSON"));
    const json = (q<HTMLTextAreaElement>("#views-json") as HTMLTextAreaElement).value;
    expect(json).toBe(savedViews.exportJson());
    expect(q("#views-json")?.hasAttribute("readonly")).toBe(true);

    click(byText("button", "Import JSON"));
    const area = q<HTMLTextAreaElement>("#views-json") as HTMLTextAreaElement;
    expect(area.value).toBe("");
    expect((byText("button", "Import") as HTMLButtonElement).disabled).toBe(true);
    type(area, json);
    click(byText("button", "Import"));
    expect(document.body.textContent).toContain("Imported 1 view.");
    expect(savedViews.snapshot().views.map((v) => v.name)).toEqual(["Open work", "Open work"]);
  });

  it("reports an import error and changes nothing", () => {
    savedViews.create("Keep");
    draw(<ManageViewsDialog open onOpenChange={() => {}} />);
    click(byText("button", "Import JSON"));
    type(q<HTMLTextAreaElement>("#views-json") as HTMLTextAreaElement, "{nope");
    click(byText("button", "Import"));
    expect(document.body.textContent).toContain("Nothing imported.");
    expect(document.body.textContent).toContain("not valid JSON");
    expect(savedViews.snapshot().views.map((v) => v.name)).toEqual(["Keep"]);
  });

  it("imports with 'Replace my current views'", () => {
    savedViews.create("Old");
    const file = JSON.stringify({ v: 1, views: [{ id: "n1", name: "New", state: { v: 2, query: "p2" } }] });
    draw(<ManageViewsDialog open onOpenChange={() => {}} />);
    click(byText("button", "Import JSON"));
    type(q<HTMLTextAreaElement>("#views-json") as HTMLTextAreaElement, file);
    click(q("#views-replace"));
    click(byText("button", "Import"));
    expect(savedViews.snapshot().views.map((v) => v.name)).toEqual(["New"]);
  });
});

describe("ttv/13 rename, edit query and delete dialogs", () => {
  const show = (dialog: ViewDialog, onClose = vi.fn(), onDeleted?: (id: string) => void) => {
    draw(<ViewDialogs dialog={dialog} onClose={onClose} onDeleted={onDeleted} />);
    return onClose;
  };

  it("renames, refusing a blank name", () => {
    const id = savedViews.create("Old") as string;
    const onClose = show({ kind: "rename", id });
    const input = q<HTMLInputElement>("#rename-view-name") as HTMLInputElement;
    expect(input.value).toBe("Old");
    type(input, "   ");
    expect((byText("button", "Rename") as HTMLButtonElement).disabled).toBe(true);
    type(input, "New name");
    submit(q<HTMLFormElement>("form") as HTMLFormElement);
    expect(savedViews.snapshot().byId.get(id)?.name).toBe("New name");
    expect(onClose).toHaveBeenCalled();
  });

  it("edits the saved query, and the working query leaves the saved one alone", () => {
    const id = savedViews.create("V", { ...DEFAULT_VIEW_STATE, query: "p1" }) as string;
    show({ kind: "query", id, target: "saved" });
    const input = q<HTMLInputElement>('input[placeholder^="(today"]') as HTMLInputElement;
    expect(input.value).toBe("p1");
    type(input, "p1 &");
    expect((byText("button", "Save query") as HTMLButtonElement).disabled).toBe(true);
    type(input, "P2 | P3");
    submit(q<HTMLFormElement>("form") as HTMLFormElement);
    expect(savedViews.snapshot().byId.get(id)?.state.query).toBe("p2 | p3");

    show(null);
    show({ kind: "query", id, target: "working" });
    type(q<HTMLInputElement>('input[placeholder^="(today"]') as HTMLInputElement, "p4");
    submit(q<HTMLFormElement>("form") as HTMLFormElement);
    expect(savedViews.snapshot().byId.get(id)?.state.query).toBe("p2 | p3");
    expect(savedViews.working(id)?.query).toBe("p4");
    expect(savedViews.isModified(id)).toBe(true);
  });

  it("asks before deleting and deletes only on confirm", () => {
    const id = savedViews.create("Doomed") as string;
    const onDeleted = vi.fn();
    const onClose = show({ kind: "delete", id }, vi.fn(), onDeleted);
    expect(q('[role="alertdialog"]')?.textContent).toContain("Delete “Doomed”?");
    click(byText("button", "Cancel"));
    expect(savedViews.snapshot().views).toHaveLength(1);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onDeleted).not.toHaveBeenCalled();

    click(byText("button", "Delete"));
    expect(savedViews.snapshot().views).toHaveLength(0);
    expect(onDeleted).toHaveBeenCalledWith(id);
  });
});

describe("unsaved query text", () => {
  beforeEach(resetUnsaved);
  const queryInput = () => q<HTMLInputElement>('input[placeholder^="(today"]') as HTMLInputElement;

  it("New view counts a typed query", () => {
    draw(<NewViewDialog open onOpenChange={() => {}} />);
    expect(hasUnsaved()).toBe(false);
    type(queryInput(), "p1");
    expect(hasUnsaved()).toBe(true);
  });

  it("New view does not count the prefill", () => {
    draw(<NewViewDialog open fromCurrent onOpenChange={() => {}} />);
    expect(hasUnsaved()).toBe(false);
  });

  it("Edit query counts a changed query", () => {
    const id = savedViews.create("Urgent", { ...DEFAULT_VIEW_STATE, query: "p1" }, null) as string;
    draw(<ViewDialogs dialog={{ kind: "query", id, target: "saved" } as ViewDialog} onClose={() => {}} />);
    expect(hasUnsaved()).toBe(false);
    type(queryInput(), "p2");
    expect(hasUnsaved()).toBe(true);
  });
});
