/// <reference types="node" />
/** Verify every text pair and control boundary against every surface, in both modes. Tokens may be hex or oklch. */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
type Rgb = [number, number, number];
const entry = new URL("../index.css", import.meta.url);
function cssSource(url: URL): string {
  return readFileSync(url, "utf8").replace(/@import "(\.\/[^";]+)";/g, (_all, relative: string) => cssSource(new URL(relative, url)));
}
const css = cssSource(entry).replace(/\/\*[\s\S]*?\*\//g, "");
function palette(dark: boolean) {
  const active = new Set([":root", ...(dark ? [".dark"] : [])]);
  const vars = new Map<string, string>();
  for (const block of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (!block[1].trim().split(/,\s*/).some((selector) => active.has(selector.trim()))) continue;
    for (const pair of block[2].matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) vars.set(pair[1], pair[2].trim());
  }
  function resolve(key: string, depth = 0): string {
    if (depth > 12) throw new Error(`Token alias cycle: ${key}`);
    const value = vars.get(key);
    if (!value) throw new Error(`Missing token ${key} in ${dark ? "dark" : "light"}`);
    const alias = /^var\((--[\w-]+)\)$/.exec(value);
    return alias ? resolve(alias[1], depth + 1) : value;
  }
  return resolve;
}
function oklchToSrgb(L: number, C: number, H: number): Rgb {
  const a = C * Math.cos((H * Math.PI) / 180);
  const b = C * Math.sin((H * Math.PI) / 180);
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const lin: Rgb = [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
  return lin.map((x) => {
    const c = Math.min(Math.max(x, 0), 1);
    return c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055;
  }) as Rgb;
}

function luminance([r, g, b]: Rgb): number {
  const lin = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}


function toRgb(value: string, token: string): Rgb {
  const hex = /^#([0-9a-f]{6})$/i.exec(value);
  if (hex) return [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16) / 255) as Rgb;
  const match = /^oklch\(\s*([\d.]+)\s+([\d.]+)\s+([\d.]+)\s*\)$/.exec(value);
  if (!match) throw new Error(`Expected opaque hex or oklch token: ${token}=${value}`);
  return oklchToSrgb(Number(match[1]), Number(match[2]), Number(match[3]));
}

function contrast(resolve: (key: string) => string, a: string, b: string) {
  const light = (token: string) => luminance(toRgb(resolve(`--${token}`), token));
  const x = light(a), y = light(b);
  return (Math.max(x,y) + 0.05) / (Math.min(x,y) + 0.05);
}
it("uses WCAG reference luminance", () => {
  expect(luminance(oklchToSrgb(1, 0, 0))).toBeCloseTo(1, 3);
  expect(luminance(oklchToSrgb(0, 0, 0))).toBeCloseTo(0, 3);
  expect(luminance(toRgb("#FFFFFF", "white"))).toBeCloseTo(1, 5);
});
const SURFACES = ["sh-card", "sh-tray", "sh-raise", "sh-sheet", "sh-frame", "sh-selection", "task-row-selected"];
// Every text colour that can sit on a surface. Carnelian is the one accent; the aliases resolve to it.
const TEXT = ["foreground", "muted-foreground", "sh-carnelian", "due-overdue", "status-awaiting", "warning", "danger", "destructive", "status-error", "sh-selection-fg", "sh-tone", "sh-complete", "success", "status-done"];
for (const dark of [false, true]) {
  describe(dark ? "dark" : "light", () => {
    const resolve = palette(dark);
    for (const surface of SURFACES) {
      for (const text of TEXT) {
        it(`${text} is readable on ${surface} (>= 4.5:1)`, () => expect(contrast(resolve, text, surface)).toBeGreaterThanOrEqual(4.5));
      }
      it(`focus ring and input boundary are visible on ${surface} (>= 3:1)`, () => {
        expect(contrast(resolve, "ring", surface)).toBeGreaterThanOrEqual(3);
        expect(contrast(resolve, "input", surface)).toBeGreaterThanOrEqual(3);
      });
    }
    it("keeps the completion check readable on its fill", () => {
      expect(contrast(resolve, "sh-on-complete", "sh-complete")).toBeGreaterThanOrEqual(3);
    });
    it("keeps primary buttons readable", () => {
      expect(contrast(resolve, "primary-foreground", "primary")).toBeGreaterThanOrEqual(4.5);
    });
    it("draws the needs-you outline chip: carnelian text and outline on a transparent fill over the card", () => {
      expect(resolve("--sh-carnelian-bg")).toBe("transparent");
      expect(contrast(resolve, "sh-carnelian", "sh-card")).toBeGreaterThanOrEqual(4.5);
    });
    it("keeps the line-strong ring a decorative hairline distinct from every surface", () => {
      // line-strong outlines selected rows and chips beside text and icons; it is never the only
      // control boundary (input is, at >= 3:1), so it only has to be distinguishable.
      for (const surface of SURFACES) expect(contrast(resolve, "sh-line-strong", surface)).toBeGreaterThan(1.1);
    });
    it("keeps danger the same colour as carnelian", () => {
      expect(resolve("--danger")).toBe(resolve("--sh-carnelian"));
    });
  });
}

describe("skeleton visibility", () => {
  for (const dark of [false, true]) it(dark ? "dark" : "light", () => {
    const resolve = palette(dark);
    for (const surface of ["sh-card", "sh-tray", "sh-frame", "sh-sheet"])
      expect(contrast(resolve, "sh-skeleton", surface), surface).toBeGreaterThanOrEqual(1.25);
    // animate-pulse drops to 50% opacity: the trough must still beat the old dark block (1.12:1).
    const card = toRgb(resolve("--sh-card"), "--sh-card");
    const bar = toRgb(resolve("--sh-skeleton"), "--sh-skeleton");
    const mid = card.map((c, i) => (c + bar[i]) / 2) as Rgb;
    const [hi, lo] = [luminance(mid), luminance(card)].sort((a, b) => b - a);
    expect((hi + 0.05) / (lo + 0.05)).toBeGreaterThanOrEqual(1.12);
  });
  it("is what Skeleton paints", () => {
    expect(readFileSync(new URL("../components/ui/skeleton.tsx", import.meta.url), "utf8")).toContain("bg-(--sh-skeleton)");
  });
});
