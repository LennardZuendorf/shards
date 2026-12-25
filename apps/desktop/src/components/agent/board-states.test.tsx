// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CallError } from "@/lib/transport";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const refetch = vi.fn();
const s = vi.hoisted(() => ({ open: {}, members: {}, memories: {}, scratch: {} }) as Record<string, unknown>);
const fail = new CallError("internal", "simulated failure: vault read failed");
const off = new CallError("validation", "space 'memories' is disabled in [spaces]");

vi.mock("@/lib/hooks", async (orig) => ({
  ...(await orig<object>()),
  useTasks: () => s.open,
  useMembers: () => s.members,
  useMe: () => "lennard",
  useProjects: () => ({ data: [] }),
}));
vi.mock("@/components/memory/hooks", async (orig) => ({ ...(await orig<object>()), useAllMemories: () => s.memories }));
vi.mock("@/components/scratch/hooks", async (orig) => ({ ...(await orig<object>()), useScratchList: () => s.scratch }));
vi.mock("@/lib/api", async (orig) => ({ ...(await orig<object>()), recentActivity: async () => [] }));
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
  Object.assign(s, { open: ok(), members: ok(), memories: ok(), scratch: ok() });
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});
const mount = () => act(async () => root.render(<QueryClientProvider client={new QueryClient()}><AgentsView /></QueryClientProvider>));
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
  it("keeps cached tasks when a re-read fails", async () => {
    s.open = bad(fail, []);
    await mount();
    expect(host.textContent).toContain("Crew");
    expect(host.textContent).not.toContain("Couldn’t load");
  });
});
