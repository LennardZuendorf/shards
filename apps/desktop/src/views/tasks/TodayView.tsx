import { ViewLoading } from "@/components/shared/ViewLoading";
import { startOfDay } from "date-fns";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useMemo, useState } from "react";
import { EmptyState } from "@/components/shared/EmptyState";
import { Button } from "@/components/ui/button";
import { openQuickAdd } from "@/app/quickadd-store";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { usePatchMany } from "@/components/task/actions";
import { ScheduleContent } from "@/components/task/pickers";
import { TaskComposer } from "@/components/task/TaskComposer";
import { DisplayMenu } from "@/components/task/DisplayMenu";
import { FilterChips } from "@/components/task/FilterChips";
import { FilterMenu } from "@/components/task/FilterMenu";
import { archivedProjectIds, todayGroups, todaySets } from "@/components/task/group-specs";
import { useViewOptions } from "@/components/task/hooks";
import { TaskList, type TaskGroupSpec } from "@/components/task/TaskList";
import { useTaskViewModel } from "@/components/task/useTaskTable";
import { LayoutToggle } from "@/components/task/LayoutToggle";
import { TaskTable } from "@/components/task/table/TaskTable";
import { TaskBoard } from "@/components/task/TaskBoard";
import { TaskListSkeleton, TaskQueryError, TaskView } from "@/components/task/TaskView";
import { longDate, moveDueToDay, parseDue, toDateKey } from "@/lib/dates";
import { useMe, useProjects, useTasks } from "@/lib/hooks";
import { useLocaleChanges } from "@/lib/locale";
import { useTaskScope } from "@/lib/scope";
import { useOthersGroup } from "@/components/task/others-group";
import { ScopeToggle } from "@/components/task/ScopeToggle";
import { toastWithUndo } from "@/lib/query";
import { taskUpdate } from "@/lib/api";
import type { Task } from "@/lib/types";

const NO_TASKS: Task[] = [];
const NO_SECTIONS: string[] = [];

/** Today: an Overdue group (with "Reschedule") and today's tasks. */
export function TodayView() {
  const q = useTasks();
  const me = useMe();
  const projects = useProjects();
  const [scope, setScope] = useTaskScope("today");
  useLocaleChanges();
  const now = new Date();
  const todayKey = toDateKey(now);
  const vo = useViewOptions("today");
  const archived = useMemo(() => archivedProjectIds(projects.data), [projects.data]);
  // Mine: the plan of the acting human; delegated work waits in a collapsed group.
  // todayKey: recompute when the day rolls over.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const sets = useMemo(() => todaySets(q.data ?? [], new Date(), scope, me, archived), [q.data, todayKey, scope, me, archived]);
  const { overdue, today, others } = sets;
  const total = overdue.length + today.length;
  const othersGroup = useOthersGroup(others);

  const othersTitle = othersGroup?.title;
  const delivered: TaskGroupSpec[] = useMemo(() => {
    const list: TaskGroupSpec[] = todayGroups(sets, new Date()).map((g) =>
      g.key === "overdue"
        ? { ...g, actions: <RescheduleOverdue tasks={sets.overdue} /> }
        : { ...g, empty: sets.overdue.length ? <p className="py-3 text-[13px] text-muted-foreground">Nothing else due today.</p> : undefined },
    );
    if (othersGroup) list.push(othersGroup);
    return list;
    // othersGroup is rebuilt every render; its tasks and title are what it carries.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sets, others, othersTitle]);
  const model = useTaskViewModel({ delivered, storageKey: "today", state: vo.state, setState: vo.setState, ctx: vo.ctx });
  const layout = vo.state.layout;
  const pool = useMemo(() => [...overdue, ...today, ...others], [overdue, today, others]);
  const filters = { value: vo.options.filters, onChange: vo.setFilters };

  return (
    <TaskView
      title="Today"
      wide={layout !== "list"}
      layout={layout}
      below={<FilterChips filters={vo.options.filters} onChange={vo.setFilters} />}
      toolbar={
        <>
          <FilterMenu filters={vo.options.filters} onChange={vo.setFilters} />
          <DisplayMenu options={vo.options} onChange={vo.set} state={vo.state} setState={vo.setState} defaultLabel="Overdue, Today" />
          <ScopeToggle value={scope} onChange={setScope} />
          <LayoutToggle value={layout} onChange={(l) => vo.setState({ layout: l })} />
        </>
      }
      subtitle={
        <>
          <span>{longDate(now)}</span>
          {q.data && <span className="text-muted-foreground/40">·</span>}
          {q.data && (
            <span className="inline-flex items-center gap-1">
              {total ? `${total} task${total > 1 ? "s" : ""}` : "No tasks"}
              {overdue.length > 0 && <span className="text-foreground">({overdue.length} overdue)</span>}
              {others.length > 0 && <span className="text-muted-foreground">· {others.length} delegated</span>}
            </span>
          )}
        </>
      }
    >
      {q.isLoading ? (
        <ViewLoading figure="slow" label="Loading tasks" caption="reading tasks/" fallback={<TaskListSkeleton groups={2} rows={4} />} />
      ) : q.error && !q.data ? (
        <TaskQueryError error={q.error} onRetry={() => void q.refetch()} />
      ) : total === 0 && !othersGroup ? (
        <>
          <TaskComposer defaults={{ due: todayKey }} />
          <EmptyState
            art="today"
            title="Nothing due today"
            description={<>Tasks with today’s date show here; agents pick ready work with <code className="font-mono text-xs">shards task next</code>.</>}
            action={<Button size="sm" onClick={() => openQuickAdd({ due: todayKey })}>Add task</Button>}
          />
        </>
      ) : layout === "table" ? (
        <TaskTable groups={delivered} model={model} storageKey="today" filters={filters} />
      ) : layout === "board" ? (
        <TaskBoard project={null} storageKey="today" state={vo.state} ctx={vo.ctx} tasks={pool} completed={NO_TASKS} sections={NO_SECTIONS} />
      ) : (
        <TaskList groups={delivered} model={model} storageKey="today" rowProps={{ showProject: true, density: vo.options.density }} filters={filters} />
      )}
    </TaskView>
  );
}

function RescheduleOverdue({ tasks }: { tasks: Task[] }) {
  const [open, setOpen] = useState(false);
  const patchMany = usePatchMany();
  const apply = (day: Date | null) => {
    setOpen(false);
    const items = tasks.map((t) => ({ task: t, args: { due: day ? moveDueToDay(t.due, day) : null } }));
    const before = tasks.map((t) => ({ id: t.id, due: t.due ?? "" }));
    patchMany.mutate(items, {
      onSuccess: () =>
        toastWithUndo(
          `Rescheduled ${tasks.length} task${tasks.length > 1 ? "s" : ""}`,
          () => Promise.all(before.map((b) => taskUpdate(b.id, { due: b.due }))),
        ),
    });
  };
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="xs" className="text-foreground">
          <ShardsGlyph.due /> Reschedule
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-auto p-0">
        <div className="flex items-center justify-between border-b px-3 py-2">
          <span className="text-xs text-muted-foreground">Move {tasks.length} overdue to…</span>
          <Button size="xs" onClick={() => apply(startOfDay(new Date()))}>
            Today
          </Button>
        </div>
        <ScheduleContent due={null} onPick={(d) => apply(d ? (parseDue(d)?.date ?? null) : null)} onDone={() => setOpen(false)} />
      </PopoverContent>
    </Popover>
  );
}
