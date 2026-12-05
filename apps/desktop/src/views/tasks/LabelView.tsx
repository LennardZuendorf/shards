import { EllipsisIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useMemo, useState } from "react";
import { openQuickAdd } from "@/app/quickadd-store";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { LabelDialogs, LabelMenuItems, type LabelDialog } from "@/components/task/LabelMenu";
import { EmptyState } from "@/components/shared/EmptyState";
import { DisplayMenu } from "@/components/task/DisplayMenu";
import { FilterChips } from "@/components/task/FilterChips";
import { FilterMenu } from "@/components/task/FilterMenu";
import { archivedProjectIds, labelGroups, labelViewTasks } from "@/components/task/group-specs";
import { useViewOptions } from "@/components/task/hooks";
import { TaskComposer } from "@/components/task/TaskComposer";
import { TaskList } from "@/components/task/TaskList";
import { LayoutToggle } from "@/components/task/LayoutToggle";
import { TaskTable } from "@/components/task/table/TaskTable";
import { TaskBoard } from "@/components/task/TaskBoard";
import { useTaskViewModel } from "@/components/task/useTaskTable";
import { TaskListSkeleton, TaskQueryError, TaskView } from "@/components/task/TaskView";
import { useProjects, useTasks } from "@/lib/hooks";
import { navigate, paths, useRouteParams } from "@/lib/router";
import type { Task } from "@/lib/types";

const NO_TASKS: Task[] = [];
const NO_SECTIONS: string[] = [];

/** Every open task carrying one label, grouped by project (Inbox first), soonest due first. */
export function LabelView() {
  const { name = "" } = useRouteParams<{ name: string }>();
  const q = useTasks();
  const projects = useProjects();
  const [dialog, setDialog] = useState<LabelDialog>(null);
  const vo = useViewOptions(`label:${name}`);
  const layout = vo.state.layout;
  const toolbar = (
    <>
      <FilterMenu filters={vo.options.filters} onChange={vo.setFilters} />
      <DisplayMenu options={vo.options} onChange={vo.set} state={vo.state} setState={vo.setState} defaultLabel="Project" />
      <LayoutToggle value={layout} onChange={(l) => vo.setState({ layout: l })} />
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost" size="icon-sm" aria-label="Label actions" className="text-muted-foreground">
            <EllipsisIcon />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-56">
          <LabelMenuItems name={name} onDialog={setDialog} />
        </DropdownMenuContent>
      </DropdownMenu>
      <LabelDialogs dialog={dialog} onClose={() => setDialog(null)} onRenamed={(_from, to) => navigate(paths.label(to))} />
    </>
  );
  const tasks = useMemo(
    () => (q.data ?? []).filter((t) => (t.status === "open" || t.status === "claimed") && t.tags.includes(name)),
    [q.data, name],
  );
  const archived = useMemo(() => archivedProjectIds(projects.data), [projects.data]);
  // One list feeds the groups, the count and the empty branch, so an all-archived label reads as zero.
  const visible = useMemo(() => labelViewTasks(tasks, archived), [tasks, archived]);
  const delivered = useMemo(() => {
    const list = projects.data ?? [];
    const title = (id: string | null) => (id ? (list.find((p) => p.id === id)?.title ?? id) : "Inbox");
    return labelGroups(
      visible,
      list.map((p) => p.id),
      title,
      name,
      archived,
    );
  }, [visible, projects.data, name, archived]);
  const model = useTaskViewModel({ delivered, storageKey: `label.${name}`, state: vo.state, setState: vo.setState, ctx: vo.ctx });
  const icon = (
    <ShardsGlyph.label className="size-5 text-muted-foreground" />
  );
  return (
    <TaskView
      title={name}
      wide={layout !== "list"}
      layout={layout}
      icon={icon}
      toolbar={toolbar}
      below={<FilterChips filters={vo.options.filters} onChange={vo.setFilters} />}
      subtitle={q.data ? <span>{visible.length ? `${visible.length} open task${visible.length > 1 ? "s" : ""}` : "No open tasks"}</span> : null}
    >
      {q.isLoading ? (
        <TaskListSkeleton />
      ) : q.error && !q.data ? (
        <TaskQueryError error={q.error} onRetry={() => void q.refetch()} />
      ) : visible.length === 0 ? (
        <>
          <TaskComposer defaults={{ labels: [name] }} />
          <EmptyState
            art="tasks"
            title={`Nothing labelled @${name}`}
            description="Tasks you add here get this label."
            action={<Button variant="outline" size="sm" onClick={() => openQuickAdd({ labels: [name] })}>Add task</Button>}
          />
        </>
      ) : layout === "table" ? (
        <TaskTable storageKey={`label.${name}`} groups={delivered} model={model} filters={{ value: vo.options.filters, onChange: vo.setFilters }} />
      ) : layout === "board" ? (
        <TaskBoard project={null} storageKey={`label.${name}`} state={vo.state} ctx={vo.ctx} tasks={visible} completed={NO_TASKS} sections={NO_SECTIONS} />
      ) : (
        <TaskList
          storageKey={`label.${name}`}
          groups={delivered}
          model={model}
          rowProps={{ showProject: vo.options.group !== "default" && vo.options.group !== "project", density: vo.options.density }}
          filters={{ value: vo.options.filters, onChange: vo.setFilters }}
        />
      )}
    </TaskView>
  );
}
