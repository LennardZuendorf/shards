import { describe, expect, it } from "vitest";
import { COLUMNS, SORT_KEYS, columnSpec, compareTasksBy, sortTasksMulti, sortValue, type SortingKey } from "./task-columns";
import { sortTasks } from "./view-options";
import { DIRS, POOL, SORTS } from "./golden-fixtures";
import { compareManual } from "@/components/task/model";
import type { Task } from "./types";

const ids = (ts: readonly Task[]) => ts.map((t) => t.id);

function mk(id: string, over: Partial<Task> = {}): Task {
  return {
    id,
    type: "task",
    title: `Task ${id}`,
    tags: [],
    owner: null,
    created: "2026-10-01T00:00:00Z",
    updated: "2026-10-01T00:00:00Z",
    status: "open",
    priority: "normal",
    claimed_by: null,
    project: null,
    blocks: [],
    blocked_by: [],
    ...over,
  };
}

describe("ttv/5 column registry", () => {
  it("lists every column once in default order", () => {
    expect(COLUMNS.map((c) => c.id)).toEqual(["select", "id", "title", "state", "who", "due", "priority", "labels", "owner", "heldBy", "deadline", "project", "section", "created", "updated"]);
    expect(new Set(COLUMNS.map((c) => c.id)).size).toBe(COLUMNS.length);
  });

  it("gives every sortable column a sort key and no other column one", () => {
    for (const c of COLUMNS) expect(c.sortable).toBe(c.sortKey !== undefined);
    expect(SORT_KEYS).toEqual(expect.arrayContaining(["due", "priority", "title", "created", "updated"]));
  });

  it("keeps select and title always visible, widths above their minimum", () => {
    expect(columnSpec("select")?.hideable).toBe(false);
    expect(columnSpec("title")?.hideable).toBe(false);
    for (const c of COLUMNS) expect(c.defaultWidth).toBeGreaterThanOrEqual(c.minWidth);
  });

  it("maps groupable columns to their grouping", () => {
    expect(columnSpec("due")?.groupable).toBe("due");
    expect(columnSpec("owner")?.groupable).toBe("assignee");
    expect(columnSpec("labels")?.groupable).toBe("label");
    expect(columnSpec("title")?.groupable).toBeNull();
  });
});

describe("ttv/5 accessors", () => {
  it("return undefined, never null, for missing values", () => {
    const t = mk("x", { due: null, deadline: null, owner: null, claimed_by: null, section: null, created: null, updated: null });
    for (const k of SORT_KEYS) {
      const v = sortValue(t, k);
      expect(v === null).toBe(false);
    }
    expect(sortValue(t, "due")).toBeUndefined();
    expect(sortValue(t, "deadline")).toBeUndefined();
    expect(sortValue(t, "owner")).toBeUndefined();
    expect(sortValue(t, "heldBy")).toBeUndefined();
    expect(sortValue(t, "section")).toBeUndefined();
    expect(sortValue(t, "created")).toBeUndefined();
    expect(sortValue(t, "updated")).toBeUndefined();
  });

  it("returns present values", () => {
    const t = mk("x", { due: "2026-10-15", priority: "urgent", owner: "ana" });
    expect(typeof sortValue(t, "due")).toBe("number");
    expect(sortValue(t, "priority")).toBe(0);
    expect(sortValue(t, "owner")).toBe("ana");
  });
});

describe("ttv/5 sortTasksMulti equals sortTasks", () => {
  for (const sort of SORTS) {
    for (const dir of DIRS) {
      it(`${sort} ${dir}`, () => {
        const expected = ids(sortTasks(POOL, sort, dir));
        const keys: SortingKey[] = sort === "manual" ? [] : [{ by: sort, dir }];
        expect(ids(sortTasksMulti(POOL, keys))).toEqual(expected);
        expect(ids([...POOL].sort(compareTasksBy(keys)))).toEqual(expected);
      });
    }
  }

  it("no keys equals manual order", () => {
    expect(ids(sortTasksMulti(POOL, []))).toEqual(ids([...POOL].sort(compareManual)));
  });
});

describe("ttv/5 multi-key", () => {
  const pool = [
    mk("a", { priority: "high", due: "2026-10-20", order: 3 }),
    mk("b", { priority: "urgent", due: "2026-10-22", order: 2 }),
    mk("c", { priority: "high", due: "2026-10-18", order: 1 }),
    mk("d", { priority: "urgent", due: null, order: 5 }),
    mk("e", { priority: "high", due: "2026-10-18", order: 0 }),
    mk("f", { priority: "low", due: "2026-10-01", order: 4 }),
  ];

  it("priority asc then due asc, missing due last", () => {
    const s: SortingKey[] = [
      { by: "priority", dir: "asc" },
      { by: "due", dir: "asc" },
    ];
    expect(ids(sortTasksMulti(pool, s))).toEqual(["b", "d", "e", "c", "a", "f"]);
  });

  it("ties on every key fall back to manual order", () => {
    const s: SortingKey[] = [{ by: "priority", dir: "asc" }];
    expect(ids(sortTasksMulti(pool, s))).toEqual(["b", "d", "e", "c", "a", "f"]);
  });

  it("desc reverses only its own key and keeps missing values last", () => {
    const s: SortingKey[] = [
      { by: "priority", dir: "asc" },
      { by: "due", dir: "desc" },
    ];
    expect(ids(sortTasksMulti(pool, s))).toEqual(["b", "d", "a", "e", "c", "f"]);
    const due: SortingKey[] = [{ by: "due", dir: "desc" }];
    const out = ids(sortTasksMulti(pool, due));
    expect(out).toEqual(["b", "a", "e", "c", "f", "d"]);
  });

  it("matches the comparator and is total", () => {
    const s: SortingKey[] = [
      { by: "due", dir: "desc" },
      { by: "title", dir: "asc" },
    ];
    const cmp = compareTasksBy(s);
    expect(ids([...pool].sort(cmp))).toEqual(ids(sortTasksMulti(pool, s)));
    for (const x of pool) for (const y of pool) if (x !== y) expect(cmp(x, y)).toBe(-cmp(y, x));
  });

  it("sorts titles with the numeric collator and missing text keys last", () => {
    const t = [mk("1", { title: "Task 10" }), mk("2", { title: "task 2" }), mk("3", { title: "Task 1" })];
    expect(ids(sortTasksMulti(t, [{ by: "title", dir: "asc" }]))).toEqual(["3", "2", "1"]);
    const o = [mk("1", { owner: null }), mk("2", { owner: "b" }), mk("3", { owner: "a" })];
    expect(ids(sortTasksMulti(o, [{ by: "owner", dir: "asc" }]))).toEqual(["3", "2", "1"]);
    expect(ids(sortTasksMulti(o, [{ by: "owner", dir: "desc" }]))).toEqual(["2", "3", "1"]);
  });

  it("compares created and updated as ISO strings", () => {
    const t = [mk("1", { created: "2026-09-02T08:00:00Z" }), mk("2", { created: "2026-09-01T08:00:00Z" }), mk("3", { created: null })];
    expect(ids(sortTasksMulti(t, [{ by: "created", dir: "asc" }]))).toEqual(["2", "1", "3"]);
    expect(ids(sortTasksMulti(t, [{ by: "created", dir: "desc" }]))).toEqual(["1", "2", "3"]);
  });
});

describe("ttv/5 purity and timing", () => {
  it("does not mutate its input", () => {
    const input = [...POOL];
    const before = ids(input);
    sortTasksMulti(input, [{ by: "due", dir: "desc" }]);
    expect(ids(input)).toEqual(before);
    expect(sortTasksMulti(input, [])).not.toBe(input);
  });

  it("sorts 2,000 tasks by two keys in under 10 ms", () => {
    const big: Task[] = Array.from({ length: 2000 }, (_, i) =>
      mk(`t${String(i).padStart(4, "0")}`, {
        title: `Task ${(i * 7919) % 2000}`,
        priority: (["urgent", "high", "normal", "low"] as const)[(i * 31) % 4],
        due: i % 5 === 0 ? null : `2026-${String(10 + ((i * 13) % 3)).padStart(2, "0")}-${String(1 + ((i * 17) % 28)).padStart(2, "0")}`,
        order: (i * 104729) % 5000,
      }),
    );
    const s: SortingKey[] = [
      { by: "priority", dir: "asc" },
      { by: "due", dir: "asc" },
    ];
    sortTasksMulti(big, s);
    const runs: number[] = [];
    for (let i = 0; i < 5; i++) {
      const t0 = performance.now();
      sortTasksMulti(big, s);
      runs.push(performance.now() - t0);
    }
    expect(Math.min(...runs)).toBeLessThan(10);
  });
});
