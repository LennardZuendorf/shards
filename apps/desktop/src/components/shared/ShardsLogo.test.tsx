import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ShardsLogo } from "./ShardsLogo";

describe("ShardsLogo", () => {
  it("is decorative and carries the carnelian flake", () => {
    const html = renderToStaticMarkup(<ShardsLogo />);
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain("fill-carnelian stroke-carnelian");
    expect(html).toContain('viewBox="0 -4 108 108"');
  });

  it("line variant has an unfilled body with scaled stroke", () => {
    const html = renderToStaticMarkup(<ShardsLogo size={36} />);
    expect(html).toContain('fill="none"');
    expect(html).toContain('stroke-width="4.5"');
  });

  it("solid variant fills the body with fixed strokes", () => {
    const html = renderToStaticMarkup(<ShardsLogo variant="solid" size={20} />);
    expect(html).toContain('fill="currentColor"');
    expect(html).toContain('stroke-width="7"');
    expect(html).toContain('stroke-width="4"');
    expect(html).not.toContain('fill="none"');
  });
});
