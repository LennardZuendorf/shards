// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ScrollPane } from "./ScrollPane";

let updates: (() => void)[];
let observed: Element[];
class ResizeStub {
  constructor(callback: () => void) { updates.push(callback); }
  observe(element: Element) { observed.push(element); }
  unobserve() {}
  disconnect() {}
}
let container: HTMLDivElement;
let root: ReturnType<typeof createRoot>;

beforeEach(() => {
  updates = [];
  observed = [];
  vi.stubGlobal("ResizeObserver", ResizeStub);
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});
afterEach(() => { act(() => root.unmount()); container.remove(); vi.unstubAllGlobals(); });

function dimensions(viewport: HTMLElement, height: number, content: number) {
  Object.defineProperty(viewport.parentElement, "clientHeight", { configurable: true, value: height });
  Object.defineProperty(viewport, "clientHeight", { configurable: true, value: height });
  Object.defineProperty(viewport, "scrollHeight", { configurable: true, value: content });
}

describe("ScrollPane", () => {
  it("tracks overflow at the one-pixel boundary and transfers focus at the end", () => {
    act(() => root.render(<ScrollPane label="Task content" detail><button>Last control</button></ScrollPane>));
    const viewport = container.querySelector<HTMLElement>("[data-detail-scroll]")!;
    dimensions(viewport, 100, 101);
    act(() => updates.forEach(update => update()));
    expect(container.querySelector("[aria-controls]")).toBeNull();
    dimensions(viewport, 100, 220);
    act(() => updates.forEach(update => update()));
    const cue = container.querySelector<HTMLButtonElement>("[aria-controls]")!;
    expect(cue.textContent).toBe("More below ↓");
    expect(cue.getAttribute("aria-label")).toContain("Task content");
    cue.focus();
    viewport.scrollTop = 120;
    act(() => viewport.dispatchEvent(new Event("scroll")));
    expect(container.querySelector("[aria-controls]")).toBeNull();
    expect(document.activeElement).toBe(viewport);
    viewport.scrollTop = 0;
    act(() => viewport.dispatchEvent(new Event("scroll")));
    expect(container.querySelector("[aria-controls]")).not.toBeNull();
  });

  it("updates when a route child grows while the wrapper stays fixed", () => {
    act(() => root.render(<ScrollPane label="Main" contentClassName="h-full"><div>Route</div></ScrollPane>));
    const viewport = container.querySelector<HTMLElement>('[role="region"]')!;
    dimensions(viewport, 100, 100);
    act(() => updates.forEach(update => update()));
    expect(container.querySelector("[aria-controls]")).toBeNull();
    const route = viewport.querySelector("div > div")!;
    expect(observed).toContain(route);
    dimensions(viewport, 100, 180);
    act(() => updates.forEach(update => update()));
    expect(container.querySelector("[aria-controls]")).not.toBeNull();
  });

  it("advances only the owning viewport when panes overflow independently", () => {
    act(() => root.render(<><ScrollPane label="Main">main</ScrollPane><ScrollPane label="Detail">detail</ScrollPane></>));
    const panes = [...container.querySelectorAll<HTMLElement>('[role="region"]')];
    panes.forEach(pane => dimensions(pane, 100, 300));
    const first = vi.fn(); const second = vi.fn();
    panes[0].scrollBy = first; panes[1].scrollBy = second;
    act(() => updates.forEach(update => update()));
    const buttons = container.querySelectorAll<HTMLButtonElement>("[aria-controls]");
    act(() => buttons[1].click());
    expect(second).toHaveBeenCalledWith({ top: 100, behavior: "instant" });
    expect(first).not.toHaveBeenCalled();
  });
});
