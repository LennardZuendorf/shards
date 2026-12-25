// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { clearUnsaved, hasUnsaved, resetUnsaved, restoreUnsaved, setUnsaved, startUnsavedSync, subscribeUnsaved, useUnsaved } from "./unsaved";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function Probe({ k, dirty, retained }: { k: string; dirty: boolean; retained?: boolean }) {
  useUnsaved(k, dirty, { retained });
  return null;
}
const mount = (node: React.ReactNode) => {
  const root = createRoot(document.createElement("div"));
  act(() => root.render(node));
  return { render: (next: React.ReactNode) => act(() => root.render(next)), unmount: () => act(() => root.unmount()) };
};

afterEach(resetUnsaved);

describe("unsaved registry", () => {
  it("reports flips only", () => {
    const listener = vi.fn();
    const off = subscribeUnsaved(listener);
    setUnsaved("a", true);
    setUnsaved("b", true);
    setUnsaved("a", false);
    expect(listener).toHaveBeenCalledTimes(1);
    expect(hasUnsaved()).toBe(true);
    setUnsaved("b", false);
    expect(listener).toHaveBeenCalledTimes(2);
    expect(hasUnsaved()).toBe(false);
    off();
  });

  it("a mount-scoped flag clears on unmount", () => {
    const one = mount(<Probe k="q" dirty />);
    one.unmount();
    expect(hasUnsaved()).toBe(false);
    const a = mount(<Probe k="q" dirty />);
    const b = mount(<Probe k="q" dirty />);
    a.unmount();
    expect(hasUnsaved()).toBe(true);
    b.unmount();
  });

  it("a retained flag survives unmount and a later clean mount clears it", () => {
    mount(<Probe k="t:1" dirty retained />).unmount();
    expect(hasUnsaved()).toBe(true);
    const again = mount(<Probe k="t:1" dirty={false} retained />);
    expect(hasUnsaved()).toBe(false);
    again.unmount();
  });

  it("clearing a prefix drops only that item", () => {
    for (const key of ["task:1:title", "task:1:comment", "task:12:title"]) setUnsaved(key, true);
    clearUnsaved("task:1:");
    expect(hasUnsaved()).toBe(true);
    clearUnsaved("task:12:");
    expect(hasUnsaved()).toBe(false);
  });

  it("sync sends the initial value and each flip", () => {
    const send = vi.fn();
    const off = startUnsavedSync(send);
    setUnsaved("a", true);
    setUnsaved("a", false);
    expect(send.mock.calls).toEqual([[false], [true], [false]]);
    off();
  });

  it("a flag dropped after its item was cleared does not come back on restore", () => {
    setUnsaved("task:1:title", true);
    clearUnsaved("task:1:");
    setUnsaved("task:1:title", false);
    restoreUnsaved("task:1:");
    expect(hasUnsaved()).toBe(false);
  });
});
