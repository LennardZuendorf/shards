// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SlidingNumber } from "./sliding-number";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
});

describe("SlidingNumber", () => {
  it("steps digits by layout height, not by the transformed box", async () => {
    vi.stubGlobal("ResizeObserver", class {
      cb: () => void;
      constructor(cb: () => void) { this.cb = cb; }
      observe() { this.cb(); }
      unobserve() {}
      disconnect() {}
    });
    vi.stubGlobal("IntersectionObserver", class {
      observe() {}
      unobserve() {}
      disconnect() {}
    });
    // Mid-animation: the painted box is 6.4px tall while the layout box is 12px.
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 6, 6.4));
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(12);
    const host = document.body.appendChild(document.createElement("div"));
    const root = createRoot(host);
    await act(async () => root.render(<SlidingNumber number={5} fromNumber={5} initiallyStable />));
    const digit = (n: string) => [...host.querySelectorAll<HTMLElement>('[data-slot="sliding-number-display"]')].find((el) => el.textContent === n)!;
    await vi.waitFor(() => expect(digit("6").style.transform).toBe("translateY(12px)"));
    act(() => root.unmount());
  });
});
