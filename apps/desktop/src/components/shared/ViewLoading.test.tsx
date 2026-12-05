// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const conn = vi.hoisted(() => ({ value: "live" as string }));
vi.mock("@/lib/query", () => ({ useConnection: () => conn.value }));
const fig = vi.hoisted(() => vi.fn((_el: HTMLElement, _o?: unknown) => ({ destroy: () => {}, update: () => {} })));
vi.mock("../hairline/figures", () => ({ stack: fig, dish: fig }));

import { ViewLoading } from "./ViewLoading";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let box: HTMLDivElement;

beforeAll(async () => {
  await import("./LoadingCard");
});
beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }));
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

async function wait() {
  await act(async () => {
    vi.advanceTimersByTime(400);
    await vi.dynamicImportSettled();
  });
}

describe("ViewLoading", () => {
  it("shows the view's own figure and operation once the host is live", async () => {
    conn.value = "live";
    act(() => root.render(<ViewLoading figure="stack" label="Loading memories" caption="reading memories/" />));
    await wait();
    expect(box.querySelector("[data-loading-figure]")?.getAttribute("data-loading-figure")).toBe("stack");
    expect(box.querySelector("[data-loading-caption]")?.textContent).toBe("reading memories/");
  });

  it("shows the dish while the host connection is still being made", async () => {
    conn.value = "connecting";
    act(() => root.render(<ViewLoading figure="stack" label="Loading memories" caption="reading memories/" />));
    await wait();
    expect(box.querySelector("[data-loading-figure]")?.getAttribute("data-loading-figure")).toBe("dish");
    expect(box.querySelector("[data-loading-caption]")?.textContent).toBe("host: connecting");
  });
});
