import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { PriorityCheckbox } from "./PriorityCheckbox";
import { DeadlineChip, DueChip } from "./DueChip";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";

describe("semantic colors", () => {
  it("keeps completed checks visible on the completion color", () => {
    const html = renderToStaticMarkup(<PriorityCheckbox checked priority="high" />);
    expect(html).toContain('aria-checked="true"');
    expect(html).toContain("bg-(--sh-complete)");
    expect(html).toContain("stroke-(--sh-on-complete)");
  });

  it("keeps cancelled checks and historical dates neutral", () => {
    const check = renderToStaticMarkup(<PriorityCheckbox checked cancelled priority="high" />);
    expect(check).not.toContain("bg-(--sh-complete)");
    const now = new Date("2026-12-11T12:00:00");
    for (const html of [renderToStaticMarkup(<DueChip due="2026-12-10" now={now} inactive />), renderToStaticMarkup(<DeadlineChip deadline="2026-12-10" now={now} inactive />)]) {
      expect(html).not.toContain("text-due-overdue");
      expect(html).toContain("Yesterday");
    }
  });

  it("marks overdue dates and deadlines with their icon and text", () => {
    const now = new Date("2026-12-11T12:00:00");
    for (const html of [renderToStaticMarkup(<DueChip due="2026-12-10" now={now} />), renderToStaticMarkup(<DeadlineChip deadline="2026-12-10" now={now} />)]) {
      expect(html).toContain("text-due-overdue");
      expect(html).toContain("<svg");
      expect(html).toContain("Yesterday");
    }
  });

  it("distinguishes overdue recurring dates without hiding recurrence", () => {
    const html = renderToStaticMarkup(<DueChip due="2026-12-10" recur="every day" now={new Date("2026-12-11T12:00:00")} />);
    expect(html).toContain('title="Overdue ');
    expect(html).toContain('data-icon="recur"');
    expect(html).toContain('lucide-triangle-alert');
    const inactive = renderToStaticMarkup(<DueChip due="2026-12-10" recur="every day" inactive now={new Date("2026-12-11T12:00:00")} />);
    expect(inactive).not.toContain('lucide-triangle-alert');
    expect(inactive).not.toContain('title="Overdue ');
  });

  it("distinguishes overdue deadlines without hiding the target", () => {
    const now = new Date("2026-12-11T12:00:00");
    const html = renderToStaticMarkup(<DeadlineChip deadline="2026-12-10" now={now} />);
    expect(html).toContain('title="Overdue Deadline ');
    expect(html).toContain('lucide-target');
    expect(html).toContain('lucide-triangle-alert');
    const inactive = renderToStaticMarkup(<DeadlineChip deadline="2026-12-10" now={now} inactive />);
    expect(inactive).not.toContain('lucide-triangle-alert');
    expect(inactive).not.toContain('title="Overdue ');
  });

  it("styles shared active tabs with the selection surface", () => {
    const html = renderToStaticMarkup(<Tabs defaultValue="folders"><TabsList><TabsTrigger value="folders">Folders</TabsTrigger></TabsList></Tabs>);
    expect(html).toContain("data-[state=active]:bg-(--sh-selection)");
    expect(html).toContain('aria-selected="true"');
    expect(html).toContain('data-state="active"');
  });
});
