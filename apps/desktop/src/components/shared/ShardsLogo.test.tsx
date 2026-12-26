import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ShardsLogo } from "./ShardsLogo";

const fills = (html: string) => [...html.matchAll(/fill="([^"]+)"/g)].map((m) => m[1]);
const paths = (size: number) => [...renderToStaticMarkup(<ShardsLogo size={size} />).matchAll(/ d="([^"]+)"/g)].map((m) => m[1]);

describe("ShardsLogo", () => {
  it("is a decorative mark of four pieces, only the tasks piece in the accent", () => {
    const html = renderToStaticMarkup(<ShardsLogo />);
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain('viewBox="0 0 100 100"');
    expect(fills(html)).toEqual(["var(--sh-mark-1)", "var(--sh-mark-accent)", "var(--sh-mark-2)", "var(--sh-mark-3)"]);
  });

  it("uses the wider-gap paths at 24px and below", () => {
    expect(paths(20)).toEqual(paths(24));
    expect(paths(32)).not.toEqual(paths(24));
  });

  it("paints every piece in currentColor when mono", () => {
    expect(fills(renderToStaticMarkup(<ShardsLogo variant="mono" />))).toEqual(Array(4).fill("currentColor"));
  });
});
