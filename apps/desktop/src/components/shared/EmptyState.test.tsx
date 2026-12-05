import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { EmptyState, type EmptyArt } from "./EmptyState";

const ARTS: EmptyArt[] = ["tasks", "inbox", "today", "waiting", "completed", "agents", "notes", "memories", "scratch", "search", "filters", "project"];
const LABELS: Record<EmptyArt, string> = {
  tasks: "status: open",
  inbox: "project: -",
  today: "status: ready",
  waiting: "status: blocked",
  completed: "status: done",
  agents: "claimed_by: -",
  notes: "title: -",
  memories: "importance: -",
  scratch: "owner: -",
  search: "query: -",
  filters: "filter: -",
  project: "project: -",
};

describe("EmptyState art", () => {
  it.each(ARTS)("%s is decorative line art with a field label and no accent", (art) => {
    const html = renderToStaticMarkup(<EmptyState art={art} title="Nothing here" />);
    expect(html).toContain(`data-empty-art="${art}"`);
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain(`>${LABELS[art]}<`);
    expect(html).not.toMatch(/carnelian|animate-|<animate/);
    expect(html).not.toContain("fill=\"currentColor\"");
  });
});
