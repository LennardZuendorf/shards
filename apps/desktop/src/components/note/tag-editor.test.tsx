import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { TagEditor } from "./TagEditor";

describe("TagEditor", () => {
  it("names the add button when it shows only the icon", () => {
    expect(renderToStaticMarkup(<TagEditor value={["a11y"]} onChange={() => {}} />)).toContain('aria-label="Add tag"');
  });
});
