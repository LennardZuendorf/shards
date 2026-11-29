import { describe, expect, it } from "vitest";
import { createSavedViewsStore, summarizeViewState } from "./saved-views";
import { parseQuery, queryToChips } from "./task-query";
import { activeFilterLabels, chipLabel, composeMenuQuery, filtersActive, filtersOfQuery, splitMenuFilters, standInQuery } from "./view-options";
import { DEFAULT_VIEW_STATE } from "./view-state";

const ctx = { me: "lennard", resolveMember: (n: string) => ({ maya: "maya", lennard: "lennard" })[n.toLowerCase()] ?? null, memberName: (id: string) => ({ maya: "Maya", lennard: "Lennard" })[id] ?? id };

describe("ttv/12 query stand-in for v1 filters", () => {
  it("a query makes filtersActive true and round-trips; no query is no filter", () => {
    expect(filtersActive(filtersOfQuery("p1"))).toBe(true);
    expect(standInQuery(filtersOfQuery("p1 & @ops"))).toBe("p1 & @ops");
    expect(filtersActive(filtersOfQuery("   "))).toBe(false);
    expect(standInQuery({ priority: ["urgent"] })).toBeNull();
  });

  it("names the active filters the way chips do", () => {
    expect(activeFilterLabels(filtersOfQuery("p1 & @ops"))).toEqual(["Priority: Urgent", "Label: ops"]);
    expect(activeFilterLabels(filtersOfQuery("p1 | @ops"))).toEqual(["Custom query"]);
    expect(activeFilterLabels({ priority: ["urgent"], blocked: false })).toEqual(["Priority: Urgent", "Not blocked"]);
  });
});

describe("ttv/12 chip labels", () => {
  const label = (q: string, name?: (n: string) => string) => {
    const p = parseQuery(q);
    const chips = p.ok ? queryToChips(p.ast) : null;
    return (chips ?? []).map((c) => chipLabel(c, name));
  };
  it("keeps the texts the v1 chips showed", () => {
    expect(label("p1 | p2")).toEqual(["Priority: Urgent, High"]);
    expect(label("overdue | today")).toEqual(["Due: Overdue, Today"]);
    expect(label("has deadline & !status: blocked")).toEqual(["Has deadline", "Not blocked"]);
    expect(label("status: blocked")).toEqual(["Blocked"]);
    expect(label("assigned to: none | assigned to: me | assigned to: maya", (n) => n.toUpperCase())).toEqual(["Assignee: Unassigned, Me, MAYA"]);
    expect(label("#Shards launch & search: foo")).toEqual(["Project: Shards launch", "Search: foo"]);
  });
});

describe("ttv/12 Filter menu query bridge", () => {
  it("splits a query into the menu's filters and the clauses it leaves alone", () => {
    const split = splitMenuFilters("(p1 | p2) & @ops & #Shards launch & !@admin & (assigned to: me | assigned to: none) & has deadline & !status: blocked", ctx);
    expect(split.filters).toEqual({ priority: ["urgent", "high"], labels: ["ops"], assignees: ["lennard", ""], hasDeadline: true, blocked: false });
    expect(split.rest).toEqual(["#Shards launch", "!@admin"]);
  });

  it("owns a field once: a second clause on the same field stays as it was", () => {
    const { filters, rest } = splitMenuFilters("p1 & p2", ctx);
    expect(filters).toEqual({ priority: ["urgent"] });
    expect(rest).toEqual(["p2"]);
  });

  it("composes back to a canonical query, menu clauses first, others kept", () => {
    const { filters, rest } = splitMenuFilters("#Shards launch & p1 & @ops", ctx);
    expect(composeMenuQuery(filters, rest, ctx)).toBe("p1 & @ops & #Shards launch");
    expect(composeMenuQuery({ assignees: ["lennard", "maya", ""] }, [], ctx)).toBe("assigned to: me | assigned to: Maya | assigned to: none");
    expect(composeMenuQuery({}, [], ctx)).toBe("");
    expect(composeMenuQuery({}, ["!@admin"], ctx)).toBe("!@admin");
  });

  it("an unreadable query is kept whole", () => {
    expect(splitMenuFilters("p1 &", ctx)).toEqual({ filters: {}, rest: ["p1 &"] });
  });
});

describe("ttv/12 Save view parts", () => {
  const kv = () => {
    const data = new Map<string, string>();
    return { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v), removeItem: (k: string) => void data.delete(k), data };
  };

  it("summarises each stored part in words", () => {
    const s = summarizeViewState({ ...DEFAULT_VIEW_STATE, layout: "table", grouping: ["project", "due"], sorting: [{ by: "priority", dir: "asc" }, { by: "due", dir: "desc" }], density: "compact" });
    expect(s).toMatchObject({ layout: "Table", grouping: "Project › Due date", sorting: "1 Priority ↑ · 2 Due ↓", density: "Compact" });
    expect(summarizeViewState(DEFAULT_VIEW_STATE).sorting).toBe("Manual order");
  });

  it("saveCurrentAsView keeps the checked parts and resets the unchecked ones", () => {
    const work = { ...DEFAULT_VIEW_STATE, query: "p1", grouping: ["priority" as const], sorting: [{ by: "title" as const, dir: "desc" as const }], density: "compact" as const, layout: "table" as const };
    // A regular list keeps its working state at its own key.
    const k = kv();
    const s2 = createSavedViewsStore(() => k);
    k.setItem("shards.view.inbox", JSON.stringify({ ...work, v: 2 }));
    const id = s2.saveCurrentAsView("inbox", "Mine", {}, { sorting: false, density: false });
    const view = s2.snapshot().byId.get(id as string);
    expect(view?.state).toMatchObject({ query: "#Inbox & p1", grouping: ["priority"], layout: "table", sorting: [], density: "comfortable" });
  });
});
