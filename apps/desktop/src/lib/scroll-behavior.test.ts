/// <reference types="node" />
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import { scrollBehavior } from "./scroll-behavior";

const SRC = fileURLToPath(new URL("..", import.meta.url));
const motion = (reduce: boolean) => vi.stubGlobal("window", { matchMedia: (query: string) => ({ matches: reduce && query === "(prefers-reduced-motion: reduce)" }) });

describe("reduced motion", () => {
  afterEach(() => { vi.unstubAllGlobals(); });
  it("scrolls smoothly by default and jumps under reduced motion", () => {
    motion(false);
    expect(scrollBehavior()).toBe("smooth");
    motion(true);
    expect(scrollBehavior()).toBe("auto");
  });
  it("has no hard-coded smooth scroll", () => {
    const hits = (readdirSync(SRC, { recursive: true }) as string[])
      .filter((f) => /\.tsx?$/.test(f) && !/\.test\./.test(f))
      .filter((f) => /behavior:\s*["']smooth["']/.test(readFileSync(join(SRC, f), "utf8")));
    expect(hits).toEqual([]);
  });
  it("runs each CSS animation once instead of looping it very fast", () => {
    const block = /@media \(prefers-reduced-motion: reduce\) \{\s*\*,[\s\S]*?\}/.exec(readFileSync(join(SRC, "index.css"), "utf8"))?.[0] ?? "";
    expect(block).toContain("animation-iteration-count: 1 !important;");
  });
});
