import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Task } from "@/lib/types";
import { SyncBadge } from "./SyncBadge";

const task = (over: Partial<Task>) => over as Task;
const html = (t: Partial<Task>, variant?: "chip" | "detail") => renderToStaticMarkup(<SyncBadge task={task(t)} variant={variant} />);

describe("SyncBadge", () => {
  it("renders nothing for a local task and for a row without source", () => {
    expect(html({ source: "local", sync_state: null })).toBe("");
    expect(html({})).toBe("");
  });

  it("shows the source as text, with the full sentence for assistive tech and as a tooltip", () => {
    const out = html({ source: "todoist", sync_state: "synced" });
    expect(out).toContain(">Todoist<");
    expect(out).toContain('data-sync-state="synced"');
    expect(out).toContain('title="Todoist, two-way. In sync with Todoist."');
    expect(out).toContain('class="sr-only"');
  });

  it("names a read-only task", () => {
    expect(html({ source: "todoist_readonly", sync_state: "synced" })).toContain("Todoist · read-only");
  });

  it.each([
    ["pending", "Todoist · pending", "text-status-working"],
    ["diverged", "Todoist · edited here", "text-warning"],
    ["conflict", "Todoist · conflict", "text-destructive"],
    ["unknown", "Todoist · unknown", "text-warning"],
  ] as const)("%s reads %s and is not colour alone", (state, label, tone) => {
    const out = html({ source: "todoist", sync_state: state });
    expect(out).toContain(label);
    expect(out).toContain(tone);
  });

  it("keeps the icon out of the accessibility tree", () => {
    expect(html({ source: "todoist", sync_state: "pending" })).toMatch(/<svg[^>]*aria-hidden="true"/);
  });

  it("prints the sentence in the detail variant instead of hiding it", () => {
    const out = html({ source: "todoist", sync_state: "pending" }, "detail");
    expect(out).toContain("The next sync sends your local edit to Todoist.");
    expect(out).not.toContain('class="sr-only"');
  });

  it("never wraps inside a row chip", () => {
    expect(html({ source: "todoist", sync_state: "synced" })).toContain("whitespace-nowrap");
  });
});
