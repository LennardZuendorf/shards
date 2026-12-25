/**
 * One task in a list (or, `variant="card"`, on a board): priority checkbox, inline-renamable
 * title, description preview, a chips row and hover actions. Completing animates the check, then
 * the row fades out; the Undo toast reopens it.
 */
import {
  CalendarIcon,
  ChevronRightIcon,
  ClockIcon,
  CornerLeftUpIcon,
  EllipsisIcon,
  FlagIcon,
  GitForkIcon,
  GripVerticalIcon,
  InboxIcon,
  LockIcon,
  MessageSquareTextIcon,
} from "lucide-react";
import { memo, useEffect, useRef, useState, type HTMLAttributes, type ReactNode, type Ref } from "react";
import { clockLabel, timestampLabel } from "@/lib/dates";
import { useLocaleChanges } from "@/lib/locale";
import { HarnessChip } from "@/components/agent/HarnessChip";
import { harnessBadge } from "@/components/agent/harness";
import { MemberAvatar } from "@/components/shared/Avatar";
import { ProjectDot } from "@/components/shared/ProjectDot";
import { DeadlineChip, DueChip } from "@/components/shared/DueChip";
import { LabelChip } from "@/components/shared/LabelChip";
import { SyncBadge } from "@/components/todoist/SyncBadge";
import { PriorityCheckbox } from "@/components/shared/PriorityCheckbox";
import { StatusBadge } from "@/components/shared/StatusBadge";
import { ContextMenu, ContextMenuContent, ContextMenuTrigger } from "@/components/ui/context-menu";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Popover, PopoverAnchor, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { openTask, useDetail } from "@/app/detail";
import { guessMemberKind } from "@/lib/api/host";
import { useMemberMap } from "@/lib/hooks";
import { navigate, paths } from "@/lib/router";
import { sessionState } from "@/lib/status";
import { syncBadge } from "@/lib/todoist";
import type { Project, Task } from "@/lib/types";
import type { Density } from "@/lib/ui-contract";
import { cn } from "@/lib/utils";
import { useTaskActions, type TaskActions } from "./actions";
import { useActingMe } from "./hooks";
import { descriptionPreview } from "./model";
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
  /** Show "# Project / section" on the chips row (off inside a project view). */
  showProject?: boolean;
  /** Show the section even when the project is hidden. */
  showSection?: boolean;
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
  project?: Project | null;
  /** Search hit highlighting for the title. */
  renderTitle?: (title: string) => ReactNode;
  variant?: "row" | "card";
  /** dnd-kit sortable wiring (whole row drags after a 4px move). */
  drag?: DragHandle & { style?: React.CSSProperties; isDragging?: boolean; isOverlay?: boolean };
  /** Show the date chip (off in a day group where every row has the same day). */
  showDue?: boolean;
  /** Compact: 36px minimum; metadata may grow the row. */
  density?: Density;
}

function Chip({ children, className, title }: { children: ReactNode; className?: string; title?: string }) {
  return (
    <span title={title} className={cn("inline-flex items-center gap-1 text-xs whitespace-nowrap text-muted-foreground", className)}>
      {children}
    </span>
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
  showProject = true,
  showSection = false,
  showCompleted = false,
  parentTitle,
  blockedCount = 0,
  project,
  renderTitle,
  variant = "row",
  drag,
  showDue = true,
  density = "comfortable",
}: TaskRowProps) {
  useLocaleChanges();
  const actions = useTaskActions();
  const members = useMemberMap();
  const me = useActingMe();
  const { isOpen } = useDetail();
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
  const preview = card ? descriptionPreview(task.body) : "";

  const claimer = task.claimed_by;
  // The claimer's kind may be guessed from its name (it already was, for the working pulse).
  // The owner's may not: an id containing "claude" is not proof of an agent, and a human-owned
  // task must never read "Queued". So the queued rule sees only what the member list confirms.
  const confirmedKind = (id: string) => members.get(id)?.kind;
  const claimerKind = claimer ? (members.get(claimer)?.kind ?? guessMemberKind(claimer, actions.me)) : null;
  const state = sessionState(task, confirmedKind);
  const agentWork = claimer && claimerKind === "agent";

  const onCheck = () => {
    if (done) {
      actions.reopen(task);
      return;
    }
    completeAnimated(task, actions.complete);
  };

  const projectChip =
    showProject || (showSection && task.section) ? (
      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          navigate(task.project ? paths.project(task.project) : paths.inbox());
        }}
        className="inline-flex max-w-48 min-w-0 items-center gap-1 text-xs text-muted-foreground hover:text-foreground"
      >
        {showProject && (
          <>
            {task.project ? (
              <ProjectDot id={task.project} className="size-3 shrink-0" />
            ) : (
              <InboxIcon className="size-3 shrink-0 text-muted-foreground" />
            )}
            <span className="truncate">{task.project ? (project?.title ?? task.project) : "Inbox"}</span>
          </>
        )}
        {task.section && (
          <span className="truncate text-muted-foreground">
            {showProject && <span className="mx-0.5 text-muted-foreground/50">/</span>}
            {task.section}
          </span>
        )}
      </button>
    ) : null;

  const owner = task.owner;
  const people: string[] = [];
  if (owner && owner !== me) people.push(owner);
  if (claimer && claimer !== owner) people.push(claimer);

  const chips: ReactNode[] = [];
  if (showCompleted && done && task.completed) {
    const at = new Date(task.completed);
    if (!Number.isNaN(at.getTime())) {
      const by = task.updated_by ?? "unknown";
      chips.push(
        <Chip key="completed" title={`Completed ${timestampLabel(at)} by ${by}`}>
          <ClockIcon className="size-3" />
          <time dateTime={task.completed}>{clockLabel(at)}</time>
          <span className="mx-0.5 text-muted-foreground/40">·</span>
          {task.updated_by ? <MemberAvatar id={task.updated_by} size="xs" tooltip /> : <span>{by}</span>}
        </Chip>,
      );
    }
  }
  if (showDue && task.due) chips.push(<DueChip inactive={done} key="due" due={task.due} recur={task.recur} recurFrom={task.recur_from} />);
  else if (task.recur) chips.push(<DueChip inactive={done} key="due" due={task.due} recur={task.recur} recurFrom={task.recur_from} />);
  if (task.deadline) chips.push(<DeadlineChip inactive={done} key="deadline" deadline={task.deadline} />);
  if (subtaskCount > 0 && !onToggleCollapse)
    chips.push(
      <Chip key="sub" title={`${subtaskCount} subtask${subtaskCount > 1 ? "s" : ""}`}>
        <GitForkIcon className="size-3 rotate-180" />
        {subtaskCount}
      </Chip>,
    );
  if (blockedCount > 0)
    chips.push(
      <Chip key="blocked" title={`Blocked by ${blockedCount} open task${blockedCount > 1 ? "s" : ""}`} className="text-warning">
        <LockIcon className="size-3" />
        Blocked
      </Chip>,
    );
  if (agentWork && (state === "awaiting" || state === "error")) chips.push(<StatusBadge key="state" state={state} className="h-[18px] px-1.5 text-xs" />);
  else if (state === "queued") chips.push(<StatusBadge key="state" state="queued" className="h-[18px] px-1.5 text-xs" />);
  if (harnessBadge(task)) chips.push(<HarnessChip key="harness" task={task} />);
  // Todoist source and sync state: quiet unless something needs attention. Before the labels.
  if (syncBadge(task)) chips.push(<SyncBadge key="sync" task={task} />);
  for (const l of task.tags) chips.push(<LabelChip key={`l-${l}`} name={l} />);

  const hasMeta = chips.length > 0 || !!projectChip;
  const avatars = (size: "xs" | "sm") =>
    people.map((id) => (
      <MemberAvatar key={id} id={id} size={size} tooltip active={id === claimer && state === "working" && claimerKind === "agent"} />
    ));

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
          ? "rounded-xl bg-card px-4 py-3.5 shadow-[0_0_0_1px_var(--sh-line)] transition-[box-shadow,background-color] duration-(--dur-instant) hover:shadow-[0_0_0_1px_var(--sh-input)]"
          : "@container/task-row rounded-xl pr-3 pl-3.5 transition-colors duration-(--dur-instant)",
        !card && (selected || open || picked ? "bg-(--task-row-selected)" : "hover:bg-(--task-row-hover)"),
        card && (selected || open || picked) && "bg-(--task-row-selected) ring-2 ring-ring",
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
      <div className={cn("relative flex items-start gap-3", !card && "min-h-(--task-row-height) py-3 pr-1 @max-sm/task-row:grid @max-sm/task-row:grid-cols-[auto_minmax(0,1fr)_auto_auto] @max-sm/task-row:gap-x-2 @max-sm/task-row:gap-y-1", compact && "min-h-(--task-row-h-compact) py-1")}>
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
          className={cn("mt-px", !card && "mt-[5px]")}
          aria-label={done ? `Reopen “${task.title}”` : `Complete “${task.title}”`}
        />
        <div className={cn("min-w-0 flex-1", !card && "pt-1 @max-sm/task-row:contents @2xl/task-row:flex @2xl/task-row:items-start @2xl/task-row:gap-4")}>
          <div className={cn("min-h-5 min-w-0 flex-1", card ? "flex items-start gap-2" : "@max-sm/task-row:contents")}>
            <div
              data-task-title=""
              className={cn(
                "min-w-0 flex-1 text-[14.5px] leading-5 break-words",
                card ? "text-sm" : "@max-sm/task-row:col-start-2 @max-sm/task-row:row-start-1 @max-sm/task-row:pt-1",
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
            {card && !hasMeta && people.length > 0 && (
              <span className="mt-px flex shrink-0 items-center -space-x-1">{avatars("sm")}</span>
            )}
          </div>
          {hasMeta && (
            <div className={cn("flex min-w-0 gap-y-1", card ? "mt-3 items-end gap-x-3" : "mt-1 flex-wrap items-center gap-x-3 @max-sm/task-row:col-[2/-1] @max-sm/task-row:mt-0 @2xl/task-row:mt-0 @2xl/task-row:max-w-1/2")}>
              {/* Cards: chips wrap inside their column so avatars stay on the last chip line. */}
              {card ? <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1.5">{chips}</div> : chips}
              {(projectChip || (card && people.length > 0)) && (
                <div className={cn("flex min-w-0 max-w-full items-center gap-2.5", card && "ml-auto shrink-0")}>
                  {projectChip}
                  {card && people.length > 0 && <span className="flex items-center -space-x-1">{avatars("sm")}</span>}
                </div>
              )}
            </div>
          )}
          {task.body && card && preview && (
            <div className="mt-1 flex items-center gap-1 text-xs text-muted-foreground">
              <MessageSquareTextIcon className="size-3" /> {preview}
            </div>
          )}
        </div>
        {!card && people.length > 0 && (
          <span className="mt-1 flex shrink-0 items-center -space-x-1 @max-sm/task-row:col-start-3 @max-sm/task-row:row-start-1">{avatars("sm")}</span>
        )}
        {/* hover actions */}
        {!editing && !drag?.isOverlay && (
          <div
            onClick={(e) => e.stopPropagation()}
            onPointerDown={(e) => e.stopPropagation()}
            onDoubleClick={(e) => e.stopPropagation()}
            className={cn(
              "flex shrink-0 items-center gap-0.5 transition-opacity duration-100",
              card ? "absolute top-1.5 right-1.5 rounded-md bg-card/95 ring-1 ring-border" : "justify-end self-start rounded-md @max-sm/task-row:col-start-4 @max-sm/task-row:row-start-1",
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
