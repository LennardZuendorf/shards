// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryDetail } from "@/components/memory/MemoryDetail";
import { NoteFileReader } from "@/components/note/NoteFileReader";
import { ScratchViewer } from "@/components/scratch/ScratchViewer";
import { TaskDetail } from "@/components/task/TaskDetail";
import { TooltipProvider } from "@/components/ui/tooltip";
import { CallError } from "@/lib/transport";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

const refetch = vi.fn();
const state = vi.hoisted(() => ({ q: {} as unknown }));
const fail = new CallError("internal", "simulated failure: vault read failed");

vi.mock("@/components/memory/hooks", async (orig) => ({ ...(await orig<object>()), useMemory: () => state.q }));
vi.mock("@/components/scratch/hooks", async (orig) => ({ ...(await orig<object>()), useScratch: () => state.q }));
vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useNoteFile: () => state.q, useTask: () => state.q, useMemberMap: () => new Map(), useProjects: () => ({ data: [] }) }));

const fallback = { path: "x.md", abs_path: "/v/x.md", title: "X", tags: [], id: null, modified: null } as never;
const listed = [{ id: "m-x", title: "Listed", kind: "fact", scope: "shared", tags: [], importance: 3 }] as never;
const panes: [string, ReactNode, string][] = [
  ["memory", <MemoryDetail id="m-x" onClose={() => {}} onNavigate={() => {}} />, "Memory not found"],
  ["scratch", <ScratchViewer agent="a" name="n" onClose={() => {}} />, "Scratchpad not found"],
  ["note", <NoteFileReader path="x.md" />, "File not found"],
  ["task", <TaskDetail id="t-x" target={null as never} onClose={() => {}} />, "Task not found"],
];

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
const mount = (el: ReactNode) => act(async () => root.render(<QueryClientProvider client={new QueryClient()}><TooltipProvider>{el}</TooltipProvider></QueryClientProvider>));
const click = (label: string) => act(() => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === label)!.click());
const errored = (error: CallError) => ({ data: undefined, isLoading: false, error, refetch });

describe("failed detail reads", () => {
  it.each(panes)("%s: failed read offers Retry", async (_n, el, missing) => {
    state.q = errored(fail);
    await mount(el);
    expect(host.textContent).toContain("Couldn’t load");
    expect(host.textContent).not.toContain(missing);
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
  });
  it.each(panes)("%s: a missing record still says so", async (_n, el, missing) => {
    state.q = errored(new CallError("not_found", "not found"));
    await mount(el);
    expect(host.textContent).toContain(missing);
  });
  it("note with a listed fallback does not stay a skeleton", async () => {
    state.q = errored(fail);
    await mount(<NoteFileReader path="x.md" fallback={fallback} />);
    expect(host.textContent).toContain("Couldn’t load notes");
  });
  it("memory known from the list does not show an empty body editor", async () => {
    state.q = errored(fail);
    await mount(<MemoryDetail id="m-x" all={listed} onClose={() => {}} onNavigate={() => {}} />);
    expect(host.textContent).toContain("Couldn’t load this memory");
  });
  it("a disabled memory space still reads as a sentence", async () => {
    state.q = errored(new CallError("validation", "memories space is disabled"));
    await mount(<MemoryDetail id="m-x" onClose={() => {}} onNavigate={() => {}} />);
    expect(host.textContent).toContain("Memories are turned off in this vault");
  });
  it("note listed as a fallback but gone says so", async () => {
    state.q = errored(new CallError("not_found", "not found"));
    await mount(<NoteFileReader path="x.md" fallback={fallback} />);
    expect(host.textContent).toContain("File not found");
    expect(host.querySelector('[data-slot="skeleton"]')).toBeNull();
  });
});
