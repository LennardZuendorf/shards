/**
 * Shared frame for task views: big title + subtitle, toolbar, loading skeleton, error and the
 * view-wide keyboard map (j/k, Enter, e/x, 1–4, t, r, ⌘⌫, ⌘⇧↑/↓, Tab/⇧Tab, v, s, l).
 */
import type { UseQueryResult } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useRoute } from "@/lib/router";
import { canFocus, focusModeStore } from "@/app/focus-mode";
import { FocusToggle } from "@/app/FocusControls";
import { ReadError } from "@/components/shared/ReadError";
import { PageHeader } from "@/components/shared/PageHeader";
import { Skeleton } from "@/components/ui/skeleton";
import { closeDetail, openTask, useDetail } from "@/app/detail";
import { moveDueToDay } from "@/lib/dates";
import { DETAIL_MODAL, useHotkey } from "@/lib/hotkeys";
import type { Priority } from "@/lib/types";
import { cn } from "@/lib/utils";
import type { ViewLayout } from "@/lib/view-state";
import { addDays, startOfDay } from "date-fns";
import { toast } from "sonner";
import { usePatchMany, useTaskActions } from "./actions";
import { signalSummary } from "@/lib/row-signal";
import { Kbd } from "@/components/shared/Kbd";
import { BulkBar } from "./BulkBar";
import { useViewSignal } from "./signals";
import { FilterEditorContext } from "./filter-editor";
import { planIndent, planMove, planOutdent } from "./model";
import {
  clearMulti,
  extendSelection,
  useMultiCount,
  completeAnimated,
  openRowPicker,
  rowPlace,
  moveSelection,
  overlayOpen,
  rowTask,
  select,
  selectedId,
  selectNeighbourOf,
  startEditing,
  toggleMulti,
  visibleRowIds,
} from "./selection";
import "./register";

export interface TaskViewProps {
  title: ReactNode;
  /** Small line under the title (date, counts). */
  subtitle?: ReactNode;
  /** Right side of the title row. */
  toolbar?: ReactNode;
  icon?: ReactNode;
  children: ReactNode;
  className?: string;
  /** Wider canvas (table, board). */
  wide?: boolean;
  /** The layout on screen; Focus mode takes only List. Defaults to Board when `wide`, else List. */
  layout?: ViewLayout;
  /** Under the header, above the list (active filter chips). */
  below?: ReactNode;
}

function FilterEditorProvider({ children }: { children: ReactNode }) {
  const [editing, setEditing] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const input = useRef<HTMLInputElement>(null);
  return <FilterEditorContext.Provider value={{ editing, setEditing, trigger, input }}>{children}</FilterEditorContext.Provider>;
}

export function TaskView({ title, subtitle, toolbar, icon, children, className, wide, layout, below }: TaskViewProps) {
  useTaskKeyboard();
  const route = useRoute();
  const focus = focusModeStore.use();
  const eligible = canFocus(route.name, layout ?? (wide ? "board" : "list"));
  useLayoutEffect(() => focusModeStore.registerView(route.path, eligible), [route.path, eligible]);
  useHotkey("mod+\\", focusModeStore.toggle, { enabled: eligible, allowInInput: false, description: "Toggle Focus mode", group: "General" });
  return (
    <div className={cn("@container/view w-full px-(--task-gutter) pt-7 pb-10 sm:pt-9", wide ? "max-w-none" : focus ? "mx-auto max-w-[700px] pt-10 sm:pt-16" : "max-w-[1104px]", className)}>
      <FilterEditorProvider key={route.path}>
        <PageHeader title={title} subtitle={subtitle} actions={<><FocusToggle />{toolbar}</>} icon={icon} className={cn(below && "mb-2", focus && "[&_h1]:text-(length:--text-focus-title)")} />
        {below}
      </FilterEditorProvider>
      <SignalLine />
      {children}
      {focus && (
        <p data-focus-keys="" className="mt-12 flex flex-wrap justify-center gap-x-8 gap-y-2 font-mono text-xs text-muted-foreground">
          <span>j k move</span>
          <span>e finish</span>
          <span>q add</span>
          <span className="inline-flex items-center gap-1.5"><Kbd keys={"mod+\\"} /> leave</span>
        </p>
      )}
      <BulkBar />
    </div>
  );
}

/** When several tasks share the view's strongest signal, the section says it once. */
function SignalLine() {
  const view = useViewSignal();
  if (!view || view.count < 2) return null;
  return (
    <p data-view-signal="" className="mb-2 flex items-center gap-2.5 text-[13px] text-carnelian">
      <span aria-hidden="true" className="size-1.5 rounded-full bg-carnelian" />
      {signalSummary(view)}
    </p>
  );
}

/** Row skeletons that match TaskRow's rhythm. */
export function TaskListSkeleton({ rows = 7, groups = 1 }: { rows?: number; groups?: number }) {
  return (
    <div className="space-y-6" aria-busy="true" aria-label="Loading tasks">
      {Array.from({ length: groups }, (_, g) => (
        <div key={g}>
          {groups > 1 && <Skeleton className="mb-2 h-4 w-28" />}
          {Array.from({ length: rows }, (_, i) => (
            <div key={i} className="flex items-start gap-2.5 border-b border-border/60 py-2.5">
              <Skeleton className="size-[18px] shrink-0 rounded-full" />
              <div className="flex-1 space-y-1.5">
                <Skeleton className={["h-3.5 w-1/2", "h-3.5 w-5/6", "h-3.5 w-2/3"][(i + g) % 3]} />
                {i % 3 !== 1 && <Skeleton className="h-3 w-24 opacity-70" />}
              </div>
            </div>
          ))}
        </div>
      ))}
    </div>
  );
}

/** Error panel for a failed query: a plain-words title and next step, the raw message below. */
export function TaskQueryError({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  return <ReadError error={error} what="tasks" onRetry={onRetry} />;
}

/**
 * A drop view before its working set is ready (R35): the rows wait for project metadata, so this
 * shows the projects query's error when it failed and the view's own skeleton while it loads.
 */
export function WorkingSetPending({ projects, children }: { projects: Pick<UseQueryResult<unknown>, "isError" | "error" | "refetch">; children: ReactNode }) {
  if (projects.isError) return <TaskQueryError error={projects.error} onRetry={() => void projects.refetch()} />;
  return <>{children}</>;
}

/* ------------------------------------------------------------- keyboard */

const PRI: Record<string, Priority> = { "1": "urgent", "2": "high", "3": "normal", "4": "low" };

/** A task key: it also works inside the detail sheet, which is a modal on narrow windows. */
function useTaskKey(keys: string, handler: (e: KeyboardEvent) => void, opts: Parameters<typeof useHotkey>[2]) {
  useHotkey(keys, handler, { ...opts, modal: DETAIL_MODAL });
}

function useTaskKeyboard() {
  const actions = useTaskActions();
  const { target } = useDetail();
  const detailTask = target?.kind === "task" ? target.id : null;
  const group = "Tasks";

  const current = () => {
    if (overlayOpen()) return null;
    let id = selectedId();
    if (!id || !visibleRowIds().includes(id)) {
      id = detailTask && visibleRowIds().includes(detailTask) ? detailTask : null;
      if (id) select(id);
    }
    return rowTask(id);
  };

  const move = (d: number) => {
    if (overlayOpen()) return;
    if (!selectedId() && detailTask) select(detailTask);
    moveSelection(d);
    const id = selectedId();
    if (id && detailTask && id !== detailTask) openTask(id);
  };

  useTaskKey("shift+j", () => !overlayOpen() && extendSelection(1), { description: "Extend selection down", group });
  useTaskKey("shift+k", () => !overlayOpen() && extendSelection(-1), { description: "Extend selection up", group });
  useTaskKey("shift+arrowdown", () => !overlayOpen() && extendSelection(1), { group });
  useTaskKey("shift+arrowup", () => !overlayOpen() && extendSelection(-1), { group });
  const multiCount = useMultiCount();
  useTaskKey("escape", () => clearMulti(), { description: "Clear selection", group, enabled: multiCount > 0, allowDefault: true });
  useEffect(() => clearMulti, []);
  useTaskKey("j", () => move(1), { description: "Next task", group });
  useTaskKey("k", () => move(-1), { description: "Previous task", group });
  useTaskKey("arrowdown", () => move(1), { group });
  useTaskKey("arrowup", () => move(-1), { group });
  useTaskKey(
    "enter",
    (e) => {
      // Enter on a focused control keeps its native meaning.
      const el = e.target as HTMLElement | null;
      if (el?.closest?.("button, a, [role=button], [role=menuitem], [role=option], [role=tab], summary") || overlayOpen()) return;
      e.preventDefault();
      const t = current();
      if (t) openTask(t.id);
      else moveSelection(1);
    },
    { description: "Open task", group, allowDefault: true },
  );
  const complete = () => {
    const t = current();
    if (!t) return;
    if (t.status === "done" || t.status === "cancelled") actions.reopen(t);
    else completeAnimated(t, actions.complete);
  };
  useTaskKey("e", complete, { description: "Complete task", group });
  useTaskKey(
    "x",
    () => {
      const t = current();
      if (t) toggleMulti(t.id);
    },
    { description: "Select task", group },
  );
  const pri = (k: string) => () => {
    const t = current();
    if (t) actions.setPriority(t, PRI[k]);
  };
  useTaskKey("1", pri("1"), { description: "Priority 1–4", group });
  useTaskKey("2", pri("2"), { group });
  useTaskKey("3", pri("3"), { group });
  useTaskKey("4", pri("4"), { group });
  useTaskKey(
    "t",
    () => {
      const t = current();
      if (t) actions.schedule(t, moveDueToDay(t.due, startOfDay(new Date())));
    },
    { description: "Schedule for today", group },
  );
  useTaskKey(
    "shift+t",
    () => {
      const t = current();
      if (t) actions.schedule(t, moveDueToDay(t.due, addDays(startOfDay(new Date()), 1)));
    },
    { description: "Schedule for tomorrow", group },
  );
  useTaskKey(
    "r",
    () => {
      const t = current();
      if (t) startEditing(t.id);
    },
    { description: "Rename task", group },
  );
  const del = () => {
    const t = current();
    if (!t) return;
    selectNeighbourOf(t.id);
    if (detailTask === t.id) closeDetail();
    actions.remove(t);
  };
  useTaskKey("mod+backspace", del, { description: "Delete task", group, allowInInput: false });
  useTaskKey("mod+delete", del, { group, allowInInput: false });

  // Structure edits: reorder, indent, outdent. They write `order` / `parent` through the same
  // patch a drag uses, and only in manually ordered lists (a date-sorted view has no order).
  const patchMany = usePatchMany();
  const structural = () => {
    const t = current();
    const place = t ? rowPlace(t.id) : null;
    if (!t || !place) return null;
    if (!place.manual) {
      toast.info(
        place.sorted
          ? "Manual order is off while sorted. Clear the sort keys in Display to reorder."
          : "This list is sorted for you. Reorder and indent in a project or the Inbox.",
      );
      return null;
    }
    return { t, place };
  };
  const reorder = (delta: -1 | 1) => () => {
    const s = structural();
    if (!s) return;
    const writes = planMove(s.place.siblings, s.t.id, delta);
    if (!writes) return;
    s.place.beforeWrite?.();
    patchMany.mutate(writes.map((w) => ({ task: s.place.siblings.find((x) => x.id === w.id) ?? s.t, args: { order: w.order } })));
    select(s.t.id, { scroll: true, focus: true });
  };
  useTaskKey("mod+shift+arrowup", reorder(-1), { description: "Move task up", group, allowInInput: false });
  useTaskKey("mod+shift+arrowdown", reorder(1), { description: "Move task down", group, allowInInput: false });
  // ⌥↑/⌥↓ (design § Project: list layout) take the same path.
  useTaskKey("alt+arrowup", reorder(-1), { group, allowInInput: false });
  useTaskKey("alt+arrowdown", reorder(1), { group, allowInInput: false });
  // Tab keeps its focus meaning unless it actually indents a focused task row: a sorted list,
  // the first sibling or a top-level row leave the key to the browser.
  const onRow = (e: KeyboardEvent) => !!(e.target as HTMLElement | null)?.closest?.("[data-task-row]");
  const structureTarget = (e: KeyboardEvent) => {
    if (!onRow(e) || overlayOpen()) return null;
    const t = rowTask(selectedId());
    const place = t ? rowPlace(t.id) : null;
    return t && place?.manual ? { t, place } : null;
  };
  useTaskKey(
    "tab",
    (e) => {
      const s = structureTarget(e);
      const plan = s ? planIndent(s.place.siblings, s.t.id, (id) => rowPlace(id)?.children ?? []) : null;
      if (!s || !plan) return;
      e.preventDefault();
      s.place.beforeWrite?.();
      actions.update(s.t, { parent: plan.parent, order: plan.order });
      select(s.t.id, { scroll: true, focus: true });
    },
    { description: "Make subtask of the task above", group, allowDefault: true },
  );
  useTaskKey(
    "shift+tab",
    (e) => {
      const s = structureTarget(e);
      if (!s || !s.t.parent) return;
      e.preventDefault();
      const parentPlace = s.place.parent ? rowPlace(s.place.parent.id) : null;
      const plan = planOutdent(s.place.parent, parentPlace?.siblings ?? null);
      s.place.beforeWrite?.();
      actions.update(s.t, plan.order === null ? { parent: null } : { parent: null, order: plan.order });
      select(s.t.id, { scroll: true, focus: true });
    },
    { description: "Lift subtask out of its parent", group, allowDefault: true },
  );
  const picker = (kind: "project" | "date" | "labels" | "assign") => () => {
    const t = current();
    if (!t) return;
    select(t.id, { scroll: true });
    openRowPicker({ id: t.id, kind });
  };
  useTaskKey("v", picker("project"), { description: "Move to project", group });
  useTaskKey("s", picker("date"), { description: "Schedule…", group });
  useTaskKey("l", picker("labels"), { description: "Labels", group });
  useTaskKey("a", picker("assign"), { description: "Assign…", group });
}
