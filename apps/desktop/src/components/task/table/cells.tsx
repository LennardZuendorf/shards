/** The Table layout's cells (ttv/15): one renderer per column, reusing the list row controls. */
import { ChevronRightIcon } from "lucide-react";
import { useCarriedSignal } from "../signals";
import { SyncBadge } from "@/components/todoist/SyncBadge";
import { useNow } from "@/lib/now";
import { isOverdue } from "@/lib/dates";
import { rowSignal } from "@/lib/row-signal";
import { Fragment, useEffect, useRef, useState, type ReactNode } from "react";
import { DeadlineChip, DueChip } from "@/components/shared/DueChip";
import { PriorityCheckbox } from "@/components/shared/PriorityCheckbox";
import { priorityMeta } from "@/lib/priority";
import { navigate, paths } from "@/lib/router";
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
  /** Without the State column the title says what asks for attention. */
  stateShown: boolean;
  /** An overdue date in a hidden column is said by the title instead. */
  dueShown: boolean;
  deadlineShown: boolean;
  /** A label copy of a task shown above: it never takes the view's carnelian. */
  copy: boolean;
}

/** State in one word. Ready reads `open`, work someone holds reads `claimed`. */
const STATE_WORD: Record<RowState["kind"], string> = {
  needs: "needs you",
  error: "error",
  working: "claimed",
  queued: "queued",
  blocked: "blocked",
  ready: "open",
  scheduled: "scheduled",
  done: "done",
};

function StateCell({ state, quiet = false }: { state: RowState; quiet?: boolean }) {
  const hot = !quiet && (state.kind === "needs" || state.kind === "error");
  const word = state.kind === "done" ? state.label.toLowerCase() : STATE_WORD[state.kind];
  return (
    <span data-state-kind={state.kind} className={cn("block truncate", hot && "text-carnelian")}>
      {word}
      {state.blockers > 1 && ` · ${state.blockers}`}
    </span>
  );
}

function Person({ id, members, title }: { id: string | null | undefined; members: ReadonlyMap<string, Member>; title?: string }) {
  if (!id) return null;
  return (
    <span title={title} className="block truncate">
      {members.get(id)?.name ?? id}
    </span>
  );
}

/** Who holds it, else who owns it; the tooltip says both. */
function WhoCell({ task, members }: { task: Task; members: ReadonlyMap<string, Member> }) {
  const name = (id: string) => members.get(id)?.name ?? id;
  const title = [task.claimed_by && `Held by ${name(task.claimed_by)}`, task.owner && `Owned by ${name(task.owner)}`].filter(Boolean).join(" · ");
  return <Person id={task.claimed_by || task.owner} members={members} title={title} />;
}

/** Labels on one line as `ci, bug`; each opens its label view. */
function LabelsCell({ tags }: { tags: readonly string[] }) {
  const labels = [...new Set(tags)];
  return (
    <span title={labels.join(", ")} className="block truncate">
      {labels.map((l, i) => (
        <Fragment key={l}>
          {i > 0 && ", "}
          <span
            role="link"
            className="cursor-pointer hover:text-foreground hover:underline"
            onClick={(e) => {
              e.stopPropagation();
              navigate(paths.label(l));
            }}
          >
            {l}
          </span>
        </Fragment>
      ))}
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
      className="w-full min-w-0 rounded-md bg-background px-1 text-[14px] leading-5 ring-2 ring-ring outline-none"
    />
  );
}

function TitleCell(c: CellContext) {
  const { row, task } = c;
  const done = task.status === "done" || task.status === "cancelled";
  return (
    <div className="flex min-w-0 items-center gap-2" style={row.depth ? { paddingLeft: row.depth * 20 } : undefined}>
      <PriorityCheckbox
          cancelled={task.status === "cancelled"}
        priority={task.priority}
        checked={c.checked}
        recurring={!!task.recur}
        onCheckedChange={c.onCheck}
        size="sm"
        // Plain text at rest: the circle shows on the row in use, a finished row, or on touch.
        className={cn("shrink-0", !c.checked && "opacity-0 group-hover/tr:opacity-100 group-focus-within/tr:opacity-100 group-aria-[current=true]/tr:opacity-100 [@media(hover:none)]:opacity-100")}
        aria-label={done ? `Reopen “${task.title}”` : `Complete “${task.title}”`}
      />
      {c.editing ? (
        <TitleEditor task={task} actions={c.actions} onDone={c.onEditDone} />
      ) : (
        <span
          data-task-title=""
          className={cn("min-w-0 truncate text-sm leading-5", c.checked && "text-muted-foreground line-through decoration-muted-foreground/60")}
        >
          {task.title}
        </span>
      )}
      {/* After the title, so parents and plain rows start their text at the same place. */}
      {row.subtaskCount > 0 && (
        <button
          type="button"
          aria-label={row.collapsed ? "Expand subtasks" : "Collapse subtasks"}
          aria-expanded={!row.collapsed}
          title={`${row.subtaskCount} subtask${row.subtaskCount > 1 ? "s" : ""}`}
          onClick={(e) => {
            e.stopPropagation();
            c.onToggleParent();
          }}
          className="inline-flex h-6 shrink-0 items-center gap-0.5 rounded px-0.5 text-xs text-muted-foreground hover:bg-foreground/[0.06] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
        >
          <ChevronRightIcon className={cn("size-3.5 transition-transform duration-150", !row.collapsed && "rotate-90")} />
          {row.subtaskCount}
        </button>
      )}
      <SignalMark task={task} stateShown={c.stateShown} dueShown={c.dueShown} deadlineShown={c.deadlineShown} copy={c.copy} />
    </div>
  );
}

const Plain = ({ children }: { children: ReactNode }) => <span className="block truncate">{children}</span>;

export function Cell({ id, ctx: c }: { id: Exclude<ColumnId, "select">; ctx: CellContext }): ReactNode {
  const { task } = c;
  switch (id) {
    case "id":
      return <span className="block truncate font-mono text-xs" title={task.id}>{task.id}</span>;
    case "title":
      return <TitleCell {...c} />;
    case "state":
      return <SignalState task={task} state={c.state} copy={c.copy} />;
    case "who":
      return <WhoCell task={task} members={c.members} />;
    case "priority":
      // Normal is the unmarked case, as on a list row.
      return task.priority && task.priority !== "normal" ? <Plain>{priorityMeta(task.priority).label.toLowerCase()}</Plain> : null;
    case "owner":
      return <Person id={task.owner} members={c.members} />;
    case "heldBy":
      return <Person id={task.claimed_by} members={c.members} />;
    case "due":
      return task.due || task.recur ? <DateCell task={task} kind="due" copy={c.copy} /> : null;
    case "deadline":
      return task.deadline ? <DateCell task={task} kind="deadline" copy={c.copy} /> : null;
    case "labels":
      return task.tags.length ? <LabelsCell tags={task.tags} /> : null;
    case "project":
      return <Plain>{task.project ? (c.project?.title ?? task.project) : "Inbox"}</Plain>;
    case "section":
      return task.section ? <Plain>{task.section}</Plain> : null;
    case "created":
      return task.created ? <Plain>{relativeTime(task.created)}</Plain> : null;
    case "updated":
      return task.updated ? <Plain>{relativeTime(task.updated)}</Plain> : null;
  }
}

/** The row's signal in words, for the case where no shown column says it. */
function SignalMark({ task, stateShown, dueShown, deadlineShown, copy }: { task: Task; stateShown: boolean; dueShown: boolean; deadlineShown: boolean; copy: boolean }) {
  const held = useCarriedSignal(task);
  const carried = copy ? null : held;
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

function SignalState({ task, state, copy }: { task: Task; state: RowState; copy: boolean }) {
  const held = useCarriedSignal(task);
  const carried = copy ? null : held;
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
function DateCell({ task, kind, copy }: { task: Task; kind: "due" | "deadline"; copy: boolean }) {
  const carried = useCarriedSignal(task);
  const quiet = copy || carried !== "overdue";
  const inactive = task.status === "done" || task.status === "cancelled";
  return kind === "due" ? (
    <DueChip variant="plain" inactive={inactive} quiet={quiet} due={task.due} recur={task.recur} recurFrom={task.recur_from} />
  ) : (
    <DeadlineChip plain inactive={inactive} quiet={quiet} deadline={task.deadline} />
  );
}
