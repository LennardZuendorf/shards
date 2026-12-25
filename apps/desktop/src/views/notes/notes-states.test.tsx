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
const state = vi.hoisted(() => ({ q: {} as unknown, hits: {} as unknown }));
const fail = new CallError("internal", "simulated failure: vault read failed");
const off = new CallError("validation", "space 'notes' is disabled in [spaces]");

vi.mock("@/lib/hooks", async (orig) => ({ ...(await orig<object>()), useNoteFiles: () => state.q }));
vi.mock("@/components/note/hooks", () => ({ useNoteSearch: () => state.hits }));
vi.mock("@/app/header", () => ({ HeaderActions: () => null }));
vi.mock("@/components/note/NoteFileReader", () => ({ NoteFileReader: () => null }));

import { NotesView } from "./NotesView";

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  refetch.mockClear();
  state.hits = { data: [], isPending: false, error: null, refetch };
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});
const mount = () => act(async () => root.render(<QueryClientProvider client={new QueryClient()}><NotesView /></QueryClientProvider>));
const click = (label: string) => act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === label)!.click());
const file = { path: "a.md", abs_path: "/v/a.md", folder: "", title: "a", tags: [], id: null, modified: null };

describe("notes load states", () => {
  beforeEach(() => {
    window.location.hash = "#/notes";
  });
  it("shows no file count while loading", async () => {
    state.q = { data: undefined, isLoading: true, error: null, refetch };
    await mount();
    expect(host.querySelector('[data-testid="notes-count"]')).toBeNull();
  });
  it("offers Retry on a failed read", async () => {
    state.q = { data: undefined, isLoading: false, error: fail, refetch };
    await mount();
    expect(host.textContent).toContain("Couldn’t load notes");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
    expect(host.textContent).not.toContain("0 files");
  });
  it("links to Settings when turned off", async () => {
    state.q = { data: undefined, isLoading: false, error: off, refetch };
    await mount();
    expect(host.querySelector('a[href="#/settings"]')).not.toBeNull();
  });
  it("names the filter that matched nothing", async () => {
    window.location.hash = "#/notes?q=zzzz";
    state.q = { data: [file], isLoading: false, error: null, refetch };
    await mount();
    expect(host.textContent).toContain("No files match");
    expect(host.textContent).toContain("“zzzz”");
    expect(host.textContent).toContain("Clear filters");
  });
  it("does not call a pending search empty", async () => {
    window.location.hash = "#/notes?q=zzzz";
    state.q = { data: [file], isLoading: false, error: null, refetch };
    state.hits = { data: undefined, isPending: true, error: null, refetch };
    await mount();
    expect(host.textContent).not.toContain("No files match");
    expect(host.textContent).not.toContain("0 of 1");
    expect(host.querySelector('[aria-label="Searching notes"]')).not.toBeNull();
  });
  it("offers Retry on a failed search with no other match", async () => {
    window.location.hash = "#/notes?q=zzzz";
    state.q = { data: [file], isLoading: false, error: null, refetch };
    state.hits = { data: undefined, isPending: false, error: fail, refetch };
    await mount();
    expect(host.textContent).not.toContain("No files match");
    expect(host.textContent).not.toContain("0 of 1");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
  });
});
