import { describe, expect, it } from "vitest";
import { groupCollapseKey, isGroupCollapsed, isParentCollapsed, PARENT_COLLAPSE_KEY, setGroupCollapsed, setParentCollapsed, toggleGroupCollapsed, toggleParentCollapsed } from "./collapse";

describe("ttv/7 collapse sets", () => {
  const plain = { key: "s:Doing", title: "Doing" };
  const shut = { key: "others", title: "Agents", defaultCollapsed: true };
  const headerless = { key: "s:", title: undefined };

  it("keeps the persisted keys", () => {
    expect(groupCollapseKey("project:p1")).toBe("shards.collapsed.project:p1");
    expect(PARENT_COLLAPSE_KEY).toBe("shards.collapsed.parents");
  });

  it("stores a toggle away from the default (inverted for defaultCollapsed)", () => {
    const empty: ReadonlySet<string> = new Set();
    expect(isGroupCollapsed(plain, empty)).toBe(false);
    expect(isGroupCollapsed(shut, empty)).toBe(true);
    const a = toggleGroupCollapsed(empty, plain);
    expect([...a]).toEqual(["s:Doing"]);
    expect(isGroupCollapsed(plain, a)).toBe(true);
    const b = toggleGroupCollapsed(empty, shut);
    expect([...b]).toEqual(["others"]);
    expect(isGroupCollapsed(shut, b)).toBe(false);
    expect(toggleGroupCollapsed(b, shut).size).toBe(0);
  });

  it("returns a new set and never mutates; a no-op returns the same set", () => {
    const empty: ReadonlySet<string> = new Set();
    const a = setGroupCollapsed(empty, plain, true);
    expect(a).not.toBe(empty);
    expect(empty.size).toBe(0);
    expect(setGroupCollapsed(a, plain, true)).toBe(a);
    expect(setGroupCollapsed(empty, shut, true)).toBe(empty);
  });

  it("never collapses a headerless or non-collapsible group", () => {
    const empty: ReadonlySet<string> = new Set();
    expect(toggleGroupCollapsed(empty, headerless)).toBe(empty);
    expect(toggleGroupCollapsed(empty, { ...plain, collapsible: false })).toBe(empty);
    expect(isGroupCollapsed(headerless, new Set(["s:"]))).toBe(false);
  });

  it("toggles parents by task id", () => {
    const empty: ReadonlySet<string> = new Set();
    const a = toggleParentCollapsed(empty, "t1");
    expect(isParentCollapsed("t1", a)).toBe(true);
    expect(isParentCollapsed("t1", toggleParentCollapsed(a, "t1"))).toBe(false);
    expect(setParentCollapsed(a, "t1", true)).toBe(a);
    expect(setParentCollapsed(a, "t2", false)).toBe(a);
  });
});
