// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";
import { RecurList } from "./pickers";
import { DueChip } from "../shared/DueChip";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe("stored recurrence", () => {
  it("shows the complete rule and preserves it when changing the anchor", () => {
    const rule = "RRULE:FREQ=MONTHLY;BYMONTHDAY=1,-1";
    const onPick = vi.fn();
    const host = document.createElement("div");
    const root = createRoot(host);
    act(() => root.render(<RecurList recur={rule} recurFrom="due" onPick={onPick} />));
    expect(host.textContent).toContain("Every month on the 1st, last day");
    expect(onPick).not.toHaveBeenCalled();
    const toggle = [...host.querySelectorAll("button")].find((button) => button.textContent?.includes("Repeat after completion"));
    expect(toggle).toBeDefined();
    act(() => toggle?.click());
    expect(onPick).toHaveBeenCalledWith(rule, "completion");
    act(() => root.unmount());
  });

  it("shows the same complete description on due chips", () => {
    const host = document.createElement("div");
    const root = createRoot(host);
    act(() => root.render(<DueChip due="2026-12-20" recur="FREQ=YEARLY;BYMONTH=2,12;BYMONTHDAY=-1" recurFrom="completion" />));
    expect(host.querySelector("[title]")?.getAttribute("title")).toContain("Every year in February, December on the last day after completion");
    act(() => root.unmount());
  });
});
