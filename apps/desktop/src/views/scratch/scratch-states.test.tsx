// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CallError } from "@/lib/transport";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} }) as never;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

const refetch = vi.fn();
const state = vi.hoisted(() => ({ q: {} as unknown }));
const fail = new CallError("internal", "simulated failure: vault read failed");
const off = new CallError("validation", "space 'scratch' is disabled in [spaces]");

vi.mock("@/components/scratch/hooks", async (orig) => ({ ...(await orig<object>()), useScratchList: () => state.q, useScratchBodies: () => new Map() }));
vi.mock("@/components/scratch/ScratchCard", () => ({ ScratchCard: ({ item }: { item: { name: string } }) => <div>{item.name}</div> }));
vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useMembers: () => ({ data: [] }), useMemberMap: () => new Map() }));
vi.mock("@/components/shared/Avatar", () => ({ MemberAvatar: () => null }));
vi.mock("@/app/header", () => ({ HeaderActions: () => null }));

import { ScratchView } from "./ScratchView";

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  refetch.mockClear();
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});
const mount = () => act(async () => root.render(<QueryClientProvider client={new QueryClient()}><ScratchView /></QueryClientProvider>));
const click = (label: string) => act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === label)!.click());
const pad = { agent: "a", name: "plan", updated: new Date().toISOString() };

describe("scratchpad load states", () => {
  it("offers Retry on a failed read", async () => {
    state.q = { data: undefined, isLoading: false, error: fail, refetch };
    await mount();
    expect(host.textContent).toContain("Couldn’t load scratchpads");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
  });
  it("links to Settings when turned off", async () => {
    state.q = { data: undefined, isLoading: false, error: off, refetch };
    await mount();
    expect(host.querySelector('a[href="#/settings"]')).not.toBeNull();
  });
  it("keeps cached pads when a re-read fails", async () => {
    state.q = { data: [pad], isLoading: false, error: fail, refetch };
    await mount();
    expect(host.textContent).toContain("plan");
    expect(host.textContent).not.toContain("Couldn’t load");
  });
  it("names the filter that matched nothing and clears it", async () => {
    state.q = { data: [pad], isLoading: false, error: null, refetch };
    await mount();
    const input = host.querySelector<HTMLInputElement>('input[aria-label="Filter scratchpads"]')!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "zzzz");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(host.textContent).toContain("No scratchpads match");
    expect(host.textContent).toContain("“zzzz”");
    await click("Clear filters");
    expect(host.textContent).toContain("plan");
  });
});
