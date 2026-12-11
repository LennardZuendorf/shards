import { BookmarkIcon, EllipsisIcon, RotateCcwIcon, SlidersHorizontalIcon, TriangleAlertIcon } from "lucide-react";
import { useCallback, useMemo, useState } from "react";
import { toast } from "sonner";
import { useHeaderTitle } from "@/app/header";
import { EmptyState } from "@/components/shared/EmptyState";
import { PageHeader } from "@/components/shared/PageHeader";
import { SavedViewIcon } from "@/components/shared/ShardsIcon";
import { DisplayMenu } from "@/components/task/DisplayMenu";
import { compareByDue } from "@/components/task/model";
import type { TaskGroupSpec } from "@/components/task/TaskList";
import { TaskList } from "@/components/task/TaskList";
import { QueryBar } from "@/components/task/QueryBar";
import { LayoutToggle } from "@/components/task/LayoutToggle";
import { TaskTable } from "@/components/task/table/TaskTable";
import { TaskBoard } from "@/components/task/TaskBoard";
import { useTaskViewModel, type ViewStatePatch } from "@/components/task/useTaskTable";
import { TaskListSkeleton, TaskQueryError, TaskView } from "@/components/task/TaskView";
import { openManageViews } from "@/components/views/dialog-store";
import { useViewQueryContext } from "@/components/views/use-view-query";
import { ViewDialogs, ViewMenuItems, type ViewDialog } from "@/components/views/ViewMenu";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { useTasks } from "@/lib/hooks";
import { navigate, paths, useRouteParams } from "@/lib/router";
import { applyOptionsPatch, savedViews, tasksForQuery, useSavedViews, useSavedViewState } from "@/lib/saved-views";
import type { Task } from "@/lib/types";
import { toLegacyOptions, type SavedView, type ViewStateV2 } from "@/lib/view-state";

const NO_TASKS: Task[] = [];
const NO_SECTIONS: string[] = [];
const NO_GROUPS: TaskGroupSpec[] = [];

/**
 * A saved view: every open and claimed task its query matches (R44, ttv/13). The route id picks
 * the view; the body is keyed by it, so going from view A to view B starts from B's own state.
 * List, Table and Board (ttv/16) render the same engine model; the layout is part of the view's
 * working state, so it is remembered per view and saved with it.
 */
export function SavedViewPage() {
  const { id = "" } = useRouteParams<{ id: string }>();
  const { byId } = useSavedViews();
  const view = byId.get(id);
  return view ? <SavedViewBody key={view.id} view={view} /> : <ViewNotFound />;
}

function ViewNotFound() {
  useHeaderTitle(null);
  return (
    <div className="mx-auto w-full max-w-[940px] px-(--task-gutter) pt-7 pb-10 sm:pt-9">
      <PageHeader title="View not found" />
      <EmptyState
        icon={BookmarkIcon}
        tone="muted"
        title="View not found"
        description="This view was deleted, or it was saved on another device. Views stay on the device that created them."
        action={
          <>
            <Button asChild variant="outline" size="sm">
              <a href={`#${paths.today()}`}>Back to Today</a>
            </Button>
            <Button variant="ghost" size="sm" onClick={openManageViews}>
              Manage views
            </Button>
          </>
        }
      />
    </div>
  );
}

function SavedViewBody({ view }: { view: SavedView }) {
  useHeaderTitle(view.name);
  const [working, setWorking] = useSavedViewState(view.id);
  const { modified } = useSavedViews();
  const state = working ?? view.state;
  const isModified = modified.has(view.id);
  const q = useTasks();
  const vq = useViewQueryContext();
  const [dialog, setDialog] = useState<ViewDialog>(null);

  const options = useMemo(() => toLegacyOptions(state), [state]);
  const outcome = useMemo(() => (q.data ? tasksForQuery(q.data, state.query, vq.query) : null), [q.data, state.query, vq.query]);
  const groups = useMemo<TaskGroupSpec[]>(
    () => (outcome && outcome.ok ? [{ key: "view", tasks: outcome.tasks, compare: compareByDue, reorder: false, addDefaults: null }] : NO_GROUPS),
    [outcome],
  );
  // The query already chose the rows; the engine groups, sorts and lays them out.
  const engineState = useMemo<ViewStateV2>(() => {
    const { filters: _filters, ...rest } = state;
    return { ...rest, query: "" };
  }, [state]);
  const setEngineState = useCallback((patch: ViewStatePatch) => setWorking((prev) => ({ ...prev, ...patch })), [setWorking]);
  const model = useTaskViewModel<TaskGroupSpec>({ delivered: groups, storageKey: `view.${view.id}`, state: engineState, setState: setEngineState, ctx: vq.group });
  const layout = state.layout;
  const pool = outcome && outcome.ok ? outcome.tasks : NO_TASKS;

  const n = outcome && outcome.ok ? outcome.tasks.length : 0;
  const editQuery = () => setDialog({ kind: "query", id: view.id, target: "working" });

  const saveAsNew = () => {
    const copy = savedViews.create(`${view.name} copy`, state);
    if (!copy) return toast.error("You have too many saved views. Delete one first.");
    toast.success(`Saved as “${view.name} copy”`);
    navigate(paths.view(copy));
  };

  const toolbar = (
    <>
      <Button variant="ghost" size="sm" className="text-muted-foreground" onClick={editQuery}>
        <SlidersHorizontalIcon /> Edit query
      </Button>
      <DisplayMenu options={options} onChange={(patch) => setWorking((prev) => applyOptionsPatch(prev, patch))} state={engineState} setState={setEngineState} defaultLabel="Flat list">
        <LayoutToggle value={layout} onChange={(l) => setEngineState({ layout: l })} />
      </DisplayMenu>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost" size="icon-sm" aria-label="View actions" className="text-muted-foreground">
            <EllipsisIcon />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-52">
          <ViewMenuItems id={view.id} onDialog={setDialog} />
        </DropdownMenuContent>
      </DropdownMenu>
      <ViewDialogs dialog={dialog} onClose={() => setDialog(null)} onDeleted={() => navigate(paths.today())} />
    </>
  );

  const below = (
    <>
      <QueryBar view={`view:${view.id}`} defaultMode="query" />
      {isModified && (
        <div role="status" data-view-modified="" className="mb-3 flex flex-wrap items-center gap-2 rounded-lg bg-muted px-3 py-2 text-sm">
          <span aria-hidden="true" className="size-1.5 shrink-0 rounded-full bg-warning" />
          <span>Modified from the saved view</span>
          <div className="ml-auto flex flex-wrap items-center gap-1.5">
            <Button variant="ghost" size="xs" aria-label="Reset to saved view" onClick={() => savedViews.resetWorking(view.id)}>
              <RotateCcwIcon /> Reset
            </Button>
            <Button variant="outline" size="xs" onClick={saveAsNew}>
              Save as new
            </Button>
            <Button
              size="xs"
              onClick={() => {
                if (savedViews.update(view.id)) toast.success(`Updated “${view.name}”`);
              }}
            >
              Update view
            </Button>
          </div>
        </div>
      )}
    </>
  );

  return (
    <TaskView
      title={view.name}
      wide={layout !== "list"}
      layout={layout}
      icon={<SavedViewIcon icon={view.icon} className="text-muted-foreground" />}
      toolbar={toolbar}
      below={below}
      subtitle={outcome ? <span>{outcome.ok ? (n ? `${n} open task${n > 1 ? "s" : ""}` : "No open tasks") : "Query needs a fix"}</span> : null}
    >
      {q.isLoading ? (
        <TaskListSkeleton />
      ) : q.error && !q.data ? (
        <TaskQueryError error={q.error} onRetry={() => void q.refetch()} />
      ) : outcome && !outcome.ok ? (
        <EmptyState
          icon={TriangleAlertIcon}
          tone="muted"
          title="This view’s query can’t be read"
          description={`${outcome.error.message} (at character ${outcome.error.pos + 1})`}
          action={
            <Button variant="outline" size="sm" onClick={editQuery}>
              Edit query
            </Button>
          }
        />
      ) : n === 0 ? (
        <EmptyState
          title="Nothing matches this view"
          description={state.query ? "No open task matches the query; tasks that start to match appear here." : "This vault has no open tasks."}
          action={
            state.query ? (
              <Button variant="outline" size="sm" onClick={editQuery}>
                Edit query
              </Button>
            ) : undefined
          }
        />
      ) : layout === "table" ? (
        <TaskTable storageKey={`view.${view.id}`} groups={groups} model={model} sorted={state.sorting.length > 0} />
      ) : layout === "board" ? (
        <TaskBoard project={null} storageKey={`view.${view.id}`} state={engineState} ctx={vq.group} tasks={pool} completed={NO_TASKS} sections={NO_SECTIONS} />
      ) : (
        <TaskList
          storageKey={`view.${view.id}`}
          groups={groups}
          model={model}
          rowProps={{ showProject: options.group !== "project", density: state.density }}
          sorted={state.sorting.length > 0}
        />
      )}
    </TaskView>
  );
}
