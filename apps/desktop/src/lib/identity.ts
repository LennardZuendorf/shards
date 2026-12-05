import { hashString } from "./color";

const SHAPES = ["diamond", "square", "ring", "triangle"] as const;
/** The three line-shard glyph paths (24 grid, stroke 1.5): an agent gets one by a stable hash of its id. */
export const AGENT_GLYPHS = [
  "M15 3.5 19.5 19 5 20.5 8 9.5Z",
  "M6 20.5 9.5 3.5 18.5 9 14 17Z",
  "M4 14 11 4.5 20 10 16.5 19.5 7 19.5Z",
] as const;
export function agentGlyphIndex(id: string): number { return hashString(id) % AGENT_GLYPHS.length; }
export function agentGlyph(id: string): string { return AGENT_GLYPHS[agentGlyphIndex(id)]; }
export function projectShape(id: string) { return SHAPES[hashString(id) % SHAPES.length]; }
