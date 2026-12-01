import { describe, expect, it } from "vitest";
import { isCollapsible, isGroupCollapsed, storedForCollapsed } from "./group-def";

describe("ttv/3 group definition", () => {
  it("collapsible defaults to having a title and honours an explicit flag", () => {
    expect(isCollapsible({ title: "Overdue" })).toBe(true);
    expect(isCollapsible({})).toBe(false);
    expect(isCollapsible({ title: "" })).toBe(false);
    expect(isCollapsible({ title: "Later", collapsible: false })).toBe(false);
    expect(isCollapsible({ collapsible: true })).toBe(true);
  });

  it("the stored set records a toggle away from the default", () => {
    const open = { key: "g", title: "G" };
    const closed = { key: "g", title: "G", defaultCollapsed: true };
    expect(isGroupCollapsed(open, new Set())).toBe(false);
    expect(isGroupCollapsed(open, new Set(["g"]))).toBe(true);
    expect(isGroupCollapsed(closed, new Set())).toBe(true);
    expect(isGroupCollapsed(closed, new Set(["g"]))).toBe(false);
    expect(isGroupCollapsed({ key: "g", defaultCollapsed: true }, new Set())).toBe(false);
    expect(isGroupCollapsed({ key: "g", defaultCollapsed: true }, new Set(["g"]))).toBe(false);
  });

  it("storedForCollapsed inverts the default", () => {
    expect(storedForCollapsed({}, true)).toBe(true);
    expect(storedForCollapsed({}, false)).toBe(false);
    expect(storedForCollapsed({ defaultCollapsed: true }, true)).toBe(false);
    expect(storedForCollapsed({ defaultCollapsed: true }, false)).toBe(true);
  });
});
