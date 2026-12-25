// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryDetail } from "@/components/memory/MemoryDetail";
import { TooltipProvider } from "@/components/ui/tooltip";
import { CallError } from "@/lib/transport";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

const get = vi.hoisted(() => vi.fn());
vi.mock("@/lib/api", async (orig) => ({ ...(await orig<object>()), memoryGet: get, graph: async () => ({ nodes: [], edges: [] }) }));
vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useMemberMap: () => new Map(), useProjects: () => ({ data: [] }) }));

const listed = [{ id: "m-x", title: "Listed", kind: "fact", scope: "shared", tags: [], importance: 3 }] as never;
let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  document.body.innerHTML = "";
});
const button = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim().startsWith(label));
const key = (k: string, shiftKey = false) => act(async () => void window.dispatchEvent(new KeyboardEvent("keydown", { key: k, shiftKey, bubbles: true })));

describe("memory body still pending", () => {
  it("offers no edit, append or supersede while a retried first read is pending", async () => {
    get.mockRejectedValueOnce(new CallError("internal", "vault read failed")).mockReturnValue(new Promise(() => {}));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    await act(async () => root.render(
      <QueryClientProvider client={client}><TooltipProvider><MemoryDetail id="m-x" all={listed} onClose={() => {}} onNavigate={() => {}} /></TooltipProvider></QueryClientProvider>,
    ));
    await vi.waitFor(() => expect(button("Retry")).toBeDefined());
    await act(async () => button("Retry")!.click());
    await vi.waitFor(() => expect(host.textContent).toContain("Listed"));
    for (const label of ["Edit", "Append", "Supersede"]) expect(button(label)?.disabled).toBe(true);
    expect(host.textContent).not.toContain("No details yet");
    await key("e");
    await key("S", true);
    expect(host.querySelector('textarea[aria-label="Memory body"]')).toBeNull();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  });
});
