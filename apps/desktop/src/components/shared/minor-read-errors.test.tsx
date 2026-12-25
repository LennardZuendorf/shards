// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useDetailRenderer } from "@/app/detail";
import { RecallPlayground } from "@/components/memory/RecallPlayground";
import "@/components/note/register";
import { TooltipProvider } from "@/components/ui/tooltip";
import { useHostStatus } from "@/lib/hooks";
import { CallError } from "@/lib/transport";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

const fail = new CallError("internal", "simulated failure: vault read failed");
const api = vi.hoisted(() => ({ recall: vi.fn(), status: vi.fn() }));
const state = vi.hoisted(() => ({ files: {} as unknown }));
vi.mock("@/lib/api", async (orig) => ({ ...(await orig<object>()), memoryRecall: api.recall, hostStatus: api.status }));
vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useNoteFiles: () => state.files, useMemberMap: () => new Map(), useMembers: () => ({ data: [] }) }));

let host: HTMLDivElement;
let root: Root;
let client: QueryClient;
beforeEach(() => {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});
const mount = (el: ReactNode) => act(async () => root.render(<QueryClientProvider client={client}><TooltipProvider>{el}</TooltipProvider></QueryClientProvider>));

describe("minor read errors", () => {
  it("keeps cached recall results when a re-read fails", async () => {
    window.location.hash = "#/memories?tab=recall&rq=deploy";
    api.recall.mockResolvedValueOnce([{ id: "m-x", title: "Deploy note", score: 1 }]).mockRejectedValue(fail);
    await mount(<RecallPlayground all={[]} onOpen={() => {}} />);
    await vi.waitFor(() => expect(host.textContent).toContain("Deploy note"));
    await act(() => client.refetchQueries());
    await vi.waitFor(() => expect(client.getQueryCache().getAll()[0].state.status).toBe("error"));
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(host.textContent).toContain("Deploy note");
    expect(host.textContent).not.toContain("Recall failed");
  });

  it("does not call a note missing from a stale list deleted when the re-read failed", async () => {
    state.files = { data: [], error: fail, isLoading: false, refetch: vi.fn() };
    function Pane() {
      const Renderer = useDetailRenderer("note");
      return Renderer ? <Renderer id="n-x" onClose={() => {}} target={null as never} /> : null;
    }
    await mount(<Pane />);
    expect(host.textContent).toContain("Couldn’t load notes");
    expect(host.textContent).not.toContain("Note not found");
  });

  it("separates a failed host status from a host without the tool", async () => {
    let q!: ReturnType<typeof useHostStatus>;
    function Probe() {
      q = useHostStatus();
      return null;
    }
    api.status.mockRejectedValueOnce(fail).mockRejectedValue(new CallError("validation", "unknown tool: host_status"));
    await mount(<Probe />);
    await vi.waitFor(() => expect(q.error).toBe(fail));
    await act(() => q.refetch());
    await vi.waitFor(() => expect(q.data).toBeNull());
    expect(q.error).toBeNull();
  });
});
