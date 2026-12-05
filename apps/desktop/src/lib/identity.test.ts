import { describe, expect, it } from "vitest";
import { AGENT_GLYPHS, agentGlyph, projectShape } from "./identity";

describe("identity presentation", () => {
  it("picks an agent glyph by a stable hash of the id", () => {
    expect(agentGlyph("claude-code")).toBe(agentGlyph("claude-code"));
    expect(AGENT_GLYPHS).toContain(agentGlyph("new-agent"));
  });
  it("uses all three glyphs across ids", () => {
    const used = new Set(Array.from({ length: 40 }, (_, i) => agentGlyph(`agent-${i}`)));
    expect(used.size).toBe(3);
  });
  it("keeps project shapes stable across ordering and Unicode ids", () => {
    const ids = ["n-launch", "n-home", "n-åäö", "n-東京"];
    const first = new Map(ids.map(id => [id, projectShape(id)]));
    expect(ids.toReversed().map(id => [id, projectShape(id)])).toEqual(ids.toReversed().map(id => [id, first.get(id)]));
    expect(ids.every(id => ["diamond", "square", "ring", "triangle"].includes(projectShape(id)))).toBe(true);
  });
  it.each(["constructor", "toString", "__proto__"])("gives inherited property name %s a glyph", (id) => {
    expect(AGENT_GLYPHS).toContain(agentGlyph(id));
  });
});
