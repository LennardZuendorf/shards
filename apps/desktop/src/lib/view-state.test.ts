import { describe, expect, it } from "vitest";
import { parseViewOptions } from "./view-options";
import { DEFAULT_VIEW_OPTIONS, viewOptionsKey, viewStateKey, type ViewId, type ViewOptions } from "./ui-contract";
import {
  COLUMN_IDS,
  DEFAULT_COLUMN_ORDER,
  DEFAULT_COLUMN_SIZING,
  DEFAULT_COLUMN_VISIBILITY,
  DEFAULT_VIEW_STATE,
  SAVED_VIEWS_KEY,
  isDirty,
  layoutFromLegacyProjectLayout,
  newSavedViewId,
  parseSavedViews,
  parseViewState,
  serializeViewState,
  toLegacyOptions,
  viewStateFromLegacyOptions,
  type ViewStateV2,
} from "./view-state";

const PROJECT: ViewId = "project:n-abc";
const INBOX: ViewId = "inbox";

const GROUPS = ["default", "none", "due", "priority", "project", "section", "assignee", "label"] as const;
const SORTS = ["manual", "due", "priority", "title", "created", "updated"] as const;

function seeded(seed: number): () => number {
  let s = seed;
  return () => {
    s = (s * 1664525 + 1013904223) % 4294967296;
    return s / 4294967296;
  };
}

describe("ttv/2 view state keys", () => {
  it("keeps the key shape and adds view:<id>", () => {
    expect(viewStateKey("today")).toBe("shards.view.today");
    expect(viewStateKey("view:v-1")).toBe("shards.view.view:v-1");
    expect(viewStateKey(PROJECT)).toBe(viewOptionsKey(PROJECT));
    expect(DEFAULT_VIEW_OPTIONS).toEqual({ group: "default", sort: "manual", dir: "asc", density: "comfortable", filters: {} });
  });
});

describe("ttv/2 defaults", () => {
  it("defaults to today's behaviour as a list", () => {
    expect(DEFAULT_VIEW_STATE).toMatchObject({ v: 2, layout: "list", grouping: ["default"], sorting: [], query: "", density: "comfortable" });
    expect(DEFAULT_VIEW_STATE.filters).toBeUndefined();
  });

  it("lists every column once with a width and a visibility", () => {
    expect(COLUMN_IDS).toEqual(["select", "id", "title", "state", "who", "due", "priority", "labels", "owner", "heldBy", "deadline", "project", "section", "created", "updated"]);
    expect([...DEFAULT_COLUMN_ORDER]).toEqual([...COLUMN_IDS]);
    expect(Object.keys(DEFAULT_COLUMN_VISIBILITY).sort()).toEqual([...COLUMN_IDS].sort());
    expect(Object.keys(DEFAULT_COLUMN_SIZING).sort()).toEqual([...COLUMN_IDS].sort());
    expect(DEFAULT_COLUMN_VISIBILITY.title).toBe(true);
  });

  it("falls back to the defaults for non-object input and unknown future versions", () => {
    for (const raw of [undefined, null, 0, 1, "x", true, [], [1], () => 1, { v: 3 }, { v: 99, layout: "table" }, { v: "2" }, { v: 0 }, { v: -1 }, { v: null }]) {
      expect(parseViewState(raw, INBOX)).toEqual(DEFAULT_VIEW_STATE);
    }
  });

  it("never throws on garbage field types and keeps every field valid", () => {
    const junk: unknown[] = [null, undefined, 7, "x", true, [], {}, [1, "a", null], { a: 1 }, NaN, () => 1];
    for (const v of [1, 2, undefined]) {
      for (const a of junk) {
        const raw = { v, layout: a, grouping: a, sorting: a, query: a, density: a, columns: a, filters: a, group: a, sort: a, dir: a };
        const s = parseViewState(raw, PROJECT);
        expect(s.v).toBe(2);
        expect(s).toEqual(parseViewState(JSON.parse(JSON.stringify(serializeViewState(s))), PROJECT));
      }
    }
  });
});

describe("ttv/2 v1 upgrade", () => {
  it("upgrades a v1 object field by field", () => {
    const s = parseViewState({ group: "priority", sort: "due", dir: "desc", density: "compact", filters: { priority: ["urgent"] } }, INBOX);
    expect(s).toMatchObject({ v: 2, layout: "list", grouping: ["priority"], sorting: [{ by: "due", dir: "desc" }], query: "", density: "compact", filters: { priority: ["urgent"] } });
  });

  it("maps sort manual to no sort and drops empty filters", () => {
    const s = parseViewState({ group: "default", sort: "manual", dir: "desc", density: "comfortable", filters: {} }, INBOX);
    expect(s.sorting).toEqual([]);
    expect(s.filters).toBeUndefined();
  });

  it("resets only the invalid v1 field", () => {
    const base = { group: "label", sort: "title", dir: "desc", density: "compact", filters: { blocked: true } };
    const ok = parseViewState(base, INBOX);
    expect(parseViewState({ ...base, group: "bogus" }, INBOX)).toEqual({ ...ok, grouping: ["default"] });
    expect(parseViewState({ ...base, sort: "bogus" }, INBOX)).toEqual({ ...ok, sorting: [] });
    expect(parseViewState({ ...base, dir: "up" }, INBOX)).toEqual({ ...ok, sorting: [{ by: "title", dir: "asc" }] });
    expect(parseViewState({ ...base, density: "tight" }, INBOX)).toEqual({ ...ok, density: "comfortable" });
    const { filters: _drop, ...noFilters } = ok;
    expect(parseViewState({ ...base, filters: "nope" }, INBOX)).toEqual(noFilters);
  });

  it("agrees with parseViewOptions on every v1 group, sort, dir and view", () => {
    const rnd = seeded(7);
    const pick = <T,>(xs: readonly T[]) => xs[Math.floor(rnd() * xs.length)];
    for (let i = 0; i < 300; i++) {
      const view = pick<ViewId>([INBOX, "today", PROJECT, "label:x", "view:v-1"]);
      const raw = {
        group: rnd() < 0.15 ? "bogus" : pick(GROUPS),
        sort: rnd() < 0.15 ? 3 : pick(SORTS),
        dir: rnd() < 0.15 ? "up" : pick(["asc", "desc"]),
        density: rnd() < 0.15 ? null : pick(["comfortable", "compact"]),
        filters: rnd() < 0.5 ? {} : { priority: ["urgent", "bogus"], due: ["today"], hasDeadline: false },
      };
      const parsed = parseViewOptions(raw, view);
      const legacy = parsed.sort === "manual" ? { ...parsed, dir: "asc" } : parsed;
      const back = toLegacyOptions(parseViewState(raw, view));
      expect(back).toEqual(legacy);
    }
  });

  it("survives parse, serialize and parse unchanged", () => {
    const rnd = seeded(42);
    const pick = <T,>(xs: readonly T[]) => xs[Math.floor(rnd() * xs.length)];
    for (let i = 0; i < 200; i++) {
      const view = pick<ViewId>([INBOX, PROJECT, "label:x"]);
      const raw = { group: pick(GROUPS), sort: pick(SORTS), dir: pick(["asc", "desc"]), density: pick(["comfortable", "compact"]), filters: rnd() < 0.5 ? {} : { labels: ["a"], blocked: true } };
      const once = parseViewState(raw, view);
      const twice = parseViewState(JSON.parse(JSON.stringify(serializeViewState(once))), view);
      expect(twice).toEqual(once);
    }
  });

  it("treats an explicit v: 1 as the v1 shape", () => {
    expect(parseViewState({ v: 1, group: "due", sort: "priority", dir: "asc", density: "compact", filters: {} }, INBOX)).toMatchObject({ grouping: ["due"], sorting: [{ by: "priority", dir: "asc" }] });
  });
});

describe("ttv/2 section grouping", () => {
  it("is valid only in project views", () => {
    expect(parseViewState({ group: "section" }, PROJECT).grouping).toEqual(["section"]);
    for (const view of [INBOX, "today", "label:x", "upcoming", "view:v-1"] as ViewId[]) {
      expect(parseViewState({ group: "section" }, view).grouping).toEqual(["default"]);
      expect(parseViewState({ v: 2, grouping: ["section"] }, view).grouping).toEqual(["default"]);
    }
    for (const view of [INBOX, "today", "label:x", "upcoming"] as ViewId[]) expect(parseViewState({ v: 2, grouping: ["due", "section"] }, view).grouping).toEqual(["default"]);
    expect(parseViewState({ v: 2, grouping: ["priority", "section"] }, PROJECT).grouping).toEqual(["priority", "section"]);
  });
});

describe("ttv/2 v2 parsing", () => {
  const good: ViewStateV2 = {
    v: 2,
    layout: "table",
    grouping: ["priority", "due"],
    sorting: [
      { by: "due", dir: "desc" },
      { by: "title", dir: "asc" },
    ],
    query: "p1 & today",
    density: "compact",
    columns: {
      visibility: { ...DEFAULT_COLUMN_VISIBILITY, created: true },
      order: ["title", "select", ...COLUMN_IDS.filter((c) => c !== "title" && c !== "select")],
      sizing: { ...DEFAULT_COLUMN_SIZING, title: 500 },
      pinned: ["title"],
    },
  };

  it("keeps a valid v2 state as it is", () => {
    expect(parseViewState(good, INBOX)).toEqual(good);
    expect(parseViewState(JSON.parse(JSON.stringify(serializeViewState(good))), INBOX)).toEqual(good);
  });

  it("resets only the invalid field", () => {
    const bad = (over: Record<string, unknown>) => parseViewState({ ...good, ...over }, INBOX);
    expect(bad({ layout: "grid" })).toEqual({ ...good, layout: "list" });
    expect(bad({ grouping: ["priority", "bogus"] })).toEqual({ ...good, grouping: ["default"] });
    expect(bad({ sorting: [{ by: "manual", dir: "asc" }] })).toEqual({ ...good, sorting: [] });
    expect(bad({ query: 5 })).toEqual({ ...good, query: "" });
    expect(bad({ density: "tight" })).toEqual({ ...good, density: "comfortable" });
    expect(bad({ columns: "x" })).toEqual({ ...good, columns: DEFAULT_VIEW_STATE.columns });
  });

  it("rejects bad grouping paths", () => {
    const g = (grouping: unknown) => parseViewState({ v: 2, grouping }, PROJECT).grouping;
    expect(g(["due", "due"])).toEqual(["default"]);
    expect(g(["due", "default"])).toEqual(["default"]);
    expect(g(["default", "due"])).toEqual(["default"]);
    expect(g(["none", "due"])).toEqual(["default"]);
    expect(g([])).toEqual(["default"]);
    expect(g("due")).toEqual(["default"]);
    expect(g(["default"])).toEqual(["default"]);
    expect(g(["none"])).toEqual(["none"]);
    expect(g(["status"])).toEqual(["status"]);
    expect(g(["section", "status", "label"])).toEqual(["section", "status", "label"]);
  });

  it("rejects duplicate sort keys and bad entries", () => {
    const s = (sorting: unknown) => parseViewState({ v: 2, sorting }, INBOX).sorting;
    expect(s([{ by: "due", dir: "asc" }, { by: "due", dir: "desc" }])).toEqual([]);
    expect(s([{ by: "due", dir: "up" }])).toEqual([]);
    expect(s([null])).toEqual([]);
    expect(s({})).toEqual([]);
    expect(s([{ by: "due", dir: "desc" }, { by: "priority", dir: "asc" }])).toHaveLength(2);
  });

  const OLD = ["select", "title", "state", "priority", "owner", "heldBy", "due", "deadline", "labels", "project", "section", "created", "updated"];
  const OLD_SHOWN = ["select", "title", "priority", "owner", "due", "labels", "project"];
  const oldColumns = (over: { order?: string[]; visibility?: Record<string, boolean>; sizing?: Record<string, number> } = {}) => ({
    order: over.order ?? OLD,
    visibility: { ...Object.fromEntries(OLD.map((id) => [id, OLD_SHOWN.includes(id)])), ...over.visibility },
    sizing: { select: 40, title: 360, state: 110, priority: 100, owner: 130, heldBy: 130, due: 120, deadline: 120, labels: 170, project: 150, section: 140, created: 120, updated: 120, ...over.sizing },
  });

  it("moves untouched columns from before the Id and Who columns to the new defaults", () => {
    expect(parseViewState({ v: 2, columns: oldColumns() }, INBOX).columns).toEqual(DEFAULT_VIEW_STATE.columns);
  });

  it("keeps what the person changed in columns from before the Id and Who columns", () => {
    const order = ["select", "title", "due", ...OLD.filter((id) => !["select", "title", "due"].includes(id))];
    const c = parseViewState({ v: 2, columns: oldColumns({ order, visibility: { created: true, labels: false }, sizing: { priority: 222 } }) }, INBOX).columns;
    expect(c.order).toEqual(["select", "id", "title", "due", "state", "who", "priority", "owner", "heldBy", "deadline", "labels", "project", "section", "created", "updated"]);
    expect(c.visibility).toEqual({ ...DEFAULT_VIEW_STATE.columns.visibility, created: true, labels: false });
    expect(c.sizing).toEqual({ ...DEFAULT_VIEW_STATE.columns.sizing, priority: 222 });
    expect(parseViewState({ v: 2, columns: { ...oldColumns(), pinned: ["select", "title"] } }, INBOX).columns.pinned).toEqual(["select", "id", "title"]);
  });

  it("repairs columns entry by entry", () => {
    const c = (columns: unknown) => parseViewState({ v: 2, columns }, INBOX).columns;
    const cols = c({
      visibility: { due: false, state: "yes", nope: true, title: false },
      order: ["due", "bogus", "due", "title"],
      sizing: { title: 10, due: 200, owner: "wide", labels: Infinity, project: 5000 },
      pinned: ["title", "title", "bogus"],
    });
    expect(cols.visibility.due).toBe(false);
    expect(cols.visibility.state).toBe(DEFAULT_COLUMN_VISIBILITY.state);
    expect(cols.visibility.title).toBe(true);
    expect(cols.order.slice(0, 2)).toEqual(["due", "title"]);
    expect([...cols.order].sort()).toEqual([...COLUMN_IDS].sort());
    expect(cols.sizing.title).toBe(DEFAULT_COLUMN_SIZING.title);
    expect(cols.sizing.due).toBe(200);
    expect(cols.sizing.owner).toBe(DEFAULT_COLUMN_SIZING.owner);
    expect(cols.sizing.labels).toBe(DEFAULT_COLUMN_SIZING.labels);
    expect(cols.sizing.project).toBe(DEFAULT_COLUMN_SIZING.project);
    expect(cols.pinned).toEqual(["title"]);
    expect(c({ pinned: [] }).pinned).toBeUndefined();
  });

  it("does not share mutable defaults between results", () => {
    const a = parseViewState({ v: 2 }, INBOX);
    a.columns.order.reverse();
    a.columns.visibility.due = false;
    a.grouping.push("due");
    expect(parseViewState({ v: 2 }, INBOX).columns).toEqual(DEFAULT_VIEW_STATE.columns);
    expect(DEFAULT_VIEW_STATE.columns.visibility.due).toBe(true);
    expect(DEFAULT_VIEW_STATE.grouping).toEqual(["default"]);
  });

  it("carries v1 filters through v2 data", () => {
    const s = parseViewState({ v: 2, filters: { priority: ["high", "x"], assignees: [""] } }, INBOX);
    expect(s.filters).toEqual({ priority: ["high"], assignees: [""] });
  });
});

describe("ttv/2 serialize and adapters", () => {
  it("dual-writes the legacy mirror next to the v2 fields", () => {
    const s = parseViewState({ v: 2, grouping: ["priority", "due"], sorting: [{ by: "due", dir: "desc" }, { by: "title", dir: "asc" }], density: "compact" }, INBOX);
    const out = serializeViewState(s);
    expect(out).toMatchObject({ v: 2, grouping: ["priority", "due"], group: "priority", sort: "due", dir: "desc", density: "compact" });
    expect(parseViewOptions(JSON.parse(JSON.stringify(out)), INBOX)).toMatchObject({ group: "priority", sort: "due", dir: "desc", density: "compact" });
  });

  it("mirrors manual order as sort manual, dir asc", () => {
    expect(serializeViewState(DEFAULT_VIEW_STATE)).toMatchObject({ group: "default", sort: "manual", dir: "asc" });
  });

  it("mirrors status grouping as default, the nearest v1 value", () => {
    const s = parseViewState({ v: 2, grouping: ["status"] }, INBOX);
    expect(serializeViewState(s).group).toBe("default");
    expect(toLegacyOptions(s).group).toBe("default");
  });

  it("does not mutate its input", () => {
    const s = parseViewState({ v: 2, grouping: ["due"], sorting: [{ by: "due", dir: "asc" }] }, INBOX);
    const before = JSON.stringify(s);
    serializeViewState(s);
    toLegacyOptions(s);
    expect(JSON.stringify(s)).toBe(before);
  });

  it("round trips legacy options", () => {
    const o: ViewOptions = { group: "assignee", sort: "updated", dir: "desc", density: "compact", filters: { due: ["today"], hasDeadline: true } };
    expect(toLegacyOptions(viewStateFromLegacyOptions(o, INBOX))).toEqual(o);
    expect(toLegacyOptions(viewStateFromLegacyOptions(DEFAULT_VIEW_OPTIONS, INBOX))).toEqual(DEFAULT_VIEW_OPTIONS);
  });
});

describe("ttv/2 legacy layout seeding", () => {
  it("maps the project layout key to layout and grouping", () => {
    expect(layoutFromLegacyProjectLayout("list")).toEqual({ layout: "list", grouping: ["default"] });
    expect(layoutFromLegacyProjectLayout("board-section")).toEqual({ layout: "board", grouping: ["section"] });
    expect(layoutFromLegacyProjectLayout("board-status")).toEqual({ layout: "board", grouping: ["status"] });
  });

  it("falls back to list for anything else", () => {
    for (const raw of [undefined, null, "table", 3, {}]) expect(layoutFromLegacyProjectLayout(raw)).toEqual({ layout: "list", grouping: ["default"] });
  });

  it("produces a state the parser keeps", () => {
    const seed = layoutFromLegacyProjectLayout("board-section");
    expect(parseViewState({ ...DEFAULT_VIEW_STATE, ...seed }, PROJECT)).toMatchObject(seed);
    expect(parseViewState({ ...DEFAULT_VIEW_STATE, ...layoutFromLegacyProjectLayout("board-status") }, PROJECT)).toMatchObject({ layout: "board", grouping: ["status"] });
  });
});

describe("ttv/2 isDirty", () => {
  const a = parseViewState({ v: 2, layout: "table", grouping: ["due"], sorting: [{ by: "due", dir: "asc" }], query: "p1" }, INBOX);

  it("is clean for an equal state in any key order", () => {
    const shuffled = {
      columns: { sizing: { ...a.columns.sizing }, order: [...a.columns.order], visibility: { ...a.columns.visibility } },
      query: a.query,
      sorting: [{ dir: "asc" as const, by: "due" as const }],
      grouping: [...a.grouping],
      layout: a.layout,
      density: a.density,
      v: 2 as const,
    };
    expect(isDirty(shuffled, a)).toBe(false);
    expect(isDirty(a, a)).toBe(false);
  });

  it("ignores empty optionals", () => {
    expect(isDirty({ ...a, filters: {} }, a)).toBe(false);
    expect(isDirty({ ...a, columns: { ...a.columns, pinned: [] } }, a)).toBe(false);
  });

  it("detects a change in any field", () => {
    expect(isDirty({ ...a, layout: "list" }, a)).toBe(true);
    expect(isDirty({ ...a, grouping: ["due", "priority"] }, a)).toBe(true);
    expect(isDirty({ ...a, sorting: [{ by: "due", dir: "desc" }] }, a)).toBe(true);
    expect(isDirty({ ...a, sorting: [] }, a)).toBe(true);
    expect(isDirty({ ...a, query: "p2" }, a)).toBe(true);
    expect(isDirty({ ...a, density: "compact" }, a)).toBe(true);
    expect(isDirty({ ...a, columns: { ...a.columns, order: [...a.columns.order].reverse() } }, a)).toBe(true);
    expect(isDirty({ ...a, columns: { ...a.columns, sizing: { ...a.columns.sizing, title: 401 } } }, a)).toBe(true);
    expect(isDirty({ ...a, columns: { ...a.columns, visibility: { ...a.columns.visibility, due: false } } }, a)).toBe(true);
    expect(isDirty({ ...a, columns: { ...a.columns, pinned: ["title"] } }, a)).toBe(true);
    expect(isDirty({ ...a, filters: { blocked: true } }, a)).toBe(true);
  });
});

describe("ttv/2 saved views", () => {
  it("uses the shards.views key", () => {
    expect(SAVED_VIEWS_KEY).toBe("shards.views");
  });

  it("generates ids from an injectable random source", () => {
    expect(newSavedViewId(() => 0)).toBe("v-00000000");
    expect(newSavedViewId(() => 0.999999)).toBe("v-zzzzzzzz");
    expect(newSavedViewId(() => 1)).toBe("v-zzzzzzzz");
    expect(newSavedViewId(() => NaN)).toBe("v-00000000");
    const rnd = seeded(3);
    expect(newSavedViewId(rnd)).toMatch(/^v-[0-9a-z]{8}$/);
    expect(newSavedViewId(seeded(5))).toBe(newSavedViewId(seeded(5)));
  });

  it("avoids taken ids even with a constant source", () => {
    const taken = new Set(["v-00000000", "v-00000000-2"]);
    expect(newSavedViewId(() => 0, taken)).toBe("v-00000000-3");
  });

  it("parses a valid doc as it is", () => {
    const state = parseViewState({ v: 2, layout: "table", query: "p1" }, "view:v-a");
    const doc = { v: 1, order: ["v-b", "v-a"], views: [{ id: "v-a", name: "A", state }, { id: "v-b", name: "B", state: DEFAULT_VIEW_STATE }] };
    expect(parseSavedViews(JSON.parse(JSON.stringify(doc)))).toEqual(doc);
  });

  it("falls back to an empty doc for garbage and unknown versions", () => {
    for (const raw of [undefined, null, 5, "x", [], {}, { v: 2, views: [] }, { v: 1 }, { v: 1, views: "x" }]) {
      expect(parseSavedViews(raw)).toEqual({ v: 1, order: [], views: [] });
    }
  });

  it("repairs entries, order and states", () => {
    const doc = parseSavedViews({
      v: 1,
      order: ["v-b", "ghost", "v-b", 7],
      views: [
        { id: "v-a", name: "  Mine  ", state: { v: 2, grouping: ["section"] } },
        { id: "v-a", name: "Dup", state: {} },
        { id: "bad id", name: "x" },
        { id: 3, name: "x" },
        null,
        { id: "v-b", name: 5, state: "nope" },
        { id: "v-c", name: "C", state: { v: 9, layout: "table" } },
      ],
    });
    expect(doc.views.map((v) => v.id)).toEqual(["v-a", "v-b", "v-c"]);
    expect(doc.order).toEqual(["v-b", "v-a", "v-c"]);
    expect(doc.views[0].name).toBe("Mine");
    expect(doc.views[0].state.grouping).toEqual(["default"]);
    expect(doc.views[1].name).toBe("Untitled view");
    expect(doc.views[1].state).toEqual(DEFAULT_VIEW_STATE);
    expect(doc.views[2].state).toEqual(DEFAULT_VIEW_STATE);
  });
});

describe("review-fix saved view grouping repair", () => {
  const g = (grouping: unknown) => parseViewState({ v: 2, grouping }, "view:v-1").grouping;

  it("drops only the invalid level and keeps the rest", () => {
    expect(g(["section", "priority"])).toEqual(["priority"]);
    expect(g(["priority", "section", "due"])).toEqual(["priority", "due"]);
    expect(g(["priority", "bogus", "due"])).toEqual(["priority", "due"]);
    expect(g(["due", "due", "priority"])).toEqual(["due", "priority"]);
  });

  it("keeps default and none only alone and first", () => {
    expect(g(["default", "priority"])).toEqual(["priority"]);
    expect(g(["priority", "none"])).toEqual(["priority"]);
    expect(g(["none"])).toEqual(["none"]);
    expect(g(["default"])).toEqual(["default"]);
    expect(g(["section"])).toEqual(["default"]);
    expect(g([])).toEqual(["default"]);
  });

  it("is stable when parsed again", () => {
    const once = g(["section", "default", "priority", "priority", "label"]);
    expect(once).toEqual(["priority", "label"]);
    expect(g(once)).toEqual(once);
  });

  it("a saved project list grouped by section and priority keeps priority in parseSavedViews", () => {
    const doc = parseSavedViews({ v: 1, views: [{ id: "v-a", name: "A", state: { v: 2, grouping: ["section", "priority"] } }] });
    expect(doc.views[0].state.grouping).toEqual(["priority"]);
  });
});
