import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

const boot = readFileSync(new URL("../../public/theme-boot.js", import.meta.url), "utf8");

function firstPaint(values: Record<string, string>, systemDark = false, blocked = false) {
  const classes = new Set<string>();
  const attributes = new Map<string, string>();
  const root = {
    classList: { add: (v: string) => classes.add(v), toggle: (v: string, on: boolean) => on ? classes.add(v) : classes.delete(v) },
    setAttribute: (k: string, v: string) => attributes.set(k, v),
    removeAttribute: (k: string) => attributes.delete(k),
    style: { colorScheme: "" },
  };
  runInNewContext(boot, {
    document: { documentElement: root },
    window: { matchMedia: () => ({ matches: systemDark }) },
    localStorage: {
      getItem: (key: string) => { if (blocked) throw new Error("blocked"); return values[key] ?? null; },
      removeItem: (key: string) => { if (blocked) throw new Error("blocked"); delete values[key]; },
    },
  });
  return { dark: classes.has("dark"), attributes: [...attributes.keys()], scheme: root.style.colorScheme };
}

describe("appearance before first paint", () => {
  for (const mode of ["light", "dark"]) {
    it(`restores ${mode} without depending on system appearance`, () => {
      expect(firstPaint({ "shards-theme": mode }, mode === "light")).toEqual({ dark: mode === "dark", attributes: [], scheme: mode });
    });
  }
  it("follows the operating system in system mode", () => {
    expect(firstPaint({}, true)).toEqual({ dark: true, attributes: [], scheme: "dark" });
    expect(firstPaint({ "shards-theme": "system" }, false)).toEqual({ dark: false, attributes: [], scheme: "light" });
  });
  it("ignores and clears a stored retired stone", () => {
    const stored = { "shards-stone": "jade", "shards-theme": "dark" };
    expect(firstPaint(stored, false)).toEqual({ dark: true, attributes: [], scheme: "dark" });
    expect(stored).toEqual({ "shards-theme": "dark" });
  });
  it("rejects malformed theme values and handles denied storage", () => {
    expect(firstPaint({ "shards-theme": "invalid" }, true)).toEqual({ dark: true, attributes: [], scheme: "dark" });
    expect(firstPaint({}, false, true)).toEqual({ dark: false, attributes: [], scheme: "light" });
  });
});
