// @vitest-environment jsdom
/** A long memory list mounts a window of rows, and the open memory is always one of them. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
Element.prototype.scrollIntoView = () => {};
window.matchMedia = (media: string) => ({ matches: true, media, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList;

const route = vi.hoisted(() => ({ id: undefined as string | undefined }));
const memories = vi.hoisted(() =>
  Array.from({ length: 600 }, (_, i) => ({ id: `m-${String(i).padStart(4, "0")}`, title: `Memory ${i}`, type: "memory", kind: "fact", scope: "shared", tags: [], importance: 3, body: "", created: "2026-01-01T00:00:00Z", updated: `2026-01-01T00:${String(59 - (i % 60)).padStart(2, "0")}:00Z` })),
);
vi.mock("@/lib/router", async (orig) => ({ ...(await orig<object>()), useRouteParams: () => ({ id: route.id }), useRouteQuery: () => new URLSearchParams(), setRouteQuery: vi.fn() }));
vi.mock("@/components/memory/hooks", () => ({ useAllMemories: () => ({ data: memories, isLoading: false, error: null }) }));
vi.mock("@/components/memory/MemoryDetail", () => ({ MemoryDetail: () => null }));
vi.mock("@/components/memory/MemoryDialog", () => ({ MemoryDialog: () => null }));
vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useHostStatus: () => ({ data: undefined }), useProjects: () => ({ data: [] }), useMemberMap: () => new Map() }));

import { TooltipProvider } from "@/components/ui/tooltip";
import { MemoriesView } from "./MemoriesView";

let host: HTMLDivElement;
let root: Root;
const own = { height: Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight")!, width: Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth")! };
beforeEach(() => {
  vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(76 * 8);
  vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(600);
  route.id = undefined;
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 76 * 8 });
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", { configurable: true, get: () => 600 });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(async () => {
  vi.restoreAllMocks();
  await act(async () => root.unmount());
  document.body.innerHTML = "";
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", own.height);
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", own.width);
});

const draw = () =>
  act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <TooltipProvider>
          <MemoriesView />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  );
const mounted = () => [...host.querySelectorAll<HTMLElement>("[data-id]")].map((el) => el.dataset.id);

describe("a long memory list", () => {
  it("mounts a window of rows", async () => {
    await draw();
    expect(mounted().length).toBeGreaterThan(0);
    expect(mounted().length).toBeLessThanOrEqual(80);
  });

  it("keeps the open memory mounted however far down it is", async () => {
    route.id = "m-0599";
    const scrolled: (string | undefined)[] = [];
    Element.prototype.scrollIntoView = function (this: HTMLElement) {
      scrolled.push(this.dataset.id);
    };
    await draw();
    expect(scrolled).toContain("m-0599");
    expect(mounted()).toContain("m-0599");
    expect(mounted().length).toBeLessThanOrEqual(80);
  });
});
