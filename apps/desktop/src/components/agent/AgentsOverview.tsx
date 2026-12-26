import type { Unread } from "./hooks";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { HarnessChip } from "./HarnessChip";
import { openTask } from "@/app/detail";
import { Avatar } from "@/components/shared/Avatar";
import { Link } from "@/components/shared/Link";
import { StatusBadge } from "@/components/shared/StatusBadge";
import { Button } from "@/components/ui/button";
import { paths } from "@/lib/router";
import type { ViewSignal } from "@/lib/row-signal";
import type { Memory, Member, Task } from "@/lib/types";
import { askingTask, leadTask, stateBadge, stateFor, type IdentityCard } from "./agent-utils";

function CurrentWork({ card, lead }: { card: IdentityCard; lead?: Task }) {
  // The task behind the row's button is always named, and first.
  const held = card.claimed.length ? card.claimed : card.queue.slice(0, 1);
  const work = lead ? [lead, ...held.filter((t) => t.id !== lead.id)] : held;
  if (!work.length) return <span className="text-xs text-muted-foreground">No current task</span>;
  return (
    <ul className="min-w-0 space-y-1">
      {work.slice(0, 2).map((task) => (
        <li key={task.id}>
          <button type="button" onClick={() => openTask(task.id)} className="block max-w-full truncate text-left text-[13px] hover:underline" title={task.title}>
            {task.title || "Untitled task"}
          </button>
          <HarnessChip task={task} />
        </li>
      ))}
      {work.length > 2 && <li className="text-xs text-muted-foreground">+{work.length - 2} more</li>}
    </ul>
  );
}

export function AgentCrewRow({ card, unread, isMe, signal, crew, onAssign }: { card: IdentityCard; unread?: Unread; isMe?: boolean; signal?: ViewSignal | null; crew?: ReadonlySet<string>; onAssign: (member: Member) => void }) {
  const m = card.member;
  // A task one agent owns and another holds is on both rows; only the holder's row speaks for it.
  const speaks = (t: Task) => !crew || (t.claimed_by && crew.has(t.claimed_by) ? t.claimed_by : t.owner) === m.id;
  const mine = { awaiting: card.awaiting.filter(speaks), errored: card.errored.filter(speaks) };
  // Its own tasks come before a shared one.
  const about = leadTask(mine) ? mine : card;
  // Answer only where there is a question; an agent behind a person's task just opens it.
  const asks = askingTask(about);
  const lead = leadTask(about);
  // The row is loud only when it alone holds the view's one signal.
  // A question outranks an error, as it does on a task row.
  // State, lead task and button come from one set of tasks, so a shared task never sets this row.
  const badge = stateBadge({ awaiting: about.awaiting, state: about === mine ? stateFor({ claimed: card.claimed, ...mine }) : card.state });
  const state = badge.state;
  const own = asks ? "needs-you" : state === "error" ? "error" : null;
  const shared = !!lead && !speaks(lead);
  const quiet = shared || (!!signal && !(signal.count === 1 && signal.kind === own));
  return (
    <article className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)] items-start gap-x-4 gap-y-3 border-b border-border py-5 xl:grid-cols-[auto_180px_minmax(140px,1fr)_auto]">
      <Avatar id={m.id} kind={m.kind} name={m.name} color={m.color} avatar={m.avatar} size="lg" active={card.state === "working"} />
      <div className="min-w-0">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <Link to={paths.agents(m.id)} className="truncate text-sm font-semibold hover:underline">{m.name}</Link>
          {isMe && <span className="rounded-md bg-muted px-1.5 py-0.5 text-xs text-muted-foreground">You</span>}
          {/* Waiting only behind a person's task is blocked, not a question for you. */}
          <StatusBadge {...badge} quiet={quiet || badge.quiet} />
        </div>
        <p className="mt-0.5 truncate font-mono text-xs text-muted-foreground">{m.id}</p>
      </div>
      <div className="col-span-2 min-w-0 xl:col-span-1">
        <CurrentWork card={card} lead={lead} />
      </div>
      <div className="col-span-2 flex flex-wrap items-center gap-x-3 gap-y-2 pl-1 xl:col-span-1 xl:justify-end xl:pl-0">
        <Link to={`${paths.memories()}?owner=${encodeURIComponent(m.id)}`} className="inline-flex items-center gap-1 text-xs text-muted-foreground hover:text-foreground">
          <ShardsGlyph.memory className="size-3.5" /> {unread?.has("memories") ? "—" : card.memories} memories
        </Link>
        <Link to={paths.scratch(m.id)} className="inline-flex items-center gap-1 text-xs text-muted-foreground hover:text-foreground">
          <ShardsGlyph.scratch className="size-3.5" /> {unread?.has("scratch") ? "—" : card.scratch} scratchpads
        </Link>
        {asks && !shared ? (
          <Button size="sm" onClick={() => openTask(asks.id)}>Answer</Button>
        ) : lead ? (
          <Button size="sm" variant="outline" onClick={() => openTask(lead.id)}>Open task</Button>
        ) : null}
        <Button variant="ghost" size="sm" onClick={() => onAssign(m)}>Assign</Button>
      </div>
    </article>
  );
}

export function PeopleSection({ people, unread, me }: { people: IdentityCard[]; unread?: Unread; me: string | null }) {
  if (!people.length) return null;
  return (
    <section aria-labelledby="people-heading">
      <div className="mb-3 flex items-center gap-2">
        <h2 id="people-heading" className="text-sm font-semibold">People</h2>
        <span className="font-mono text-xs text-muted-foreground tabular-nums">{people.length}</span>
      </div>
      <div className="flex flex-wrap gap-2">
        {people.map((card) => (
          <Link key={card.member.id} to={paths.agents(card.member.id)} className="inline-flex min-w-0 items-center gap-2 rounded-full border bg-card py-1.5 pr-3 pl-1.5 text-sm hover:bg-row-hover">
            <Avatar id={card.member.id} kind="human" name={card.member.name} color={card.member.color} avatar={card.member.avatar} size="md" />
            <span className="max-w-40 truncate font-medium">{card.member.name}</span>
            {card.member.id === me && <span className="text-xs text-muted-foreground">You</span>}
            <span className="font-mono text-xs text-muted-foreground">{unread?.has("done") ? "—" : card.doneToday} today</span>
          </Link>
        ))}
      </div>
    </section>
  );
}

export function RecentMemoriesSection({ memories }: { memories: Memory[] }) {
  const recent = memories.slice(0, 3);
  return (
    <section aria-labelledby="recent-memories-heading">
      <div className="mb-3 flex items-center gap-2">
        <h2 id="recent-memories-heading" className="text-sm font-semibold">Recently remembered</h2>
        <Link to={paths.memories()} className="ml-auto text-xs text-muted-foreground hover:text-foreground">All memories</Link>
      </div>
      {recent.length ? (
        <ul className="divide-y divide-border/70 rounded-xl border bg-card">
          {recent.map((memory) => (
            <li key={memory.id} className="grid min-w-0 gap-1 px-3 py-2.5 sm:grid-cols-[minmax(110px,0.3fr)_minmax(0,1fr)] sm:gap-4 sm:px-4">
              <Link to={paths.memories(memory.id)} className="truncate font-mono text-xs text-muted-foreground hover:text-foreground">{memory.owner ?? "Shared"}</Link>
              <Link to={paths.memories(memory.id)} className="line-clamp-2 text-[13px] hover:underline" title={memory.title}>
                {memory.snippet ?? memory.body ?? memory.title}
              </Link>
            </li>
          ))}
        </ul>
      ) : <p className="rounded-xl border border-dashed px-4 py-5 text-sm text-muted-foreground">No memories yet</p>}
    </section>
  );
}
