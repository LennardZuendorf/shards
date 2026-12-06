import { describe, expect, it } from "vitest";
import {
  MAX_SAVED_VIEWS,
  applyOptionsPatch,
  canSaveAsView,
  canonicalQuery,
  createSavedViewsStore,
  foldFilters,
  mergeQueries,
  scopeQueryFor,
  tasksForQuery,
  viewIdForRoute,
  workingFromRaw,
  type ViewsKV,
} from "./saved-views";
import type { Task } from "./types";
import type { ViewId } from "./ui-contract";
import { parseQuery } from "./task-query";
import { DEFAULT_VIEW_STATE, SAVED_VIEWS_KEY, serializeViewState, type ViewStateV2 } from "./view-state";

function fakeKV(seed: Record<string, string> = {}): ViewsKV & { data: Map<string, string> } {
  const data = new Map(Object.entries(seed));
  return {
    data,
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => void data.set(k, v),
    removeItem: (k) => void data.delete(k),
  };
}

/** A deterministic id source: every call yields a different id. */
function counter() {
  let n = 0;
  return () => {
    n += 1;
    return (n % 997) / 997;
  };
}

const newStore = (kv: ViewsKV = fakeKV()) => createSavedViewsStore(() => kv, counter());

const state = (over: Partial<ViewStateV2> = {}): ViewStateV2 => ({ ...DEFAULT_VIEW_STATE, ...over });
const workingKey = (id: string) => `shards.view.view:${id}`;

describe("ttv/13 saved views store", () => {
  it("creates, lists in order and trims the name", () => {
    const store = newStore();
    const a = store.create("  Mine   today ", state({ query: "p1" }));
    const b = store.create("Second");
    expect(a && b && a !== b).toBe(true);
    const snap = store.snapshot();
    expect(snap.views.map((v) => v.name)).toEqual(["Mine today", "Second"]);
    expect(snap.byId.get(a as string)?.state.query).toBe("p1");
  });

  it("uses a default name for a blank one and caps the document", () => {
    const store = newStore();
    store.create("   ");
    expect(store.snapshot().views[0].name).toBe("Untitled view");
    for (let i = 1; i < MAX_SAVED_VIEWS; i++) expect(store.create(`v${i}`)).not.toBeNull();
    expect(store.create("one too many")).toBeNull();
    expect(store.snapshot().views).toHaveLength(MAX_SAVED_VIEWS);
  });

  it("renames, refusing an empty name", () => {
    const store = newStore();
    const id = store.create("Old") as string;
    expect(store.rename(id, "New")).toBe(true);
    expect(store.rename(id, "   ")).toBe(false);
    expect(store.rename("nope", "x")).toBe(false);
    expect(store.snapshot().byId.get(id)?.name).toBe("New");
  });

  it("duplicates right after the original with its saved snapshot", () => {
    const store = newStore();
    const a = store.create("A", state({ query: "p1" })) as string;
    const b = store.create("B") as string;
    store.writeWorking(a, state({ query: "p2" }));
    const copy = store.duplicate(a) as string;
    const snap = store.snapshot();
    expect(snap.views.map((v) => v.id)).toEqual([a, copy, b]);
    expect(snap.byId.get(copy)?.name).toBe("A copy");
    expect(snap.byId.get(copy)?.state.query).toBe("p1");
    expect(store.isModified(copy)).toBe(false);
  });

  it("deletes a view and its working copy", () => {
    const kv = fakeKV();
    const store = newStore(kv);
    const id = store.create("A") as string;
    store.writeWorking(id, state({ query: "p1" }));
    expect(kv.data.has(workingKey(id))).toBe(true);
    expect(store.remove(id)).toBe(true);
    expect(kv.data.has(workingKey(id))).toBe(false);
    expect(store.snapshot().views).toEqual([]);
    expect(store.remove(id)).toBe(false);
  });

  it("moves up and down and stops at the ends", () => {
    const store = newStore();
    const [a, b, c] = ["A", "B", "C"].map((n) => store.create(n) as string);
    expect(store.move(a, -1)).toBe(false);
    expect(store.move(c, 1)).toBe(false);
    expect(store.move(c, -1)).toBe(true);
    expect(store.snapshot().views.map((v) => v.id)).toEqual([a, c, b]);
    store.setOrder([b, "unknown", a]);
    expect(store.snapshot().views.map((v) => v.id)).toEqual([b, a, c]);
  });

  it("marks a view modified when its working copy differs, and update copies working into the snapshot", () => {
    const store = newStore();
    const id = store.create("A", state({ query: "p1" })) as string;
    expect(store.isModified(id)).toBe(false);
    store.writeWorking(id, state({ query: "p1", sorting: [{ by: "due", dir: "asc" }] }));
    expect(store.isModified(id)).toBe(true);
    expect(store.snapshot().modified.has(id)).toBe(true);
    expect(store.update(id)).toBe(true);
    expect(store.isModified(id)).toBe(false);
    expect(store.snapshot().byId.get(id)?.state.sorting).toEqual([{ by: "due", dir: "asc" }]);
    expect(store.working(id)?.sorting).toEqual([{ by: "due", dir: "asc" }]);
  });

  it("resetWorking copies the snapshot back into the working key", () => {
    const kv = fakeKV();
    const store = newStore(kv);
    const id = store.create("A", state({ query: "p1" })) as string;
    store.writeWorking(id, state({ query: "p3" }));
    expect(store.isModified(id)).toBe(true);
    expect(store.resetWorking(id)).toBe(true);
    expect(store.isModified(id)).toBe(false);
    expect(JSON.parse(kv.data.get(workingKey(id)) as string).query).toBe("p1");
    expect(store.resetWorking("nope")).toBe(false);
  });

  it("writes the v1 mirror beside the working state", () => {
    const kv = fakeKV();
    const store = newStore(kv);
    const id = store.create("A") as string;
    store.writeWorking(id, state({ sorting: [{ by: "priority", dir: "desc" }] }));
    const stored = JSON.parse(kv.data.get(workingKey(id)) as string);
    expect(stored).toMatchObject({ v: 2, sort: "priority", dir: "desc", group: "default" });
    expect(stored).toEqual(JSON.parse(JSON.stringify(serializeViewState(state({ sorting: [{ by: "priority", dir: "desc" }] })))));
  });

  it("setQuery on the saved snapshot keeps the working copy in step; on the working copy it marks modified", () => {
    const store = newStore();
    const id = store.create("A", state({ query: "p1" })) as string;
    store.writeWorking(id, state({ query: "p1", density: "compact" }));
    store.setQuery(id, "P2 & @ui", "saved");
    expect(store.snapshot().byId.get(id)?.state.query).toBe("p2 & @ui");
    expect(store.working(id)).toMatchObject({ query: "p2 & @ui", density: "compact" });
    expect(store.isModified(id)).toBe(true);
    store.setQuery(id, "p4", "working");
    expect(store.snapshot().byId.get(id)?.state.query).toBe("p2 & @ui");
    expect(store.working(id)?.query).toBe("p4");
  });

  it("returns one stable snapshot until something changes", () => {
    const store = newStore();
    const id = store.create("A") as string;
    const first = store.snapshot();
    expect(store.snapshot()).toBe(first);
    store.writeWorking(id, state({ query: "p1" }));
    expect(store.snapshot()).not.toBe(first);
  });

  it("notifies subscribers on every write", () => {
    const store = newStore();
    let n = 0;
    const off = store.subscribe(() => n++);
    const id = store.create("A") as string;
    store.rename(id, "B");
    store.writeWorking(id, state({ query: "p1" }));
    expect(n).toBe(3);
    off();
    store.rename(id, "C");
    expect(n).toBe(3);
  });

  it("keeps views in memory when storage is blocked and never throws", () => {
    const blocked: ViewsKV = {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => {
        throw new Error("denied");
      },
      removeItem: () => {
        throw new Error("denied");
      },
    };
    const store = newStore(blocked);
    const id = store.create("Session only", state({ query: "p1" })) as string;
    expect(store.snapshot().views.map((v) => v.name)).toEqual(["Session only"]);
    store.writeWorking(id, state({ query: "p2" }));
    expect(store.isModified(id)).toBe(true);
    expect(store.update(id)).toBe(true);
    expect(store.snapshot().byId.get(id)?.state.query).toBe("p2");
    expect(store.remove(id)).toBe(true);
    expect(store.snapshot().views).toEqual([]);
  });

  it("works with no storage at all", () => {
    const store = createSavedViewsStore(() => null, counter());
    expect(store.snapshot().views).toEqual([]);
    expect(store.create("A")).not.toBeNull();
    expect(store.snapshot().views).toHaveLength(1);
  });

  it("reads a corrupt or foreign document as empty", () => {
    for (const raw of ["{not json", "null", "[]", '{"v":9,"views":[]}', '{"v":1,"views":"x"}']) {
      const store = newStore(fakeKV({ [SAVED_VIEWS_KEY]: raw }));
      expect(store.snapshot().views).toEqual([]);
      expect(store.create("fresh")).not.toBeNull();
    }
  });

  it("repairs a document: bad ids dropped, order completed, a corrupt working copy falls back to the snapshot", () => {
    const doc = {
      v: 1,
      order: ["b", "ghost"],
      views: [
        { id: "a", name: "A", state: state({ query: "p1" }) },
        { id: "b", name: " ", state: { v: 2, layout: "nope", query: 5 } },
        { id: "bad id!", name: "X", state: DEFAULT_VIEW_STATE },
      ],
    };
    const kv = fakeKV({ [SAVED_VIEWS_KEY]: JSON.stringify(doc), [workingKey("a")]: "{broken" });
    const store = newStore(kv);
    const snap = store.snapshot();
    expect(snap.views.map((v) => [v.id, v.name])).toEqual([
      ["b", "Untitled view"],
      ["a", "A"],
    ]);
    expect(snap.byId.get("b")?.state.query).toBe("");
    expect(store.isModified("a")).toBe(false);
  });
});

describe("ttv/13 export and import", () => {
  const seeded = () => {
    const store = newStore();
    store.create("Open work", state({ query: "!p4 & !assigned to: maya", layout: "table", grouping: ["project", "due"], sorting: [{ by: "priority", dir: "asc" }] }));
    store.create("Today", state({ query: "today | overdue" }));
    return store;
  };

  it("round-trips through JSON into an empty store, state intact", () => {
    const a = seeded();
    const b = newStore();
    const r = b.importJson(a.exportJson(), "merge");
    expect(r).toMatchObject({ ok: true, added: 2, skipped: 0, renamedIds: 0 });
    expect(b.snapshot().views).toEqual(a.snapshot().views);
  });

  it("gives fresh ids to imported views that collide and keeps both sets", () => {
    const a = seeded();
    const json = a.exportJson();
    const r = a.importJson(json, "merge");
    expect(r).toMatchObject({ ok: true, added: 2, renamedIds: 2 });
    const views = a.snapshot().views;
    expect(views).toHaveLength(4);
    expect(new Set(views.map((v) => v.id)).size).toBe(4);
    expect(views.map((v) => v.name)).toEqual(["Open work", "Today", "Open work", "Today"]);
  });

  it("replace swaps the whole document and drops old working copies", () => {
    const kv = fakeKV();
    const store = newStore(kv);
    const old = store.create("Old") as string;
    store.writeWorking(old, state({ query: "p1" }));
    const r = store.importJson(seeded().exportJson(), "replace");
    expect(r).toMatchObject({ ok: true, added: 2 });
    expect(store.snapshot().views.map((v) => v.name)).toEqual(["Open work", "Today"]);
    expect(kv.data.has(workingKey(old))).toBe(false);
  });

  it("never throws and reports errors for bad input, leaving the store alone", () => {
    const store = seeded();
    const before = store.exportJson();
    const huge = "x".repeat(1_000_001);
    for (const text of ["", "   ", "{nope", "[]", "42", "null", '{"v":2,"views":[]}', '{"v":1}', huge]) {
      const r = store.importJson(text, "replace");
      expect(r.ok).toBe(false);
      expect(r.errors.length).toBeGreaterThan(0);
    }
    expect(store.importJson(undefined as unknown as string).ok).toBe(false);
    expect(store.exportJson()).toBe(before);
  });

  it("skips entries that are not views and repairs bad fields in the rest", () => {
    const store = newStore();
    const file = JSON.stringify({
      v: 1,
      views: [5, null, { id: "x y", name: "Bad id", state: { v: 2, query: "p1" } }, { name: "No id", state: "junk" }, { id: "ok", name: "Fine", state: { v: 2, query: "p2", layout: "weird" } }],
    });
    const r = store.importJson(file);
    expect(r).toMatchObject({ ok: true, added: 3, skipped: 2, renamedIds: 2 });
    expect(r.errors).toHaveLength(2);
    const views = store.snapshot().views;
    expect(views.map((v) => v.name).sort()).toEqual(["Bad id", "Fine", "No id"]);
    expect(views.find((v) => v.name === "Fine")?.state.layout).toBe("list");
  });

  it("honours the file's order, and a file with only unusable entries changes nothing", () => {
    const store = newStore();
    store.importJson(JSON.stringify({ v: 1, order: ["b", "a"], views: [{ id: "a", name: "A", state: {} }, { id: "b", name: "B", state: {} }] }));
    expect(store.snapshot().views.map((v) => v.id)).toEqual(["b", "a"]);
    const r = store.importJson(JSON.stringify({ v: 1, views: [1, 2] }), "replace");
    expect(r.ok).toBe(false);
    expect(store.snapshot().views).toHaveLength(2);
  });

  it("caps the imported count at the document limit", () => {
    const store = newStore();
    const views = Array.from({ length: MAX_SAVED_VIEWS + 5 }, (_, i) => ({ id: `v${i}`, name: `V${i}`, state: {} }));
    const r = store.importJson(JSON.stringify({ v: 1, views }));
    expect(r).toMatchObject({ added: MAX_SAVED_VIEWS, skipped: 5 });
  });
});

describe("ttv/13 scopeQueryFor and saving a list as a view", () => {
  it("bakes each list's implicit scope into canonical query text", () => {
    expect(scopeQueryFor("project:n-1")).toBe("#n-1");
    expect(scopeQueryFor("label:backend")).toBe("@backend");
    expect(scopeQueryFor("inbox")).toBe("#Inbox");
    expect(scopeQueryFor("today")).toBe("overdue | today");
    expect(scopeQueryFor("upcoming")).toBe("!no date & !overdue");
    expect(scopeQueryFor("waiting")).toBe("");
    expect(scopeQueryFor("view:v-1")).toBe("");
  });

  it("quotes values that hold operators, and every scope parses back", () => {
    expect(scopeQueryFor("project:a&b")).toBe('#"a&b"');
    for (const v of ["inbox", "today", "upcoming", "project:n-1", "label:a b", "label:x&y"] as const) expect(parseQuery(scopeQueryFor(v)).ok).toBe(true);
  });

  it("review-fix: a project scope is its id, so renames, repeated titles and an Inbox title do not move it", () => {
    for (const id of ["n-1", "p-3f9a", "n-1-2"]) {
      const text = scopeQueryFor(`project:${id}`);
      expect(text).toBe(`#${id}`);
      const parsed = parseQuery(text);
      expect(parsed.ok && parsed.ast).toMatchObject({ term: { type: "project", name: id } });
    }
    expect(scopeQueryFor("project:")).toBe("");
    const projects = [
      { id: "n-1", title: "Personal" },
      { id: "n-2", title: "Personal" },
      { id: "n-3", title: "Inbox" },
    ];
    const task = (id: string, project: string | null) => ({ id, type: "task", title: id, tags: [], status: "open", priority: "normal", owner: "me", claimed_by: null, project }) as unknown as Task;
    const pool = [task("a", "n-1"), task("b", "n-2"), task("c", "n-3"), task("d", null)];
    const ids = (view: ViewId) => {
      const r = tasksForQuery(pool, scopeQueryFor(view), { projects });
      return r.ok ? r.tasks.map((t) => t.id) : null;
    };
    expect(ids("project:n-1")).toEqual(["a"]);
    expect(ids("project:n-3")).toEqual(["c"]);
    const renamed = tasksForQuery(pool, scopeQueryFor("project:n-1"), { projects: [{ id: "n-1", title: "Renamed" }] });
    expect(renamed.ok && renamed.tasks.map((t) => t.id)).toEqual(["a"]);
  });

  it("knows which lists can be saved", () => {
    expect(["inbox", "today", "upcoming", "project:x", "label:y", "view:z"].every((v) => canSaveAsView(v as never))).toBe(true);
    expect(canSaveAsView("waiting")).toBe(false);
  });

  it("merges queries without losing text", () => {
    expect(mergeQueries("", "  ")).toBe("");
    expect(mergeQueries("#A", "")).toBe("#A");
    expect(mergeQueries("#A", "p1 | p2")).toBe("#A & (p1 | p2)");
    expect(mergeQueries("#A & @b", "p1")).toBe("#A & @b & p1");
    expect(mergeQueries("#A", "p1 &")).toBe("(#A) & (p1 &)");
    expect(canonicalQuery("P1   &  @x")).toBe("p1 & @x");
    expect(canonicalQuery("broken (")).toBe("broken (");
  });

  it("saveCurrentAsView keeps the list's query, v1 filters, grouping and sort", () => {
    const kv = fakeKV({
      "shards.view.project:n-1": JSON.stringify({ v: 2, layout: "table", grouping: ["due"], sorting: [{ by: "priority", dir: "desc" }], query: "p1 | p2", density: "compact", filters: { labels: ["ui"] } }),
    });
    const store = newStore(kv);
    const id = store.saveCurrentAsView("project:n-1", "Launch urgent") as string;
    const saved = store.snapshot().byId.get(id);
    expect(saved?.name).toBe("Launch urgent");
    expect(saved?.state).toMatchObject({ layout: "table", grouping: ["due"], sorting: [{ by: "priority", dir: "desc" }], density: "compact" });
    expect(saved?.state.filters).toBeUndefined();
    const q = saved?.state.query ?? "";
    expect(parseQuery(q).ok).toBe(true);
    expect(q).toContain("#n-1");
    expect(q).toContain("@ui");
    expect(q).toContain("(p1 | p2)");
  });

  it("saveCurrentAsView on an untouched list saves just the scope, and a v1 project list loses section grouping safely", () => {
    const kv = fakeKV({ "shards.view.project:n-1": JSON.stringify({ group: "section", sort: "due", dir: "asc" }) });
    const store = newStore(kv);
    const a = store.saveCurrentAsView("label:ui", "UI") as string;
    expect(store.snapshot().byId.get(a)?.state.query).toBe("@ui");
    const b = store.saveCurrentAsView("project:n-1", "P") as string;
    expect(store.snapshot().byId.get(b)?.state).toMatchObject({ query: "#n-1", grouping: ["default"], sorting: [{ by: "due", dir: "asc" }] });
  });
});

describe("review-fix save as view keeps the other grouping levels", () => {
  it("a project list grouped by section then priority saves the priority level", () => {
    const kv = fakeKV({ "shards.view.project:n-1": JSON.stringify({ v: 2, grouping: ["section", "priority"], sorting: [{ by: "due", dir: "asc" }] }) });
    const store = newStore(kv);
    const id = store.saveCurrentAsView("project:n-1", "P") as string;
    expect(store.snapshot().byId.get(id)?.state).toMatchObject({ grouping: ["priority"], sorting: [{ by: "due", dir: "asc" }] });
    const other = store.create("Made", state({ grouping: ["section", "due", "priority"] })) as string;
    expect(store.snapshot().byId.get(other)?.state.grouping).toEqual(["due", "priority"]);
  });
});

describe("ttv/13 helpers", () => {
  it("foldFilters turns v1 filters into query text", () => {
    const folded = foldFilters(state({ filters: { priority: ["urgent"] }, query: "@a" }));
    expect(folded.filters).toBeUndefined();
    expect(folded.query).toBe("p1 & @a");
    const plain = state({ query: "p1" });
    expect(foldFilters(plain)).toBe(plain);
  });

  it("workingFromRaw falls back to the saved state", () => {
    const saved = state({ query: "p1" });
    expect(workingFromRaw(null, saved, "a")).toBe(saved);
    expect(workingFromRaw("nope", saved, "a")).toBe(saved);
    expect(workingFromRaw(JSON.stringify({ v: 2, query: "p3" }), saved, "a").query).toBe("p3");
  });

  it("maps routes to the list's ViewId", () => {
    expect(viewIdForRoute("project", { id: "n-1" })).toBe("project:n-1");
    expect(viewIdForRoute("label", { name: "ui" })).toBe("label:ui");
    expect(viewIdForRoute("view", { id: "v-1" })).toBe("view:v-1");
    expect(viewIdForRoute("inbox", {})).toBe("inbox");
    expect(viewIdForRoute("notes", {})).toBeNull();
    expect(viewIdForRoute("project", {})).toBeNull();
  });

  it("applies Display patches to a state", () => {
    const s = state();
    expect(applyOptionsPatch(s, { group: "project" }).grouping).toEqual(["project"]);
    expect(applyOptionsPatch(s, { sort: "due" }).sorting).toEqual([{ by: "due", dir: "asc" }]);
    const sorted = state({ sorting: [{ by: "due", dir: "asc" }, { by: "title", dir: "asc" }] });
    expect(applyOptionsPatch(sorted, { dir: "desc" }).sorting).toEqual([{ by: "due", dir: "desc" }, { by: "title", dir: "asc" }]);
    expect(applyOptionsPatch(sorted, { sort: "manual" }).sorting).toEqual([]);
    expect(applyOptionsPatch(s, { dir: "desc" }).sorting).toEqual([]);
    expect(applyOptionsPatch(s, { density: "compact" }).density).toBe("compact");
  });

  it("tasksForQuery matches open and claimed tasks and reports a bad query", () => {
    const task = (id: string, over: Partial<Task>) => ({ id, type: "task", title: id, tags: [], status: "open", priority: "normal", owner: "me", claimed_by: null, project: null, ...over }) as unknown as Task;
    const all = [task("a", { priority: "urgent" }), task("b", { status: "done", priority: "urgent" }), task("c", { status: "claimed", priority: "urgent" }), task("d", {})];
    const ok = tasksForQuery(all, "p1");
    expect(ok.ok && ok.tasks.map((t) => t.id)).toEqual(["a", "c"]);
    const every = tasksForQuery(all, "");
    expect(every.ok && every.tasks.map((t) => t.id)).toEqual(["a", "c", "d"]);
    const bad = tasksForQuery(all, "p1 &");
    expect(bad.ok).toBe(false);
  });
});

describe("saved view icon", () => {
  it("stores, clears and copies an optional shard icon, and round-trips through export/import", () => {
    const kv = fakeKV();
    const store = newStore(kv);
    const id = store.create("Launch", DEFAULT_VIEW_STATE, "facet") as string;
    expect(store.snapshot().byId.get(id)?.icon).toBe("facet");
    const copy = store.duplicate(id) as string;
    expect(store.snapshot().byId.get(copy)?.icon).toBe("facet");
    expect(store.setIcon(id, "chip")).toBe(true);
    expect(store.snapshot().byId.get(id)?.icon).toBe("chip");
    const exported = store.exportJson();
    expect(store.setIcon(id, null)).toBe(true);
    expect("icon" in (store.snapshot().byId.get(id) ?? {})).toBe(false);
    const other = newStore(fakeKV());
    other.importJson(exported, "replace");
    expect(other.snapshot().views.map((v) => v.icon)).toEqual(["chip", "facet"]);
  });

  it("keeps schema v1 readable: no icon, or an unknown or invalid one, is ignored", () => {
    const kv = fakeKV({
      [SAVED_VIEWS_KEY]: JSON.stringify({
        v: 1,
        order: ["a", "b", "c", "d"],
        views: [
          { id: "a", name: "Old", state: serializeViewState(DEFAULT_VIEW_STATE) },
          { id: "b", name: "Bad", state: serializeViewState(DEFAULT_VIEW_STATE), icon: "diamond" },
          { id: "c", name: "Proto", state: serializeViewState(DEFAULT_VIEW_STATE), icon: "constructor" },
          { id: "d", name: "Good", state: serializeViewState(DEFAULT_VIEW_STATE), icon: "scar" },
        ],
      }),
    });
    expect(newStore(kv).snapshot().views.map((v) => v.icon)).toEqual([undefined, undefined, undefined, "scar"]);
  });

  it("saveCurrentAsView keeps the chosen icon", () => {
    const store = newStore();
    const id = store.saveCurrentAsView("inbox", "Inbox copy", {}, "cluster") as string;
    expect(store.snapshot().byId.get(id)?.icon).toBe("cluster");
  });
});
