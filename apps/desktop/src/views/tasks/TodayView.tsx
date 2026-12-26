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
import { todayGroups, todaySets } from "@/components/task/group-specs";
import { useViewOptions } from "@/components/task/hooks";
import { TaskList, type TaskGroupSpec } from "@/components/task/TaskList";
import { useTaskViewModel } from "@/components/task/useTaskTable";
import { LayoutToggle } from "@/components/task/LayoutToggle";
import { TaskTable } from "@/components/task/table/TaskTable";
import { TaskBoard } from "@/components/task/TaskBoard";
import { useViewSignal } from "@/components/task/signals";
import { TaskListSkeleton, TaskQueryError, TaskView, WorkingSetPending } from "@/components/task/TaskView";
import { isOverdue, longDate, moveDueToDay, parseDue, toDateKey } from "@/lib/dates";
import { useMe, useWorkingSet } from "@/lib/hooks";
import { pipelineFilter } from "@/lib/task-pipeline";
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
  const ws = useWorkingSet("today");
  const q = ws.query;
  const me = useMe();
  const [scope, setScope] = useTaskScope("today");
  useLocaleChanges();
  const now = new Date();
  const todayKey = toDateKey(now);
  const vo = useViewOptions("today");
  // Mine: the plan of the acting human; delegated work waits in a collapsed group.
  // todayKey: recompute when the day rolls over.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const sets = useMemo(() => todaySets(ws.tasks, new Date(), scope, me), [ws.tasks, todayKey, scope, me]);
  const { overdue, today, others } = sets;
  const matching = useMemo(() => {
    const { predicate } = pipelineFilter(vo.state, vo.ctx);
    return predicate
      ? { overdue: overdue.filter(predicate), today: today.filter(predicate), others: others.filter(predicate) }
      : sets;
  }, [vo.state, vo.ctx, sets, overdue, today, others]);
  const total = matching.overdue.length + matching.today.length;
  const poolSize = overdue.length + today.length + others.length;
  // The same rule the rows and the signal line use: a passed time or deadline is overdue too.
  const late = [...matching.overdue, ...matching.today].filter((t) => isOverdue(t.due, now) || isOverdue(t.deadline, now)).length;
  const view = useViewSignal();
  // The signal line above the list says the number once it counts several.
  const lineSaysIt = view?.kind === "overdue" && view.count > 1;
  const othersGroup = useOthersGroup(others);

  const othersTitle = othersGroup?.title;
  const delivered: TaskGroupSpec[] = useMemo(() => {
    const list: TaskGroupSpec[] = todayGroups(sets, new Date()).map((g) =>
      g.key === "overdue"
        ? { ...g, actions: matching.overdue.length ? <RescheduleOverdue tasks={matching.overdue} /> : undefined }
        : { ...g, empty: sets.overdue.length ? <p className="py-3 text-[13px] text-muted-foreground">Nothing else due today.</p> : undefined },
    );
    if (othersGroup) list.push(othersGroup);
    return list;
    // othersGroup is rebuilt every render; its tasks and title are what it carries.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sets, others, othersTitle, matching.overdue]);
  const model = useTaskViewModel({ delivered, storageKey: "today", state: vo.state, setState: vo.setState, ctx: vo.ctx });
  const layout = vo.state.layout;
  const pool = useMemo(() => [...overdue, ...today, ...others], [overdue, today, others]);
  const filters = { value: vo.options.filters, onChange: vo.setFilters };
  const counted = !!q.data && ws.ready;
  const skeleton = <TaskListSkeleton groups={2} rows={4} />;

  return (
    <TaskView
      title="Today"
      wide={layout !== "list"}
      layout={layout}
      below={<FilterChips resultCount={{ n: total + matching.others.length, of: poolSize }} />}
      toolbar={
        <>
          <FilterMenu filters={vo.options.filters} onChange={vo.setFilters} />
          <DisplayMenu options={vo.options} onChange={vo.set} state={vo.state} setState={vo.setState} defaultLabel="Overdue, Today">
            <LayoutToggle value={layout} onChange={(l) => vo.setState({ layout: l })} />
          </DisplayMenu>
        </>
      }
      subtitle={
        <>
          <span>{longDate(now)}</span>
          {counted && (total > 0 || matching.others.length > 0) && <span className="text-muted-foreground/40">·</span>}
          {counted && (total > 0 || matching.others.length > 0) && (
            <span className="inline-flex items-center gap-1">
              {total > 0 && `${total} task${total > 1 ? "s" : ""}`}
              {late > 0 && !lineSaysIt && <span className="text-foreground">({late} overdue)</span>}
              {matching.others.length > 0 && <span className="text-muted-foreground">{total > 0 && "· "}{matching.others.length} delegated</span>}
            </span>
          )}
          <span className="font-sans"><ScopeToggle value={scope} onChange={setScope} /></span>
        </>
      }
    >
      {q.isLoading ? (
        skeleton
      ) : q.error && !q.data ? (
        <TaskQueryError error={q.error} onRetry={() => void q.refetch()} />
      ) : !ws.ready ? (
        <WorkingSetPending projects={ws.projects}>{skeleton}</WorkingSetPending>
      ) : poolSize === 0 ? (
        <>
          <TaskComposer defaults={{ due: todayKey }} />
          <EmptyState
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
        <TaskList groups={delivered} model={model} storageKey="today" rowProps={{ density: vo.options.density }} filters={filters} />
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
