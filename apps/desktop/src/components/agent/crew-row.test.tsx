/** The crew row offers Answer only where an agent asked something. */
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { ViewSignal } from "@/lib/row-signal";
import type { Task } from "@/lib/types";
import type { IdentityCard } from "./agent-utils";
import { AgentCrewRow } from "./AgentsOverview";

const task = (id: string, tags: string[] = []): Task =>
  ({ id, type: "task", title: id, tags, status: "claimed", owner: null, claimed_by: "codex", blocks: [], blocked_by: [] }) as unknown as Task;

const one = { kind: "needs-you", count: 1 } as const;
const row = (awaiting: Task[], signal: ViewSignal | null = one, held = awaiting, state = "awaiting", crew?: Set<string>) => {
  const card = {
    member: { id: "codex", name: "Codex", kind: "agent" },
    state, claimed: held, awaiting, errored: held.filter((t) => t.tags.includes("error")), queue: [], activity: [], memories: 0, scratch: 0, doneToday: 0,
  } as unknown as IdentityCard;
  return renderToStaticMarkup(
    <TooltipProvider>
      <AgentCrewRow card={card} signal={signal} crew={crew} onAssign={() => {}} />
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

  it("names the asking task first, wherever it sits among the agent's work", () => {
    const asks = task("asks", ["needs-input"]);
    const third = row([asks], one, [task("one"), task("two"), asks]);
    expect(third).toContain(">asks</button>");
    expect(third.indexOf(">asks</button>")).toBeLessThan(third.indexOf(">one</button>"));
    expect(row([asks], one, [])).toContain(">asks</button>");
  });

  it("is carnelian alone, muted beside another, and says blocked without a question", () => {
    expect(row([task("asks", ["needs-input"])])).toContain("text-carnelian");
    expect(row([task("asks", ["needs-input"])], { kind: "needs-you", count: 2 })).not.toContain("text-carnelian");
    const blocked = row([task("blocked")]);
    expect(blocked).toContain("blocked");
    expect(blocked).not.toContain("needs you");
  });

  it("leaves an errored row neutral while another agent asks", () => {
    const errored = row([], one, [task("broke", ["error"])], "error");
    expect(errored).not.toContain("text-carnelian");
    expect(row([], { kind: "error", count: 1 }, [task("broke", ["error"])], "error")).toContain("text-carnelian");
  });

  it("says needs you for an agent that asks while it also has an error", () => {
    const html = row([task("asks", ["needs-input"])], one, [task("broke", ["error"])], "error");
    expect(html).toContain("needs you");
    expect(html).toContain("text-carnelian");
  });

  it("leads to the failed task, not the one that only waits", () => {
    const broke = task("broke", ["error"]);
    const html = row([task("blocked")], { kind: "error", count: 1 }, [task("one"), task("two"), broke], "error");
    expect(html.indexOf(">broke</button>")).toBeGreaterThan(-1);
    expect(html.indexOf(">broke</button>")).toBeLessThan(html.indexOf(">one</button>"));
    expect(html).toContain(">Open task<");
  });

  it("leaves the question to the agent that holds the task", () => {
    const shared = { ...task("asks", ["needs-input"]), owner: "codex", claimed_by: "claude" } as Task;
    const html = row([shared], one, [], "awaiting", new Set(["codex", "claude"]));
    expect(html).not.toContain("text-carnelian");
    expect(html).not.toContain(">Answer<");
    expect(html).toContain(">Open task<");
  });

  it("answers its own question before one another agent holds", () => {
    const shared = { ...task("theirs", ["needs-input"]), owner: "codex", claimed_by: "claude" } as Task;
    const own = task("ours", ["needs-input"]);
    const html = row([shared, own], { kind: "needs-you", count: 1 }, [], "awaiting", new Set(["codex", "claude"]));
    expect(html).toContain(">Answer<");
    expect(html.indexOf(">ours</button>")).toBeGreaterThan(-1);
    expect(html.indexOf(">ours</button>")).toBeLessThan(html.indexOf(">theirs</button>") === -1 ? Infinity : html.indexOf(">theirs</button>"));
  });

  it("takes no error from a task another agent holds", () => {
    const theirs = { ...task("theirs", ["error"]), owner: "codex", claimed_by: "claude" } as Task;
    const card = {
      member: { id: "codex", name: "Codex", kind: "agent" },
      state: "error", claimed: [], awaiting: [task("waits")], errored: [theirs], queue: [], activity: [], memories: 0, scratch: 0, doneToday: 0,
    } as unknown as IdentityCard;
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <AgentCrewRow card={card} signal={{ kind: "error", count: 1 }} crew={new Set(["codex", "claude"])} onAssign={() => {}} />
      </TooltipProvider>,
    );
    expect(html).not.toContain("text-carnelian");
    expect(html).toContain("blocked");
    expect(html).not.toContain(">error<");
  });
});

