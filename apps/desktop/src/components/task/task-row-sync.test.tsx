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

  it("stays quiet while a linked task is fine", () => {
    expect(rowHtml(task({ source: "todoist", sync_state: "pending" }))).not.toContain("data-sync-state");
    expect(rowHtml(task({ source: "todoist_readonly", sync_state: "synced" }))).not.toContain("data-sync-state");
  });

  it("names a conflict or a local edit of a read-only task in the who slot", () => {
    expect(rowHtml(task({ source: "todoist", sync_state: "conflict" }))).toContain("Todoist · conflict");
    expect(rowHtml(task({ source: "todoist_readonly", sync_state: "diverged" }))).toContain("edited here");
  });
});
