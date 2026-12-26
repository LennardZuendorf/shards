/** A list row carries title, who and when; states are words. */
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



describe("task row: title, who, when", () => {
  it("mutes a blocked title and says the word, with no coloured marker", () => {
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <TaskRow task={task({ blocked_by: ["t-2"] })} blockedCount={1} />
      </TooltipProvider>,
    );
    expect(html).toContain(">blocked</span>");
    expect(html).not.toContain("text-warning");
  });
  it("shows no chips for labels, priority or recurrence", () => {
    const html = rowHtml(task({ tags: ["a", "b"], priority: "urgent", recur: "FREQ=DAILY;INTERVAL=1" }));
    expect(html).not.toContain(">a<");
    expect(html).toContain(">Repeats</span>");
  });
  it("strikes a done title in muted text", () => {
    const html = rowHtml(task({ status: "done", completed: "2026-11-02T00:00:00Z" }));
    expect(html).toContain("line-through");
    expect(html).toContain("text-muted-foreground");
  });
});
