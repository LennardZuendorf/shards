import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { EmptyState } from "./EmptyState";

describe("EmptyState", () => {
  it("shows factual text and the next action without an illustrated card", () => {
    const html = renderToStaticMarkup(
      <EmptyState title="No scratchpads yet" description="Keep working notes here." action={<button>Add scratchpad</button>} />,
    );
    expect(html).toContain("No scratchpads yet");
    expect(html).toContain("Keep working notes here.");
    expect(html).toContain("<button>Add scratchpad</button>");
    expect(html).not.toMatch(/<svg|<img|data-empty-art/);
  });
});
