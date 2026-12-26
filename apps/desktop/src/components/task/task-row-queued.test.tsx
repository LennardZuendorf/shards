/**
 * A task **queued for an agent** reads "Queued" on its row (desktop-app R16, P29): assigned to an
 * agent, open, not yet taken. Before this, `sessionState` had no `queued` member and such a task
 * said "Idle" — the same word a task with nothing to do gets, so the board could not tell
 * "claude has this next" from "nobody has this".
 *
 * Rendered with `renderToStaticMarkup`; the stores around `TaskRow` are stubbed exactly as in
 * `task-row-labels.test.tsx`, so the chip is the real component.
 */
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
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

const detail = vi.hoisted(() => ({ target: null as { kind: string; id: string } | null }));
vi.mock("@/app/detail", () => ({
  openTask: vi.fn(),
  closeDetail: vi.fn(),
  useDetail: () => ({ isOpen: () => false, target: detail.target }),
}));

vi.mock("@/lib/hooks", () => ({
  // The host's member list, loaded: the only thing that can confirm an owner is an agent.
  useMemberMap: () =>
    new Map([
      ["claude", { id: "claude", kind: "agent", name: "claude" }],
      ["codex", { id: "codex", kind: "agent", name: "codex" }],
      ["lennard", { id: "lennard", kind: "human", name: "Lennard" }],
    ]),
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
    title: "Draft the changelog",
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

describe("who a row names (R16, P29)", () => {
  const who = (t: Task) => /data-row-who=""[^>]*>([\s\S]*?)<\/span><\/div>/.exec(rowHtml(t))?.[1] ?? "";

  it("names the agent a task waits for, without a status chip", () => {
    expect(who(task({ owner: "claude" }))).toContain(">claude<");
    expect(rowHtml(task({ owner: "claude" }))).not.toContain(">Queued<");
  });

  it("says nothing about the person who is looking", () => {
    expect(who(task({ owner: "lennard" }))).toBe("");
  });

  it("names the one who holds the task over its owner", () => {
    const html = who(task({ owner: "maya", claimed_by: "codex", status: "claimed" }));
    expect(html).toContain(">codex<");
    expect(html).not.toContain(">maya<");
  });

  it("says blocked or needs you instead of a name", () => {
    expect(who(task({ owner: "maya", tags: ["needs-input"] }))).toContain("needs you");
    expect(who(task({ owner: "maya", tags: ["needs-input"] }))).not.toContain(">maya<");
  });

  it("leaves the row while a task detail is open, except inside that detail", () => {
    detail.target = { kind: "task", id: "t-9" };
    try {
      const subtask = task({ owner: "codex" });
      expect(rowHtml(subtask)).not.toContain("data-row-who");
      const kept = renderToStaticMarkup(
        <TooltipProvider>
          <TaskRow task={subtask} keepWho />
        </TooltipProvider>,
      );
      expect(kept).toContain("data-row-who");
    } finally {
      detail.target = null;
    }
  });

  it("keeps needs you on its row while another task's detail is open", () => {
    detail.target = { kind: "task", id: "t-9" };
    try {
      expect(rowHtml(task({ owner: "codex", tags: ["needs-input"] }))).toContain("needs you");
    } finally {
      detail.target = null;
    }
  });

  it("names the project on a Completed row", () => {
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <TaskRow task={task({ status: "done", completed: "2026-11-02T09:00:00Z", project: "n-launch" })} showCompleted />
      </TooltipProvider>,
    );
    expect(html).toContain("data-row-project");
    expect(html).toContain("n-launch");
  });
});
