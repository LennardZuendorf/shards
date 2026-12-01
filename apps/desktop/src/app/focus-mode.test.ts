import { describe, expect, it } from "vitest";
import { canFocus, createFocusModeStore } from "./focus-mode";

describe("Focus mode eligibility", () => {
  it("refuses every entry without a current eligible task view", () => {
    const s = createFocusModeStore();
    s.set(true); expect(s.getSnapshot()).toBe(false);
    s.registerView("/project/a", false);
    s.toggle(); expect(s.getSnapshot()).toBe(false);
    expect(canFocus("project", "board")).toBe(false);
    expect(canFocus("notes", "list")).toBe(false);
    expect(canFocus("today", "list")).toBe(true);
  });
  it("exits for destination changes and boards without changing other preferences", () => {
    const s = createFocusModeStore();
    s.registerView("/project/a", true); s.toggle();
    expect(s.getSnapshot()).toBe(true);
    s.registerView("/project/b", true);
    expect(s.getSnapshot()).toBe(false);
    s.toggle(); s.registerView("/project/b", false);
    expect(s.getSnapshot()).toBe(false);
  });
  it("ignores cleanup from a replaced registration", () => {
    const s = createFocusModeStore();
    const old = s.registerView("/today", true);
    const current = s.registerView("/project/a", true);
    old(); s.toggle(); expect(s.getSnapshot()).toBe(true);
    current(); expect(s.getSnapshot()).toBe(false);
    s.toggle(); expect(s.getSnapshot()).toBe(false);
  });
});

describe("ttv/16 Focus eligibility per layout", () => {
  it("refuses the table and board layouts on every task route", () => {
    for (const route of ["inbox", "today", "upcoming", "project", "label"] as const) {
      expect(canFocus(route, "list")).toBe(true);
      expect(canFocus(route, "table")).toBe(false);
      expect(canFocus(route, "board")).toBe(false);
    }
  });
});
