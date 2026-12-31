// @vitest-environment jsdom
/** A long task list mounts a window of rows, and the cursor, ranges and headers still work. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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
vi.mock("@/app/detail", () => ({ openTask: vi.fn(), closeDetail: vi.fn(), useDetail: () => ({ isOpen: () => false, target: null }) }));
vi.mock("./TaskMenu", () => ({ TaskMenuItems: () => null, default: () => null }));
vi.mock("./pickers", () => ({ LabelPickerContent: () => null, PriorityItems: () => null, ProjectPickerContent: () => null, ScheduleContent: () => null }));
vi.mock("./TaskComposer", () => ({ TaskComposer: () => null }));

import { TooltipProvider } from "@/components/ui/tooltip";
import { clearMulti, moveSelection, multiIds, rangeTo, select, selectedId } from "./selection";
import { TaskTable } from "./table/TaskTable";
import { TaskList } from "./TaskList";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
Element.prototype.scrollIntoView = () => {};

const task = (i: number): Task =>
  ({ id: `t-${String(i).padStart(4, "0")}`, title: `Task ${i}`, status: "open", priority: "normal", tags: [], order: i, blocks: [], blocked_by: [] }) as unknown as Task;
const many = Array.from({ length: 1000 }, (_, i) => task(i));

let main: HTMLDivElement;
let root: Root;
beforeEach(() => {
  clearMulti();
  select(null);
  main = document.body.appendChild(document.createElement("div"));
  main.id = "main";
  // jsdom lays nothing out: the virtualizer reads the scroller's size from these.
  Object.defineProperty(main, "offsetHeight", { value: 600 });
  Object.defineProperty(main, "clientHeight", { value: 600 });
  Object.defineProperty(main, "clientWidth", { value: 800 });
  Object.defineProperty(main, "offsetWidth", { value: 800 });
  root = createRoot(main);
});
afterEach(async () => {
  vi.restoreAllMocks();
  await act(async () => root.unmount());
  document.body.innerHTML = "";
});

const draw = (tasks: Task[]) =>
  act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <TooltipProvider>
          <TaskList storageKey="virtual" groups={[{ key: "a", title: "All", tasks }]} />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  );
const mounted = () => [...main.querySelectorAll<HTMLElement>("[data-task-row]")].map((el) => el.dataset.taskRow);
const frame = () => act(async () => new Promise<void>((done) => requestAnimationFrame(() => done())));

describe("a long task list", () => {
  it("mounts at most 80 of its rows and keeps the header", async () => {
    await draw(many);
    expect(mounted().length).toBeGreaterThan(5);
    expect(mounted().length).toBeLessThanOrEqual(80);
    expect(mounted()[0]).toBe("t-0000");
    expect(main.textContent).toContain("All");
  });

  it("draws a short list whole", async () => {
    await draw(many.slice(0, 80));
    expect(mounted()).toHaveLength(80);
  });

  it("walks past the mounted rows with the cursor, mounting and focusing each", async () => {
    await draw(many);
    await act(async () => select("t-0900"));
    expect(mounted()).toContain("t-0900");
    expect(mounted().length).toBeLessThanOrEqual(80);
    await act(async () => moveSelection(1));
    await frame();
    expect(selectedId()).toBe("t-0901");
    expect((document.activeElement as HTMLElement).dataset.taskRow).toBe("t-0901");
  });

  it("selects a range across rows that are not mounted", async () => {
    await draw(many);
    await act(async () => select("t-0002"));
    await act(async () => rangeTo("t-0500"));
    expect(multiIds()).toHaveLength(499);
  });
});

describe("a long table", () => {
  const sized = (name: "offsetHeight" | "offsetWidth", value: number) => {
    const own = Object.getOwnPropertyDescriptor(HTMLElement.prototype, name)!;
    Object.defineProperty(HTMLElement.prototype, name, { configurable: true, get: () => value });
    return () => Object.defineProperty(HTMLElement.prototype, name, own);
  };
  let restore: (() => void)[] = [];
  beforeEach(() => {
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(600);
    vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(800);
    restore = [sized("offsetHeight", 36), sized("offsetWidth", 800)];
  });
  afterEach(() => restore.forEach((undo) => undo()));
  const drawTable = () =>
    act(async () =>
      root.render(
        <QueryClientProvider client={new QueryClient()}>
          <TooltipProvider>
            <TaskTable storageKey="virtual-table" groups={[{ key: "a", title: "All", tasks: many }]} />
          </TooltipProvider>
        </QueryClientProvider>,
      ),
    );
  const rows = () => [...main.querySelectorAll<HTMLElement>("tr[data-task-row]")].map((el) => el.dataset.taskRow);

  it("mounts a window of rows, says how many there are, and follows the cursor", async () => {
    await drawTable();
    expect(rows().length).toBeLessThanOrEqual(80);
    expect(rows()[0]).toBe("t-0000");
    const table = main.querySelector("table")!;
    expect(Number(table.getAttribute("aria-rowcount"))).toBeGreaterThan(1000);
    expect(main.querySelector("tr[data-group-row]")).not.toBeNull();
    await act(async () => select("t-0700"));
    expect(rows()).toContain("t-0700");
    expect(rows().length).toBeLessThanOrEqual(80);
  });
});

describe("a windowed list below content that grows", () => {
  const observers: { callback: () => void; seen: Set<Element> }[] = [];
  const own = globalThis.ResizeObserver;
  beforeEach(() => {
    observers.length = 0;
    globalThis.ResizeObserver = class {
      private entry: (typeof observers)[number];
      constructor(callback: () => void) {
        this.entry = { callback, seen: new Set() };
        observers.push(this.entry);
      }
      observe(el: Element) {
        this.entry.seen.add(el);
      }
      unobserve() {}
      disconnect() {
        this.entry.seen.clear();
      }
    } as unknown as typeof ResizeObserver;
  });
  afterEach(() => void (globalThis.ResizeObserver = own));

  it("moves its window when a box around it changes height, without rendering again", async () => {
    // As in the app: the scroller's child is a fixed-height box, and the content grows inside it.
    await act(async () =>
      root.render(
        <QueryClientProvider client={new QueryClient()}>
          <TooltipProvider>
            <div className="h-full">
              <TaskList storageKey="virtual" groups={[{ key: "a", title: "All", tasks: many }]} />
            </div>
          </TooltipProvider>
        </QueryClientProvider>,
      ),
    );
    expect(mounted().length).toBeGreaterThan(0);
    const content = main.firstElementChild!.firstElementChild!;
    const list = main.querySelector("[role=list] > div")!;
    // Something above pushes the list far below the viewport.
    list.getBoundingClientRect = () => ({ top: 50_000 }) as DOMRect;
    await act(async () => observers.filter((o) => o.seen.has(content)).forEach((o) => o.callback()));
    expect(mounted()).toHaveLength(0);
  });

  it("mounts its rows when scrolled into view, before the scroll ends", async () => {
    await draw(many);
    const list = main.querySelector("[role=list] > div")!;
    const scroll = () => act(async () => void main.dispatchEvent(new Event("scroll")));
    list.getBoundingClientRect = () => ({ top: 50_000, bottom: 90_000 }) as DOMRect;
    await scroll();
    expect(mounted()).toHaveLength(0);
    list.getBoundingClientRect = () => ({ top: 0, bottom: 40_000 }) as DOMRect;
    await scroll();
    expect(mounted().length).toBeGreaterThan(0);
  });
});

describe("a windowed list attached to a scrolled pane", () => {
  it("leaves the pane where it is, on crossing the threshold and on expanding a group", async () => {
    // jsdom has no scrolling: keep the offset a write asks for.
    main.scrollTo = ((options: ScrollToOptions) => void (main.scrollTop = options.top ?? 0)) as typeof main.scrollTo;
    await draw(many.slice(0, 80));
    main.scrollTop = 900;
    await draw(many.slice(0, 81));
    expect(main.scrollTop).toBe(900);

    const both = (folded: boolean) =>
      act(async () =>
        root.render(
          <QueryClientProvider client={new QueryClient()}>
            <TooltipProvider>
              <TaskList
                key={String(folded)}
                storageKey={`fold.${folded}`}
                groups={[
                  { key: "a", title: "All", tasks: many.slice(0, 100) },
                  { key: "b", title: "Later", tasks: many.slice(100, 200), defaultCollapsed: true },
                ]}
              />
            </TooltipProvider>
          </QueryClientProvider>,
        ),
      );
    await both(true);
    main.scrollTop = 900;
    await act(async () => main.querySelector<HTMLButtonElement>('button[aria-expanded="false"]')!.click());
    expect(main.scrollTop).toBe(900);
  });
});

