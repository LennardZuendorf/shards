import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AGENT_GLYPHS } from "@/lib/identity";
import { Avatar } from "./Avatar";

const glyphOf = (id: string) => /<path d="([^"]+)"/.exec(renderToStaticMarkup(<Avatar id={id} kind="agent" />))?.[1];

describe("Avatar", () => {
  it("draws the same line-shard glyph for the same agent id", () => {
    expect(glyphOf("claude-code")).toBe(glyphOf("claude-code"));
    expect(AGENT_GLYPHS).toContain(glyphOf("claude-code"));
  });
  it("keeps the same agent colour across sizes and distinguishes the two Crew agents", () => {
    const color = (id: string, size: "xs" | "lg") =>
      /<svg[^>]+style="color:([^"]+)"/.exec(renderToStaticMarkup(<Avatar id={id} kind="agent" size={size} />))?.[1];
    const ops = color("product-ops-agent", "lg");
    expect(ops).toBeTruthy();
    expect(ops).toBe(color("product-ops-agent", "xs"));
    expect(ops).not.toBe(color("product-analytics-agent", "lg"));
  });
  it("uses all three glyphs across agents", () => {
    expect(new Set(Array.from({ length: 40 }, (_, i) => glyphOf(`agent-${i}`))).size).toBe(3);
  });
  it("renders an agent as an r6 tile with a 1.5 stroke glyph", () => {
    const html = renderToStaticMarkup(<Avatar id="ops-agent" kind="agent" />);
    expect(html).toContain('data-avatar="glyph"');
    expect(html).toContain("rounded-[6px]");
    expect(html).toContain("ring-[var(--sh-line-strong)]");
    expect(html).toContain('stroke-width="1.5"');
    expect(html).not.toContain("rounded-full");
  });
  it("shows a custom avatar as an object-cover image in the same tile", () => {
    const html = renderToStaticMarkup(<Avatar id="ops-agent" kind="agent" avatar="data:image/png;base64,AAAA" />);
    expect(html).toContain('data-avatar="custom"');
    expect(html).toContain('<img src="data:image/png;base64,AAAA"');
    expect(html).toContain("object-cover");
    expect(html).toContain("rounded-[6px]");
    expect(html).not.toContain("<path");
  });
  it("renders a person as a circle with initials, or their PNG in a circle", () => {
    const initials = renderToStaticMarkup(<Avatar id="maya" name="Maya Chen" kind="human" />);
    expect(initials).toContain("rounded-full");
    expect(initials).toContain(">MC<");
    const png = renderToStaticMarkup(<Avatar id="maya" kind="human" avatar="data:image/png;base64,AAAA" />);
    expect(png).toContain("rounded-full");
    expect(png).toContain("<img");
  });
  it("uses the configured colour on the glyph and outline of a neutral tile", () => {
    const html = renderToStaticMarkup(<Avatar id="ops-agent" kind="agent" color="teal" />);
    expect(html).not.toContain("background");
    expect(html).toContain("outline-color:var(--project-teal)");
    expect(html).toMatch(/<svg[^>]+style="color:var\(--project-teal\)"/);
    expect(html).not.toContain("bg-primary");
  });
});
