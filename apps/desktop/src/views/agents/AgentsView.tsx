/**
 * Agent overview: needs-you tasks, compact crew rows, people and recent memories. Member detail
 * keeps the full queues and activity timeline.
 */
import { askingTask, stateBadge } from "@/components/agent/agent-utils";
import { NEEDS_INPUT_LABELS } from "@/lib/status";
import { ArrowLeftIcon, MessageSquareIcon, UserPlusIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useMemo, useState } from "react";
import { HeaderActions, useHeaderTitle } from "@/app/header";
import { AgentCard } from "@/components/agent/AgentCard";
import { AgentSetupDialog } from "@/components/agent/AgentSetupDialog";
import { AssignTaskDialog } from "@/components/agent/AssignTaskDialog";
import { AgentCrewRow, PeopleSection, RecentMemoriesSection } from "@/components/agent/AgentsOverview";
import { useBoard, READY_ARGS } from "@/components/agent/hooks";
import { useHandoffLabel, useOpenHandoff } from "@/components/agent/handoff-context";
import { useNow } from "@/components/agent/primitives";
import "@/components/memory/register";
import { useSignalSource, useViewSignal } from "@/components/task/signals";
import { signalSummary } from "@/lib/row-signal";
import "@/components/note/register";
import "@/components/scratch/register";
import { Avatar } from "@/components/shared/Avatar";
import { PageHeader } from "@/components/shared/PageHeader";
import { ReadError } from "@/components/shared/ReadError";
import { PAGE_WIDTH } from "@/components/shared/page-width";
import { EmptyState } from "@/components/shared/EmptyState";
import { StatusBadge } from "@/components/shared/StatusBadge";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Link } from "@/components/shared/Link";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useMembers, useProjects, useTasks } from "@/lib/hooks";
import { paths, useRouteParams } from "@/lib/router";
import type { Member } from "@/lib/types";

export function AgentsView() {
  const { id } = useRouteParams<{ id?: string }>();
  const openHandoff = useOpenHandoff();
  const chatLabel = useHandoffLabel();
  const now = useNow();
  const { board, me, loading, error, partial, unread, memories } = useBoard(now);
  const ready = useTasks({ ...READY_ARGS });
  const readyIds = useMemo(() => (ready.data ? new Set(ready.data.map((t) => t.id)) : undefined), [ready.data]);
  const projects = useProjects().data ?? [];
  const configuredAgents = (useMembers().data ?? []).filter((m) => m.kind === "agent");
  const projectTitle = (pid: string | null) => (pid ? (projects.find((p) => p.id === pid)?.title ?? pid) : null);
  const [setupOpen, setSetupOpen] = useState(false);
  const [setupMember, setSetupMember] = useState<Member | null>(null);
  const [assignTo, setAssignTo] = useState<Member | null>(null);

  const focused = id ? [...board.agents, ...board.humans].find((c) => c.member.id === id) : undefined;
  // One carnelian per view: the asking and the failed tasks are this view's signal, so the sidebar
  // dot gives way, and several are counted once above the crew.
  const signalled = useMemo(
    // A task that only waits on a person has no signal, overdue or not. A member page publishes
    // what its own badge says.
    () => board.agents.filter((c) => !id || c.member.id === id).flatMap((c) => [...c.awaiting.filter((t) => t.tags.some((x) => NEEDS_INPUT_LABELS.includes(x))), ...c.errored]),
    [id, board],
  );
  useSignalSource(signalled);
  const crew = useMemo(() => new Set(board.agents.map((c) => c.member.id)), [board]);
  const signal = useViewSignal();
  useHeaderTitle(focused ? focused.member.name : null);

  const firstAgent = board.agents[0]?.member ?? null;

  if (error) {
    return <div className={PAGE_WIDTH.task}>{!id && <PageHeader title="Agents" />}<ReadError error={error.error} what={error.what} onRetry={error.retry} /></div>;
  }

  if (id) {
    return (
      <div className={PAGE_WIDTH.task}>
        <Link to={paths.agents()} className="mb-4 inline-flex items-center gap-1 text-xs text-muted-foreground hover:text-foreground">
          <ArrowLeftIcon className="size-3.5" /> All agents & people
        </Link>
        {focused?.member.kind === "agent" && (
          <HeaderActions>
            <Button size="sm" variant="outline" aria-haspopup="dialog" onClick={() => openHandoff({ role: focused.member.id })}>
              <MessageSquareIcon /> {chatLabel}
            </Button>
          </HeaderActions>
        )}
        {partial && <ReadError compact error={partial.error} what={partial.what} onRetry={partial.retry} />}
        {loading ? (
          <Skeleton className="h-80 rounded-xl" />
        ) : focused ? (
          <AgentCard card={focused} unread={unread} now={now} readyIds={readyIds} projectTitle={projectTitle} expanded isMe={focused.member.id === me} onAssign={setAssignTo} onSetup={(m) => { setSetupMember(m); setSetupOpen(true); }} />
        ) : (
          <EmptyState compact icon={ShardsGlyph.agent} tone="muted" title={`No one called “${id}”`} description="They may not own or have touched anything in this vault yet." />
        )}
        <AssignTaskDialog member={assignTo} open={!!assignTo} onOpenChange={(o) => !o && setAssignTo(null)} onSetup={(m) => { setSetupMember(m); setSetupOpen(true); }} />
        {setupOpen && <AgentSetupDialog members={configuredAgents} initialMember={setupMember} open onOpenChange={setSetupOpen} />}
      </div>
    );
  }

  return (
    <div className={PAGE_WIDTH.task}>
      <PageHeader
        title="Agents"
        subtitle={
          loading ? null : (
            <span>
              {board.agents.length} agent{board.agents.length === 1 ? "" : "s"} · {board.humans.length} {board.humans.length === 1 ? "person" : "people"}
            </span>
          )
        }
      />
      <HeaderActions>
        <Button size="sm" variant="outline" aria-haspopup="dialog" onClick={() => openHandoff()}>
          <MessageSquareIcon /> {chatLabel}
        </Button>
        <Button size="sm" variant="outline" onClick={() => { setSetupMember(null); setSetupOpen(true); }}>Set up an agent</Button>
        {firstAgent && (
          <DropdownMenu>
            <DropdownMenuTrigger render={<Button size="sm" variant="ghost" className="text-muted-foreground">
                <UserPlusIcon /> Assign to agent
              </Button>} />
            <DropdownMenuContent
              align="end"
              className="w-56"
              onKeyDownCapture={(event) => {
                // Keep Tab inside the modal picker. Escape still closes it.
                if (event.key !== "Tab") return;
                const items = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="menuitem"]:not([aria-disabled="true"])')];
                if (!items.length) return;
                event.preventDefault();
                event.stopPropagation();
                const current = items.findIndex((item) => item === document.activeElement);
                const next = event.shiftKey ? (current < 1 ? items.length - 1 : current - 1) : (current + 1) % items.length;
                items[next].focus();
              }}
            >
              <DropdownMenuLabel className="text-xs text-muted-foreground">Hand a task to…</DropdownMenuLabel>
              {board.agents.map((c) => (
                <DropdownMenuItem key={c.member.id} onClick={() => setAssignTo(c.member)}>
                  <Avatar id={c.member.id} kind={c.member.kind} name={c.member.name} color={c.member.color} avatar={c.member.avatar} size="xs" />
                  <span className="truncate">{c.member.name}</span>
                  <StatusBadge {...stateBadge(c)} compact className="ml-auto" />
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </HeaderActions>

      <div className="space-y-8 pb-8">
        {partial && <ReadError compact error={partial.error} what={partial.what} onRetry={partial.retry} />}
        <section aria-labelledby="agents-heading">
          <div className="flex items-center gap-2">
            <h2 id="agents-heading" className="text-[13px] font-normal text-muted-foreground">Crew</h2>
            {!loading && <span className="font-mono text-xs text-muted-foreground tabular-nums">{board.agents.length}</span>}
          </div>
          {signal && signal.count > 1 && (
            <p data-view-signal="" className="mt-2 flex items-center gap-2.5 text-[13px] text-carnelian">
              <span aria-hidden="true" className="size-1.5 rounded-full bg-carnelian" />
              {signalSummary(signal)}
            </p>
          )}
          {loading ? (
            <div className="space-y-2 rounded-xl border bg-card p-3" aria-busy="true" aria-label="Loading agents">
              <Skeleton className="h-16 rounded-lg" />
              <Skeleton className="h-16 rounded-lg" />
            </div>
          ) : board.agents.length === 0 ? (
            <div className="rounded-xl border border-dashed">
              <EmptyState
                title="No agents yet"
                description="Add or select an identity to connect a local AI session."
                action={
                  <Button variant="outline" size="sm" onClick={() => { setSetupMember(null); setSetupOpen(true); }}>Set up an agent</Button>
                }
              />
            </div>
          ) : (
            <div>
              {[...board.agents].sort((a, b) => Number(!!askingTask(b)) - Number(!!askingTask(a))).map((card) => <AgentCrewRow key={card.member.id} signal={signal} crew={crew} card={card} unread={unread} onAssign={setAssignTo} />)}
            </div>
          )}
        </section>

        {!loading && <PeopleSection people={board.humans} unread={unread} me={me} />}
        {!loading && !unread.has("memories") && <RecentMemoriesSection memories={memories} />}

        {!loading && board.agents.length > 0 && (
          <section aria-labelledby="agent-details-heading">
            <div className="mb-3 flex items-center gap-2">
              <h2 id="agent-details-heading" className="text-sm font-semibold">Queues and activity</h2>
              <span className="text-xs text-muted-foreground">Open a crew member for full details</span>
            </div>
            <div className="flex flex-wrap gap-2">
              {board.agents.map((card) => (
                <Link key={card.member.id} to={paths.agents(card.member.id)} className="rounded-full border border-(--sh-line-strong) px-3 py-1.5 text-xs text-muted-foreground hover:bg-row-hover hover:text-foreground">
                  {card.member.name} <span className="font-mono">· {card.claimed.length} working · {card.queue.length} queued</span>
                </Link>
              ))}
            </div>
          </section>
        )}
      </div>

      <AssignTaskDialog member={assignTo} open={!!assignTo} onOpenChange={(o) => !o && setAssignTo(null)} onSetup={(m) => { setSetupMember(m); setSetupOpen(true); }} />
      {setupOpen && <AgentSetupDialog members={configuredAgents} initialMember={setupMember} open onOpenChange={setSetupOpen} />}
    </div>
  );
}
