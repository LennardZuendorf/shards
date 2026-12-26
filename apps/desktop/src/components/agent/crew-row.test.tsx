/** The crew row offers Answer only where an agent asked something. */
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { Task } from "@/lib/types";
import type { IdentityCard } from "./agent-utils";
import { AgentCrewRow } from "./AgentsOverview";

const task = (id: string, tags: string[] = []): Task =>
  ({ id, type: "task", title: id, tags, status: "claimed", owner: null, claimed_by: "codex", blocks: [], blocked_by: [] }) as unknown as Task;

const row = (awaiting: Task[]) => {
  const card = {
    member: { id: "codex", name: "Codex", kind: "agent" },
    state: "awaiting", claimed: awaiting, awaiting, errored: [], queue: [], activity: [], memories: 0, scratch: 0, doneToday: 0,
  } as unknown as IdentityCard;
  return renderToStaticMarkup(
    <TooltipProvider>
      <AgentCrewRow card={card} onAssign={() => {}} />
    </TooltipProvider>,
  );
};

describe("crew row action", () => {
  it("opens a task that only waits on a person, without calling it an answer", () => {
    const html = row([task("blocked")]);
    expect(html).toContain(">Open task<");
    expect(html).not.toContain(">Answer<");
  });

  it("offers Answer when one of the waiting tasks asks a question", () => {
    expect(row([task("blocked"), task("asks", ["needs-input"])])).toContain(">Answer<");
  });
});
