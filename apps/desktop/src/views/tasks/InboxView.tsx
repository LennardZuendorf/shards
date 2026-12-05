import { ViewLoading } from "@/components/shared/ViewLoading";
import { openQuickAdd } from "@/app/quickadd-store";
import { Button } from "@/components/ui/button";
import { useMemo } from "react";
import { EmptyState } from "@/components/shared/EmptyState";
import { DisplayMenu } from "@/components/task/DisplayMenu";
import { FilterChips } from "@/components/task/FilterChips";
import { FilterMenu } from "@/components/task/FilterMenu";
import { GettingStarted } from "@/components/task/GettingStarted";
import { inboxTasks } from "@/components/task/group-specs";
import { useViewOptions } from "@/components/task/hooks";
import { LayoutToggle } from "@/components/task/LayoutToggle";
import { isEmptyVault } from "@/components/task/onboarding";
import { SectionedList } from "@/components/task/SectionedList";
import { useSectionStore } from "@/components/task/section-store";
import { TaskTable } from "@/components/task/table/TaskTable";
import { TaskBoard } from "@/components/task/TaskBoard";
import { TaskComposer } from "@/components/task/TaskComposer";
import { TaskListSkeleton, TaskQueryError, TaskView } from "@/components/task/TaskView";
import { useHostStatus, useProjects, useTasks } from "@/lib/hooks";
import { countTopLevel } from "@/lib/scope";
import { useSectionedModel } from "./layout";

const NO_TASKS: never[] = [];

/** Inbox: open tasks without a project (subtasks nest under their parents); onboarding when the vault is empty. */
export function InboxView() {
  const q = useTasks();
  const status = useHostStatus();
  const projects = useProjects();
  const empty = isEmptyVault(status.data?.counts.tasks, projects.data?.length);
  const vo = useViewOptions("inbox");
  const layout = vo.state.layout;
  const tasks = useMemo(() => inboxTasks(q.data ?? []), [q.data]);
  const store = useSectionStore(null, tasks);
  const table = useSectionedModel({ project: null, tasks, sections: store.sections, storageKey: "inbox", state: vo.state, setState: vo.setState, ctx: vo.ctx, enabled: layout === "table" });
  // Top-level only, the rule the sidebar badge uses (an orphaned subtask is a root and counts).
  const n = countTopLevel(tasks);
  const filters = { value: vo.options.filters, onChange: vo.setFilters };
  return (
    <TaskView
      title="Inbox"
      wide={layout !== "list"}
      layout={layout}
      toolbar={
        <>
          <FilterMenu filters={vo.options.filters} onChange={vo.setFilters} />
          <DisplayMenu options={vo.options} onChange={vo.set} state={vo.state} setState={vo.setState} defaultLabel="Sections" />
          <LayoutToggle value={layout} onChange={(l) => vo.setState({ layout: l })} />
        </>
      }
      below={<FilterChips filters={vo.options.filters} onChange={vo.setFilters} />}
      subtitle={q.data ? <span>{n ? `${n} task${n > 1 ? "s" : ""}` : "Nothing waiting"}</span> : null}
    >
      {q.isLoading ? (
        <ViewLoading figure="drawer" label="Loading the inbox" caption="reading tasks/" fallback={<TaskListSkeleton />} />
      ) : q.error && !q.data ? (
        <TaskQueryError error={q.error} onRetry={() => void q.refetch()} />
      ) : tasks.length === 0 && empty ? (
        <GettingStarted />
      ) : tasks.length === 0 ? (
        <>
          <TaskComposer defaults={{ project: null }} />
          <EmptyState
            art="inbox"
            title="Nothing to file"
            description={<>Tasks without a project wait here. Agents add them with <code className="font-mono text-xs">shards task new</code>.</>}
            action={<Button size="sm" onClick={() => openQuickAdd()}>Add task</Button>}
          />
        </>
      ) : layout === "table" ? (
        <TaskTable groups={table.delivered} model={table.model} storageKey="inbox" onBeforeDrop={store.ensurePersisted} filters={filters} />
      ) : layout === "board" ? (
        <TaskBoard project={null} reorderable storageKey="inbox" state={vo.state} ctx={vo.ctx} tasks={tasks} completed={NO_TASKS} sections={store.sections} onBeforeDrop={store.ensurePersisted} />
      ) : (
        <SectionedList project={null} tasks={tasks} storageKey="inbox" options={vo.options} state={vo.state} setState={vo.setState} ctx={vo.ctx} onFilters={vo.setFilters} />
      )}
    </TaskView>
  );
}
