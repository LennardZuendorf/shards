// @vitest-environment jsdom
/** A typed draft on a route editor must outlive the view for as long as its unsaved flag does. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} }) as never;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
Element.prototype.scrollIntoView = () => {};

const h = vi.hoisted(() => ({
  pad: { agent: "a", name: "plan", body: "old", updated: "2026-12-01T00:00:00Z" },
  memory: { type: "memory", id: "m-1", title: "Deploys", kind: "fact", scope: "shared", owner: "lennard", importance: 3, tags: [], body: "old", created: "2026-12-01T00:00:00Z", updated: "2026-12-01T00:00:00Z" },
}));

vi.mock("@/lib/hooks", async (orig) => ({
  ...(await orig<object>()),
  useHostStatus: () => ({ data: { vault: "/vault" } }),
  useMembers: () => ({ data: [] }),
  useMemberMap: () => new Map(),
  useProjects: () => ({ data: [] }),
}));
vi.mock("@/components/scratch/hooks", async (orig) => ({
  ...(await orig<object>()),
  useScratch: () => ({ data: h.pad, isLoading: false, error: null }),
  useScratchList: () => ({ data: [h.pad], isLoading: false, error: null }),
  useScratchBodies: () => new Map(),
}));
vi.mock("@/components/memory/hooks", async (orig) => ({
  ...(await orig<object>()),
  useMemory: () => ({ data: h.memory, isLoading: false, error: null }),
  useAllMemories: () => ({ data: [h.memory], isLoading: false, error: null }),
}));
vi.mock("@/components/memory/MemoryLinks", () => ({ MemoryLinks: () => null }));
vi.mock("@/components/note/TagEditor", () => ({ TagEditor: () => null }));
vi.mock("@/components/note/Markdown", () => ({ Markdown: () => null }));
vi.mock("@/components/scratch/ScratchCard", () => ({ ScratchCard: () => null }));
vi.mock("@/components/shared/Avatar", () => ({ MemberAvatar: () => null, Avatar: () => null }));
vi.mock("@/app/header", () => ({ HeaderActions: () => null }));

import { resetDetailDraftStores } from "@/app/detail-drafts";
import { TooltipProvider } from "@/components/ui/tooltip";
import { hasUnsaved, resetUnsaved } from "@/lib/unsaved";
import { MemoriesView } from "./memories/MemoriesView";
import { ScratchView } from "./scratch/ScratchView";

let host: HTMLDivElement;
let root: Root | null = null;

const unmount = () => {
  act(() => root?.unmount());
  root = null;
  host?.remove();
};
const mount = async (hash: string, view: ReactNode) => {
  window.location.hash = hash;
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await act(async () =>
    root!.render(
      <QueryClientProvider client={new QueryClient()}>
        <TooltipProvider>{view}</TooltipProvider>
      </QueryClientProvider>,
    ),
  );
};
const type = (label: string, value: string) =>
  act(async () => {
    const el = host.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)!;
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el) as object, "value")!.set!.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
const valueOf = (label: string) => host.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)?.value;
const click = (text: string) => act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim().startsWith(text))!.click());

beforeEach(() => {
  resetUnsaved();
  resetDetailDraftStores();
});
afterEach(unmount);

describe("route editor drafts", () => {
  it("keeps a scratchpad note across leaving and reopening", async () => {
    await mount("#/scratch/a/plan", <ScratchView />);
    await type("Leave a note", "half a thought");
    unmount();
    expect(hasUnsaved()).toBe(true);
    await mount("#/scratch/a/plan", <ScratchView />);
    expect(valueOf("Leave a note")).toBe("half a thought");
  });

  it("keeps a memory body draft across leaving and reopening", async () => {
    await mount("#/memories/m-1", <MemoriesView />);
    await click("Append");
    const label = host.querySelector("textarea")!.getAttribute("aria-label")!;
    await type(label, "more detail");
    unmount();
    expect(hasUnsaved()).toBe(true);
    await mount("#/memories/m-1", <MemoriesView />);
    expect(valueOf(label)).toBe("more detail");
  });
});
