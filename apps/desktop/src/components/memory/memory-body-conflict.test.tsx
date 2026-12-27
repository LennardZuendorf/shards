// @vitest-environment jsdom
/** R26 for a memory body: a save over another writer's change is refused until the operator chooses. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DetailDraftProvider } from "@/app/detail-drafts";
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

const disk = vi.hoisted(() => ({ body: "first", writes: [] as [string, string | undefined][], hold: null as Promise<void> | null, reading: null as Promise<void> | null }));
vi.mock("@/lib/api", async (orig) => ({
  ...(await orig<object>()),
  memoryGet: async () => (await disk.reading, { id: "m-x", title: "Kept", kind: "fact", scope: "shared", tags: [], importance: 3, body: disk.body }),
  graph: async () => ({ nodes: [], edges: [] }),
  hostMemorySetBody: async (_id: string, body: string, expected?: string | null) => {
    disk.writes.push([body, expected ?? undefined]);
    await disk.hold;
    if (expected && expected !== (await bodySha256(disk.body))) throw new CallError("conflict", "changed on disk");
    // The core trims the trailing blank space of a body.
    disk.body = body.trimEnd();
    return { id: "m-x", body_sha256: await bodySha256(disk.body) };
  },
}));
vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useMe: () => "lennard", useMembers: () => ({ data: [] }), useMemberMap: () => new Map(), useProjects: () => ({ data: [] }) }));

let host: HTMLDivElement;
let root: Root;
let drafts = 0;
let target = "";
/** A memory as the list holds it: everything but the body. */
const row = { id: "m-x", title: "Kept", kind: "fact", scope: "shared", tags: [], importance: 3 } as never;
/** The detail over its retained drafts, on a fresh cache each time it is called. */
const view = () => (
  <QueryClientProvider key={Math.random()} client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <TooltipProvider>
      <DetailDraftProvider targetKey={target}>
        <MemoryDetail id="m-x" all={[row]} onClose={() => {}} onNavigate={() => {}} />
      </DetailDraftProvider>
    </TooltipProvider>
  </QueryClientProvider>
);
beforeEach(async () => {
  resetUnsaved();
  disk.body = "first";
  disk.writes = [];
  disk.hold = null;
  disk.reading = null;
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  target = `test-memory-${++drafts}`;
  await act(async () => root.render(view()));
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

  it("refuses again when a third body lands between the choice and the save", async () => {
    await saveOverTheirs();
    let land = () => {};
    disk.hold = new Promise<void>((done) => (land = done));
    await click("Use my body");
    await vi.waitFor(() => expect(disk.writes).toHaveLength(2));
    disk.body = "a third";
    await act(async () => land());
    await vi.waitFor(() => expect(host.textContent).toContain("changed on disk"));
    expect(disk.writes[1]).toEqual(["mine", await bodySha256("theirs")]);
    expect(disk.body).toBe("a third");
    expect(area()!.value).toBe("mine");
  });

  it("is not a conflict when the operator keeps typing while their own save runs", async () => {
    await click("Edit");
    await type("mine\n\n");
    let land = () => {};
    disk.hold = new Promise<void>((done) => (land = done));
    await click("Save");
    await vi.waitFor(() => expect(disk.writes).toHaveLength(1));
    await type("mine and more");
    await act(async () => land());
    await vi.waitFor(() => expect(button("Save").disabled).toBe(false));
    expect(host.textContent).not.toContain("changed on disk");
    await click("Save");
    await vi.waitFor(() => expect(area()).toBeNull());
    expect(disk.writes[1]).toEqual(["mine and more", await bodySha256("mine")]);
  });

  it("sends the hash of the body as the core stores it, not as it was typed", async () => {
    await click("Edit");
    await type("mine\n\n");
    // The read back after the save has not landed: the editor opens on the text as typed.
    disk.reading = new Promise<void>(() => {});
    await click("Save");
    await vi.waitFor(() => expect(area()).toBeNull());
    await click("Edit");
    await type("mine again");
    await click("Save");
    await vi.waitFor(() => expect(disk.writes).toHaveLength(2));
    expect(disk.writes[1]).toEqual(["mine again", await bodySha256("mine")]);
  });

  it("says nothing about a retained draft until the body has been read again", async () => {
    await click("Edit");
    await type("mine");
    // The detail opens again from the list row, before its read lands.
    let read = () => {};
    disk.reading = new Promise<void>((done) => (read = done));
    await act(async () => root.render(view()));
    expect(area()!.value).toBe("mine");
    expect(host.textContent).not.toContain("changed on disk");
    await act(async () => read());
  });

  it("takes the other writer's body on request and writes nothing", async () => {
    await saveOverTheirs();
    await click("Use latest");
    await vi.waitFor(() => expect(area()!.value).toBe("theirs"));
    expect(disk.writes).toHaveLength(1);
    expect(host.textContent).not.toContain("changed on disk");
  });

  it("never answers a refusal with the body from before it", async () => {
    let read = () => {};
    disk.reading = null;
    await click("Edit");
    await type("mine");
    disk.body = "theirs";
    // The read after the refusal has not landed: the cache still holds "first".
    disk.reading = new Promise<void>((done) => (read = done));
    await click("Save");
    await vi.waitFor(() => expect(host.textContent).toContain("changed on disk"));
    await click("Use latest");
    expect(area()!.value).toBe("mine");
    await act(async () => read());
    await vi.waitFor(() => expect(area()!.value).toBe("theirs"));
  });
});

