/**
 * ttv/14 — `TaskBoard` renders the model of `board-model.ts`: columns from grouping level 0,
 * cards narrowed and ordered by the shared state, the caption, and the collapsed-column keys.
 */
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";
import { DEFAULT_VIEW_STATE, type ViewStateV2 } from "@/lib/view-state";

const h = vi.hoisted(() => ({ storage: new Map<string, string>(), signal: [] as { id: string }[] }));

vi.mock("./signals", () => ({ useSignalSource: (tasks: { id: string }[]) => void (h.signal = tasks) }));

vi.mock("./actions", () => ({
  usePatchMany: () => ({ mutate: vi.fn() }),
  usePendingTakeBack: () => [null, vi.fn()],
  useTaskActions: () => ({ me: "lennard" }),
}));
vi.mock("./hooks", async () => {
  const persistent = await import("./persistent");
  return { useOpenIds: () => new Set<string>(), usePersistentSet: persistent.usePersistentSet };
});
vi.mock("./TaskComposer", () => ({ TaskComposer: () => null }));
vi.mock("./TaskRow", () => ({ TaskRow: ({ task }: { task: Task }) => <span data-card={task.id} /> }));
vi.mock("react-dom", async (importOriginal) => ({ ...(await importOriginal<typeof import("react-dom")>()), createPortal: () => null }));

import { TaskBoard } from "./TaskBoard";

const task = (id: string, over: Partial<Task> = {}): Task => ({
  id,
  type: "task",
  title: `Task ${id}`,
  tags: [],
  owner: "lennard",
  created: null,
  updated: null,
  status: "open",
  priority: "normal",
  claimed_by: null,
  project: "n-1",
  blocks: [],
  blocked_by: [],
  ...over,
});

function render(state: Partial<ViewStateV2>, tasks: Task[], completed: Task[] = [], stored: Record<string, unknown> = {}) {
  h.storage.clear();
  for (const [k, v] of Object.entries(stored)) h.storage.set(k, JSON.stringify(v));
  (globalThis as unknown as { document: unknown }).document ??= { body: {} };
  (globalThis as unknown as { window: unknown }).window = {
    localStorage: { getItem: (k: string) => h.storage.get(k) ?? null, setItem: (k: string, v: string) => void h.storage.set(k, v) },
  };
  const html = renderToStaticMarkup(<TaskBoard project="n-1" state={{ ...DEFAULT_VIEW_STATE, ...state }} tasks={tasks} completed={completed} sections={["Next", "Later"]} />);
  const columns = [...html.matchAll(/data-board-column="([^"]*)"/g)].map((m) => m[1]);
  const cardIds = [...html.matchAll(/data-card="([^"]+)"/g)].map((m) => m[1]);
  return { html, columns, cardIds };
}

const tasks = [task("a", { section: "Next", priority: "urgent", order: 2 }), task("b", { section: "Later", order: 1 }), task("c", { section: "Next", priority: "urgent", order: 1 })];

describe("ttv/14 TaskBoard on the shared view state", () => {
  it("default grouping in a project: section columns, empty ones included", () => {
    const { columns, cardIds } = render({}, tasks);
    expect(columns).toEqual(["Next", "Later"]);
    expect(cardIds).toEqual(["c", "a", "b"]);
  });

  it("filters and sort apply to the cards; columns stay", () => {
    const { columns, cardIds } = render({ query: "p1", sorting: [{ by: "title", dir: "desc" }] }, tasks);
    expect(columns).toEqual(["Next", "Later"]);
    expect(cardIds).toEqual(["c", "a"]);
  });

  it("status grouping: five columns, Cancelled folded unless toggled under the unchanged key", () => {
    const folded = render({ grouping: ["status"] }, tasks);
    expect(folded.columns).toEqual(["open", "progress", "blocked", "done", "cancelled"]);
    expect(folded.html).toContain('aria-label="Cancelled (collapsed)"');
    const open = render({ grouping: ["status"] }, tasks, [], { "shards.board.n-1.status.collapsed": ["cancelled"] });
    expect(open.html).not.toContain("Cancelled (collapsed)");
  });

  it("section columns fold under shards.board.<project>.section.collapsed", () => {
    expect(render({}, tasks, [], { "shards.board.n-1.section.collapsed": ["Later"] }).html).toContain('aria-label="Later (collapsed)"');
  });

  it("priority grouping renders priority columns; extra levels show the muted caption", () => {
    const { columns, html } = render({ grouping: ["priority", "due"] }, tasks);
    expect(columns).toEqual(["urgent", "high", "normal", "low"]);
    expect(html).toContain("only the first grouping level");
  });

  it("label grouping falls back to sections and says why", () => {
    const { columns, html } = render({ grouping: ["label"] }, tasks);
    expect(columns).toEqual(["Next", "Later"]);
    expect(html).toContain("Labels can’t be board columns");
  });
});

describe("TaskBoard view signal", () => {
  it("counts only the cards a filter leaves on the board", () => {
    render({ query: "p1" }, tasks);
    expect(h.signal.map((t) => t.id).sort()).toEqual(["a", "c"]);
  });

  it("leaves out a subtask that has no card of its own", () => {
    render({}, [...tasks, task("sub", { parent: "a", section: "Next", tags: ["needs-input"] })]);
    expect(h.signal.map((t) => t.id).sort()).toEqual(["a", "b", "c"]);
  });
});
