// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { destroy, update, riffle } = vi.hoisted(() => {
  const destroy = vi.fn();
  const update = vi.fn();
  return { destroy, update, riffle: vi.fn((_el: HTMLElement, _o?: unknown) => ({ destroy, update })) };
});
vi.mock("../hairline/figures", () => ({ riffle, drawer: riffle }));

import { HairlineFigure } from "./HairlineFigure";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let box: HTMLDivElement;
let reduce = false;

beforeEach(() => {
  reduce = false;
  vi.stubGlobal("matchMedia", (q: string) => ({
    matches: reduce && q.includes("reduce"),
    addEventListener: () => {},
    removeEventListener: () => {},
  }));
  box = document.createElement("div");
  document.body.append(box);
  root = createRoot(box);
});
afterEach(() => {
  act(() => root.unmount());
  box.remove();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("HairlineFigure", () => {
  it("mounts the figure on its host with the label and low intensity, never play", () => {
    act(() => root.render(<HairlineFigure name="riffle" label="A tray" />));
    const host = box.querySelector<HTMLElement>("[data-hairline-figure=riffle]");
    expect(riffle).toHaveBeenCalledTimes(1);
    expect(riffle.mock.calls[0][0]).toBe(host);
    const opts = riffle.mock.calls[0][1] as Record<string, unknown>;
    expect(opts).toMatchObject({ label: "A tray", intensity: 0.35, theme: "auto" });
    expect(opts).not.toHaveProperty("play");
  });

  it("loops only when asked, follows the prop, and rests under reduced motion", () => {
    act(() => root.render(<HairlineFigure name="riffle" label="a" play />));
    expect(riffle.mock.calls[0][1]).toMatchObject({ play: true });
    act(() => root.render(<HairlineFigure name="riffle" label="a" play={false} />));
    expect(update).toHaveBeenLastCalledWith({ intensity: 0.35, label: "a", play: false });
    act(() => root.unmount());
    reduce = true;
    root = createRoot(box);
    act(() => root.render(<HairlineFigure name="riffle" label="a" play />));
    expect(riffle.mock.calls.at(-1)?.[1]).toMatchObject({ play: false });
  });

  it("themes from Shards tokens only (no colour literals)", () => {
    act(() => root.render(<HairlineFigure name="riffle" label="x" />));
    const style = box.querySelector<HTMLElement>("[data-hairline-figure]")?.getAttribute("style") ?? "";
    expect(style).toContain("--hairline-plate: var(--sh-card)");
    expect(style).toContain("--hairline-hi: var(--sh-fg)");
    expect(style).toContain("--hairline-edge: var(--sh-muted)");
    expect(style).toContain("--hairline-stroke: 1.25");
    expect(style).not.toMatch(/#[0-9a-f]{3,8}\b|oklch\(|rgba?\(/i);
  });

  it("destroys the figure on unmount and updates options in place", () => {
    act(() => root.render(<HairlineFigure name="riffle" label="a" />));
    act(() => root.render(<HairlineFigure name="riffle" label="b" intensity={0.5} />));
    expect(riffle).toHaveBeenCalledTimes(1);
    expect(update).toHaveBeenLastCalledWith({ intensity: 0.5, label: "b" });
    act(() => root.unmount());
    expect(destroy).toHaveBeenCalledTimes(1);
    root = createRoot(box);
  });

  it("hides decorative figures from assistive tech but never a focusable one", () => {
    act(() => root.render(<HairlineFigure name="drawer" label="x" decorative />));
    expect(box.querySelector("[data-hairline-figure=drawer]")?.getAttribute("aria-hidden")).toBe("true");
    act(() => root.render(<HairlineFigure name="riffle" label="x" decorative />));
    expect(box.querySelector("[data-hairline-figure=riffle]")?.hasAttribute("aria-hidden")).toBe(false);
  });

  it("rests under prefers-reduced-motion: no pointer response and out of the tab order", () => {
    reduce = true;
    act(() => root.render(<HairlineFigure name="riffle" label="x" />));
    const host = box.querySelector<HTMLElement>("[data-hairline-figure]");
    expect(host?.className).toContain("pointer-events-none");
    expect(host?.tabIndex).toBe(-1);
    expect(riffle.mock.calls[0][1]).not.toHaveProperty("play");
  });
});
