// @vitest-environment jsdom
/** A folded group draws no row, so its tasks cannot take the view's one signal. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, useMemo } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

vi.mock("@/lib/hooks", () => ({ useMe: () => "lennard", useMemberMap: () => new Map(), useTasks: () => ({ data: [] }), useProjects: () => ({ data: [] }) }));
vi.mock("@/app/detail", () => ({ openTask: vi.fn(), closeDetail: vi.fn(), useDetail: () => ({ isOpen: () => false, target: null }) }));
vi.mock("./TaskMenu", () => ({ TaskMenuItems: () => null, default: () => null }));
vi.mock("./TaskComposer", () => ({ TaskComposer: () => null }));

import { TooltipProvider } from "@/components/ui/tooltip";
import { DEFAULT_VIEW_STATE } from "@/lib/view-state";
import { useViewSignal } from "./signals";
import { TaskTable } from "./table/TaskTable";
import { TaskList, type TaskGroupSpec } from "./TaskList";
import { TaskRow } from "./TaskRow";
import { StatusLine, SyncLine } from "./TaskDetail";
import { useTaskViewModel } from "./useTaskTable";
import type { TaskActions } from "./actions";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const asks = { id: "t-asks", type: "task", title: "Asks", tags: ["needs-input"], status: "claimed", priority: "normal", owner: "codex", claimed_by: "codex", project: null, blocks: [], blocked_by: [], created: null, updated: null } as Task;

function Signal() {
  const view = useViewSignal();
  return <p data-signal="">{view?.kind ?? "none"}</p>;
}

async function signalFor(defaultCollapsed: boolean) {
  const group: TaskGroupSpec = { key: "others", title: "Agents", label: "Agents", tasks: [asks], defaultCollapsed, dropArgs: () => null, fixed: true };
  const host = document.createElement("div");
  const root = createRoot(host);
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <TooltipProvider>
          <Signal />
          <TaskList groups={[group]} storageKey={`folded.${defaultCollapsed}`} />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  );
  const seen = host.querySelector("[data-signal]")?.textContent;
  await act(async () => root.unmount());
  return seen;
}

describe("view signal and folded groups", () => {
  it("counts a task only while its row is shown", async () => {
    expect(await signalFor(false)).toBe("needs-you");
    expect(await signalFor(true)).toBe("none");
  });
});

async function htmlOf(node: React.ReactNode) {
  const host = document.createElement("div");
  const root = createRoot(host);
  await act(async () => root.render(<QueryClientProvider client={new QueryClient()}><TooltipProvider>{node}</TooltipProvider></QueryClientProvider>));
  const html = host.innerHTML;
  await act(async () => root.unmount());
  return html;
}

const columns = DEFAULT_VIEW_STATE.columns;
const withState = { ...DEFAULT_VIEW_STATE, columns: { ...columns, visibility: { ...columns.visibility, state: true } } };
function WithStateColumn({ group }: { group: TaskGroupSpec }) {
  const groups = useMemo(() => [group], [group]);
  const model = useTaskViewModel({ delivered: groups, storageKey: "both", state: withState });
  return <TaskTable groups={groups} storageKey="both" model={model} />;
}

describe("signals a surface draws", () => {
  it("keeps a row no list publishes muted", async () => {
    expect(await htmlOf(<TaskRow task={asks} keepWho />)).toContain("text-carnelian");
    expect(await htmlOf(<TaskRow task={asks} keepWho quiet />)).not.toContain("text-carnelian");
  });

  it("shows a sync conflict in its table row", async () => {
    const conflict = { ...asks, id: "t-sync", tags: [], status: "open", claimed_by: null, source: "todoist", sync_state: "conflict" } as Task;
    const group: TaskGroupSpec = { key: "all", title: "All", label: "All", tasks: [conflict], dropArgs: () => null };
    expect(await htmlOf(<TaskTable groups={[group]} storageKey="conflict" />)).toMatch(/conflict/i);
  });

  it("says needs you in a table whose State column is hidden", async () => {
    const group: TaskGroupSpec = { key: "all", title: "All", label: "All", tasks: [asks], dropArgs: () => null };
    const html = await htmlOf(<TaskTable groups={[group]} storageKey="asks" />);
    expect(html).toContain("needs you");
    expect(html).toContain("text-carnelian");
  });

  it("says overdue in the title when the date's column is hidden", async () => {
    const late = { ...asks, id: "t-late", tags: [], status: "open", claimed_by: null, deadline: "2000-01-01" } as Task;
    const group: TaskGroupSpec = { key: "all", title: "All", label: "All", tasks: [late], dropArgs: () => null };
    expect(await htmlOf(<TaskTable groups={[group]} storageKey="late" />)).toContain(">overdue</span>");
  });

  it("puts the question before the error in the State column", async () => {
    const both = { ...asks, id: "t-both", tags: ["needs-input", "error"] } as Task;
    const group: TaskGroupSpec = { key: "all", title: "All", label: "All", tasks: [both], dropArgs: () => null };
    const html = await htmlOf(<WithStateColumn group={group} />);
    expect(html).toContain('data-state-kind="needs"');
  });

  it("keeps the detail's error words neutral beside a view that has its signal", async () => {
    const broke = { ...asks, id: "t-broke", tags: ["error"] } as Task;
    const group: TaskGroupSpec = { key: "all", title: "All", label: "All", tasks: [asks], dropArgs: () => null };
    const actions = { me: "lennard" } as TaskActions;
    expect(await htmlOf(<StatusLine task={broke} actions={actions} />)).toContain("text-carnelian");
    const beside = await htmlOf(<><TaskList groups={[group]} storageKey="beside" /><section data-detail=""><StatusLine task={broke} actions={actions} /></section></>);
    expect(beside.split("data-detail")[1]).not.toContain("text-carnelian");
  });

  it("accents needs you in a detail alone on screen, not beside a signalling list", async () => {
    const actions = { me: "lennard" } as TaskActions;
    const group: TaskGroupSpec = { key: "all", title: "All", label: "All", tasks: [asks], dropArgs: () => null };
    expect(await htmlOf(<StatusLine task={asks} actions={actions} />)).toContain("text-carnelian");
    const beside = await htmlOf(<><TaskList groups={[group]} storageKey="asked" /><section data-detail=""><StatusLine task={asks} actions={actions} /></section></>);
    expect(beside.split("data-detail")[1]).not.toContain("carnelian");
  });

  it("leaves a diverged row's sync badge without the accent", async () => {
    const diverged = { ...asks, id: "t-div", tags: [], status: "open", claimed_by: null, owner: null, source: "todoist", sync_state: "diverged" } as Task;
    const html = await htmlOf(<TaskRow task={diverged} keepWho />);
    expect(html).toContain('data-sync-state="diverged"');
    expect(html).not.toContain("text-carnelian");
    expect(html).not.toContain("text-(--sh-carnelian)");
  });

  it("says blocked in the State column for a task that asks nothing", async () => {
    const waiting = { ...asks, id: "t-wait", tags: [], blocked_by: ["t-x"], blocked_by_unsatisfied: ["t-x"] } as Task;
    const group: TaskGroupSpec = { key: "all", title: "All", label: "All", tasks: [waiting], dropArgs: () => null };
    const html = await htmlOf(<WithStateColumn group={group} />);
    expect(html).toContain('data-state-kind="blocked"');
    expect(html).not.toContain("Needs you");
  });

  it("shows the avatar of a person who completed a task", async () => {
    const done = { ...asks, id: "t-done", tags: [], status: "done", claimed_by: null, completed: "2026-11-24T08:00:00Z", updated_by: "lennard" } as Task;
    expect(await htmlOf(<TaskRow task={done} showCompleted />)).toContain('data-kind="human"');
  });
});


describe("a task drawn under two labels", () => {
  const twice = { ...asks, tags: ["needs-input", "alpha", "beta"] } as Task;
  const byLabel = { ...withState, grouping: ["label"] as typeof withState.grouping };
  function Grouped({ table }: { table: boolean }) {
    const groups = useMemo<TaskGroupSpec[]>(() => [{ key: "all", title: "All", tasks: [twice] }], []);
    const model = useTaskViewModel({ delivered: groups, storageKey: `copies.${table}`, state: byLabel });
    const List = table ? TaskTable : TaskList;
    return <List groups={groups} storageKey={`copies.${table}`} model={model} />;
  }

  it.each([false, true])("carries the carnelian on the first copy only (table: %s)", async (table) => {
    const html = await htmlOf(<Grouped table={table} />);
    const host = document.createElement("div");
    host.innerHTML = html;
    const rows = [...host.querySelectorAll('[data-task-row="t-asks"]')];
    expect(rows.length).toBeGreaterThan(1);
    expect(rows.map((r) => r.querySelector(".text-carnelian") !== null)).toEqual(rows.map((_, i) => i === 0));
  });
});

describe("a detail with no list signal", () => {
  const line = async (over: Partial<Task>) => {
    const task = { ...asks, tags: [], status: "open", claimed_by: null, source: "todoist", sync_state: "conflict", ...over } as Task;
    const host = document.createElement("div");
    host.innerHTML = await htmlOf(<SyncLine task={task} />);
    return host.querySelector("[data-sync-state]")!.className;
  };

  it("keeps the badge accent only for a conflict nothing else says", async () => {
    expect(await line({})).toContain("text-destructive");
    expect(await line({ sync_state: "diverged", due: "2000-01-01" })).toContain("text-muted-foreground");
    expect(await line({ status: "claimed", claimed_by: "codex", tags: ["agent-error"] })).toContain("text-muted-foreground");
    expect(await line({ tags: ["needs-input"] })).toContain("text-muted-foreground");
  });
});
