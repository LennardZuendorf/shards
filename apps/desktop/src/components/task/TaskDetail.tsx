import { ScrollPane } from "@/components/shared/ScrollPane";
import { isNotFound } from "@/lib/errors";
import { ReadError } from "@/components/shared/ReadError";
import type { IconComponent } from "@/components/shared/ShardsIcon";
/**
 * Task detail pane (registered for `?open=task:<id>`): editable title, Markdown description,
 * a fields grid, subtasks, blockers, activity with comments, and a metadata footer.
 */
import { HarnessChip } from "@/components/agent/HarnessChip";
import { useOpenHandoff } from "@/components/agent/handoff-context";
import { useQueryClient } from "@tanstack/react-query";
import { ChevronRightIcon, CopyIcon, EllipsisIcon, FileIcon, FlagIcon, InboxIcon, LinkIcon, MessageSquareIcon, PencilIcon, SendHorizontalIcon, XIcon } from "lucide-react";
import { TargetIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { toast } from "sonner";
import { changedOnDisk, copied, refusedSave } from "@/lib/copy";
import { Avatar, MemberAvatar } from "@/components/shared/Avatar";
import { DeadlineChip, DueChip } from "@/components/shared/DueChip";
import { EmptyState } from "@/components/shared/EmptyState";
import { Kbd } from "@/components/shared/Kbd";
import { LabelChip } from "@/components/shared/LabelChip";
import { PriorityCheckbox } from "@/components/shared/PriorityCheckbox";
import { PriorityFlag } from "@/components/shared/PriorityFlag";
import { StatusBadge } from "@/components/shared/StatusBadge";
import { SyncBadge } from "@/components/todoist/SyncBadge";
import { syncBadge } from "@/lib/todoist";
import { CloseButton } from "@/components/shared/CloseButton";
import { PaneHeader } from "@/components/shared/PaneHeader";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { openTask, type DetailRendererProps } from "@/app/detail";
import { hostTaskSetBody, taskAppend, taskGet } from "@/lib/api";
import { guessMemberKind } from "@/lib/api/host";
import { isOverdue, parseDue, relativeTime, timestampLabel, toDateKey, weekdayMonthDay } from "@/lib/dates";
import { useLocalePrefs } from "@/lib/locale";
import { createDescriptionAutosave, type DescriptionAutosave } from "@/lib/description-autosave";
import { useMe, useMemberMap, useTask, useTasks } from "@/lib/hooks";
import { PRIORITY_META, asPriority } from "@/lib/priority";
import { qk } from "@/lib/query";
import { describeRecur } from "@/lib/recur";
import { navigate, paths } from "@/lib/router";
import { ERROR_LABELS, NEEDS_INPUT_LABELS, sessionState } from "@/lib/status";
import type { Task } from "@/lib/types";
import { cn } from "@/lib/utils";
import { OpenInButton } from "@/components/shared/OpenIn";
import { useOpenHotkey } from "@/components/shared/open-in";
import { useTaskActions, type TaskActions } from "./actions";
import { useOpenIds, useOpenTaskMap, useProjectMap } from "./hooks";
import { Markdown } from "./Markdown";
import { buildTree, compareManual, completionActor, joinBody, openBlockers, parseComments, parseTerminalStamp, splitBody, type Comment } from "./model";
import { errorText, isUnknownTool } from "./patch";
import {
  LabelPickerContent,
  MemberPickerContent,
  PriorityItems,
  ProjectPickerContent,
  RecurList,
  ScheduleContent,
  TaskPickerContent,
} from "./pickers";
import { useViewSignal } from "./signals";
import { completeAnimated } from "./selection";
import { TaskComposer } from "./TaskComposer";
import { TaskMenuItems } from "./TaskMenu";
import { TaskRow } from "./TaskRow";
import { useNow } from "@/lib/now";
import { rowSignal } from "@/lib/row-signal";
import { useDetailDraftController, useDetailDraftState } from "@/app/detail-draft-state";
import { ProjectDot } from "@/components/shared/ProjectDot";
import { handoffContext } from "@/lib/handoff-context";
import { SourceConflictNotice } from "@/components/shared/SourceConflictNotice";
import { clearUnsaved, setUnsaved, useUnsaved } from "@/lib/unsaved";

/** Set once the host answered "unknown tool" for host_task_set_body. */
let bodyEditUnsupported = false;

export function TaskDetail({ id, onClose }: DetailRendererProps) {
  const q = useTask(id);
  const t = q.data;
  const missing = !q.isLoading && !t && (!q.error || isNotFound(q.error));
  useEffect(() => {
    if (missing) clearUnsaved(`task:${id}:`);
  }, [missing, id]);
  if (q.isLoading) {
    return (
      <Shell onClose={onClose}>
        <div className="space-y-4 p-6">
          <Skeleton className="h-6 w-4/5" />
          <Skeleton className="h-4 w-1/2" />
          <div className="space-y-2 pt-4">
            {Array.from({ length: 5 }, (_, i) => (
              <Skeleton key={i} className="h-7 w-full" />
            ))}
          </div>
        </div>
      </Shell>
    );
  }
  if (!t && q.error && !isNotFound(q.error)) {
    return (
      <Shell onClose={onClose}>
        <ReadError compact error={q.error} what="tasks" onRetry={() => void q.refetch()} />
      </Shell>
    );
  }
  if (!t) {
    return (
      <Shell onClose={onClose}>
        <EmptyState
          compact
          icon={FileIcon}
          tone="muted"
          title="Task not found"
          description={q.error ? errorText(q.error) : `${id} may have been deleted or moved out of the vault.`}
          action={
            <Button variant="outline" size="sm" onClick={onClose}>
              Close
            </Button>
          }
        />
      </Shell>
    );
  }
  return <Loaded task={t} onClose={onClose} />;
}

function Shell({ children, onClose, header, actions, footer }: { children: ReactNode; onClose: () => void; header?: ReactNode; actions?: ReactNode; footer?: ReactNode }) {
  return (
    <div data-task-detail className="flex h-full flex-col">
      <PaneHeader>
        <div className="min-w-0 flex-1">{header}</div>
        {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
        <Tooltip>
          <TooltipTrigger render={<CloseButton onClick={onClose} aria-label="Close details" className="text-muted-foreground" />} />
          <TooltipContent side="bottom">
            Close <Kbd keys="escape" inverted className="ml-1" />
          </TooltipContent>
        </Tooltip>
      </PaneHeader>
      <ScrollPane label="Task content" detail viewportClassName="overscroll-contain">{children}</ScrollPane>
      {footer && <div data-task-actions="" className="flex shrink-0 flex-wrap items-center gap-2 px-5 py-3">{footer}</div>}
    </div>
  );
}

/** The CLI's verbs: Finish first, then give the task back or take it. */
function DetailActions({ task, actions }: { task: Task; actions: TaskActions }) {
  const handoff = handoffContext(task, actions.me);
  return (
    <>
      <Button onClick={() => completeAnimated(task, actions.complete)}>Finish</Button>
      {task.claimed_by ? (
        <Button variant="outline" onClick={() => actions.release(task)}>
          {handoff.canTakeBack ? "Take back" : "Release"}
        </Button>
      ) : task.status === "open" ? (
        <Button variant="outline" onClick={() => actions.claim(task)}>
          Claim
        </Button>
      ) : null}
    </>
  );
}

function Loaded({ task, onClose }: { task: Task; onClose: () => void }) {
  const actions = useTaskActions();
  const openHandoff = useOpenHandoff();
  const projects = useProjectMap();
  const project = task.project ? projects.get(task.project) : null;
  const done = task.status === "done" || task.status === "cancelled";
  useOpenHotkey(task.path);

  const moreActions = (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="ghost" size="icon-sm" aria-label="More actions" className="text-muted-foreground">
          <EllipsisIcon />
        </Button>} />
      <DropdownMenuContent align="end" className="w-60">
        <TaskMenuItems task={task} actions={actions} kind="dropdown" />
      </DropdownMenuContent>
    </DropdownMenu>
  );
  const askAboutTask = (
    <Tooltip>
      <TooltipTrigger render={<Button variant="ghost" size="icon-sm" aria-label="Ask about task" aria-haspopup="dialog" className="text-muted-foreground" onClick={() => openHandoff({ task })}>
        <MessageSquareIcon />
      </Button>} />
      <TooltipContent side="bottom">Ask about task</TooltipContent>
    </Tooltip>
  );

  const header = (
    <div className="flex min-w-0 items-center gap-1 text-[13px]">
      <button
        type="button"
        onClick={() => navigate(task.project ? paths.project(task.project) : paths.inbox())}
        className="inline-flex min-w-0 items-center gap-1.5 rounded-md px-1.5 py-1 text-muted-foreground hover:bg-accent hover:text-foreground"
      >
        {task.project ? (
          <ProjectDot id={task.project} />
        ) : (
          <InboxIcon className="size-3.5 shrink-0 text-foreground" />
        )}
        <span className="truncate">{task.project ? (project?.title ?? task.project) : "Inbox"}</span>
        {task.section && (
          <>
            <span className="text-muted-foreground/50">/</span>
            <span className="truncate">{task.section}</span>
          </>
        )}
      </button>
    </div>
  );

  return (
    <Shell onClose={onClose} header={header} actions={<>{askAboutTask}{moreActions}{task.path ? <OpenInButton absPath={task.path} compact /> : null}</>} footer={done ? null : <DetailActions task={task} actions={actions} />}>
      <div className="px-5 pt-5 pb-3">
        {task.parent && <ParentCrumb id={task.parent} />}
        <div className="flex items-start gap-3">
          <PriorityCheckbox
          cancelled={task.status === "cancelled"}
            priority={task.priority}
            checked={done}
            recurring={!!task.recur}
            className="mt-[5px]"
            onCheckedChange={() => (done ? actions.reopen(task) : completeAnimated(task, actions.complete))}
          />
          <TitleEditor task={task} actions={actions} />
        </div>
        <StatusLine task={task} actions={actions} />
        <SyncLine task={task} />
        <Description task={task} />
      </div>
      <Fields task={task} actions={actions} />
      <Subtasks task={task} />
      <Dependencies task={task} actions={actions} />
      <Activity task={task} />
      <Footer task={task} />
    </Shell>
  );
}

function ParentCrumb({ id }: { id: string }) {
  const open = useOpenTaskMap();
  const p = open.get(id);
  return (
    <button
      type="button"
      onClick={() => openTask(id)}
      className="mb-2 ml-[30px] inline-flex max-w-full items-center gap-1 text-xs text-muted-foreground hover:text-foreground"
    >
      <ShardsGlyph.graph className="size-3 rotate-180" />
      <span className="truncate">{p?.title ?? id}</span>
      <ChevronRightIcon className="size-3" />
    </button>
  );
}

/* ------------------------------------------------------------- title */

function TitleEditor({ task, actions }: { task: Task; actions: TaskActions }) {
  const [draft, setValue] = useDetailDraftState("task-title", task.title);
  const [focused, setFocused] = useDetailDraftState("task-title-focused", false);
  const [base, setBase] = useDetailDraftState("task-title-base", task.title);
  const value = focused ? draft : task.title;
  const changedOnDisk = focused && base !== task.title && draft !== base && draft !== task.title;
  const drafts = useDetailDraftController();
  const ref = useRef<HTMLTextAreaElement>(null);
  useUnsaved(`task:${task.id}:title`, focused && draft !== base, { retained: true });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const fitTitle = () => {
      el.style.height = "0px";
      el.style.height = `${el.scrollHeight}px`;
    };
    fitTitle();
    let width = el.getBoundingClientRect().width;
    const observer = new ResizeObserver(() => {
      const nextWidth = el.getBoundingClientRect().width;
      if (nextWidth === width) return;
      width = nextWidth;
      fitTitle();
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [value]);
  const save = () => actions.rename(task, value);
  return (
    <div className="min-w-0 flex-1">
      <textarea
        ref={ref}
        rows={1}
        value={value}
        aria-label="Task title"
        data-detail-field="title"
        onFocus={() => { if (!focused) { setValue(task.title); setBase(task.title); } setFocused(true); }}
        onBlur={() => {
          if (drafts?.isRelocating()) return;
          if (draft === base) { setFocused(false); return; }
          if (changedOnDisk) return;
          setFocused(false);
          save();
        }}
        onChange={(e) => setValue(e.target.value.replace(/\n/g, " "))}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            (e.target as HTMLTextAreaElement).blur();
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            setValue(task.title);
            setFocused(false);
            requestAnimationFrame(() => ref.current?.blur());
          }
        }}
        className={cn(
          "-mx-1.5 w-[calc(100%+0.75rem)] resize-none overflow-hidden rounded-md bg-transparent px-1.5 py-0.5 font-heading text-(length:--text-sheet-title) leading-tight font-medium tracking-[-0.03em] outline-none hover:bg-accent/50 focus:bg-transparent focus:ring-2 focus:ring-ring",
          (task.status === "done" || task.status === "cancelled") && "text-muted-foreground line-through decoration-muted-foreground/50",
        )}
      />
      {changedOnDisk && <SourceConflictNotice field="title" onKeep={() => { save(); setFocused(false); }} onReload={() => { setValue(task.title); setBase(task.title); setFocused(false); }} />}
    </div>
  );
}

/** Todoist source and sync state; nothing for a local task. */
export function SyncLine({ task }: { task: Task }) {
  const view = useViewSignal();
  if (!syncBadge(task)) return null;
  // The badge takes the accent only for a conflict that nothing else on screen says: not a list
  // beside the detail, a question, or the status line's error words.
  const said =
    !!view ||
    task.tags.some((x) => NEEDS_INPUT_LABELS.includes(x)) ||
    (task.status === "claimed" && !!task.claimed_by && task.tags.some((x) => ERROR_LABELS.includes(x)));
  return (
    <div className="mt-2 ml-[30px]">
      <SyncBadge task={task} variant="detail" className={task.sync_state === "conflict" && !said ? undefined : "text-muted-foreground"} />
    </div>
  );
}

export function StatusLine({ task, actions }: { task: Task; actions: TaskActions }) {
  const members = useMemberMap();
  // The view beside the detail keeps its one signal; the detail's words go neutral then.
  const view = useViewSignal();
  // A task queued for an agent has a state to show although nobody holds it (R16). Only the
  // member list confirms an owner is an agent; a name heuristic is not proof of one.
  const state = sessionState(task, (id) => members.get(id)?.kind);
  const kind = task.claimed_by ? (members.get(task.claimed_by)?.kind ?? guessMemberKind(task.claimed_by, actions.me)) : null;
  const queued = !task.claimed_by && state === "queued";
  if (task.status === "open" && !task.claimed_by && !queued) return null;
  return (
    <div className="mt-2 ml-[30px] flex flex-wrap items-center gap-2 text-xs">
      {task.status === "done" || task.status === "cancelled" ? (
        <>
          <span className={cn("inline-flex items-center gap-1 font-medium", task.status === "done" ? "text-success" : "text-muted-foreground")}>
            {task.status === "done" && <ShardsGlyph.done className="size-3.5" />}
            {task.status === "done" ? "Completed" : "Cancelled"}
            {task.completed && <span className="font-normal text-muted-foreground">· {relativeTime(task.completed)}</span>}
          </span>
          <Button variant="outline" size="xs" onClick={() => actions.reopen(task)}>
            <ShardsGlyph.release /> Reopen
          </Button>
        </>
      ) : task.claimed_by ? (
        <>
          <MemberAvatar id={task.claimed_by} size="sm" active={state === "working" && kind === "agent"} />
          <span className="text-sm text-foreground">
            {members.get(task.claimed_by)?.name ?? task.claimed_by}{" "}
            {task.tags.some((x) => NEEDS_INPUT_LABELS.includes(x)) ? (
              <span className={cn("inline-flex items-center gap-1.5", !view && "text-carnelian")}>
                {!view && <span aria-hidden="true" className="size-1.5 rounded-full bg-carnelian" />}
                needs you
              </span>
            ) : state === "error" ? (
              <span className={view ? "text-muted-foreground" : "text-carnelian"}>reported an error</span>
            ) : state === "awaiting" ? (
              "is blocked"
            ) : (
              "is working on it"
            )}
          </span>
          <HarnessChip task={task} />
        </>
      ) : queued ? (
        <StatusBadge state="queued" />
      ) : null}
    </div>
  );
}

/* ------------------------------------------------------- description */

/** Per-target draft keys (see `app/detail-drafts.tsx`): they outlive a remount and a task switch. */
const DESCRIPTION_EDITING = "description-editing";
const DESCRIPTION_DRAFT = "description-draft";
const DESCRIPTION_CONFLICT = "description-conflict";
const DESCRIPTION_STATUS = "description-status";
const DESCRIPTION_CONTROLLER = "description-autosave";

type DescriptionStatus = "idle" | "saving" | "saved";

interface DescriptionConflict {
  /** Display name of the writer whose newer text was kept, when the vault can attribute it. */
  author: string | null;
  /** That write's `updated`, shown beside the name. */
  at: string | null;
}

/**
 * R10: the description saves one second after typing stops and on leaving the field, with no Save
 * button; ⌘Enter still saves immediately and Escape leaves edit mode writing nothing (D2).
 *
 * `lib/description-autosave.ts` owns that policy. This component owns the wiring, and every piece
 * of session state lives in the per-target draft store: a responsive remount or a switch to
 * another task must not drop a pending write, a refused draft, or the `updated` the draft was
 * composed against (D1 option 3, recorded 2026-11-16 — before each write, re-read the task and
 * refuse when `updated` moved, naming the later writer).
 */
function Description({ task }: { task: Task }) {
  const client = useQueryClient();
  const drafts = useDetailDraftController();
  const members = useMemberMap();
  const me = useMe();
  const { description } = useMemo(() => splitBody(task.body), [task.body]);
  const [editing, setEditing] = useDetailDraftState(DESCRIPTION_EDITING, false);
  const [draft, setDraft] = useDetailDraftState(DESCRIPTION_DRAFT, description);
  const [conflict, setConflict] = useDetailDraftState<DescriptionConflict | null>(DESCRIPTION_CONFLICT, null);
  const [status, setStatus] = useDetailDraftState<DescriptionStatus>(DESCRIPTION_STATUS, "idle");
  const [unsupported, setUnsupported] = useState(bodyEditUnsupported);
  const ref = useRef<HTMLTextAreaElement>(null);
  const local = useRef<DescriptionAutosave | null>(null);

  // The controller outlives this render (and this mount), so its callbacks read the newest values.
  const latest = useRef({ task, description, drafts, client, members, me, setUnsupported });
  useLayoutEffect(() => {
    latest.current = { task, description, drafts, client, members, me, setUnsupported };
  }, [task, description, drafts, client, members, me]);

  const controller = (): DescriptionAutosave | null =>
    latest.current.drafts ? latest.current.drafts.read<DescriptionAutosave | null>(DESCRIPTION_CONTROLLER, null) : local.current;

  const put = (key: string, value: unknown) => {
    latest.current.drafts?.write(key, value);
  };

  /** One controller per editing session, held by the target's store so a remount re-attaches it. */
  const ensureController = (): DescriptionAutosave => {
    const held = controller();
    if (held) return held;
    const store = latest.current.drafts;
    // The `## Comments` tail as of the last read: every write must leave it byte-for-byte alone.
    let tail = splitBody(latest.current.task.body).rest;
    let ctl: DescriptionAutosave | null = null;
    ctl = createDescriptionAutosave({
      loaded: { body: latest.current.description, updated: latest.current.task.updated ?? null, sha256: latest.current.task.body_sha256 ?? null },
      text: store ? store.read(DESCRIPTION_DRAFT, latest.current.description) : latest.current.description,
      read: async () => {
        const fresh = await taskGet(latest.current.task.id);
        const split = splitBody(fresh.body);
        tail = split.rest;
        const writer = fresh.claimed_by ?? fresh.owner ?? null;
        return {
          body: split.description,
          updated: fresh.updated ?? null,
          author: writer && writer !== latest.current.me ? writer : null,
        };
      },
      write: async (text, expectSha256) => {
        const saved = await hostTaskSetBody(latest.current.task.id, joinBody(text, tail), expectSha256);
        return { updated: saved.updated ?? null, sha256: saved.body_sha256 ?? null };
      },
      onEvent: (event) => {
        if (event.kind === "writing") {
          put(DESCRIPTION_STATUS, "saving");
        } else if (event.kind === "saved") {
          // The pane may be gone by now, so no render will take the flag down.
          if (!ctl?.dirty()) setUnsaved(`task:${latest.current.task.id}:description`, false);
          put(DESCRIPTION_CONFLICT, null);
          put(DESCRIPTION_STATUS, "saved");
          void latest.current.client.invalidateQueries({ queryKey: qk.tasks.detail(latest.current.task.id) });
        } else if (event.kind === "conflict") {
          const writer = event.author && event.author !== latest.current.me ? latest.current.members.get(event.author)?.name ?? event.author : null;
          put(DESCRIPTION_STATUS, "idle");
          put(DESCRIPTION_CONFLICT, { author: writer, at: event.freshUpdated });
          toast.error(refusedSave("description", writer), {
            description: "Your text is kept. Choose “Use latest”, or write over the newer text.",
          });
        } else if (event.kind === "error") {
          put(DESCRIPTION_STATUS, "idle");
          if (isUnknownTool(event.error)) {
            bodyEditUnsupported = true;
            latest.current.setUnsupported(true);
            ctl?.cancel();
            toast.error("Editing descriptions needs a newer Shards host", { description: "host_task_set_body is not available. Your text is kept in the editor." });
          } else toast.error(`Couldn’t save description: ${errorText(event.error)}`);
        } else put(DESCRIPTION_STATUS, "idle");
      },
    });
    if (store) store.write(DESCRIPTION_CONTROLLER, ctl);
    else local.current = ctl;
    return ctl;
  };

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "0px";
    el.style.height = `${Math.max(el.scrollHeight, 96)}px`;
  }, [draft, editing]);

  // R10 also covers leaving the pane: flush what is pending, but keep the controller for this
  // target so coming back resumes the same draft instead of a body it has never seen.
  useEffect(() => () => { void controller()?.flush(); }, []);

  // Closed field: follow the disk and retire a clean controller, so entering edit mode never
  // shows a body the operator has not seen. A refused draft is never overwritten this way.
  useEffect(() => {
    if (editing) return;
    const ctl = controller();
    if (ctl && ctl.dirty()) return;
    if (ctl) {
      void ctl.dispose();
      put(DESCRIPTION_CONTROLLER, null);
    }
    if (drafts && drafts.read(DESCRIPTION_DRAFT, description) !== description) put(DESCRIPTION_DRAFT, description);
  }, [editing, description, drafts]);

  // Focus the editor in a layout effect, not a timer: a deferred caret move lands after the first
  // keystroke or paste and would drop the text at the end instead of replacing what was selected.
  useLayoutEffect(() => {
    if (!editing) return;
    const el = ref.current;
    if (!el || document.activeElement === el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, [editing]);

  const start = () => {
    if (unsupported) return;
    ensureController();
    setEditing(true);
  };

  /** "On leaving the field" (R10). Stay open while a refused draft still needs a decision. */
  const leave = async () => {
    if (drafts?.isRelocating()) return;
    const ctl = controller();
    if (!ctl) {
      setEditing(false);
      return;
    }
    await ctl.blur();
    if (!ctl.dirty()) setEditing(false);
  };

  /** Escape (D2): leave edit mode writing nothing, with the text back at what is on disk. */
  const abandon = () => {
    const ctl = controller();
    if (ctl) {
      ctl.cancel();
      void ctl.dispose();
    }
    put(DESCRIPTION_CONTROLLER, null);
    put(DESCRIPTION_DRAFT, description);
    put(DESCRIPTION_CONFLICT, null);
    put(DESCRIPTION_STATUS, "idle");
    setEditing(false);
  };

  /** "Use latest": drop the refused draft and rebase on the newer body. */
  const reloadLatest = async () => {
    try {
      const fresh = await taskGet(task.id);
      const split = splitBody(fresh.body);
      controller()?.reset({ body: split.description, updated: fresh.updated ?? null, sha256: fresh.body_sha256 ?? null });
      setDraft(split.description);
      setConflict(null);
      setStatus("idle");
      void client.invalidateQueries({ queryKey: qk.tasks.detail(task.id) });
    } catch (e) {
      toast.error(`Couldn’t reload the description: ${errorText(e)}`);
    }
  };

  useUnsaved(`task:${task.id}:description`, !!controller()?.dirty() || !!conflict, { retained: true });

  if (editing) {
    return (
      <div className="mt-3 ml-[30px]">
        <textarea
          aria-label="Task description"
          data-detail-field="description"
          ref={ref}
          value={draft}
          onChange={(e) => {
            setDraft(e.target.value);
            ensureController().change(e.target.value);
          }}
          onBlur={() => void leave()}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              void ensureController().flush();
            } else if (e.key === "Escape") {
              e.preventDefault();
              abandon();
            }
          }}
          placeholder="Description (Markdown)"
          className="w-full resize-none rounded-lg border bg-background px-3 py-2 font-mono text-[12.5px] leading-relaxed outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring"
        />
        <div className="mt-1.5 flex items-center gap-2 text-xs text-muted-foreground">
          <span>Markdown · saves a second after you stop typing</span>
          <span className="ml-auto inline-flex shrink-0 items-center gap-1">
            <Kbd keys="mod+enter" /> saves now
          </span>
          <span role="status" aria-live="polite" className="min-w-14 text-right">
            {status === "saving" ? "Saving…" : status === "saved" ? "Saved" : ""}
          </span>
        </div>
        {conflict && (
          <SourceConflictNotice
            field="description"
            detail={changedOnDisk(conflict.author, conflict.at ? relativeTime(conflict.at) : null)}
            onKeep={() => void ensureController().overwrite()}
            onReload={() => void reloadLatest()}
          />
        )}
        {unsupported && <p className="mt-1.5 text-xs text-warning">This Shards host can’t edit task bodies yet (needs host_task_set_body).</p>}
      </div>
    );
  }

  return (
    <div className="mt-2 ml-[30px]">
      {description ? (
        <div
          role="button"
          tabIndex={0}
          onClick={(e) => {
            if ((e.target as HTMLElement).closest("a, input")) return;
            start();
          }}
          onKeyDown={(e) => e.key === "Enter" && start()}
          title={unsupported ? "Read-only: this host can’t edit task bodies yet" : "Click to edit"}
          className={cn("-mx-2 rounded-md px-2 py-1 transition-colors", !unsupported && "cursor-text hover:bg-accent/40")}
        >
          <Markdown>{description}</Markdown>
        </div>
      ) : unsupported ? null : (
        <button type="button" onClick={start} className="-mx-2 inline-flex items-center gap-2 rounded-md px-2 py-1 text-[13px] text-muted-foreground hover:bg-accent/40 hover:text-foreground">
          <PencilIcon className="size-3.5" /> Add description
        </button>
      )}
    </div>
  );
}

/* ------------------------------------------------------------ fields */

function FieldRow({ icon: Icon, label, children }: { icon: IconComponent; label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[112px_1fr] items-center gap-2">
      <div className="flex items-center gap-2 text-xs text-muted-foreground">
        <Icon className="size-3.5" />
        {label}
      </div>
      <div className="flex min-w-0 flex-wrap items-center gap-1">{children}</div>
    </div>
  );
}

const fieldBtn =
  "inline-flex h-7 min-w-0 max-w-full items-center gap-1.5 rounded-md px-2 text-[13px] text-foreground/90 transition-colors hover:bg-accent data-popup-open:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring";
const placeholder = "text-muted-foreground";

function Fields({ task, actions }: { task: Task; actions: TaskActions }) {
  const { weekStart } = useLocalePrefs();
  const now = useNow();
  const view = useViewSignal();
  const inactive = task.status === "done" || task.status === "cancelled";
  // Alone on screen, the detail still carries one accent: its own strongest signal.
  const hot = view ? null : rowSignal(task, now);
  const lateDue = !inactive && isOverdue(task.due, now);
  const lateDeadline = !inactive && isOverdue(task.deadline, now);
  const projects = useProjectMap();
  const project = task.project ? projects.get(task.project) : null;
  const [open, setOpen] = useState<string | null>(null);
  const [all, setAll] = useState(false);
  const priority = asPriority(task.priority);
  const pop = (key: string) => ({ open: open === key, onOpenChange: (o: boolean) => setOpen(o ? key : null) });
  const close = () => setOpen(null);
  const pm = PRIORITY_META[asPriority(task.priority)];
  const deadline = parseDue(task.deadline);

  return (
    <div data-task-fields="" className="space-y-0.5 px-3 py-2">
      <FieldRow icon={ShardsGlyph.project} label="Project">
        <Popover {...pop("project")}>
          <PopoverTrigger className={fieldBtn}>
            {task.project ? (
              <ProjectDot id={task.project} size={14} />
            ) : (
              <InboxIcon className="size-3.5 shrink-0 text-foreground" />
            )}
            <span className="truncate">{task.project ? (project?.title ?? task.project) : "Inbox"}</span>
            {task.section && <span className="truncate text-muted-foreground">/ {task.section}</span>}
          </PopoverTrigger>
          <PopoverContent align="start" className="w-auto p-0">
            <ProjectPickerContent
              project={task.project}
              section={task.section}
              onPick={(p, s, label) => {
                actions.moveTo(task, p, s, label);
                close();
              }}
            />
          </PopoverContent>
        </Popover>
      </FieldRow>

      {(all || open === "due" || task.due) && (
      <FieldRow icon={ShardsGlyph.due} label="Due">
        <Popover {...pop("due")}>
          <PopoverTrigger className={fieldBtn}>
            {task.due ? <DueChip inactive={inactive} quiet={hot !== "overdue"} due={task.due} recur={task.recur} recurFrom={task.recur_from} className="text-[13px]" /> : <span className={placeholder}>No date</span>}
            {lateDue && <span aria-hidden="true" className="text-xs text-muted-foreground">overdue</span>}
          </PopoverTrigger>
          <PopoverContent align="start" className="w-auto p-0">
            <ScheduleContent
              due={task.due}
              onPick={(d) => actions.schedule(task, d)}
              recur={task.recur}
              recurFrom={task.recur_from}
              onRecur={(r, f) => actions.setRecur(task, r, f)}
              onDone={close}
            />
          </PopoverContent>
        </Popover>
        {task.due && <ClearBtn label="Remove due date" onClick={() => actions.schedule(task, null)} />}
      </FieldRow>
      )}

      {(all || open === "recur" || task.recur) && (
      <FieldRow icon={ShardsGlyph.recur} label="Repeat">
        <Popover {...pop("recur")}>
          <PopoverTrigger className={fieldBtn}>
            {task.recur ? <span className="truncate text-due-today">{describeRecur(task.recur, task.recur_from)}</span> : <span className={placeholder}>Doesn’t repeat</span>}
          </PopoverTrigger>
          <PopoverContent align="start" className="w-56 p-1.5">
            <RecurList
              recur={task.recur ?? null}
              recurFrom={task.recur_from ?? null}
              onPick={(r, f) => {
                actions.setRecur(task, r, f);
                if (r && !task.due) actions.schedule(task, toDateKey(new Date()));
                close();
              }}
            />
          </PopoverContent>
        </Popover>
      </FieldRow>
      )}

      {(all || open === "deadline" || task.deadline) && (
      <FieldRow icon={TargetIcon} label="Deadline">
        <Popover {...pop("deadline")}>
          <PopoverTrigger className={fieldBtn}>
            {task.deadline ? (
              <>
                <DeadlineChip inactive={inactive} quiet={hot !== "overdue" || lateDue} deadline={task.deadline} className="text-[13px]" />
                {lateDeadline && <span aria-hidden="true" className="text-xs text-muted-foreground">overdue</span>}
                <span className="text-xs text-muted-foreground">{deadline && weekdayMonthDay(deadline.date)}</span>
              </>
            ) : (
              <span className={placeholder}>No deadline</span>
            )}
          </PopoverTrigger>
          <PopoverContent align="start" className="w-auto p-0">
            <Calendar
              mode="single"
              selected={deadline?.date}
              defaultMonth={deadline?.date ?? now}
              weekStartsOn={weekStart}
              onSelect={(d) => {
                if (d) actions.setDeadline(task, toDateKey(d));
                close();
              }}
            />
          </PopoverContent>
        </Popover>
        {task.deadline && <ClearBtn label="Remove deadline" onClick={() => actions.setDeadline(task, null)} />}
      </FieldRow>
      )}

      {(all || priority !== "normal") && (
      <FieldRow icon={FlagIcon} label="Priority">
        <DropdownMenu>
          <DropdownMenuTrigger className={fieldBtn}>
            <PriorityFlag priority={task.priority ?? "normal"} hideLow={false} />
            <span>{pm.label}</span>
            <span className="text-xs text-muted-foreground">{pm.short}</span>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="w-44">
            <PriorityItems value={task.priority} onPick={(p) => actions.setPriority(task, p)} />
          </DropdownMenuContent>
        </DropdownMenu>
      </FieldRow>
      )}

      {(all || open === "labels" || task.tags.length > 0) && (
      <FieldRow icon={ShardsGlyph.label} label="Labels">
        {task.tags.map((l) => (
          <LabelChip key={l} name={l} size="md" onRemove={() => actions.setLabels(task, task.tags.filter((x) => x !== l))} />
        ))}
        <Popover {...pop("labels")}>
          <PopoverTrigger className={cn(fieldBtn, task.tags.length && "size-7 justify-center px-0")} aria-label="Edit labels">
            {task.tags.length ? <ShardsGlyph.add className="size-3.5 text-muted-foreground" /> : <span className={placeholder}>Add labels</span>}
          </PopoverTrigger>
          <PopoverContent align="start" className="w-auto p-0">
            <LabelPickerContent value={task.tags} onChange={(labels) => actions.setLabels(task, labels)} />
          </PopoverContent>
        </Popover>
      </FieldRow>
      )}

      {(all || open === "owner" || (task.owner && task.owner !== task.claimed_by)) && (
      <FieldRow icon={ShardsGlyph.human} label="Assignee">
        <Popover {...pop("owner")}>
          <PopoverTrigger className={fieldBtn}>
            {task.owner ? (
              <>
                <MemberAvatar id={task.owner} size="sm" />
                <MemberName id={task.owner} />
              </>
            ) : (
              <span className={placeholder}>Unassigned</span>
            )}
          </PopoverTrigger>
          <PopoverContent align="start" className="w-auto p-0">
            <MemberPickerContent
              value={task.owner}
              onPick={(idv) => {
                actions.setOwner(task, idv);
                close();
              }}
            />
          </PopoverContent>
        </Popover>
      </FieldRow>
      )}

      <Button variant="ghost" size="xs" aria-expanded={all} className="px-0 text-[13px] font-normal text-muted-foreground" onClick={() => setAll((v) => !v)}>
        {all ? "Fewer fields" : "More fields"}
      </Button>
    </div>
  );
}

function MemberName({ id }: { id: string }) {
  const m = useMemberMap().get(id);
  return (
    <span className="truncate">
      {m?.name ?? id}
      {m?.kind === "agent" && <span className="ml-1 text-xs text-muted-foreground">agent</span>}
    </span>
  );
}

function ClearBtn({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <button type="button" aria-label={label} title={label} onClick={onClick} className="rounded p-1 text-muted-foreground/70 hover:bg-accent hover:text-foreground">
      <XIcon className="size-3" />
    </button>
  );
}

/* ---------------------------------------------------------- subtasks */

function Section({ title, count, right, children }: { title: string; count?: ReactNode; right?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-t px-5 py-4 first-of-type:border-t-0">
      <header className="mb-2 flex items-center gap-2">
        <h3 className="text-[13px] font-semibold">{title}</h3>
        {count !== undefined && <span className="text-xs text-muted-foreground tabular-nums">{count}</span>}
        <div className="ml-auto flex items-center gap-1">{right}</div>
      </header>
      {children}
    </section>
  );
}

export function Subtasks({ task }: { task: Task }) {
  const openIds = useOpenIds();
  const args = useMemo(() => ({ parent: task.id, status: "open,claimed,done,cancelled" }), [task.id]);
  const q = useTasks(args);
  const rows = useMemo(() => buildTree(q.data ?? [], compareManual).map((n) => n.task), [q.data]);
  const done = rows.filter((t) => t.status === "done" || t.status === "cancelled").length;
  const completed = rows.filter((t) => t.status === "done").length;
  const [showDone, setShowDone] = useState(false);
  const visible = rows.filter((t) => showDone || (t.status !== "done" && t.status !== "cancelled"));
  const lastOrder = rows.reduce<number | null>((m, t) => (typeof t.order === "number" && (m === null || t.order > m) ? t.order : m), null);
  return (
    <Section
      title="Subtasks"
      count={rows.length ? `${completed}/${rows.length}` : undefined}
      right={
        done > 0 ? (
          <Button variant="ghost" size="xs" className="text-muted-foreground" onClick={() => setShowDone((s) => !s)}>
            {showDone ? `Hide ${done > completed ? "closed" : "completed"}` : `Show ${done > completed ? "closed" : "completed"} (${done})`}
          </Button>
        ) : null
      }
    >
      {rows.length > 0 && (
        <div className="mb-1 h-1 overflow-hidden rounded-full bg-muted">
          <div className="h-full rounded-full bg-success transition-[width] duration-300" style={{ width: `${(completed / rows.length) * 100}%` }} />
        </div>
      )}
      <div role="list" className="-mx-1">
        {visible.map((t) => (
          <TaskRow key={t.id} task={t} keepWho quiet blockedCount={openBlockers(t, openIds).length} />
        ))}
      </div>
      <TaskComposer
        compact
        label="Add subtask"
        defaults={{
          parent: task.id,
          project: task.project,
          section: task.section,
          order: (lastOrder ?? 0) + 1024,
        }}
      />
    </Section>
  );
}

/* ------------------------------------------------------ dependencies */

function Dependencies({ task, actions }: { task: Task; actions: TaskActions }) {
  const openMap = useOpenTaskMap();
  const openIds = useOpenIds();
  const [adding, setAdding] = useState(false);
  const effective = task.effective_blockers ?? task.blocked_by;
  const unsatisfied = openBlockers(task, openIds);
  if (!effective.length && !task.blocks.length && !adding) {
    return (
      <Section
        title="Dependencies"
        right={<AddBlocker task={task} actions={actions} open={adding} setOpen={setAdding} />}
      >
        <p className="text-xs text-muted-foreground">Not blocked by anything.</p>
      </Section>
    );
  }
  const row = (id: string, removable: boolean) => {
    const t = openMap.get(id);
    const isOpen = removable ? unsatisfied.includes(id) : openIds.has(id);
    return (
      <div key={id} className="group/dep flex h-8 items-center gap-2 rounded-md px-1.5 hover:bg-accent/50">
        {isOpen ? <TaskShape className="size-4 shrink-0 text-muted-foreground" /> : <ShardsGlyph.done className="size-3.5 shrink-0 text-muted-foreground" />}
        <button type="button" onClick={() => openTask(id)} className={cn("min-w-0 flex-1 truncate text-left text-[13px] hover:underline", !isOpen && "text-muted-foreground line-through")}>
          {t?.title ?? id}
        </button>
        <span className="font-mono text-xs text-muted-foreground">{id}</span>
        {removable && (
          <button
            type="button"
            aria-label={`Remove blocker ${id}`}
            onClick={() => actions.unblock(task, id)}
            className="rounded p-0.5 text-muted-foreground opacity-0 group-hover/dep:opacity-100 hover:bg-accent hover:text-foreground"
          >
            <XIcon className="size-3" />
          </button>
        )}
      </div>
    );
  };
  return (
    <Section
      title="Dependencies"
      count={unsatisfied.length ? `${unsatisfied.length} open` : undefined}
      right={<AddBlocker task={task} actions={actions} open={adding} setOpen={setAdding} />}
    >
      {effective.length > 0 && (
        <>
          <div className="mb-1 font-mono text-xs text-muted-foreground">blocked by</div>
          <div className="-mx-1.5 mb-2 ml-1 border-l border-input pl-2">{effective.map((id) => row(id, true))}</div>
        </>
      )}
      {task.blocks.length > 0 && (
        <>
          <div className="mb-1 font-mono text-xs text-muted-foreground">blocks</div>
          <div className="-mx-1.5 ml-1 border-l border-input pl-2">{task.blocks.map((id) => row(id, false))}</div>
        </>
      )}
    </Section>
  );
}

/** The tasks piece of the mark, as an outline: a task in the dependency graph. */
function TaskShape({ className }: { className?: string }) {
  return (
    <svg data-glyph viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeLinejoin="round" className={className} aria-hidden="true">
      <path d="M17.1 12.7Q17.1 11.9 16.5 11.3L10.3 5.1Q9.7 4.5 8.8 4.5L7.8 4.5Q6.9 4.5 6.9 5.3L6.9 11.8Q6.9 12.6 7.6 13.1L16.4 19Q17.1 19.5 17.1 18.7Z" />
    </svg>
  );
}

function AddBlocker({ task, actions, open, setOpen }: { task: Task; actions: TaskActions; open: boolean; setOpen: (o: boolean) => void }) {
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger render={<Button variant="ghost" size="xs" className="text-muted-foreground">
          <ShardsGlyph.add /> Blocker
        </Button>} />
      <PopoverContent align="end" className="w-auto p-0">
        <TaskPickerContent
          placeholder="Blocked by…"
          exclude={[task.id, ...(task.effective_blockers ?? task.blocked_by)]}
          onPick={(b) => {
            actions.block(task, b.id);
            setOpen(false);
          }}
        />
      </PopoverContent>
    </Popover>
  );
}

/* ---------------------------------------------------------- activity */

interface Event {
  at: string;
  who: string | null;
  kind: "created" | "updated" | "claimed" | "completed" | "comment";
  comment?: Comment;
}

export function Activity({ task }: { task: Task }) {
  const client = useQueryClient();
  const members = useMemberMap();
  const comments = useMemo(() => parseComments(splitBody(task.body).rest), [task.body]);
  const [text, setText] = useDetailDraftState("task-comment", "");
  const [sending, setSending] = useDetailDraftState("task-comment-sending", false);
  const ref = useRef<HTMLTextAreaElement>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "0px";
    el.style.height = `${Math.min(el.scrollHeight, 200)}px`;
  }, [text]);

  const commentKey = `task:${task.id}:comment`;
  useUnsaved(commentKey, text.trim() !== "", { retained: true });

  const terminal = useMemo(() => parseTerminalStamp(task.body), [task.body]);

  const events = useMemo(() => {
    const ev: Event[] = [];
    if (task.created) ev.push({ at: task.created, who: task.owner, kind: "created" });
    for (const c of comments) ev.push({ at: c.at, who: c.actor, kind: "comment", comment: c });
    if (task.claimed_by && task.status === "claimed") ev.push({ at: task.updated ?? "", who: task.claimed_by, kind: "claimed" });
    if (task.completed) ev.push({ at: task.completed, who: completionActor(task, terminal), kind: "completed" });
    if (task.updated && task.updated !== task.created && !(task.status === "claimed" && task.claimed_by)) ev.push({ at: task.updated, who: task.updated_by ?? null, kind: "updated" });
    return ev.sort((a, b) => (a.at || "").localeCompare(b.at || ""));
  }, [task, comments, terminal]);

  const send = async () => {
    const body = text.trim();
    if (!body || sending) return;
    setSending(true);
    try {
      await taskAppend(task.id, body, { section: "Comments", timestamp: true });
      setText(current => {
        if (current !== text) return current;
        setUnsaved(commentKey, false);
        return "";
      });
      await client.invalidateQueries({ queryKey: qk.tasks.detail(task.id) });
    } catch (e) {
      toast.error(`Couldn’t add comment: ${errorText(e)}`);
    } finally {
      setSending(false);
    }
  };

  const who = (id: string | null) => (id ? (members.get(id)?.name ?? id) : "Someone");

  return (
    <Section title="Activity" count={comments.length ? `${comments.length} comment${comments.length > 1 ? "s" : ""}` : undefined}>
      <ol className="relative space-y-3 before:absolute before:top-2 before:bottom-2 before:left-[9px] before:w-px before:bg-border">
        {events.map((e, i) =>
          e.kind === "comment" && e.comment ? (
            <li key={`c-${i}`} className="relative flex gap-2.5">
              {e.who ? <MemberAvatar id={e.who} size="sm" className="mt-0.5" /> : <Avatar id="?" kind="human" size="sm" className="mt-0.5" />}
              <div className="min-w-0 flex-1 rounded-lg border bg-card px-3 py-2">
                <div className="mb-0.5 flex items-center gap-2 text-xs">
                  <span className="font-medium">{who(e.who)}</span>
                  {e.at && (
                    <span className="text-muted-foreground" title={e.at}>
                      {relativeTime(e.at)}
                    </span>
                  )}
                </div>
                <Markdown className="text-[13px]">{e.comment.text}</Markdown>
              </div>
            </li>
          ) : (
            <li key={`${e.kind}-${i}`} className="relative flex items-center gap-2.5 text-xs text-muted-foreground">
              <span className="relative z-[1] flex size-5 items-center justify-center rounded-full border bg-background">
                {e.kind === "completed" ? (
                  <ShardsGlyph.done className="size-3 text-success" />
                ) : e.kind === "claimed" ? (
                  <ShardsGlyph.claim className="size-3 text-foreground" />
                ) : e.kind === "created" ? (
                  <ShardsGlyph.add className="size-3" />
                ) : (
                  <PencilIcon className="size-3" />
                )}
              </span>
              <span className="min-w-0 truncate">
                {e.kind === "created" && (
                  <>
                    Created{e.who && <> · owner <span className="text-foreground/80">{who(e.who)}</span></>}
                  </>
                )}
                {e.kind === "claimed" && (
                  <>
                    <span className="text-foreground/80">{who(e.who)}</span> is working on this
                  </>
                )}
                {e.kind === "completed" && (
                  <>
                    Completed{e.who && <> · <span className="text-foreground/80">{who(e.who)}</span></>}
                  </>
                )}
                {e.kind === "updated" && (
                  <>
                    Last updated{e.who && <> · <span className="text-foreground/80">{who(e.who)}</span></>}
                  </>
                )}
              </span>
              <span className="ml-auto shrink-0 tabular-nums" title={e.at}>
                {relativeTime(e.at)}
              </span>
            </li>
          ),
        )}
      </ol>
      <div className="group/comment mt-4">
      <div className="flex items-end gap-2 rounded-xl border bg-background px-3 py-2 focus-within:border-foreground/20 focus-within:ring-2 focus-within:ring-ring">
        <textarea
          ref={ref}
          rows={1}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            e.stopPropagation();
            // Enter sends (the quick-add and chat habit); Shift+Enter is a new line.
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void send();
            }
          }}
          placeholder="Add a comment…"
          aria-label="Add a comment"
          data-detail-field="comment"
          className="min-h-6 flex-1 resize-none bg-transparent text-[13px] leading-6 outline-none placeholder:text-muted-foreground"
        />
        <Tooltip>
          <TooltipTrigger render={<Button size="icon-sm" className="rounded-full" disabled={!text.trim() || sending} onClick={() => void send()} aria-label="Send comment">
              <SendHorizontalIcon />
            </Button>} />
          <TooltipContent side="top">
            Comment <Kbd keys="enter" inverted className="ml-1" />
          </TooltipContent>
        </Tooltip>
      </div>
      <p className="mt-1 hidden px-1 text-xs text-muted-foreground group-focus-within/comment:block">
        <Kbd keys="enter" /> to send · <Kbd keys="shift+enter" /> new line
      </p>
      </div>
    </Section>
  );
}

/* ------------------------------------------------------------ footer */

function Footer({ task }: { task: Task }) {
  const copy = (v: string, what: string) =>
    void navigator.clipboard?.writeText(v).then(
      () => toast.success(copied(what)),
      () => toast.error("Clipboard unavailable"),
    );
  const fmt = (iso: string | null) => {
    if (!iso) return "—";
    const d = new Date(iso);
    return Number.isNaN(d.getTime()) ? iso : timestampLabel(d);
  };
  return (
    <footer className="border-t px-5 py-4 text-xs text-muted-foreground">
      <dl className="grid grid-cols-[72px_1fr] gap-x-3 gap-y-1.5">
        <dt>ID</dt>
        <dd className="flex items-center gap-1">
          <span className="font-mono text-foreground/80">{task.id}</span>
          <button type="button" onClick={() => copy(task.id, "id")} className="rounded p-0.5 hover:bg-accent hover:text-foreground" aria-label="Copy id">
            <CopyIcon className="size-3" />
          </button>
        </dd>
        {task.path && (
          <>
            <dt>File</dt>
            <dd className="flex min-w-0 items-center gap-1">
              <span className="truncate font-mono" title={task.path}>
                {task.path.replace(/^.*?\/(tasks\/)/, "$1")}
              </span>
              <button type="button" onClick={() => copy(task.path ?? "", "path")} className="shrink-0 rounded p-0.5 hover:bg-accent hover:text-foreground" aria-label="Copy path">
                <LinkIcon className="size-3" />
              </button>
            </dd>
          </>
        )}
        <dt>Created</dt>
        <dd>{fmt(task.created)}</dd>
        <dt>Updated</dt>
        <dd>{fmt(task.updated)}</dd>
        {task.completed && (
          <>
            <dt>Completed</dt>
            <dd>{fmt(task.completed)}</dd>
          </>
        )}
      </dl>
    </footer>
  );
}
