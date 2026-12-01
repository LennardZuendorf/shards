import { describe, expect, it } from "vitest";
import { SORT_KEYS as COLUMN_SORT_KEYS } from "./task-columns";
import type { ViewId } from "./ui-contract";
import {
  addGroupLevel,
  addSortKey,
  DEFAULT_VIEW_STATE,
  groupLevelChoices,
  LEGACY_SORT_KEYS,
  MAX_GROUP_LEVELS,
  MAX_SORT_KEYS,
  moveGroupLevel,
  nextGroupLevel,
  parseViewState,
  removeGroupLevel,
  removeSortKey,
  serializeViewState,
  setGroupLevel,
  setSortKey,
  SORT_KEYS,
  sortKeyChoices,
  toggleSortDir,
  toLegacyOptions,
  type GroupLevel,
  type SortLevel,
  type ViewStateV2,
} from "./view-state";

const PROJECT: ViewId = "project:p-alpha";
const INBOX: ViewId = "inbox";

describe("ttv/11 sort keys follow the column model", () => {
  it("lists every sort key of task-columns, in the same set", () => {
    expect([...SORT_KEYS].sort()).toEqual([...COLUMN_SORT_KEYS].sort());
  });

  it("keeps widened keys through a v2 round trip", () => {
    const sorting: SortLevel[] = [
      { by: "owner", dir: "desc" },
      { by: "deadline", dir: "asc" },
      { by: "heldBy", dir: "asc" },
    ];
    const s: ViewStateV2 = { ...DEFAULT_VIEW_STATE, sorting };
    expect(parseViewState(JSON.parse(JSON.stringify(serializeViewState(s))), INBOX).sorting).toEqual(sorting);
  });

  it("writes only legacy keys to the v1 mirror: the first level v1 can name, else manual", () => {
    const mirror = (sorting: SortLevel[]) => {
      const out = serializeViewState({ ...DEFAULT_VIEW_STATE, sorting });
      return [out.sort, out.dir];
    };
    expect(mirror([{ by: "owner", dir: "desc" }])).toEqual(["manual", "asc"]);
    expect(mirror([{ by: "owner", dir: "desc" }, { by: "due", dir: "desc" }])).toEqual(["due", "desc"]);
    expect(mirror([{ by: "title", dir: "asc" }, { by: "heldBy", dir: "desc" }])).toEqual(["title", "asc"]);
    for (const by of SORT_KEYS) expect(["manual", ...LEGACY_SORT_KEYS]).toContain(mirror([{ by, dir: "asc" }])[0]);
    expect(toLegacyOptions({ ...DEFAULT_VIEW_STATE, sorting: [{ by: "deadline", dir: "desc" }] }).sort).toBe("manual");
  });

  it("does not read a widened key from a v1 value", () => {
    expect(parseViewState({ group: "default", sort: "owner", dir: "asc" }, INBOX).sorting).toEqual([]);
  });
});

describe("ttv/11 group level edits", () => {
  const scope = { sections: true };

  it("offers default and none at level 1 only, and no dimension another level holds", () => {
    expect(groupLevelChoices(["default"], 0)).toEqual(["default", "none", "due", "priority", "project", "assignee", "label", "status"]);
    expect(groupLevelChoices(["due", "priority"], 1)).not.toContain("due");
    expect(groupLevelChoices(["due", "priority"], 1)).toContain("priority");
    expect(groupLevelChoices(["due", "priority"], 1)).not.toContain("default");
    expect(groupLevelChoices(["due", "priority"], 1)).not.toContain("none");
    expect(groupLevelChoices(["due", "priority"], 0)).toContain("default");
  });

  it("offers section only in project views", () => {
    expect(groupLevelChoices(["due"], 0)).not.toContain("section");
    expect(groupLevelChoices(["due"], 0, scope)).toContain("section");
  });

  it("sets, adds, removes and moves levels", () => {
    expect(setGroupLevel(["default"], 0, "due")).toEqual(["due"]);
    expect(addGroupLevel(["due"])).toEqual(["due", "priority"]);
    expect(addGroupLevel(["due", "priority"])).toEqual(["due", "priority", "project"]);
    expect(setGroupLevel(["due", "priority"], 1, "status")).toEqual(["due", "status"]);
    expect(moveGroupLevel(["due", "priority"], 1, -1)).toEqual(["priority", "due"]);
    expect(moveGroupLevel(["due", "priority"], 0, -1)).toEqual(["due", "priority"]);
    expect(removeGroupLevel(["due", "priority"], 0)).toEqual(["priority"]);
    expect(removeGroupLevel(["due"], 0)).toEqual(["default"]);
  });

  it("default and none replace the path and nothing is added after them", () => {
    expect(setGroupLevel(["due", "priority"], 0, "default")).toEqual(["default"]);
    expect(setGroupLevel(["due", "priority"], 0, "none")).toEqual(["none"]);
    expect(nextGroupLevel(["default"])).toBeNull();
    expect(nextGroupLevel(["none"])).toBeNull();
    expect(addGroupLevel(["default"])).toEqual(["default"]);
  });

  it("refuses a duplicate, a fourth level, a level out of range and section outside projects", () => {
    expect(setGroupLevel(["due", "priority"], 1, "due")).toEqual(["due", "priority"]);
    expect(setGroupLevel(["due"], 0, "section")).toEqual(["due"]);
    expect(setGroupLevel(["due"], 3, "priority")).toEqual(["due"]);
    const full: GroupLevel[] = ["due", "priority", "project"];
    expect(full).toHaveLength(MAX_GROUP_LEVELS);
    expect(addGroupLevel(full)).toEqual(full);
  });

  it("every path it can build is one the parser keeps", () => {
    const scope = { sections: true };
    let path: GroupLevel[] = ["default"];
    const seen = new Set<string>();
    const visit = (p: GroupLevel[], depth: number) => {
      const key = p.join(">");
      if (seen.has(key) || depth > 3) return;
      seen.add(key);
      expect(parseViewState({ v: 2, grouping: p }, PROJECT).grouping, key).toEqual(p);
      for (let i = 0; i < p.length; i++) for (const c of groupLevelChoices(p, i, scope)) visit(setGroupLevel(p, i, c, scope), depth + 1);
      visit(addGroupLevel(p, scope), depth + 1);
      visit(removeGroupLevel(p, 0), depth + 1);
      if (p.length > 1) visit(moveGroupLevel(p, 0, 1), depth + 1);
    };
    visit(path, 0);
    path = ["section", "due", "label"];
    visit(path, 0);
    expect(seen.size).toBeGreaterThan(50);
  });
});

describe("ttv/11 sort key edits", () => {
  it("adds the first unused key, ascending, up to the limit", () => {
    let s: SortLevel[] = [];
    s = addSortKey(s);
    expect(s).toEqual([{ by: "due", dir: "asc" }]);
    s = addSortKey(s);
    s = addSortKey(s);
    expect(s.map((x) => x.by)).toEqual(["due", "deadline", "priority"]);
    expect(s).toHaveLength(MAX_SORT_KEYS);
    expect(addSortKey(s)).toEqual(s);
  });

  it("sets a key, keeps its direction, refuses a repeat and offers section in projects only", () => {
    const s: SortLevel[] = [
      { by: "due", dir: "desc" },
      { by: "title", dir: "asc" },
    ];
    expect(setSortKey(s, 0, "priority")).toEqual([
      { by: "priority", dir: "desc" },
      { by: "title", dir: "asc" },
    ]);
    expect(setSortKey(s, 0, "title")).toEqual(s);
    expect(setSortKey(s, 0, "section")).toEqual(s);
    expect(setSortKey(s, 0, "section", { sections: true })[0]?.by).toBe("section");
    expect(sortKeyChoices(s, 1)).not.toContain("due");
  });

  it("flips a direction and removes a key", () => {
    const s: SortLevel[] = [
      { by: "due", dir: "asc" },
      { by: "title", dir: "asc" },
    ];
    expect(toggleSortDir(s, 1)).toEqual([
      { by: "due", dir: "asc" },
      { by: "title", dir: "desc" },
    ]);
    expect(removeSortKey(s, 0)).toEqual([{ by: "title", dir: "asc" }]);
  });
});
