import { describe, expect, it } from "vitest";
import { PROJECT_ICONS } from "./shards-icons";
import { AGENT_GLYPHS, agentGlyph, projectShard, resolveProjectIcon } from "./identity";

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
    const first = new Map(ids.map(id => [id, projectShard(id)]));
    expect(ids.toReversed().map(id => [id, projectShard(id)])).toEqual(ids.toReversed().map(id => [id, first.get(id)]));
    expect(ids.every(id => PROJECT_ICONS.includes(projectShard(id)))).toBe(true);
  });
  it("spreads default shards across ids and honours a valid stored icon", () => {
    const used = new Set(Array.from({ length: 80 }, (_, i) => projectShard(`n-${i}`)));
    expect(used.size).toBeGreaterThan(4);
    expect(resolveProjectIcon("n-a", "split")).toBe("split");
    expect(resolveProjectIcon("n-a", "bogus")).toBe(projectShard("n-a"));
    expect(resolveProjectIcon("n-a", undefined)).toBe(projectShard("n-a"));
    expect(resolveProjectIcon("n-a", "constructor")).toBe(projectShard("n-a"));
  });
  it.each(["constructor", "toString", "__proto__"])("gives inherited property name %s a glyph", (id) => {
    expect(AGENT_GLYPHS).toContain(agentGlyph(id));
  });
});
