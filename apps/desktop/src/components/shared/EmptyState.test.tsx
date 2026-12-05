// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const noop = vi.hoisted(() => (_el: HTMLElement, _o?: unknown) => ({ destroy: () => {}, update: () => {} }));
vi.mock("../hairline/figures", () => ({
  riffle: noop, drawer: noop, hub: noop, loupe: noop, plot: noop, query: noop, rebuild: noop, relay: noop, sieve: noop, stack: noop, terminal: noop,
}));

import { EmptyArtwork, EmptyState, type EmptyArt } from "./EmptyState";
import { FIGURES } from "./empty-figures";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ARTS: EmptyArt[] = ["tasks", "inbox", "today", "waiting", "completed", "agents", "notes", "memories", "scratch", "search", "filters", "project"];
const LABELS: Record<EmptyArt, string> = {
  tasks: "status: open",
  inbox: "project: -",
  today: "status: ready",
  waiting: "status: blocked",
  completed: "status: done",
  agents: "claimed_by: -",
  notes: "title: -",
  memories: "importance: -",
  scratch: "owner: -",
  search: "query: -",
  filters: "filter: -",
  project: "project: -",
};

describe("EmptyState art", () => {
  it.each(ARTS)("%s static art is decorative line art with a field label and no accent", (art) => {
    const html = renderToStaticMarkup(<EmptyArtwork art={art} />);
    expect(html).toContain(`data-empty-art="${art}"`);
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain(`>${LABELS[art]}<`);
    expect(html).not.toMatch(/carnelian|animate-|<animate/);
    expect(html).not.toContain("fill=\"currentColor\"");
  });

  it("today has no fitting figure and keeps the static art", () => {
    expect(FIGURES.today).toBeUndefined();
    expect(Object.keys(FIGURES).sort()).toEqual(ARTS.filter((a) => a !== "today").sort());
  });
});

describe("EmptyState hairline figures", () => {
  let root: Root;
  let box: HTMLDivElement;
  beforeEach(() => {
    vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }));
    box = document.createElement("div");
    document.body.append(box);
    root = createRoot(box);
  });
  afterEach(() => {
    act(() => root.unmount());
    box.remove();
    vi.unstubAllGlobals();
  });

  it("swaps the static art for the figure once loaded, keeping the mono caption and the copy", async () => {
    act(() => root.render(<EmptyState art="tasks" title="No tasks" action={<button>Add</button>} />));
    expect(box.querySelector("[data-empty-art=tasks]")).not.toBeNull(); // static art first (Suspense fallback)
    await vi.waitFor(() => expect(box.querySelector("[data-hairline-figure=riffle]")).not.toBeNull());
    expect(box.querySelector("[data-empty-art]")).toBeNull();
    expect(box.querySelector("[data-empty-caption]")?.textContent).toBe("status: open");
    expect(box.textContent).toContain("No tasks");
    expect(box.querySelector("button")?.textContent).toBe("Add");
  });

  it("keeps the static art for a state without a figure", async () => {
    await act(async () => root.render(<EmptyState art="today" title="Nothing today" />));
    expect(box.querySelector("[data-empty-art=today]")).not.toBeNull();
    expect(box.querySelector("[data-hairline-figure]")).toBeNull();
  });
});
