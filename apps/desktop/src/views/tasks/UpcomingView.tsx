import { addDays, addWeeks, format, isSameDay, isSameMonth, startOfDay } from "date-fns";
import { ChevronLeftIcon, ChevronRightIcon } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { DisplayMenu } from "@/components/task/DisplayMenu";
import { FilterChips } from "@/components/task/FilterChips";
import { FilterMenu } from "@/components/task/FilterMenu";
import { upcomingGroups, upcomingRange } from "@/components/task/group-specs";
import { useViewOptions } from "@/components/task/hooks";
import { TaskList, type TaskGroupSpec } from "@/components/task/TaskList";
import { useTaskViewModel } from "@/components/task/useTaskTable";
import { TaskListSkeleton, TaskQueryError, TaskView, WorkingSetPending } from "@/components/task/TaskView";
import { startOfLocaleWeek, toDateKey } from "@/lib/dates";
import { useMe, useWorkingSet } from "@/lib/hooks";
import { useLocalePrefs } from "@/lib/locale";
import { useTaskScope } from "@/lib/scope";
import { useOthersGroup } from "@/components/task/others-group";
import { ScopeToggle } from "@/components/task/ScopeToggle";
import { cn } from "@/lib/utils";
import { useTodayKey } from "@/lib/now";
import { scrollBehavior } from "@/lib/scroll-behavior";

const DAY_GAP = 8;

/** Upcoming: a week strip to jump around, then one group per day (empty days included). */
export function UpcomingView() {
  const ws = useWorkingSet("upcoming");
  const q = ws.query;
  const me = useMe();
  const [scope, setScope] = useTaskScope("upcoming");
  const todayKey = useTodayKey();
  const today = startOfDay(new Date(`${todayKey}T00:00`));
  const [week, setWeek] = useState(0);
  const [active, setActive] = useState(toDateKey(today));
  const { weekStart: firstDay } = useLocalePrefs();
  const weekStart = addWeeks(startOfLocaleWeek(today, firstDay), week);
  const stripDays = Array.from({ length: 7 }, (_, i) => addDays(weekStart, i));
  const lastStrip = stripDays[6];
  const vo = useViewOptions("upcoming");
  const days = useMemo(() => upcomingRange(todayKey, week, firstDay), [todayKey, week, firstDay]);
  const built = useMemo(() => upcomingGroups(ws.tasks, days, scope, me), [ws.tasks, days, scope, me]);
  const { byDay, others } = built;
  const othersGroup = useOthersGroup(others);

  const counts = (d: Date) => byDay.get(toDateKey(d))?.length ?? 0;

  // Day headers carry the anchor the week strip scrolls to.
  const othersTitle = othersGroup?.title;
  const delivered: TaskGroupSpec[] = useMemo(() => {
    const list: TaskGroupSpec[] = built.groups.map((g) =>
      g.key.startsWith("day:")
        ? { ...g, title: <span id={`day-${g.key.slice(4)}`}>{g.title}</span> }
        : g,
    );
    if (othersGroup) list.push(othersGroup);
    return list;
    // othersGroup is rebuilt every render; its tasks and title are what it carries.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [built, others, othersTitle]);
  const model = useTaskViewModel({ delivered, storageKey: "upcoming", state: vo.state, setState: vo.setState, ctx: vo.ctx });

  // Highlight the day group nearest the top while scrolling.
  const main = useRef<HTMLElement | null>(null);
  const weekStrip = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    main.current = document.getElementById("main");
    const el = main.current;
    if (!el) return;
    const onScroll = () => {
      const top = el.getBoundingClientRect().top + (weekStrip.current?.offsetHeight ?? 0) + DAY_GAP + 1;
      let cur: string | null = null;
      for (const h of el.querySelectorAll<HTMLElement>("[id^='day-']")) {
        const group = h.closest("header");
        if (group && group.getBoundingClientRect().top <= top) cur = h.id.slice(4);
      }
      if (cur) setActive(cur);
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  }, []);

  const jump = (d: Date) => {
    const key = toDateKey(d);
    setActive(key);
    requestAnimationFrame(() => {
      const el = main.current;
      const strip = weekStrip.current;
      const group = document.getElementById(`day-${key}`)?.closest("header");
      if (!el || !strip || !group) return;
      const top = el.scrollTop + group.getBoundingClientRect().top - el.getBoundingClientRect().top - strip.offsetHeight - DAY_GAP;
      el.scrollTo({ top, behavior: scrollBehavior() });
    });
  };

  const strip = (
    <div ref={weekStrip} className="sticky top-0 z-10 -mx-(--task-gutter) mb-2 bg-(--sh-frame) px-(--task-gutter) pt-1">
      <div className="mb-2 flex items-center gap-1">
        <span className="text-[13px] font-semibold">
          {format(weekStart, "MMMM yyyy")}
          {!isSameMonth(weekStart, lastStrip) && <span className="text-muted-foreground"> – {format(lastStrip, "MMMM")}</span>}
        </span>
        <div className="ml-auto flex items-center gap-0.5">
          <Button variant="ghost" size="icon-xs" aria-label="Previous week" disabled={week <= 0} onClick={() => setWeek((w) => Math.max(0, w - 1))}>
            <ChevronLeftIcon />
          </Button>
          <Button
            variant="outline"
            size="xs"
            onClick={() => {
              setWeek(0);
              jump(today);
            }}
          >
            Today
          </Button>
          <Button variant="ghost" size="icon-xs" aria-label="Next week" onClick={() => setWeek((w) => w + 1)}>
            <ChevronRightIcon />
          </Button>
        </div>
      </div>
      <div className="grid grid-cols-7 gap-1 border-b border-border/70 pb-2">
        {stripDays.map((d) => {
          const past = d < today;
          const n = counts(d);
          const isActive = toDateKey(d) === active;
          return (
            <button
              key={d.toISOString()}
              type="button"
              disabled={past}
              data-day={toDateKey(d)}
              onClick={() => jump(d)}
              className={cn(
                "flex flex-col items-center rounded-lg py-1.5 text-xs transition-colors",
                past ? "cursor-default text-muted-foreground" : "text-foreground hover:bg-accent",
                isActive && !past && "bg-accent text-foreground",
              )}
            >
              <span className="text-xs tracking-wide uppercase opacity-80">{format(d, "EEE")}</span>
              <span className={cn("mt-0.5 text-[15px] leading-5 font-semibold tabular-nums", isSameDay(d, today) && !isActive && "text-foreground")}>{format(d, "d")}</span>
              <span className={cn("mt-1 h-1 w-1 rounded-full", n ? (isActive ? "bg-primary" : "bg-muted-foreground/50") : "bg-transparent")} />
            </button>
          );
        })}
      </div>
    </div>
  );

  return (
    <TaskView
      title="Upcoming"
      subtitle={<span className="font-sans"><ScopeToggle value={scope} onChange={setScope} /></span>}
      below={<FilterChips filters={vo.options.filters} onChange={vo.setFilters} />}
      toolbar={
        <>
          <FilterMenu filters={vo.options.filters} onChange={vo.setFilters} />
          <DisplayMenu options={vo.options} onChange={vo.set} defaultLabel="Days" />
        </>
      }
    >
      {strip}
      {q.isLoading ? (
        <TaskListSkeleton groups={3} rows={2} />
      ) : q.error && !q.data ? (
        <TaskQueryError error={q.error} onRetry={() => void q.refetch()} />
      ) : !ws.ready ? (
        <WorkingSetPending projects={ws.projects}>
          <TaskListSkeleton groups={3} rows={2} />
        </WorkingSetPending>
      ) : (
        <TaskList
          groups={delivered}
          model={model}
          storageKey="upcoming"
          rowProps={{ showProject: true, showDue: true, density: vo.options.density }}
          filters={{ value: vo.options.filters, onChange: vo.setFilters }}
        />
      )}
    </TaskView>
  );
}
