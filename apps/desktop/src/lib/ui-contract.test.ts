import { describe, expect, it } from "vitest";
import { ROUTE_PATTERNS } from "./router";
import { DEFAULT_VIEW_OPTIONS, NAV_SECTIONS, PREF_KEYS, navRoutes, viewOptionsKey } from "./ui-contract";

describe("NAV_SECTIONS", () => {
  it("orders Search, the task views, then the team", () => {
    expect(NAV_SECTIONS.map((s) => s.id)).toEqual(["search", "tasks", "agents"]);
    expect(NAV_SECTIONS.map((s) => s.label)).toEqual(["Search", "Tasks", "Agent team"]);
  });

  it("places every built destination in its group", () => {
    expect(NAV_SECTIONS[0].routes).toEqual(["search"]);
    expect(NAV_SECTIONS[1].routes).toEqual(["inbox", "today", "upcoming", "waiting", "completed"]);
    expect(NAV_SECTIONS[2].routes).toEqual(["agents", "notes", "memories", "scratch"]);
  });

  it("names only real routes, each once", () => {
    const known = new Set(ROUTE_PATTERNS.map(([n]) => n));
    const all = navRoutes();
    expect(all.every((r) => known.has(r))).toBe(true);
    expect(new Set(all).size).toBe(all.length);
  });

  it("keeps settings out of the sections", () => {
    expect(navRoutes()).not.toContain("settings");
  });
});

describe("viewOptionsKey", () => {
  it("prefixes the view id", () => {
    expect(viewOptionsKey("today")).toBe("shards.view.today");
    expect(viewOptionsKey("project:n-abc")).toBe("shards.view.project:n-abc");
  });
});

describe("defaults and keys", () => {
  it("defaults view options to today's behaviour", () => {
    expect(DEFAULT_VIEW_OPTIONS).toEqual({ group: "default", sort: "manual", dir: "asc", density: "comfortable", filters: {} });
  });

  it("namespaces every preference key under shards.", () => {
    expect(Object.values(PREF_KEYS).every((k) => k.startsWith("shards."))).toBe(true);
  });
});
