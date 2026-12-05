import { ViewLoading } from "@/components/shared/ViewLoading";
import { ProjectDot } from "@/components/shared/ProjectDot";
import { EllipsisIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useEffect, useMemo, useState } from "react";
import { EmptyState } from "@/components/shared/EmptyState";
import { openQuickAdd } from "@/app/quickadd-store";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { DisplayMenu } from "@/components/task/DisplayMenu";
import { FilterChips } from "@/components/task/FilterChips";
import { FilterMenu } from "@/components/task/FilterMenu";
import { usePersistentState, useViewOptions } from "@/components/task/hooks";
import { boardAxis, layoutSwitchPatch, layoutSwitchValue, legacyProjectLayout, projectLayoutState, type LegacyProjectLayout } from "@/components/task/board-model";
import { BoardColumnsToggle, LayoutToggle } from "@/components/task/LayoutToggle";
import { SectionedList } from "@/components/task/SectionedList";
import { TaskTable } from "@/components/task/table/TaskTable";
import { useSectionStore } from "@/components/task/section-store";
import { ProjectDialogs, ProjectMenuItems } from "@/components/task/ProjectMenu";
import { useArchiveProject, type ProjectDialog } from "@/components/task/project-actions";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { TaskBoard } from "@/components/task/TaskBoard";
import { TaskComposer } from "@/components/task/TaskComposer";
import { countTopLevel } from "@/components/task/model";
import { TaskListSkeleton, TaskQueryError, TaskView } from "@/components/task/TaskView";
import { useHeaderTitle } from "@/app/header";
import { useProjects, useTasks } from "@/lib/hooks";
import { useRouteParams } from "@/lib/router";
import type { ViewId } from "@/lib/ui-contract";
import { cn } from "@/lib/utils";
import type { ViewLayout } from "@/lib/view-state";
import { useSectionedModel } from "./layout";

export function ProjectView() {
  const { id = "" } = useRouteParams<{ id: string }>();
  const projects = useProjects();
  const project = projects.data?.find((p) => p.id === id) ?? null;
  const q = useTasks();
  const view: ViewId = `project:${id}`;
  const vo = useViewOptions(view);
  // Layout and grouping live in the view state; the legacy key seeds them and is dual-written for one release.
  const [legacy, setLegacy] = usePersistentState<LegacyProjectLayout>(`shards.project.${id}.layout`, "list");
  const placed = projectLayoutState(vo.stored, legacy, vo.state);
  const { seeded } = placed;
  const layout = placed.layout;
  const groupingKey = placed.grouping.join(",");
  const state = useMemo(
    () => ({ ...vo.state, layout, grouping: groupingKey.split(",") as typeof vo.state.grouping }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [vo.state, layout, groupingKey],
  );
  const setState = vo.setState;
  useEffect(() => {
    if (seeded) setState({ layout, grouping: state.grouping });
  }, [seeded, setState, layout, state.grouping]);
  const mirror = legacyProjectLayout(layout, state.grouping);
  useEffect(() => {
    if (!seeded && mirror !== null && mirror !== legacy) setLegacy(mirror);
  }, [seeded, mirror, legacy, setLegacy]);
  const [showDone, setShowDone] = usePersistentState<boolean>(`shards.project.${id}.done`, false);
  const [dialog, setDialog] = useState<ProjectDialog>(null);
  const archive = useArchiveProject();
  const doneArgs = useMemo(() => ({ status: "done,cancelled", project: id, since: "30d" }), [id]);
  const board = layout === "board";
  const statusBoard = board && boardAxis(state.grouping, true).dimension === "status";
  const done = useTasks(doneArgs, { enabled: showDone || statusBoard });
  useHeaderTitle(project?.title ?? null);

  const tasks = useMemo(
    () => (q.data ?? []).filter((t) => t.project === id && (t.status === "open" || t.status === "claimed")),
    [q.data, id],
  );
  const completed = useMemo(() => (done.data ?? []).filter((t) => t.project === id), [done.data, id]);
  const store = useSectionStore(id, tasks);
  const sections = store.sections;
  const title = project?.title ?? (projects.isLoading ? "" : id);
  const table = useSectionedModel({
    project: id,
    tasks,
    completed: showDone ? completed : null,
    sections,
    storageKey: `project.${id}`,
    state,
    setState,
    ctx: vo.ctx,
    enabled: layout === "table",
  });
  const switchLayout = (next: ViewLayout) => {
    setState({ layout: next });
    const mirrored = legacyProjectLayout(next, state.grouping);
    if (mirrored) setLegacy(mirrored);
  };
  const switchColumns = (columns: "section" | "status") => {
    const value: LegacyProjectLayout = columns === "status" ? "board-status" : "board-section";
    setState(layoutSwitchPatch(value, state.grouping));
    setLegacy(value);
  };
  const pressedColumns = layoutSwitchValue(layout, state.grouping);

  const toolbar = (
    <>
      <FilterMenu filters={vo.options.filters} onChange={vo.setFilters} />
      <DisplayMenu options={vo.options} onChange={vo.set} state={state} setState={setState} defaultLabel="Sections" sections />
      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            variant="ghost"
            size="sm"
            aria-pressed={showDone}
            aria-label="Show completed tasks"
            onClick={() => setShowDone((v) => !v)}
            className={cn("text-muted-foreground", showDone && "bg-accent text-foreground")}
          >
            <ShardsGlyph.done /> <span className="hidden @2xl/view:inline">Completed</span>
          </Button>
        </TooltipTrigger>
        <TooltipContent side="bottom">{showDone ? "Hide" : "Show"} completed tasks (30 days)</TooltipContent>
      </Tooltip>
      <LayoutToggle value={layout} onChange={switchLayout} />
      {board && <BoardColumnsToggle value={pressedColumns === "board-status" ? "status" : pressedColumns === "board-section" ? "section" : ""} onChange={switchColumns} />}
      {project && (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="icon-sm" aria-label="Project actions" className="text-muted-foreground">
              <EllipsisIcon />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-52">
            <ProjectMenuItems project={project} kind="dropdown" onDialog={setDialog} />
          </DropdownMenuContent>
        </DropdownMenu>
      )}
      <ProjectDialogs dialog={dialog} onClose={() => setDialog(null)} />
    </>
  );

  const known = !!project || tasks.length > 0 || completed.length > 0;
  const topCount = countTopLevel(tasks);

  return (
    <TaskView
      wide={layout !== "list"}
      layout={layout}
      title={title}
      icon={<ProjectDot id={id} className="size-4" />}
      subtitle={
        q.data ? (
          <span>
            {project?.archived && (
              <button
                type="button"
                onClick={() => archive(project, false)}
                title="Unarchive"
                className="mr-2 rounded-sm bg-muted px-1.5 py-0.5 text-xs font-medium text-muted-foreground hover:text-foreground"
              >
                Archived · Unarchive
              </button>
            )}
            {topCount ? `${topCount} open task${topCount > 1 ? "s" : ""}` : "No open tasks"}
          </span>
        ) : null
      }
      toolbar={toolbar}
      below={<FilterChips filters={vo.options.filters} onChange={vo.setFilters} />}
    >
      {q.isLoading ? (
        <ViewLoading figure="rebuild" label="Loading the project" caption="reading tasks/" fallback={<TaskListSkeleton groups={2} rows={3} />} />
      ) : q.error && !q.data ? (
        <TaskQueryError error={q.error} onRetry={() => void q.refetch()} />
      ) : !known && !projects.isLoading ? (
        <EmptyState
          art="project"
          title="No such project"
          description={
            <>
              Nothing in this vault points at <code className="font-mono text-xs">{id}</code> yet; add a task to start it.
            </>
          }
          action={<TaskComposer defaults={{ project: id }} className="w-80" />}
        />
      ) : layout === "table" ? (
        <TaskTable groups={table.delivered} model={table.model} storageKey={`project.${id}`} onBeforeDrop={store.ensurePersisted} filters={{ value: vo.options.filters, onChange: vo.setFilters }} />
      ) : board ? (
        <TaskBoard
          project={id}
          reorderable
          state={state}
          ctx={vo.ctx}
          tasks={tasks}
          completed={showDone || statusBoard ? completed : []}
          sections={sections}
          onAddSection={(name) => !sections.includes(name) && store.setOrder([...sections, name])}
          onBeforeDrop={store.ensurePersisted}
        />
      ) : tasks.length === 0 && !showDone ? (
        <>
          <SectionedList project={id} tasks={tasks} storageKey={`project.${id}`} options={vo.options} state={state} setState={vo.setState} ctx={vo.ctx} onFilters={vo.setFilters} />
          <EmptyState
            compact
            art="project"
            title="No open tasks in this project"
            description="Tasks you add here carry this project."
            action={<Button variant="outline" size="sm" onClick={() => openQuickAdd({ project: id })}>Add task</Button>}
            className="-mt-4"
          />
        </>
      ) : (
        <SectionedList
          project={id}
          tasks={tasks}
          completed={showDone ? completed : null}
          storageKey={`project.${id}`}
          options={vo.options}
          state={state}
          setState={vo.setState}
          ctx={vo.ctx}
          onFilters={vo.setFilters}
        />
      )}
    </TaskView>
  );
}
