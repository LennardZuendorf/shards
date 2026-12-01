import { describe, expect, it } from "vitest";
import { createSavedViewsStore, summarizeViewState } from "./saved-views";
import type { Task } from "./types";
import { compileQuery, memberDirectory, parseQuery, queryToChips } from "./task-query";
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

  it("review-fix: a project id shows as its title when the caller knows it", () => {
    const p = parseQuery("#n-1 & !#n-2");
    const chips = p.ok ? (queryToChips(p.ast) ?? []) : [];
    const title = (n: string) => ({ "n-1": "Shards launch" })[n] ?? n;
    expect(chips.map((c) => chipLabel(c, undefined, title))).toEqual(["Project: Shards launch", "Not Project: n-2"]);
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
    const id = s2.saveCurrentAsView("inbox", "Mine", { sorting: false, density: false });
    const view = s2.snapshot().byId.get(id as string);
    expect(view?.state).toMatchObject({ query: "#Inbox & p1", grouping: ["priority"], layout: "table", sorting: [], density: "comfortable" });
  });
});

describe("review-fix assignee filter with duplicate display names", () => {
  const mk = (id: string, owner: string): Task => ({ id, type: "task", title: id, tags: [], status: "open", priority: "normal", owner, claimed_by: null, project: null, blocks: [], blocked_by: [], created: "2026-11-01T00:00:00Z", updated: "2026-11-01T00:00:00Z" }) as Task;
  const tasks = [mk("t1", "a-1"), mk("t2", "a-2"), mk("t3", "maya")];
  const dir = memberDirectory([
    { id: "a-1", name: "Claude" },
    { id: "a-2", name: "Claude" },
    { id: "maya", name: "Maya" },
    { id: "m-9", name: "a-1" },
  ]);
  const menuCtx = { me: "lennard", ...dir };
  const shown = (query: string) => {
    const p = parseQuery(query);
    if (!p.ok) throw new Error(p.error.message);
    return tasks.filter(compileQuery(p.ast, { resolveMember: dir.resolveMember })).map((t) => t.id);
  };

  it("checking one of two members with the same name writes its id and shows only its tasks", () => {
    const q = composeMenuQuery({ assignees: ["a-1"] }, [], menuCtx);
    expect(q).toBe("assigned to: a-1");
    expect(shown(q)).toEqual(["t1"]);
    expect(splitMenuFilters(q, menuCtx).filters.assignees).toEqual(["a-1"]);
    expect(shown(composeMenuQuery({ assignees: ["a-2"] }, [], menuCtx))).toEqual(["t2"]);
  });

  it("both ambiguous members round-trip through the menu", () => {
    const q = composeMenuQuery({ assignees: ["a-1", "a-2"] }, [], menuCtx);
    expect(shown(q)).toEqual(["t1", "t2"]);
    expect(splitMenuFilters(q, menuCtx).filters.assignees).toEqual(["a-1", "a-2"]);
  });

  it("an unambiguous member keeps a readable name and splits back to the id", () => {
    const q = composeMenuQuery({ assignees: ["maya"] }, [], menuCtx);
    expect(q).toBe("assigned to: Maya");
    expect(shown(q)).toEqual(["t3"]);
    expect(splitMenuFilters(q, menuCtx).filters.assignees).toEqual(["maya"]);
  });

  it("a name equal to another member's id is written as the id, and an exact id resolves first", () => {
    expect(dir.memberRef("m-9")).toBe("m-9");
    expect(dir.resolveMember("a-1")).toBe("a-1");
    expect(dir.resolveMember("A-2")).toBe("a-2");
    expect(dir.resolveMember("claude")).toBe("a-2");
    expect(dir.resolveMember("nobody")).toBeNull();
  });
});
