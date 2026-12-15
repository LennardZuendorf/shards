import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { PageHeader } from "./PageHeader";
import { PAGE_WIDTH } from "./page-width";

describe("page header", () => {
  it("keeps long titles readable and actions able to wrap", () => {
    const html = renderToStaticMarkup(<PageHeader title="A long project title that must remain readable" actions={<button>Display</button>} />);
    expect(html.match(/<h1/g)).toHaveLength(1);
    expect(html).toContain("break-words");
    expect(html).not.toContain("truncate");
    expect(html).toContain("flex-wrap");
  });

  it("allows subtitle text to wrap", () => {
    const html = renderToStaticMarkup(<PageHeader title="Settings" subtitle={<span>A long explanatory subtitle</span>} />);
    expect(html).not.toContain("whitespace-nowrap");
  });

  it("uses the shared responsive gutter for reading and wide pages", () => {
    expect(PAGE_WIDTH.list).toContain("px-(--task-gutter)");
    expect(PAGE_WIDTH.wide).toContain("px-(--task-gutter)");
  });
});
