/// <reference types="node" />
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const SRC = fileURLToPath(new URL("..", import.meta.url));
const files = (readdirSync(SRC, { recursive: true }) as string[]).filter((f) => f.endsWith(".tsx") && !f.endsWith(".test.tsx"));

describe("placeholder contrast", () => {
  it("never dims a placeholder", () => {
    expect(files.filter((f) => /placeholder:text-[\w-]+\/\d/.test(readFileSync(join(SRC, f), "utf8")))).toEqual([]);
  });
  it("defaults every placeholder to the muted text colour", () => {
    expect(readFileSync(join(SRC, "index.css"), "utf8")).toMatch(/::placeholder\s*\{\s*color:\s*var\(--muted-foreground\);/);
  });
});
