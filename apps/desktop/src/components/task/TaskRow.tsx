/**
 * One task in a list (or, `variant="card"`, on a board): checkbox, inline-renamable title, who
 * and when, with hover actions. Everything else lives in the detail, the table and the menus. Completing animates the check, then
 * the row fades out; the Undo toast reopens it.
 */
import {
  CalendarIcon,
  ChevronRightIcon,
  CornerLeftUpIcon,
  EllipsisIcon,
  FlagIcon,
  GripVerticalIcon,
  TargetIcon,
  } from "lucide-react";
import { memo, useEffect, useRef, useState, type HTMLAttributes, type ReactNode, type Ref } from "react";
import { clockLabel, dueLabel, isOverdue, timestampLabel } from "@/lib/dates";
import { describeRecur } from "@/lib/recur";
import { useNow } from "@/lib/now";
import { rowSignal } from "@/lib/row-signal";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useLocaleChanges } from "@/lib/locale";
import { MemberAvatar } from "@/components/shared/Avatar";
import { SyncBadge } from "@/components/todoist/SyncBadge";
import { PriorityCheckbox } from "@/components/shared/PriorityCheckbox";
import { ContextMenu, ContextMenuContent, ContextMenuTrigger } from "@/components/ui/context-menu";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Popover, PopoverAnchor, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { openTask, useDetail } from "@/app/detail";
import { guessMemberKind } from "@/lib/api/host";
import { useMemberMap } from "@/lib/hooks";
import { sessionState } from "@/lib/status";
import { syncBadge } from "@/lib/todoist";
import type { Task } from "@/lib/types";
import type { Density } from "@/lib/ui-contract";
import { cn } from "@/lib/utils";
import { useTaskActions, type TaskActions } from "./actions";
import { useViewSignal } from "./signals";
import { useActingMe, useProjectMap } from "./hooks";
import { LabelPickerContent, MemberPickerContent, PriorityItems, ProjectPickerContent, ScheduleContent } from "./pickers";
import { TaskMenuItems } from "./TaskMenu";
import {
  completeAnimated,
  select,
  startEditing,
  useIsCompleting,
  useIsEditing,
  useHasSelection,
  useIsSelected,
  useRegisterRow,
  openRowPicker,
  useRowPicker,
  isKeyboardDrag,
  clearMulti,
  rangeTo,
  toggleMulti,
  useIsMultiSelected,
} from "./selection";
import { useUnsaved } from "@/lib/unsaved";

export interface DragHandle {
  ref?: Ref<HTMLElement>;
  attributes?: HTMLAttributes<HTMLElement>;
  listeners?: Record<string, (e: never) => void>;
}

export interface TaskRowProps {
  task: Task;
  depth?: number;
  /** Direct + nested subtasks under this row (count chip + collapse chevron). */
  subtaskCount?: number;
  collapsed?: boolean;
  onToggleCollapse?: () => void;
  /**
   * Completed log (R34): render the completion time and the identity that last wrote the task
   * (`updated_by`, "unknown" when the vault carries no actor stamp), and offer no toggle on a
   * recurring row — that task is still open, only its latest occurrence is shown.
   */
  showCompleted?: boolean;
  /** Title of a parent that is not in this list (breadcrumb). */
  parentTitle?: string | null;
  /** Unsatisfied blocker count. */
  blockedCount?: number;
  /** Search hit highlighting for the title. */
  renderTitle?: (title: string) => ReactNode;
  variant?: "row" | "card";
  /** dnd-kit sortable wiring (whole row drags after a 4px move). */
  drag?: DragHandle & { style?: React.CSSProperties; isDragging?: boolean; isOverlay?: boolean };
  /** Show the date (off in a day group where every row has the same day). */
  showDue?: boolean;
  /** Rows inside the detail (subtasks) keep who while it is open. */
  keepWho?: boolean;
  /** A row no list publishes (a subtask in the detail) never takes the view's carnelian. */
  quiet?: boolean;
  /** Compact: 36px minimum; metadata may grow the row. */
  density?: Density;
}

/** The Completed log says which project a task belonged to (R34). */
function ProjectLine({ id }: { id: string | null }) {
  const project = useProjectMap().get(id ?? "");
  return (
    <div data-row-project="" className="mt-0.5 truncate text-xs text-muted-foreground">
      {id ? (project?.title ?? id) : "Inbox"}
    </div>
  );
}

/** A person or an agent in the who slot: tile (agents) and name. */
function Person({ id, active, avatar }: { id: string | null; active?: boolean; /** Show the avatar for a person too. */ avatar?: boolean }) {
  const member = useMemberMap().get(id ?? "");
  if (!id) return <span>unknown</span>;
  return (
    <>
      {(avatar || (member?.kind ?? guessMemberKind(id)) === "agent") && <MemberAvatar id={id} size="sm" active={active} tooltip />}
      <span className="truncate">{member?.name ?? id}</span>
    </>
  );
}

function InlineTitle({ task, actions, onDone }: { task: Task; actions: TaskActions; onDone: () => void }) {
  const [value, setValue] = useState(task.title);
  useUnsaved("row-title", value !== task.title);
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
      onPointerDown={(e) => e.stopPropagation()}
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
      className="-mx-1 -my-0.5 w-full rounded-md bg-background px-1 py-0.5 text-[14px] leading-5 ring-2 ring-ring outline-none"
    />
  );
}

function HoverAction({ label, children }: { label: string; children: ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent side="top" className="text-xs">
        {label}
      </TooltipContent>
    </Tooltip>
  );
}

const iconBtn =
  "inline-flex size-7 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-foreground/[0.06] hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring data-[state=open]:bg-foreground/[0.06] data-[state=open]:text-foreground";

function TaskRowImpl({
  task,
  depth = 0,
  subtaskCount = 0,
  collapsed,
  onToggleCollapse,
  showCompleted = false,
  parentTitle,
  blockedCount = 0,
  renderTitle,
  variant = "row",
  drag,
  showDue = true,
  keepWho = false,
  quiet = false,
  density = "comfortable",
}: TaskRowProps) {
  useLocaleChanges();
  const actions = useTaskActions();
  const members = useMemberMap();
  const me = useActingMe();
  const { isOpen, target } = useDetail();
  const selected = useIsSelected(task.id);
  const picked = useIsMultiSelected(task.id);
  const anySelected = useHasSelection();
  const editing = useIsEditing(task.id);
  const completing = useIsCompleting(task.id);
  const [menuOpen, setMenuOpen] = useState(false);
  const [dateOpen, setDateOpen] = useState(false);
  useRegisterRow(task);

  const done = task.status === "done" || task.status === "cancelled";
  const checked = done || completing;
  const open = isOpen("task", task.id);
  const card = variant === "card";
  const compact = density === "compact" && variant === "row";

  const claimer = task.claimed_by;
  // The claimer's kind may be guessed from its name (it already was, for the working pulse).
  // The owner's may not: an id containing "claude" is not proof of an agent, and a human-owned
  // task must never read "Queued". So the queued rule sees only what the member list confirms.
  const confirmedKind = (id: string) => members.get(id)?.kind;
  const claimerKind = claimer ? (members.get(claimer)?.kind ?? guessMemberKind(claimer, actions.me)) : null;
  const state = sessionState(task, confirmedKind);

  const onCheck = () => {
    if (done) {
      actions.reopen(task);
      return;
    }
    completeAnimated(task, actions.complete);
  };

  const now = useNow();
  const signal = rowSignal(task, now);
  const view = useViewSignal();
  // One carnelian per view: a row carries it only when it alone holds the strongest signal.
  const carries = !quiet && !!signal && (!view || (view.kind === signal && view.count === 1));
  const hot = carries ? "text-carnelian" : "text-muted-foreground";

  const owner = task.owner;
  const worker = claimer ?? (owner && owner !== me ? owner : null);
  const completedAt = showCompleted && done && task.completed ? new Date(task.completed) : null;
  const completed = completedAt && !Number.isNaN(completedAt.getTime()) ? completedAt : null;

  // Who: exactly one of a state word or a person.
  let who: ReactNode = null;
  if (completed) who = <Person id={task.updated_by ?? null} avatar />; // R34: who last wrote it
  else if (signal === "needs-you")
    who = (
      <span className={cn("inline-flex items-center gap-2", hot)}>
        {carries && <span aria-hidden="true" className="size-1.5 rounded-full bg-carnelian" />}
        needs you
      </span>
    );
  else if (task.sync_state === "conflict") who = <SyncBadge task={task} className={hot} />;
  else if (signal === "error") who = <span className={hot}>error</span>;
  else if (blockedCount > 0) who = <span title={`Blocked by ${blockedCount} open task${blockedCount > 1 ? "s" : ""}`}>blocked</span>;
  else if (worker) who = <Person id={worker} active={worker === claimer && state === "working" && claimerKind === "agent"} />;
  // Diverged or unknown is not a view signal, so it takes no carnelian.
  else if (syncBadge(task)?.tone === "warn") who = <SyncBadge task={task} className="text-muted-foreground" />;

  // When: the date the row is waiting for, or the word "overdue" in its place.
  let when: ReactNode = null;
  if (completed)
    when = (
      <time dateTime={task.completed ?? undefined} title={`Completed ${timestampLabel(completed)} by ${task.updated_by ?? "unknown"}`}>
        {clockLabel(completed)}
      </time>
    );
  else if (signal && !done && (isOverdue(task.due, now) || isOverdue(task.deadline, now)))
    when = <span className={signal === "overdue" ? hot : undefined} title={`Overdue ${isOverdue(task.due, now) ? task.due : `deadline ${task.deadline}`}`}>overdue</span>;
  // The nearer of the two dates: a deadline that comes first takes the due date's place.
  else if (task.deadline && (!task.due || task.deadline.slice(0, 10) < task.due.slice(0, 10)))
    when = <span title={`Deadline ${task.deadline}`} className="inline-flex items-center gap-1"><TargetIcon aria-hidden="true" className="size-3" /><span className="sr-only">Deadline </span>{dueLabel(task.deadline, now)}</span>;
  else if (showDue && task.due) when = <span title={task.due}>{dueLabel(task.due, now)}</span>;
  const recurs = task.recur ? (
    <span title={describeRecur(task.recur, task.recur_from)} className="inline-flex">
      <ShardsGlyph.recur className="size-3" />
      <span className="sr-only">Repeats</span>
    </span>
  ) : null;

  // The detail beside the list already says who; a signal stays on its row.
  const showWho = card || keepWho || target?.kind !== "task" || signal === "needs-you" || signal === "error";
  const whoSlot = showWho && who ? <span data-row-who="" className="flex min-w-0 items-center justify-end gap-2 text-[13px] text-muted-foreground">{who}</span> : null;
  const whenSlot = (
    <span data-row-when="" className={cn("inline-flex shrink-0 items-center justify-end gap-1 font-mono text-xs whitespace-nowrap text-muted-foreground tabular-nums", !card && "min-w-[76px] @max-sm/task-row:min-w-0")}>
      {recurs}
      {when}
    </span>
  );

  const body = (
    <div
      ref={drag?.ref as Ref<HTMLDivElement>}
      {...(drag?.attributes ?? {})}
      {...((drag?.listeners ?? {}) as HTMLAttributes<HTMLDivElement>)}
      data-task-row={drag?.isOverlay ? undefined : task.id}
      data-density={compact ? "compact" : undefined}
      data-selected={selected || undefined}
      data-picked={picked || undefined}
      // A list item, not an option: rows hold a checkbox and menu buttons, which an option
      // cannot. Roving tabindex: the selected row (or every row while none is) is the tab stop,
      // j/k move DOM focus, and Enter/Space open the detail.
      role="listitem"
      // dnd-kit's attributes describe a "sortable" button; the row stays a plain list item for
      // assistive tech. Keyboard drag starts with Shift/Alt+Space (Space alone opens the task).
      aria-roledescription={undefined}
      aria-describedby={undefined}
      aria-pressed={undefined}
      aria-disabled={undefined}
      aria-label={task.title}
      aria-current={selected ? "true" : undefined}
      tabIndex={drag?.isOverlay ? -1 : selected || !anySelected ? 0 : -1}
      onFocus={(e) => {
        if (e.target === e.currentTarget && !drag?.isOverlay) select(task.id);
      }}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget || editing) return;
        if (e.code === "Space" && (e.shiftKey || e.altKey) && drag?.listeners?.onKeyDown) {
          (drag.listeners.onKeyDown as (ev: React.KeyboardEvent) => void)(e);
          return;
        }
        if (isKeyboardDrag()) return;
        if (e.key === " ") {
          e.preventDefault();
          openTask(task.id);
        }
      }}
      style={{ ...drag?.style, ...(!card && depth > 0 && { paddingLeft: 14 + depth * 24 }) }}
      onClick={(e) => {
        // ⌘/Ctrl-click toggles a row into the selection, Shift-click selects a range.
        if (!drag?.isOverlay && (e.metaKey || e.ctrlKey)) {
          e.preventDefault();
          toggleMulti(task.id);
          return;
        }
        if (!drag?.isOverlay && e.shiftKey) {
          e.preventDefault();
          window.getSelection()?.removeAllRanges();
          rangeTo(task.id);
          return;
        }
        clearMulti();
        select(task.id);
        if (!editing) openTask(task.id);
      }}
      onDoubleClick={(e) => {
        e.preventDefault();
        startEditing(task.id);
      }}
      className={cn(
        "group/row relative outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset",
        card
          ? "rounded-(--radius-row) bg-(--sh-raise) px-4 py-3.5 transition-colors duration-(--dur-instant)"
          : "@container/task-row rounded-(--radius-row) px-3.5 transition-colors duration-(--dur-instant) after:absolute after:inset-x-3.5 after:bottom-0 after:h-px after:bg-border hover:after:opacity-0 data-selected:after:opacity-0",
        !card && (selected || open || picked ? "bg-(--task-row-selected)" : "hover:bg-(--task-row-hover)"),
        card && (selected || open || picked) && "bg-(--task-row-selected)",
        drag?.isDragging && "opacity-40",
        drag?.isOverlay && (card ? "rotate-[1.5deg] ring-1 ring-(--sh-line-strong)" : "rounded-xl border bg-background ring-1 ring-(--sh-line-strong)"),
        (completing || done) && "text-muted-foreground",
        completing && !task.recur && "animate-out fade-out-0 fill-mode-forwards [animation-delay:250ms] [animation-duration:350ms]",
      )}
    >
      {!card && (
        <span
          aria-hidden
          className="absolute top-1/2 -left-5 hidden -translate-y-1/2 cursor-grab text-muted-foreground/40 group-hover/row:block active:cursor-grabbing"
        >
          <GripVerticalIcon className="size-3.5" />
        </span>
      )}
      {!drag?.isOverlay && <RowPickerPopover task={task} actions={actions} />}
      <div
        className={cn(
          "relative flex gap-4",
          card ? "items-start gap-3" : "min-h-(--task-row-height) items-center py-2 @max-sm/task-row:grid @max-sm/task-row:grid-cols-[auto_minmax(0,1fr)_auto_auto] @max-sm/task-row:gap-x-3 @max-sm/task-row:gap-y-1 @max-sm/task-row:py-3",
          compact && "min-h-(--task-row-h-compact) py-1",
        )}
      >
        {!card && depth > 0 && (
          <span aria-hidden className={cn("pointer-events-none absolute top-0 -left-[15px] w-2.5 rounded-bl-sm border-b border-l border-input", compact ? "h-[18px]" : "h-[26px]")} />
        )}
        <PriorityCheckbox
          cancelled={task.status === "cancelled"}
          priority={task.priority}
          checked={checked}
          recurring={!!task.recur}
          disabled={showCompleted && !done}
          onCheckedChange={onCheck}
          className={cn(card && "mt-px")}
          aria-label={done ? `Reopen “${task.title}”` : `Complete “${task.title}”`}
        />
        <div className={cn("min-w-0 flex-1", !card && "@max-sm/task-row:contents")}>
          <div
            data-task-title=""
            className={cn(
              "min-w-0 text-[15px] leading-5 break-words",
              !card && "@max-sm/task-row:col-start-2 @max-sm/task-row:row-start-1",
              card && "line-clamp-3",
              blockedCount > 0 && "text-muted-foreground",
              checked && "line-through decoration-muted-foreground/60",
              task.status === "cancelled" && "opacity-70",
            )}
          >
            {editing ? (
              <InlineTitle task={task} actions={actions} onDone={() => startEditing(null)} />
            ) : renderTitle ? (
              renderTitle(task.title)
            ) : (
              task.title
            )}
          </div>
          {parentTitle && task.parent && (
            <button
              type="button"
              className="mt-0.5 flex max-w-full items-center gap-1 rounded-sm text-xs text-muted-foreground hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring @max-sm/task-row:col-[2/-1] @max-sm/task-row:justify-self-start"
              title={parentTitle}
              onPointerDown={(e) => e.stopPropagation()}
              onDoubleClick={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                if (task.parent) openTask(task.parent);
              }}
            >
              <CornerLeftUpIcon className="size-3 shrink-0" />
              <span className="shrink-0">Subtask of</span>
              <span className="truncate">{parentTitle}</span>
            </button>
          )}
          {subtaskCount > 0 && onToggleCollapse && (
            <button
              type="button"
              aria-expanded={!collapsed}
              aria-label={`${collapsed ? "Expand" : "Collapse"} ${subtaskCount} subtask${subtaskCount === 1 ? "" : "s"}`}
              onPointerDown={(e) => e.stopPropagation()}
              onDoubleClick={(e) => e.stopPropagation()}
              onClick={(e) => { e.stopPropagation(); onToggleCollapse(); }}
              className="mt-0.5 flex items-center gap-1 rounded-sm text-xs text-muted-foreground hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring @max-sm/task-row:col-[2/-1] @max-sm/task-row:justify-self-start"
            >
              <ChevronRightIcon className={cn("size-3.5 shrink-0 transition-transform", !collapsed && "rotate-90")} />
              {subtaskCount} {subtaskCount === 1 ? "subtask" : "subtasks"}
            </button>
          )}
          {showCompleted && <ProjectLine id={task.project} />}
          {card && (
            <div className="mt-3 flex items-center justify-between gap-3">
              {whoSlot ?? <span />}
              {whenSlot}
            </div>
          )}
        </div>
        {/* Hover actions keep their room before who and when, so the date stays at the row's edge. */}
        {!editing && !drag?.isOverlay && (
          <div
            onClick={(e) => e.stopPropagation()}
            onPointerDown={(e) => e.stopPropagation()}
            onDoubleClick={(e) => e.stopPropagation()}
            className={cn(
              "flex shrink-0 items-center gap-0.5 transition-opacity duration-100",
              card ? "absolute top-1.5 right-1.5 rounded-md bg-card/95 ring-1 ring-border" : "justify-end rounded-md @max-sm/task-row:col-start-4 @max-sm/task-row:row-start-1",
              menuOpen || dateOpen ? "opacity-100" : "opacity-0 group-hover/row:opacity-100 group-focus-within/row:opacity-100",
              selected && !card && "opacity-100",
            )}
          >
            {!card && (
              <Popover open={dateOpen} onOpenChange={setDateOpen}>
                <HoverAction label="Set due date">
                  <PopoverTrigger className={iconBtn} aria-label="Set due date">
                    <CalendarIcon className="size-4" />
                  </PopoverTrigger>
                </HoverAction>
                <PopoverContent align="end" className="w-auto p-0">
                  <ScheduleContent
                    due={task.due}
                    onPick={(d) => actions.schedule(task, d)}
                    recur={task.recur}
                    recurFrom={task.recur_from}
                    onRecur={(r, f) => actions.setRecur(task, r, f)}
                    onDone={() => setDateOpen(false)}
                  />
                </PopoverContent>
              </Popover>
            )}
            {!card && (
              <DropdownMenu>
                <HoverAction label="Priority">
                  <DropdownMenuTrigger className={cn(iconBtn, "@max-sm/task-row:hidden")} aria-label="Priority">
                    <FlagIcon className="size-4" />
                  </DropdownMenuTrigger>
                </HoverAction>
                <DropdownMenuContent align="end" className="w-44">
                  <PriorityItems value={task.priority} onPick={(p) => actions.setPriority(task, p)} />
                </DropdownMenuContent>
              </DropdownMenu>
            )}
            <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
              <HoverAction label="More actions">
                <DropdownMenuTrigger className={iconBtn} aria-label="More actions">
                  <EllipsisIcon className="size-4" />
                </DropdownMenuTrigger>
              </HoverAction>
              <DropdownMenuContent align="end" className="w-60">
                <TaskMenuItems task={task} actions={actions} kind="dropdown" />
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        )}
        {!card && whoSlot && <div className="flex min-w-0 max-w-[40%] shrink-0 justify-end @max-sm/task-row:col-[2/-1] @max-sm/task-row:justify-start">{whoSlot}</div>}
        {!card && <div className="flex justify-end @max-sm/task-row:col-start-3 @max-sm/task-row:row-start-1">{whenSlot}</div>}
      </div>
    </div>
  );

  if (drag?.isOverlay) return body;
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{body}</ContextMenuTrigger>
      <ContextMenuContent className="w-60">
        <TaskMenuItems task={task} actions={actions} kind="context" />
      </ContextMenuContent>
    </ContextMenu>
  );
}

export const TaskRow = memo(TaskRowImpl);

/** The picker the keyboard opened on this row (`v` project, `s` date, `l` labels, `a` assign). */
export function RowPickerPopover({ task, actions, anchor = "right-24 bottom-0 h-px w-px", align = "end" }: { task: Task; actions: TaskActions; anchor?: string; align?: "start" | "end" }) {
  const kind = useRowPicker(task.id);
  const close = () => openRowPicker(null);
  if (!kind) return null;
  return (
    <Popover open onOpenChange={(o) => !o && close()}>
      <PopoverAnchor asChild>
        <span aria-hidden data-picker-anchor="" className={cn("pointer-events-none absolute", anchor)} />
      </PopoverAnchor>
      <PopoverContent
        align={align}
        className="max-h-(--radix-popover-content-available-height) w-auto overflow-y-auto p-0"
        onClick={(e) => e.stopPropagation()}
        onDoubleClick={(e) => e.stopPropagation()}
        onCloseAutoFocus={(e) => {
          // Back to the row, so j/k and the next shortcut keep working.
          e.preventDefault();
          select(task.id, { focus: true });
        }}
      >
        {kind === "project" && (
          <ProjectPickerContent
            project={task.project}
            section={task.section}
            onPick={(p, s, label) => {
              close();
              actions.moveTo(task, p, s, label);
            }}
          />
        )}
        {kind === "date" && (
          <ScheduleContent
            due={task.due}
            onPick={(d) => actions.schedule(task, d)}
            recur={task.recur}
            recurFrom={task.recur_from}
            onRecur={(r, f) => actions.setRecur(task, r, f)}
            onDone={close}
          />
        )}
        {kind === "labels" && <LabelPickerContent value={task.tags} onChange={(l) => actions.setLabels(task, l)} />}
        {kind === "assign" && (
          <MemberPickerContent
            value={task.owner}
            onPick={(id) => {
              close();
              actions.setOwner(task, id);
            }}
          />
        )}
      </PopoverContent>
    </Popover>
  );
}
