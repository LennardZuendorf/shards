/** The Table layout's cells (ttv/15): one renderer per column, reusing the list row controls. */
import { CalendarIcon, CheckIcon, ChevronRightIcon, CircleDashedIcon, InboxIcon } from "lucide-react";
import { useCarriedSignal } from "../signals";
import { SyncBadge } from "@/components/todoist/SyncBadge";
import { useNow } from "@/lib/now";
import { isOverdue } from "@/lib/dates";
import { rowSignal } from "@/lib/row-signal";
import { ShardsGlyph, type IconComponent } from "@/components/shared/ShardsIcon";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { MemberAvatar } from "@/components/shared/Avatar";
import { Chip, type ChipTone } from "@/components/shared/Chip";
import { DeadlineChip, DueChip } from "@/components/shared/DueChip";
import { LabelChip } from "@/components/shared/LabelChip";
import { PriorityCheckbox } from "@/components/shared/PriorityCheckbox";
import { PriorityFlag } from "@/components/shared/PriorityFlag";
import { ProjectDot } from "@/components/shared/ProjectDot";
import { relativeTime } from "@/lib/dates";
import type { TaskRowItem } from "@/lib/task-pipeline";
import type { Member, Project, Task } from "@/lib/types";
import type { ColumnId } from "@/lib/view-state";
import { cn } from "@/lib/utils";
import type { TaskActions } from "../actions";
import type { RowState } from "./table-state";
import { useUnsaved } from "@/lib/unsaved";

export interface CellContext {
  row: TaskRowItem;
  task: Task;
  state: RowState;
  project: Project | null;
  members: ReadonlyMap<string, Member>;
  actions: TaskActions;
  checked: boolean;
  editing: boolean;
  onCheck: () => void;
  onToggleParent: () => void;
  onEditDone: () => void;
  compact: boolean;
  /** Without the State column the title says what asks for attention. */
  stateShown: boolean;
  /** An overdue date in a hidden column is said by the title instead. */
  dueShown: boolean;
  deadlineShown: boolean;
}

const Empty = () => (
  <span aria-hidden className="text-muted-foreground/50">
    –
  </span>
);

const STATE_STYLE: Record<RowState["kind"], { tone: ChipTone; Icon: IconComponent | null; dot?: boolean }> = {
  needs: { tone: "needs", Icon: null },
  error: { tone: "needs", Icon: null },
  working: { tone: "default", Icon: null, dot: true },
  queued: { tone: "muted", Icon: CircleDashedIcon },
  blocked: { tone: "muted", Icon: ShardsGlyph.blocked },
  ready: { tone: "muted", Icon: ShardsGlyph.ready },
  scheduled: { tone: "muted", Icon: CalendarIcon },
  done: { tone: "muted", Icon: CheckIcon },
};

export function StateCell({ state, quiet = false }: { state: RowState; quiet?: boolean }) {
  const s = STATE_STYLE[state.kind];
  return (
    <span data-state-kind={state.kind} className="inline-flex max-w-full">
      <Chip tone={quiet && s.tone === "needs" ? "muted" : s.tone}>
        {s.Icon ? <s.Icon aria-hidden className="size-3 shrink-0" /> : s.dot ? <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-foreground" /> : null}
        <span className="truncate">{state.label}</span>
        {state.blockers > 0 && <span>· {state.blockers}</span>}
      </Chip>
    </span>
  );
}

function Person({ id, members }: { id: string | null | undefined; members: ReadonlyMap<string, Member> }) {
  if (!id) return <Empty />;
  return (
    <span className="flex min-w-0 items-center gap-2">
      <MemberAvatar id={id} size="sm" />
      <span className="truncate font-mono text-[13px]">{members.get(id)?.name ?? id}</span>
    </span>
  );
}

function TitleEditor({ task, actions, onDone }: { task: Task; actions: TaskActions; onDone: () => void }) {
  const [value, setValue] = useState(task.title);
  useUnsaved("table-title", value !== task.title);
  const ref = useRef<HTMLInputElement>(null);
  const finished = useRef(false);
  useEffect(() => {
    ref.current?.focus();
    ref.current?.select();
  }, []);
  const commit = (save: boolean) => {
    if (finished.current) return;
    finished.current = true;
    if (save) actions.rename(task, value);
    onDone();
  };
  return (
    <input
      ref={ref}
      value={value}
      aria-label="Task name"
      onChange={(e) => setValue(e.target.value)}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") {
          e.preventDefault();
          commit(true);
        } else if (e.key === "Escape") {
          e.preventDefault();
          commit(false);
        }
      }}
      onBlur={() => commit(true)}
      className="w-full min-w-0 rounded-md bg-background px-1 py-0.5 text-[14px] leading-5 ring-2 ring-ring outline-none"
    />
  );
}

export function TitleCell(c: CellContext) {
  const { row, task } = c;
  const done = task.status === "done" || task.status === "cancelled";
  return (
    <div className="flex min-w-0 items-center gap-2" style={row.depth ? { paddingLeft: row.depth * 20 } : undefined}>
      {row.subtaskCount > 0 ? (
        <button
          type="button"
          aria-label={row.collapsed ? "Expand subtasks" : "Collapse subtasks"}
          aria-expanded={!row.collapsed}
          onClick={(e) => {
            e.stopPropagation();
            c.onToggleParent();
          }}
          className="-ml-1 inline-flex size-5 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-foreground/[0.06] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
        >
          <ChevronRightIcon className={cn("size-3.5 transition-transform duration-150", !row.collapsed && "rotate-90")} />
        </button>
      ) : null}
      <PriorityCheckbox
          cancelled={task.status === "cancelled"}
        priority={task.priority}
        checked={c.checked}
        recurring={!!task.recur}
        onCheckedChange={c.onCheck}
        className="shrink-0"
        aria-label={done ? `Reopen “${task.title}”` : `Complete “${task.title}”`}
      />
      {c.editing ? (
        <TitleEditor task={task} actions={c.actions} onDone={c.onEditDone} />
      ) : (
        <span
          data-task-title=""
          className={cn("min-w-0 truncate text-[15px] leading-5", c.checked && "text-muted-foreground line-through decoration-muted-foreground/60")}
        >
          {task.title}
        </span>
      )}
      {row.subtaskCount > 0 && (
        <span className="inline-flex shrink-0 items-center gap-0.5 text-xs text-muted-foreground" title={`${row.subtaskCount} subtask${row.subtaskCount > 1 ? "s" : ""}`}>
          <ShardsGlyph.graph aria-hidden className="size-3 rotate-180" />
          {row.subtaskCount}
        </span>
      )}
      <SignalMark task={task} stateShown={c.stateShown} dueShown={c.dueShown} deadlineShown={c.deadlineShown} />
    </div>
  );
}

function ProjectCell({ task, project }: { task: Task; project: Project | null }) {
  return (
    <span className="flex min-w-0 items-center gap-1.5 text-[13px]">
      {task.project ? <ProjectDot id={task.project} size={14} /> : <InboxIcon aria-hidden className="size-3 shrink-0 text-muted-foreground" />}
      <span className="truncate">{task.project ? (project?.title ?? task.project) : "Inbox"}</span>
    </span>
  );
}

const Muted = ({ children }: { children: ReactNode }) => <span className="truncate text-[13px] text-muted-foreground">{children}</span>;

export function Cell({ id, ctx: c }: { id: Exclude<ColumnId, "select">; ctx: CellContext }): ReactNode {
  const { task } = c;
  switch (id) {
    case "title":
      return <TitleCell {...c} />;
    case "state":
      return <SignalState task={task} state={c.state} />;
    case "priority":
      return <PriorityFlag priority={task.priority} hideLow={false} withLabel className="text-[13px]" />;
    case "owner":
      return <Person id={task.owner} members={c.members} />;
    case "heldBy":
      return <Person id={task.claimed_by} members={c.members} />;
    case "due":
      return task.due || task.recur ? <DateCell task={task} kind="due" /> : <Empty />;
    case "deadline":
      return task.deadline ? <DateCell task={task} kind="deadline" /> : <Empty />;
    case "labels":
      return task.tags.length ? (
        <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
          {[...new Set(task.tags)].map((l) => (
            <LabelChip key={l} name={l} />
          ))}
        </span>
      ) : (
        <Empty />
      );
    case "project":
      return <ProjectCell task={task} project={c.project} />;
    case "section":
      return task.section ? <Muted>{task.section}</Muted> : <Empty />;
    case "created":
      return task.created ? <Muted>{relativeTime(task.created)}</Muted> : <Empty />;
    case "updated":
      return task.updated ? <Muted>{relativeTime(task.updated)}</Muted> : <Empty />;
  }
}

/** The row's signal in words, for the case where no shown column says it. */
function SignalMark({ task, stateShown, dueShown, deadlineShown }: { task: Task; stateShown: boolean; dueShown: boolean; deadlineShown: boolean }) {
  const carried = useCarriedSignal(task);
  const now = useNow();
  const own = rowSignal(task, now);
  if (!own) return null;
  const dated = (dueShown && isOverdue(task.due, now)) || (deadlineShown && isOverdue(task.deadline, now));
  if (own === "overdue" ? dated : stateShown) return null;
  const hot = carried === own;
  const tone = cn("inline-flex shrink-0 items-center gap-1.5 text-[13px]", hot ? "text-carnelian" : "text-muted-foreground");
  if (own === "error" && task.sync_state === "conflict") return <SyncBadge task={task} className={tone} />;
  return (
    <span className={tone}>
      {hot && own === "needs-you" && <span aria-hidden="true" className="size-1.5 rounded-full bg-carnelian" />}
      {own === "needs-you" ? "needs you" : own}
    </span>
  );
}

function SignalState({ task, state }: { task: Task; state: RowState }) {
  const carried = useCarriedSignal(task);
  const own = rowSignal(task, useNow());
  // A sync conflict counts as an error, so the row has to show it.
  if (own === "error" && task.sync_state === "conflict") return <SyncBadge task={task} className={carried === "error" ? "text-carnelian" : "text-muted-foreground"} />;
  // A question outranks an error, as on a list row.
  // Waiting on another task without a question reads blocked, not "needs you".
  const shown: RowState =
    own === "needs-you"
      ? { kind: "needs", label: "Needs you", blockers: 0 }
      : state.kind === "needs"
        ? { kind: "blocked", label: "Blocked", blockers: task.blocked_by_unsatisfied?.length ?? 0 }
        : state;
  return <StateCell state={shown} quiet={carried !== "needs-you" && carried !== "error"} />;
}

/** A table date: overdue is carnelian only when this row alone holds the view's signal. */
function DateCell({ task, kind }: { task: Task; kind: "due" | "deadline" }) {
  const quiet = useCarriedSignal(task) !== "overdue";
  const inactive = task.status === "done" || task.status === "cancelled";
  return kind === "due" ? (
    <DueChip inactive={inactive} quiet={quiet} due={task.due} recur={task.recur} recurFrom={task.recur_from} />
  ) : (
    <DeadlineChip inactive={inactive} quiet={quiet} deadline={task.deadline} />
  );
}
