// @vitest-environment jsdom
/** R26 for a memory body: a save over another writer's change is refused until the operator chooses. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryDetail } from "@/components/memory/MemoryDetail";
import { TooltipProvider } from "@/components/ui/tooltip";
import { bodySha256 } from "@/lib/body-hash";
import { CallError } from "@/lib/transport";
import { resetUnsaved } from "@/lib/unsaved";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
Element.prototype.scrollIntoView = () => {};

const disk = vi.hoisted(() => ({ body: "first", writes: [] as [string, string | undefined][] }));
vi.mock("@/lib/api", async (orig) => ({
  ...(await orig<object>()),
  memoryGet: async () => ({ id: "m-x", title: "Kept", kind: "fact", scope: "shared", tags: [], importance: 3, body: disk.body }),
  graph: async () => ({ nodes: [], edges: [] }),
  hostMemorySetBody: async (_id: string, body: string, expected?: string | null) => {
    disk.writes.push([body, expected ?? undefined]);
    if (expected && expected !== (await bodySha256(disk.body))) throw new CallError("conflict", "changed on disk");
    disk.body = body;
    return { id: "m-x", body_sha256: await bodySha256(body) };
  },
}));
vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useMe: () => "lennard", useMembers: () => ({ data: [] }), useMemberMap: () => new Map(), useProjects: () => ({ data: [] }) }));

let host: HTMLDivElement;
let root: Root;
beforeEach(async () => {
  resetUnsaved();
  disk.body = "first";
  disk.writes = [];
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <TooltipProvider>
          <MemoryDetail id="m-x" all={[]} onClose={() => {}} onNavigate={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  );
  await vi.waitFor(() => expect(host.textContent).toContain("first"));
});
afterEach(async () => {
  await act(async () => root.unmount());
  document.body.innerHTML = "";
});

const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim().startsWith(name))!;
const click = (name: string) => act(async () => button(name).click());
const area = () => host.querySelector<HTMLTextAreaElement>('textarea[aria-label="Memory body"]');
const type = (value: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(area(), value);
    area()!.dispatchEvent(new Event("input", { bubbles: true }));
  });
/** Save, after another writer replaced the body while the editor was open. */
const saveOverTheirs = async () => {
  await click("Edit");
  await type("mine");
  disk.body = "theirs";
  await click("Save");
  await vi.waitFor(() => expect(host.textContent).toContain("changed on disk"));
  expect(disk.body).toBe("theirs");
  expect(area()!.value).toBe("mine");
};

describe("memory body save", () => {
  it("sends the hash of the body the editor started from", async () => {
    await click("Edit");
    await type("mine");
    await click("Save");
    await vi.waitFor(() => expect(area()).toBeNull());
    expect(disk.writes).toEqual([["mine", await bodySha256("first")]]);
  });

  it("keeps the draft and writes it over only when asked to", async () => {
    await saveOverTheirs();
    await click("Use my body");
    await vi.waitFor(() => expect(area()).toBeNull());
    expect(disk.body).toBe("mine");
  });

  it("takes the other writer's body on request and writes nothing", async () => {
    await saveOverTheirs();
    await click("Use latest");
    await vi.waitFor(() => expect(area()!.value).toBe("theirs"));
    expect(disk.writes).toHaveLength(1);
    expect(host.textContent).not.toContain("changed on disk");
  });
});
