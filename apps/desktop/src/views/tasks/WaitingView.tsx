/**
 * Waiting on me (R39): the one question an owner has when agents work for him — what needs me
 * right now. Every open task whose agent asked for input or reported a failure, plus every task
 * blocked by one of the operator's own open tasks, across all projects, longest wait first.
 *
 * Tasks inside an archived project never reach the queue (R35): an archived project is out of
 * play, so nothing in it can be waiting on anyone — nor block a task that is. The queue is built
 * from the `waiting` working set, which has already dropped them.
 *
 * A Needs input or Error row answers inline: the box appends the operator's signed comment and
 * clears the labels the agent raised, in one action. The stamp is the operator's own, which is
 * exactly what stops it from counting as a wait (R39), so the row leaves on the next read.
 * A Blocked row has no label to clear — its action opens the blocker it waits on.
 *
 * The queue only reads: `shards_task_list` for membership and order, `shards_task_get` for the
 * body, where the stamped question and its exact time live.
 */
import { useQueries } from "@tanstack/react-query";
import { useMemo, useRef, useState, type FormEvent } from "react";
import { MemberAvatar } from "@/components/shared/Avatar";
import { Button } from "@/components/ui/button";
import { paths } from "@/lib/router";
import { toast } from "sonner";
import { useDetail } from "@/app/detail";
import { EmptyState } from "@/components/shared/EmptyState";
import { errorText } from "@/components/task/patch";
import { useSignalSource, useViewSignal } from "@/components/task/signals";
import { TaskListSkeleton, TaskQueryError, TaskView, WorkingSetPending } from "@/components/task/TaskView";
import { taskAppend, taskGet, taskUpdate } from "@/lib/api";
import { tagSpec } from "@/lib/api/util";
import { relativeTime } from "@/lib/dates";
import { useMe, useMemberMap, useWorkingSet } from "@/lib/hooks";
import { useNow } from "@/lib/now";
import { invalidateSpaces, qk } from "@/lib/query";
import { ERROR_LABELS, NEEDS_INPUT_LABELS, waitingOnMe, type WaitingTask } from "@/lib/status";
import type { Task } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useUnsaved } from "@/lib/unsaved";

/** The answer box: one comment plus the labels the agent raised, gone in one action. */
function AnswerBox({ row, agent, autoFocus, onUse }: { row: WaitingTask; agent: string | null; autoFocus?: boolean; onUse: () => void }) {
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  useUnsaved("answer", text.trim() !== "");

  const raised = row.task.tags.filter((t) => NEEDS_INPUT_LABELS.includes(t) || ERROR_LABELS.includes(t));

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const answer = text.trim();
    if (!answer || sending) return;
    setSending(true);
    try {
      await taskAppend(row.task.id, answer, { section: "Comments", timestamp: true });
      await taskUpdate(row.task.id, { tags: tagSpec.remove(raised) });
      setText("");
      invalidateSpaces(["tasks"]);
    } catch (e) {
      toast.error(`Couldn’t answer: ${errorText(e)}`);
    } finally {
      setSending(false);
    }
  };

  return (
    <form onSubmit={submit} className="flex items-center gap-2">
      <input
        ref={inputRef}
        value={text}
        onChange={(e) => setText(e.target.value)}
        aria-label={`Answer ${row.task.title}`}
        placeholder={agent ? `Answer ${agent}` : "Answer"}
        autoFocus={autoFocus}
        onFocus={onUse}
        className="h-11 min-w-0 flex-1 rounded-(--radius-row) border border-input bg-transparent px-4 text-[15px] outline-none focus-visible:ring-2 focus-visible:ring-ring"
      />
      {/* Never disabled-looking: with text it is the fg-filled primary pill; empty, a readable ghost pill that focuses the field. */}
      <button
        type="submit"
        aria-disabled={sending || undefined}
        onClick={(e) => {
          if (!text.trim()) {
            e.preventDefault();
            inputRef.current?.focus();
          }
        }}
        className={cn(
          "inline-flex h-11 shrink-0 items-center gap-1.5 rounded-full px-5 text-sm font-medium transition-colors duration-(--dur-quick)",
          text.trim()
            ? "bg-primary text-primary-foreground hover:opacity-90"
            : "border border-(--sh-line-strong) bg-transparent text-foreground hover:bg-row-hover",
        )}
      >
        Send
      </button>
    </form>
  );
}

interface WaitingRowProps {
  row: WaitingTask;
  now: Date;
  project: string | null;
  agent: string | null;
  /** The longest wait shows its answer field; the others open it on request. */
  first: boolean;
  /** True when this row alone carries the view's signal; otherwise its words are muted. */
  carries: boolean;
  onOpen: (id: string) => void;
  onOpenBlocker: (task: Task) => void;
}

function WaitingRow({ row, now, project, agent, first, carries, onOpen, onOpenBlocker }: WaitingRowProps) {
  const waiting = relativeTime(row.since, now);
  const [asked, setAsked] = useState(false);
  const who = row.agent ?? row.task.claimed_by ?? row.task.owner;
  return (
    <li data-task-row={row.task.id} className="grid grid-cols-[28px_minmax(0,1fr)_auto] gap-x-4 gap-y-1 border-b border-border py-5">
      <span className="pt-0.5">{who ? <MemberAvatar id={who} size="md" /> : null}</span>
      <div className="min-w-0">
        <button type="button" onClick={() => onOpen(row.task.id)} className="block max-w-full text-left">
          <span className="block text-[15px] leading-5 font-medium break-words hover:underline">{row.task.title}</span>
        </button>
        <div className="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-[13px] text-muted-foreground">
          <span>{agent ?? "unknown"}</span>
          <span aria-hidden="true">·</span>
          {project ? <span className="truncate">{project}</span> : <span>No project</span>}
          {row.kind === "blocked" && <><span aria-hidden="true">·</span><span>blocked</span></>}
          {row.kind === "error" && <><span aria-hidden="true">·</span><span className={carries ? "text-carnelian" : undefined}>error</span></>}
          {row.kind === "needs-input" && (
            <><span aria-hidden="true">·</span><span className={cn("inline-flex items-center gap-1.5", carries && "text-carnelian")}>{carries && <span aria-hidden className="size-1.5 rounded-full bg-carnelian" />}needs you</span></>
          )}
        </div>
      </div>
      <span className="font-mono text-xs text-muted-foreground">{waiting ? `waiting ${waiting}` : ""}</span>
      <div className="col-span-2 col-start-2 flex flex-col gap-3 pt-2">
        {row.blocker ? (
          <p className="text-[15px] text-muted-foreground">
            Blocked by{" "}
            <button type="button" onClick={() => onOpenBlocker(row.blocker as Task)} className="font-medium text-foreground underline-offset-2 hover:underline">
              {row.blocker.title}
            </button>{" "}
            (you)
          </p>
        ) : row.message ? (
          <p className="text-[15px] leading-6 whitespace-pre-line">{row.message}</p>
        ) : null}
        {row.kind === "blocked" ? null : first || asked ? (
          // Once used, the box stays when the queue reorders, so a half-typed answer survives.
          <AnswerBox row={row} agent={agent} autoFocus={asked} onUse={() => setAsked(true)} />
        ) : (
          <Button variant="outline" size="sm" className="self-start" aria-label={`Answer ${row.task.title}`} onClick={() => setAsked(true)}>
            Answer
          </Button>
        )}
      </div>
    </li>
  );
}

export function WaitingView() {
  const ws = useWorkingSet("waiting");
  const active = ws.query;
  const projects = ws.projects;
  const me = useMe();
  const members = useMemberMap();
  const now = useNow();
  const { openTask } = useDetail();

  // Membership and a first order come from the list payload; the wait start and the agent's
  // question live in the body, so each queued row asks for one `shards_task_get`.
  const queued = useMemo(() => waitingOnMe(ws.tasks, me), [ws.tasks, me]);
  const ids = useMemo(() => queued.map((r) => r.task.id), [queued]);
  const details = useQueries({
    queries: ids.map((id) => ({ queryKey: qk.tasks.detail(id), queryFn: () => taskGet(id) })),
  });
  const idsKey = ids.join("|");
  const loadedKey = details.map((q) => q.data?.body_sha256 ?? "").join("|");
  const bodies = useMemo(() => {
    const map = new Map<string, string | null | undefined>();
    ids.forEach((id, i) => map.set(id, details[i]?.data?.body));
    return map;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [idsKey, loadedKey]);
  const rows = useMemo(() => waitingOnMe(ws.tasks, me, { bodies }), [ws.tasks, me, bodies]);

  const projectTitle = (id: string | null) =>
    id ? (projects.data?.find((p) => p.id === id)?.title ?? null) : null;
  const agentName = (id: string | null) => (id ? (members.get(id)?.name ?? id) : null);

  const error = active.error && !active.data ? active.error : null;
  // The queue is this view's signal source: several rows are counted once, above the list.
  // A blocked row draws no carnelian, so it does not count.
  const held = useMemo(() => rows.filter((r) => r.kind !== "blocked").map((r) => r.task), [rows]);
  useSignalSource(held);
  const view = useViewSignal();
  const carries = (r: WaitingTask) => view?.count === 1 && view.kind === (r.kind === "needs-input" ? "needs-you" : r.kind);
  const firstAnswerable = rows.find((r) => r.kind !== "blocked")?.task.id;

  return (
    <TaskView
      title="Waiting on me"
      subtitle={active.data && ws.ready && rows.length > 0 ? <span>{rows.length} waiting · longest first</span> : null}
    >
      {active.isLoading ? (
        <TaskListSkeleton groups={1} rows={3} />
      ) : error ? (
        <TaskQueryError error={error} onRetry={() => void active.refetch()} />
      ) : !ws.ready ? (
        <WorkingSetPending projects={projects}>
          <TaskListSkeleton groups={1} rows={3} />
        </WorkingSetPending>
      ) : rows.length === 0 ? (
        <EmptyState
          compact
          title="Nothing is waiting on you"
          description="A task lands here when its agent asks a question, reports an error or sits behind one of your tasks."
          action={
            <Button asChild variant="outline" size="sm">
              <a href={`#${paths.agents()}`}>Open Agents</a>
            </Button>
          }
        />
      ) : (
        <ul className="max-w-[760px]">
          {rows.map((row) => (
            <WaitingRow
              key={row.task.id}
              row={row}
              now={now}
              project={projectTitle(row.task.project)}
              agent={agentName(row.agent)}
              first={row.task.id === firstAnswerable}
              carries={carries(row)}
              onOpen={openTask}
              onOpenBlocker={(blocker) => openTask(blocker.id)}
            />
          ))}
        </ul>
      )}
    </TaskView>
  );
}
