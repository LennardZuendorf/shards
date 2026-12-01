/**
 * The Todoist source/sync badge on a task row (task #114, plan Task 6): the real `TaskRow` is
 * rendered with `renderToStaticMarkup` and only the state stores around it are stubbed, the same
 * harness as `task-row-labels.test.tsx`.
 */
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

vi.mock("./selection", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./selection")>();
  return {
    ...actual,
    // Selection/cursor state only decides highlight classes here.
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

// The row's menus and pickers are separate surfaces; this file is about its chips.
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

beforeEach(() => {
  (globalThis as { window?: unknown }).window = { location: { hash: "" } };
});

describe("Todoist badge on a task row", () => {
  it("shows no badge on a local task or a row without source", () => {
    expect(rowHtml(task({ source: "local", sync_state: null }))).not.toContain("data-sync-state");
    expect(rowHtml(task())).not.toContain("data-sync-state");
  });

  it("shows the source and sync state of a linked task", () => {
    const out = rowHtml(task({ source: "todoist", sync_state: "pending" }));
    expect(out).toContain('data-sync-state="pending"');
    expect(out).toContain("Todoist · pending");
  });

  it("shows a read-only task as read-only", () => {
    expect(rowHtml(task({ source: "todoist_readonly", sync_state: "synced" }))).toContain("Todoist · read-only");
  });

  it("puts the badge on the chips row, not inside the title", () => {
    const out = rowHtml(task({ source: "todoist", sync_state: "synced", tags: ["ops"] }));
    const title = out.slice(out.indexOf("data-task-title"), out.indexOf("data-sync-state"));
    // The title element has closed before the badge starts.
    expect(title).toContain("Ship the release</div>");
    // Before the labels, so the labels stay the last chips on the row.
    expect(out.indexOf("data-sync-state")).toBeLessThan(out.indexOf(">ops<"));
  });

  it("keeps the badge on a done task", () => {
    expect(rowHtml(task({ source: "todoist", sync_state: "synced", status: "done" }))).toContain("data-sync-state");
  });
});
