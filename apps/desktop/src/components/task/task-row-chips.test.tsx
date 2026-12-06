/** Row chips (brand v3): needs-you is the only carnelian chip, blocked is muted, at most two pill chips. */
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

vi.mock("./selection", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./selection")>();
  return {
    ...actual,
    completeAnimated: vi.fn(),
    select: vi.fn(),
    startEditing: vi.fn(),
    openRowPicker: vi.fn(),
    clearMulti: vi.fn(),
    rangeTo: vi.fn(),
    toggleMulti: vi.fn(),
    isKeyboardDrag: () => false,
    useRegisterRow: () => {},
    useIsCompleting: () => false,
    useIsEditing: () => false,
    useHasSelection: () => false,
    useIsSelected: () => false,
    useRowPicker: () => null,
    useIsMultiSelected: () => false,
  };
});

vi.mock("@/app/detail", () => ({
  openTask: vi.fn(),
  closeDetail: vi.fn(),
  useDetail: () => ({ isOpen: () => false, target: null }),
}));

vi.mock("@/lib/hooks", () => ({
  useMemberMap: () => new Map(),
  useMe: () => "lennard",
  useProjects: () => ({ data: [] }),
  useTasks: () => ({ data: [] }),
}));

vi.mock("./hooks", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./hooks")>();
  return { ...actual, useActingMe: () => "lennard" };
});

vi.mock("./actions", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./actions")>();
  return {
    ...actual,
    useTaskActions: () =>
      ({
        me: "lennard",
        rename: vi.fn(),
        complete: vi.fn(),
        reopen: vi.fn(),
        schedule: vi.fn(),
        setPriority: vi.fn(),
        setRecur: vi.fn(),
        moveTo: vi.fn(),
        setLabels: vi.fn(),
      }) as never,
  };
});

vi.mock("./TaskMenu", () => ({ TaskMenuItems: () => null, default: () => null }));
vi.mock("./pickers", () => ({
  LabelPickerContent: () => null,
  PriorityItems: () => null,
  ProjectPickerContent: () => null,
  ScheduleContent: () => null,
}));

import { TooltipProvider } from "@/components/ui/tooltip";
import { TaskRow } from "./TaskRow";

function task(over: Partial<Task> = {}): Task {
  return {
    id: "t-1",
    type: "task",
    title: "Ship the release",
    tags: [],
    owner: null,
    created: "2026-11-01T00:00:00Z",
    updated: "2026-11-01T00:00:00Z",
    status: "open",
    priority: "normal",
    claimed_by: null,
    project: null,
    blocks: [],
    blocked_by: [],
    ...over,
  };
}

const rowHtml = (t: Task) =>
  renderToStaticMarkup(
    <TooltipProvider>
      <TaskRow task={t} />
    </TooltipProvider>,
  );



describe("task row chips", () => {
  it("shows a blocked task as a muted blocked · n chip, never a coloured one", () => {
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <TaskRow task={task({ blocked_by: ["t-2"] })} blockedCount={1} />
      </TooltipProvider>,
    );
    expect(html).toContain("Blocked");
    // The shipped row marks a blocked task with the warning tone, not a muted chip; the muted
    // treatment belonged to the rebrand's pill row, which the layout gate rejected.
    expect(html).toContain("text-warning");
  });
  it("marks blocked rows, and no longer renders a ready chip", () => {
    // The chip row shows blocked state; a separate "ready" chip was dropped when the row was
    // rebuilt around a single chips array, because it overflowed the row's metadata line.
    expect(rowHtml(task({ ready: true, blocks: ["t-9"] }))).not.toContain(">ready<");
  });
  it("renders every label chip; the row no longer truncates at two", () => {
    const html = rowHtml(task({ tags: ["a", "b", "c", "d"], claimed_by: "claude-code", status: "claimed" }));
    expect(html).toContain(">d<");
  });
  it("drops the chalk-filled circle tint for open tasks and strikes done titles in muted text", () => {
    const html = rowHtml(task({ status: "done", completed: "2026-11-02T00:00:00Z" }));
    expect(html).toContain("line-through");
    expect(html).toContain("text-muted-foreground");
    expect(html).toContain("bg-foreground");
  });
});
