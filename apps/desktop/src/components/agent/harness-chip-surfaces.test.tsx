import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { Task } from "@/lib/types";
import { TaskMini } from "./AgentCard";

function task(over: Partial<Task> = {}): Task {
  return {
    id: "t-1", type: "task", title: "Ship it", tags: [], owner: "lennard", created: null, updated: null,
    status: "claimed", priority: "normal", claimed_by: "claude", project: null, blocks: [], blocked_by: [], ...over,
  };
}
const html = (t: Task) =>
  renderToStaticMarkup(
    <QueryClientProvider client={new QueryClient()}>
      <TooltipProvider>
        <TaskMini task={t} variant="working" />
      </TooltipProvider>
    </QueryClientProvider>,
  );

beforeEach(() => {
  (globalThis as { window?: unknown }).window = { location: { hash: "" } };
});

describe("harness chip on the agent card", () => {
  it("shows for a claimed task with claim_harness", () => {
    const out = html(task({ claim_harness: "opencode", claim_session: "abcdef1234" }));
    expect(out).toContain('data-testid="harness-chip"');
    expect(out).toContain("abcdef12");
  });
  it("does not show for claimed_by only", () => {
    expect(html(task())).not.toContain("harness-chip");
  });
});
