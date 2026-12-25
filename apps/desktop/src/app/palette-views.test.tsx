// @vitest-environment jsdom
/**
 * ttv/13: the command palette's saved-view entries (Go to view, Save current view, Manage views).
 * The cmdk primitives are replaced by recorders, as in `palette-selection.test.tsx`; the store, the
 * dialog store and the palette are the shipped code.
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const rec = vi.hoisted(() => ({
  items: new Map<string, () => void>(),
  groups: [] as string[],
  navigate: vi.fn(),
  projects: [] as { id: string; title: string; archived?: boolean; open_count?: number }[],
  type: (_v: string) => {},
  noteOpts: [] as unknown[],
  memoryOpts: [] as unknown[],
}));

vi.mock("@/app/ui-store", () => {
  let open = true;
  return {
    paletteStore: { set: (v: boolean) => void (open = v), toggle: () => {}, use: () => open },
    openCommandPalette: () => {},
    openShortcuts: () => {},
  };
});
vi.mock("@/components/ui/command", () => ({
  CommandDialog: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Command: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  CommandInput: ({ onValueChange }: { onValueChange: (v: string) => void }) => {
    rec.type = onValueChange;
    return <input readOnly />;
  },
  CommandList: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  CommandEmpty: () => null,
  CommandGroup: ({ heading, children }: { heading?: string; children?: ReactNode }) => {
    if (heading) rec.groups.push(heading);
    return <div data-group={heading}>{children}</div>;
  },
  CommandItem: ({ value, onSelect, children }: { value: string; onSelect?: () => void; children?: ReactNode }) => {
    rec.items.set(value, onSelect ?? (() => {}));
    return <button type="button" data-value={value}>{children}</button>;
  },
  CommandSeparator: () => null,
  CommandShortcut: ({ children }: { children?: ReactNode }) => <span data-shortcut="">{children}</span>,
}));
vi.mock("@/components/ui/sidebar", () => ({ useSidebar: () => ({ toggleSidebar: vi.fn() }) }));
vi.mock("@/components/task/selection", () => ({ useSelectedId: () => null, visibleRowIds: () => [], rowTask: () => null }));
vi.mock("@/components/task/actions", () => ({ useTaskActions: () => ({ me: "lennard" }) }));
vi.mock("@/lib/hooks", () => ({
  useTasks: () => ({ data: [], isLoading: false, error: null }),
  useTask: () => ({ data: null, error: null }),
  useProjects: () => ({ data: rec.projects }),
  useProjectCounts: () => null,
  useLabels: () => [],
  useMemberMap: () => new Map(),
  useNoteFiles: (opts?: { enabled?: boolean }) => {
    rec.noteOpts.push(opts);
    return { data: [{ path: "ideas/garden plan.md", title: "Garden plan", id: null, folder: "ideas", abs_path: "/v/ideas/garden plan.md" }] };
  },
}));
vi.mock("@/components/memory/hooks", () => ({
  useAllMemories: (opts?: { enabled?: boolean }) => {
    rec.memoryOpts.push(opts);
    return { data: [{ id: "m-1", title: "Likes short commits" }] };
  },
}));
vi.mock("@/lib/router", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/router")>();
  return { ...actual, navigate: rec.navigate };
});
vi.mock("@/app/routes", () => ({ ROUTES: new Proxy({}, { get: (_t, n) => ({ title: String(n), icon: () => null }) }) }));
vi.mock("@/app/detail", () => ({ useDetail: () => ({ target: null }), openTask: vi.fn() }));
vi.mock("@/app/theme", () => ({ useThemeCycle: () => ({ next: "dark", cycle: vi.fn() }) }));
vi.mock("@/app/quickadd-store", () => ({ openQuickAdd: vi.fn() }));
vi.mock("@/app/project-dialog-store", () => ({ openAddProject: vi.fn() }));

import { openManageViews, openNewView } from "@/components/views/dialog-store";
import * as dialogStore from "@/components/views/dialog-store";
import { savedViews } from "@/lib/saved-views";
import { CommandPalette } from "./CommandPalette";
import { paletteStore } from "./ui-store";

let root: Root;
let host: HTMLDivElement;
const draw = () => {
  rec.items.clear();
  rec.groups.length = 0;
  act(() => root.render(<CommandPalette />));
};

beforeEach(() => {
  localStorage.clear();
  rec.navigate.mockClear();
  rec.projects = [];
  paletteStore.set(true);
  dialogStore.closeSavedViewsDialog();
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("palette CLI hints", () => {
  it("shows the CLI equivalent of Add task and of the task-list routes, right-aligned in mono", () => {
    draw();
    const hints = [...host.querySelectorAll("[data-shortcut]")].map((n) => n.textContent);
    expect(hints).toContain("shards task new");
    expect(hints).toContain("shards task list");
    expect(hints).toContain("shards search");
  });
});

describe("ttv/13 palette saved views", () => {
  it("always offers Save current view and Manage views, and no Views group while there are none", () => {
    draw();
    expect(rec.items.has("save current view as saved view")).toBe(true);
    expect(rec.items.has("manage views saved views")).toBe(true);
    expect(rec.groups).not.toContain("Views");
    expect([...rec.items.keys()].filter((k) => k.startsWith("go view"))).toEqual([]);
  });

  it("lists a Go to view entry per saved view, in sidebar order, and navigates to it", () => {
    const a = savedViews.create("Open work") as string;
    const b = savedViews.create("Agent queue") as string;
    draw();
    expect(rec.groups).toContain("Views");
    expect([...rec.items.keys()].filter((k) => k.startsWith("go view"))).toEqual([`go view Open work ${a}`, `go view Agent queue ${b}`]);
    expect(host.textContent).toContain("Go to view: Open work");
    rec.items.get(`go view Agent queue ${b}`)?.();
    expect(rec.navigate).toHaveBeenCalledWith(`/view/${b}`);
  });

  it("picks up a view created after the palette mounted", () => {
    draw();
    act(() => void savedViews.create("Late"));
    expect([...rec.items.keys()].some((k) => k.startsWith("go view Late"))).toBe(true);
  });

  it("Save current view and Manage views open the matching dialogs", () => {
    draw();
    const state = () => {
      let s: ReturnType<typeof dialogStore.useSavedViewsDialog> | null = null;
      const Probe = () => {
        s = dialogStore.useSavedViewsDialog();
        return null;
      };
      const h = document.createElement("div");
      const r = createRoot(h);
      act(() => r.render(<Probe />));
      act(() => r.unmount());
      return s as unknown as ReturnType<typeof dialogStore.useSavedViewsDialog>;
    };
    act(() => rec.items.get("save current view as saved view")?.());
    expect(state()).toMatchObject({ kind: "new", fromCurrent: true });
    act(() => rec.items.get("manage views saved views")?.());
    expect(state().kind).toBe("manage");
    // The stores are plain functions other surfaces call too.
    act(() => openNewView());
    expect(state()).toMatchObject({ kind: "new", fromCurrent: false });
    act(() => openManageViews());
    expect(state().kind).toBe("manage");
  });
});

describe("R35 — the palette is a picker", () => {
  it("lists live projects and hides an archived one, whose count no view renders", () => {
    rec.projects = [
      { id: "p-live", title: "Garden", open_count: 2 },
      { id: "p-old", title: "Old launch", archived: true, open_count: 1 },
    ];
    draw();
    const values = [...rec.items.keys()].filter((k) => k.startsWith("project "));
    expect(values).toContain("project Garden p-live");
    expect(values).not.toContain("project Old launch p-old");
    expect(rec.groups).toContain("Projects");
  });
});

describe("palette finds notes and memories by title", () => {
  const search = (text: string) => {
    act(() => rec.type(text));
  };
  const group = (name: string) => host.querySelector(`[data-group="${name}"]`);

  it("lists neither group and keeps both reads off without search text", () => {
    rec.noteOpts.length = 0;
    rec.memoryOpts.length = 0;
    draw();
    expect(group("Notes")).toBeNull();
    expect(group("Memories")).toBeNull();
    expect(rec.noteOpts.at(-1)).toEqual({ enabled: false });
    expect(rec.memoryOpts.at(-1)).toEqual({ enabled: false });
  });

  it("opens a matching note by its path", () => {
    draw();
    search("gar");
    expect(rec.noteOpts.at(-1)).toEqual({ enabled: true });
    expect(group("Memories")).toBeNull();
    rec.items.get("note Garden plan ideas/garden plan.md")?.();
    expect(rec.navigate).toHaveBeenLastCalledWith("/notes?p=ideas%2Fgarden%20plan.md");
  });

  it("opens a matching memory by its id", () => {
    draw();
    search("short");
    rec.items.get("memory Likes short commits m-1")?.();
    expect(rec.navigate).toHaveBeenLastCalledWith("/memories/m-1");
  });
});
