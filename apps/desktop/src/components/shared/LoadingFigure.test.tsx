// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const { destroy, slow } = vi.hoisted(() => {
  const destroy = vi.fn();
  return { destroy, slow: vi.fn((_el: HTMLElement, _o?: unknown) => ({ destroy, update: vi.fn() })) };
});
vi.mock("../hairline/figures", () => ({ slow, dish: slow, plug: slow }));

import { LoadingFigure } from "./LoadingFigure";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let box: HTMLDivElement;
let reduce = false;

const props = { figure: "slow", label: "Loading tasks", caption: "reading tasks/" } as const;

async function tick(ms: number) {
  await act(async () => {
    vi.advanceTimersByTime(ms);
    await vi.dynamicImportSettled();
  });
}

// The card is a lazy chunk; warm it so the fake-timer ticks below only measure the delay.
beforeAll(async () => {
  await import("./LoadingCard");
});

beforeEach(() => {
  reduce = false;
  vi.useFakeTimers();
  vi.stubGlobal("matchMedia", (q: string) => ({ matches: reduce && q.includes("reduce"), addEventListener: () => {}, removeEventListener: () => {} }));
  box = document.createElement("div");
  document.body.append(box);
  root = createRoot(box);
});
afterEach(() => {
  act(() => root.unmount());
  box.remove();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("LoadingFigure", () => {
  it("shows only the fallback for the first 400 ms, then the figure with its mono caption", async () => {
    act(() => root.render(<LoadingFigure {...props} fallback={<p data-testid="skeleton">rows</p>} />));
    await tick(399);
    expect(box.querySelector("[data-testid=skeleton]")).not.toBeNull();
    expect(slow).not.toHaveBeenCalled();
    expect(box.querySelector("[role=status]")).toBeNull();
    await tick(1);
    expect(slow).toHaveBeenCalledTimes(1);
    expect(box.querySelector("[data-testid=skeleton]")).toBeNull();
    expect(box.querySelector("[data-loading-caption]")?.textContent).toBe("reading tasks/");
    expect(box.querySelector("[data-loading-caption]")?.className).toContain("font-mono");
  });

  it("never flashes: a load that finishes before the delay mounts no figure", async () => {
    act(() => root.render(<LoadingFigure {...props} />));
    await tick(300);
    act(() => root.render(<p>done</p>));
    await tick(500);
    expect(slow).not.toHaveBeenCalled();
  });

  it("loops via play only while pending, and stops by unmounting", async () => {
    act(() => root.render(<LoadingFigure {...props} />));
    await tick(400);
    expect(slow.mock.calls[0][1]).toMatchObject({ play: true, intensity: 0.35, label: "Loading tasks" });
    act(() => root.render(<p>done</p>));
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("draws at rest when not pending (offline)", async () => {
    act(() => root.render(<LoadingFigure {...props} pending={false} delay={0} />));
    await tick(0);
    expect(slow.mock.calls[0][1]).toMatchObject({ play: false });
  });

  it("is static under prefers-reduced-motion", async () => {
    reduce = true;
    act(() => root.render(<LoadingFigure {...props} />));
    await tick(400);
    expect(slow.mock.calls[0][1]).toMatchObject({ play: false });
  });

  it("is a status region with a name, and the figure is hidden from assistive tech", async () => {
    act(() => root.render(<LoadingFigure {...props} />));
    await tick(400);
    const status = box.querySelector("[role=status]");
    expect(status?.getAttribute("aria-label")).toBe("Loading tasks");
    expect(box.querySelector("[data-hairline-figure]")?.getAttribute("aria-hidden")).toBe("true");
  });

  it("uses no carnelian and no colour literals", async () => {
    act(() => root.render(<LoadingFigure {...props} />));
    await tick(400);
    const html = box.innerHTML;
    expect(html).not.toMatch(/carnelian|accent|destructive|#[0-9a-f]{3,8}\b|oklch\(|rgba?\(/i);
    expect(html).not.toMatch(/animate-spin/);
  });
});
