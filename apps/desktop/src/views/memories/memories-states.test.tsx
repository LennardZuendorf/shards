// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { navigate } from "@/lib/router";
import { CallError } from "@/lib/transport";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} }) as never;

const refetch = vi.fn();
const state = vi.hoisted(() => ({ q: {} as unknown }));
const fail = new CallError("internal", "simulated failure: vault read failed");
const off = new CallError("validation", "space 'memories' is disabled in [spaces]");

vi.mock("@/components/memory/hooks", async (orig) => ({ ...(await orig<object>()), useAllMemories: () => state.q }));
vi.mock("@/components/memory/MemoryRow", () => ({ MemoryRow: ({ memory }: { memory: { title: string } }) => <div>{memory.title}</div> }));
vi.mock("@/components/memory/MemoryDialog", () => ({ MemoryDialog: ({ open }: { open: boolean }) => (open ? <div>new memory dialog</div> : null) }));
vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useProjects: () => ({ data: [] }), useMemberMap: () => new Map() }));
vi.mock("@/app/header", () => ({ HeaderActions: () => null }));

import { MemoriesView } from "./MemoriesView";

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
const mount = () =>
  act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <MemoriesView />
      </QueryClientProvider>,
    ),
  );
const click = (label: string) => act(() => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === label)!.click());
const rail = () => host.querySelector('[aria-label="Memory filters"]')!.textContent;

describe("?new=1", () => {
  it("opens the memory dialog and drops the param", async () => {
    state.q = { data: [], isLoading: false, error: null, refetch };
    navigate("/memories?new=1");
    await mount();
    expect(host.textContent).toContain("new memory dialog");
    expect(window.location.href).not.toContain("new=1");
  });
});

describe("memories load states", () => {
  it("shows no counts while loading", async () => {
    state.q = { data: undefined, isLoading: true, error: null, refetch };
    await mount();
    expect(host.textContent).not.toMatch(/\d+ memories/);
    expect(rail()).not.toMatch(/\d/);
  });
  it("offers Retry on a failed read", async () => {
    state.q = { data: undefined, isLoading: false, error: fail, refetch };
    await mount();
    expect(host.textContent).toContain("Couldn’t load memories");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
    expect(host.textContent).not.toMatch(/\d+ memories/);
  });
  it("keeps cached rows when a re-read fails", async () => {
    state.q = {
      data: [{ id: "m-1", title: "Deploy runs from main", kind: "fact", scope: "shared", tags: [], importance: 3, body: "" }],
      isLoading: false,
      error: fail,
      refetch,
    };
    await mount();
    expect(host.textContent).toContain("Deploy runs from main");
    expect(host.textContent).not.toContain("Couldn’t load");
  });
  it("links to Settings when turned off", async () => {
    state.q = { data: undefined, isLoading: false, error: off, refetch };
    await mount();
    expect(host.textContent).toContain("Memories are turned off in this vault");
    expect(host.querySelector('a[href="#/settings"]')).not.toBeNull();
  });
});
