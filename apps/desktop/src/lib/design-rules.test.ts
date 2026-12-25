import { describe, expect, it } from "vitest";
const files = import.meta.glob(["../components/{task,agent}/**/*.tsx", "!../**/*.test.tsx"], { query: "?raw", import: "default", eager: true }) as Record<string, string>;
describe("design rules on task and agent surfaces", () => {
  it.each(Object.entries(files))("%s", (_path, src) => {
    expect(src).not.toMatch(/text-\[(\d|1[01])(\.\d+)?px\]/);
    expect(src).not.toMatch(/\bshadow-(xs|sm|md|lg|xl)\b/);
  });
});
