// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useViewSignal } from "@/components/task/signals";
import { TooltipProvider } from "@/components/ui/tooltip";
import { CallError } from "@/lib/transport";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const refetch = vi.fn();
const s = vi.hoisted(() => ({ open: {}, members: {}, memories: {}, scratch: {} }) as Record<string, unknown>);
const fail = new CallError("internal", "simulated failure: vault read failed");
const off = new CallError("validation", "space 'memories' is disabled in [spaces]");

vi.mock("@/lib/hooks", async (orig) => ({
  ...(await orig<object>()),
  useTasks: (args?: { status?: string; ready?: boolean }) => (args?.status === "done" && s.done ? s.done : args?.ready && s.ready ? s.ready : s.open),
  useMembers: () => s.members,
  useMe: () => "lennard",
  useProjects: () => ({ data: [] }),
}));
vi.mock("@/components/memory/hooks", async (orig) => ({ ...(await orig<object>()), useAllMemories: () => s.memories }));
vi.mock("@/components/scratch/hooks", async (orig) => ({ ...(await orig<object>()), useScratchList: () => s.scratch }));
vi.mock("@/lib/api", async (orig) => ({ ...(await orig<object>()), recentActivity: async () => { if (s.activityFails) throw fail; return []; } }));
vi.mock("@/app/header", () => ({ HeaderActions: () => null, useHeaderTitle: () => {} }));

import { AgentsView } from "@/views/agents/AgentsView";

let host: HTMLDivElement;
let root: Root;
const ok = (data: unknown = []) => ({ data, isLoading: false, error: null, refetch });
const bad = (error: CallError, data?: unknown) => ({ data, isLoading: false, error, refetch });
beforeEach(() => {
  window.location.hash = "#/agents";
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  refetch.mockClear();
  Object.assign(s, { activityFails: false, done: undefined, ready: undefined, open: ok(), members: ok(), memories: ok(), scratch: ok() });
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});
const mount = () => act(async () => root.render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><AgentsView /></QueryClientProvider>));
const click = (label: string) => act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === label)!.click());

describe("agent board states", () => {
  it("shows no counts while memories load", async () => {
    s.memories = { data: undefined, isLoading: true, error: null, refetch };
    await mount();
    expect(host.textContent).not.toMatch(/Crew\d|0 memories/);
    expect(host.querySelector('[aria-label="Loading agents"]')).not.toBeNull();
  });
  it("retries a failed task read", async () => {
    s.open = bad(fail);
    await mount();
    expect(host.textContent).toContain("Couldn’t load tasks");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
  });
  it("does not call a failed member read an empty crew", async () => {
    s.members = bad(fail);
    await mount();
    expect(host.textContent).toContain("Couldn’t load members");
    expect(host.textContent).not.toContain("No agents yet");
  });
  it("keeps the board when scratchpads fail", async () => {
    s.scratch = bad(fail);
    await mount();
    expect(host.textContent).toContain("Crew");
    expect(host.textContent).toContain("Couldn’t load scratchpads");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
  });
  it("stays quiet about a disabled space", async () => {
    s.memories = bad(off);
    await mount();
    expect(host.textContent).toContain("Crew");
    expect(host.textContent).not.toContain("Couldn’t load");
  });
  it("does not call failed memories an empty memory list", async () => {
    s.memories = bad(fail);
    await mount();
    expect(host.textContent).toContain("Couldn’t load memories");
    expect(host.textContent).not.toContain("No memories yet");
    expect(host.textContent).not.toContain("0 memories");
  });
  it("does not call failed activity a quiet week on a member page", async () => {
    window.location.hash = "#/agents/bot";
    s.members = ok([{ id: "bot", name: "Bot", kind: "agent" }]);
    s.activityFails = true;
    await mount();
    await vi.waitFor(() => expect(host.textContent).toContain("Couldn’t load activity"));
    expect(host.textContent).not.toContain("No activity in the last 7 days");
  });
  it("does not count failed memories and scratch as zero on a member page", async () => {
    window.location.hash = "#/agents/bot";
    s.members = ok([{ id: "bot", name: "Bot", kind: "agent" }]);
    s.memories = bad(fail);
    s.scratch = bad(fail);
    await mount();
    expect(host.textContent).toContain("Couldn’t load memories");
    expect(host.textContent).not.toMatch(/0 (memories|scratch)/);
  });
  it("keeps the board while failed memories and scratch are retried", async () => {
    const retrying = { data: undefined, isLoading: true, error: null, errorUpdateCount: 1, refetch };
    s.memories = retrying;
    s.scratch = retrying;
    await mount();
    expect(host.querySelector('[aria-label="Loading agents"]')).toBeNull();
    expect(host.textContent).not.toContain("No memories yet");
  });
  it.each(["done", "ready"])("reports a failed %s read", async (which) => {
    s[which] = bad(fail);
    await mount();
    expect(host.textContent).toContain("Couldn’t load tasks");
    expect(host.textContent).toContain("Crew");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
  });
  it("does not count a failed done read as zero", async () => {
    window.location.hash = "#/agents/bot";
    s.members = ok([{ id: "bot", name: "Bot", kind: "agent" }]);
    s.done = bad(fail);
    await mount();
    expect(host.textContent).toContain("— today");
  });
  it("keeps cached tasks when a re-read fails", async () => {
    s.open = bad(fail, []);
    await mount();
    expect(host.textContent).toContain("Crew");
    expect(host.textContent).not.toContain("Couldn’t load");
  });
});

describe("agents view signal", () => {
  function Signal() {
    return <p data-signal="">{useViewSignal()?.kind ?? "none"}</p>;
  }
  const late = (tags: string[]) => ({ id: "t-late", type: "task", title: "Late", tags, status: "claimed", priority: "normal", owner: "lennard", claimed_by: "bot", due: "2000-01-01", project: null, blocks: [], blocked_by: ["t-mine"], created: null, updated: null });
  const mine = { ...late([]), id: "t-mine", status: "open", claimed_by: null, due: null, blocked_by: [] };

  async function signalFor(tags: string[]) {
    s.members = ok([{ id: "bot", name: "Bot", kind: "agent" }, { id: "lennard", name: "Lennard", kind: "human" }]);
    s.open = ok([late(tags), mine]);
    await act(async () => root.render(<QueryClientProvider client={new QueryClient()}><Signal /><AgentsView /></QueryClientProvider>));
    return host.querySelector("[data-signal]")?.textContent;
  }

  it("takes no signal from an overdue task that only waits on a person", async () => {
    expect(await signalFor([])).toBe("none");
  });
  it("takes it from a task that asks", async () => {
    expect(await signalFor(["needs-input"])).toBe("needs-you");
  });
  it("lists the agent that asks above one with an error and a blocked task", async () => {
    s.members = ok([{ id: "broke", name: "Broke", kind: "agent" }, { id: "asks", name: "Asks", kind: "agent" }, { id: "lennard", name: "Lennard", kind: "human" }]);
    const own = (id: string, who: string, tags: string[], blocked_by: string[] = []) => ({ ...late(tags), id, claimed_by: who, due: null, blocked_by });
    s.open = ok([own("t-err", "broke", ["error"]), own("t-wait", "broke", [], ["t-mine"]), own("t-ask", "asks", ["needs-input"]), mine]);
    await act(async () => root.render(<QueryClientProvider client={new QueryClient()}><AgentsView /></QueryClientProvider>));
    expect([...host.querySelectorAll("article a.font-semibold")].map((a) => a.textContent)).toEqual(["Asks", "Broke"]);
  });
  it("does not say needs you on the member page of an agent that only waits", async () => {
    window.location.hash = "#/agents/bot";
    s.members = ok([{ id: "bot", name: "Bot", kind: "agent" }, { id: "lennard", name: "Lennard", kind: "human" }]);
    s.open = ok([late([]), mine]);
    await act(async () => root.render(<QueryClientProvider client={new QueryClient()}><TooltipProvider><AgentsView /></TooltipProvider></QueryClientProvider>));
    expect(host.textContent).toContain("blocked");
    expect(host.textContent).not.toContain("needs you");
  });
  it("publishes what a member page's badge says, so the sidebar dot gives way", async () => {
    window.location.hash = "#/agents/bot";
    s.members = ok([{ id: "bot", name: "Bot", kind: "agent" }, { id: "lennard", name: "Lennard", kind: "human" }]);
    s.open = ok([late(["needs-input"]), mine]);
    function Signal() {
      return <p data-signal="">{useViewSignal()?.kind ?? "none"}</p>;
    }
    await act(async () => root.render(<QueryClientProvider client={new QueryClient()}><TooltipProvider><Signal /><AgentsView /></TooltipProvider></QueryClientProvider>));
    expect(host.querySelector("[data-signal]")?.textContent).toBe("needs-you");
  });
  it("keeps overdue dates muted on a member page", async () => {
    window.location.hash = "#/agents/bot";
    s.members = ok([{ id: "bot", name: "Bot", kind: "agent" }, { id: "lennard", name: "Lennard", kind: "human" }]);
    s.open = ok([{ ...late([]), blocked_by: [] }]);
    await act(async () => root.render(<QueryClientProvider client={new QueryClient()}><TooltipProvider><AgentsView /></TooltipProvider></QueryClientProvider>));
    expect(host.textContent).toContain("Late");
    expect(host.querySelector(".text-due-overdue")).toBeNull();
  });
});

