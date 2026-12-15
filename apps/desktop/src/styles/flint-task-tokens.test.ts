import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync(new URL("./flint.css", import.meta.url), "utf8");

const token = (name: string) => new RegExp(`${name}:\\s*([^;]+);`).exec(css)?.[1]?.trim();

describe("ttv/17 task surface tokens", () => {
  it("pins the v2 mock rhythm", () => {
    expect(token("--task-row-h")).toBe("48px");
    expect(token("--task-row-h-compact")).toBe("36px");
    expect(token("--task-row-inset")).toBe("24px");
    expect(token("--task-cell-px")).toBe("12px");
    expect(token("--task-cell-px-compact")).toBe("10px");
    expect(token("--task-head-h")).toBe("40px");
    expect(token("--task-gh1-h")).toBe("48px");
    expect(token("--task-gh1-pill-h")).toBe("36px");
    expect(token("--task-gh2-h")).toBe("38px");
    expect(token("--task-query-h")).toBe("44px");
    expect(token("--task-popover-pad")).toBe("16px");
  });

  it("widens the page gutter to 32px from the sm breakpoint", () => {
    expect(token("--task-gutter")).toBe("16px");
    expect(css).toMatch(/@media \(min-width: 40rem\)\s*\{\s*:root, \.dark \{ --task-gutter: 32px; \}/);
  });

  it("keeps neutral hover distinct from warm task selection", () => {
    expect(token("--task-row-hover")).toBe("color-mix(in oklch, var(--sh-raise) 55%, var(--sh-card))");
    expect(token("--task-row-selected")).toBe("var(--sh-task-selected)");
    expect(token("--sh-task-selected")).toBe("#E2DDD4");
    expect(css).toMatch(/\.dark\s*\{[^}]*--sh-task-selected:\s*#26231F;/s);
    expect(token("--sidebar-accent")).toBe("var(--sh-selection)");
    expect(token("--due-overdue")).toBe("var(--sh-carnelian)");
    expect(token("--success")).toBe("var(--sh-complete)");
    expect(token("--status-done")).toBe("var(--sh-complete)");
  });

  it("keeps the shared hover token that other surfaces consume", () => {
    expect(token("--row-hover")).toBe("var(--sh-raise)");
    expect(token("--task-row-height")).toBe("var(--task-row-h)");
  });

  it("narrows table cell padding in compact density", () => {
    expect(css).toContain('[data-task-table][data-density="compact"] { --task-cell-px: var(--task-cell-px-compact); }');
  });
});
