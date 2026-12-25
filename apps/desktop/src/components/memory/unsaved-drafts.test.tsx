// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryDetail } from "@/components/memory/MemoryDetail";
import { MemoryDialog } from "@/components/memory/MemoryDialog";
import { TooltipProvider } from "@/components/ui/tooltip";
import { CallError } from "@/lib/transport";
import { hasUnsaved, resetUnsaved, setUnsaved } from "@/lib/unsaved";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
Element.prototype.scrollIntoView = () => {};

const get = vi.hoisted(() => vi.fn());
const update = vi.hoisted(() => vi.fn());
vi.mock("@/lib/api", async (orig) => ({ ...(await orig<object>()), memoryGet: get, memoryUpdate: update, graph: async () => ({ nodes: [], edges: [] }) }));
vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useMe: () => "lennard", useMembers: () => ({ data: [] }), useMemberMap: () => new Map(), useProjects: () => ({ data: [] }) }));

const memory = { id: "m-x", title: "Kept", kind: "fact", scope: "shared", tags: [], importance: 3, body: "b" } as never;
let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  resetUnsaved();
  get.mockReset();
  update.mockReset();
  update.mockResolvedValue(memory);
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  document.body.innerHTML = "";
});

const draw = (node: React.ReactNode) => act(async () => root.render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><TooltipProvider>{node}</TooltipProvider></QueryClientProvider>,
));
const detail = () => <MemoryDetail id="m-x" all={[memory]} onClose={() => {}} onNavigate={() => {}} />;
const type = (el: HTMLInputElement, value: string) => act(async () => {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
});
const press = (el: Element, key: string) => act(async () => void el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })));

describe("unsaved drafts", () => {
  it("clears the custom expiry flag once it is saved and the input is gone", async () => {
    get.mockResolvedValue(memory);
    await draw(detail());
    const change = () => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Change");
    await vi.waitFor(() => expect(change()).toBeDefined());
    await press(change()!, "Enter");
    const custom = [...document.querySelectorAll('[role="menuitem"]')].find((i) => i.textContent === "Custom…") as HTMLElement;
    await act(async () => custom.click());
    const input = document.querySelector<HTMLInputElement>('input[placeholder="7d, 2w, 2026-12-01"]')!;
    await act(async () => input.focus());
    await type(input, "2w");
    expect(hasUnsaved()).toBe(true);
    await act(async () => input.blur());
    expect(document.querySelector('input[placeholder="7d, 2w, 2026-12-01"]')).toBeNull();
    expect(hasUnsaved()).toBe(false);
  });

  it("drops the flags of a memory that turns out to be gone", async () => {
    setUnsaved("memory:m-x:body", true);
    get.mockRejectedValue(new CallError("not_found", "no memory m-x"));
    await draw(<MemoryDetail id="m-x" all={[]} onClose={() => {}} onNavigate={() => {}} />);
    await vi.waitFor(() => expect(host.textContent).toContain("Memory not found"));
    expect(hasUnsaved()).toBe(false);
  });

  it.each(['input[placeholder^="PR #12"]', 'input[placeholder="2w or 2026-12-01"]'])("counts %s in the new memory dialog", async (selector) => {
    await draw(<MemoryDialog open onOpenChange={() => {}} />);
    if (selector.includes("2w")) {
      const trigger = [...document.querySelectorAll<HTMLElement>('[role="combobox"]')].find((t) => t.textContent?.includes("Never"))!;
      await press(trigger, "Enter");
      const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) => /custom/i.test(o.textContent ?? ""))!;
      await press(option, "Enter");
    }
    expect(hasUnsaved()).toBe(false);
    await type(document.querySelector<HTMLInputElement>(selector)!, "x");
    expect(hasUnsaved()).toBe(true);
  });
});
