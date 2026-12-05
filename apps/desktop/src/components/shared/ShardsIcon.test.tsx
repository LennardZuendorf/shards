import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { SHARDS_ICONS, type ShardsIconName } from "@/lib/shards-icons";
import { ShardsIcon } from "./ShardsIcon";

const names = Object.keys(SHARDS_ICONS) as ShardsIconName[];

describe("ShardsIcon", () => {
  it("has the 28 brand icons and renders each", () => {
    expect(names).toHaveLength(28);
    for (const name of names) {
      const html = renderToStaticMarkup(<ShardsIcon name={name} />);
      expect(html).toContain(`data-icon="${name}"`);
      expect(html).toMatch(/<(circle|rect|path)/);
    }
  });

  it("uses a 24 grid with 1.5 round strokes", () => {
    const html = renderToStaticMarkup(<ShardsIcon name="task" size={20} />);
    expect(html).toContain('viewBox="0 0 24 24"');
    expect(html).toContain('stroke-width="1.5"');
    expect(html).toContain('stroke-linecap="round"');
    expect(html).toContain('stroke-linejoin="round"');
    expect(html).toContain('fill="none"');
    expect(html).toContain('width="20"');
  });

  it("only claim has a carnelian accent part", () => {
    const withAccent = names.filter((n) => renderToStaticMarkup(<ShardsIcon name={n} />).includes("stroke-carnelian"));
    expect(withAccent).toEqual(["claim"]);
  });

  it("is decorative by default and role=img with a label", () => {
    expect(renderToStaticMarkup(<ShardsIcon name="add" />)).toContain('aria-hidden="true"');
    const labelled = renderToStaticMarkup(<ShardsIcon name="add" aria-label="Add" />);
    expect(labelled).toContain('role="img"');
    expect(labelled).toContain('aria-label="Add"');
    expect(labelled).not.toContain("aria-hidden");
  });
});
