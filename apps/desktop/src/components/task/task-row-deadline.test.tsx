/**
 * The deadline chip **on a task row** (desktop-app R9, P12): a row carrying both dates shows the
 * due chip and a separate, outlined deadline chip, so "due Friday, must ship Tuesday" reads at a
 * glance. A row whose deadline is today but whose due date is not still shows the deadline; the
 * chip must never stand in for the due date.
 *
 * Rendered with `renderToStaticMarkup`; the stores around `TaskRow` are stubbed exactly as in
 * `task-row-labels.test.tsx`, so the chips, their order and their classes are the real components.
 */
import { addDays } from "date-fns";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { toDateKey } from "@/lib/dates";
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

const whenOf = (html: string) => /data-row-when="[^"]*"[^>]*>([\s\S]*?)<\/span><\/div>/.exec(html)?.[1] ?? "";

const NOW = new Date();
const TODAY = toDateKey(NOW);
const TOMORROW = toDateKey(addDays(NOW, 1));
const NEXT_WEEK = toDateKey(addDays(NOW, 7));
const YESTERDAY = toDateKey(addDays(NOW, -1));

beforeEach(() => {
  (globalThis as { window?: unknown }).window = { location: { hash: "" } };
});

describe("the date on a task row", () => {
  it("shows one date: a deadline that comes before the due date takes its place", () => {
    const html = rowHtml(task({ due: NEXT_WEEK, deadline: TOMORROW }));
    expect(html).toContain(`title="Deadline ${TOMORROW}"`);
    expect(html).not.toContain(`title="${NEXT_WEEK}"`);
  });

  it("shows the due date when the deadline is later", () => {
    const html = rowHtml(task({ due: TODAY, deadline: NEXT_WEEK }));
    expect(whenOf(html)).toContain(">Today<");
    expect(html).not.toContain('title="Deadline');
  });

  it("says overdue in place of the date, in carnelian when the row alone carries it", () => {
    const html = rowHtml(task({ due: NEXT_WEEK, deadline: YESTERDAY }));
    expect(html).toContain(`class="text-carnelian" title="Overdue deadline ${YESTERDAY}"`);
    expect(html).toContain(">overdue</span>");
  });
});
