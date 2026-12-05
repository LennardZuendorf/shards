/**
 * R35's executable table (docs/design/archive-working-set.md § 4 and § 8): every view id in the
 * `ui-contract` manifest declares whether its working set drops or keeps an archived project's rows.
 *
 * Three gates stand between a new view id and an undecided archived policy:
 *   1. `ViewId` -> `VIEW_IDS` / `VIEW_ID_PREFIXES`: `VIEW_ID_MANIFEST_COMPLETE` in `ui-contract.ts`
 *      fails `tsc` when the union gains a member the manifest does not cover.
 *   2. manifest -> `ARCHIVE_POLICY`: its `ids` / `prefixes` are full `Record`s over the manifest,
 *      so `tsc` fails in `archive.ts` until the new entry gets a row.
 *   3. this file: it iterates the manifest at runtime and requires an expectation for every entry.
 *      The maps are `Partial` on purpose, so a missing row is a readable vitest failure, not a
 *      compile error.
 */
import { describe, expect, it } from "vitest";
import type { Task } from "@/lib/types";
import { VIEW_ID_PREFIXES, VIEW_IDS, type ViewId } from "./ui-contract";
import { archivePolicyFor, selectableProjects, workingSetOf, type ArchivePolicy } from "./archive";

type LiteralViewId = (typeof VIEW_IDS)[number];
type ViewIdPrefix = (typeof VIEW_ID_PREFIXES)[number];

/** The decision for each literal view id. Keep in step with ARCHIVE_POLICY.ids and the doc table. */
const EXPECTED_IDS: Partial<Record<LiteralViewId, ArchivePolicy>> = {
  inbox: "keep",
  today: "drop",
  upcoming: "drop",
  waiting: "drop",
};

/** The decision for each prefix family. Keep in step with ARCHIVE_POLICY.prefixes and the doc table. */
const EXPECTED_PREFIXES: Partial<Record<ViewIdPrefix, ArchivePolicy>> = {
  "project:": "keep",
  "label:": "drop",
  "view:": "keep",
};

/** Keyed by the manifest type, so the key cannot drift from `VIEW_IDS`. */
const OMITTED_BY_VIEW_DROPS_ARCHIVED = { waiting: true } satisfies Partial<Record<LiteralViewId, true>>;

const task = (id: string, over: Partial<Task> = {}): Task => ({
  id,
  type: "task",
  title: `Task ${id}`,
  tags: [],
  owner: null,
  created: "2026-11-01T00:00:00Z",
  updated: "2026-11-01T00:00:00Z",
  status: "open",
  priority: "normal",
  claimed_by: null,
  project: null,
  blocks: [],
  blocked_by: [],
  ...over,
});

const liveProject = { id: "p-live", archived: false };
const oldProject = { id: "p-old", archived: true };
const projects = [liveProject, oldProject];

const live = task("t-live", { project: liveProject.id });
const archived = task("t-archived", { project: oldProject.id });
const loose = task("t-loose");
const tasks = [live, archived, loose];

const ALL_ROWS = [live.id, archived.id, loose.id];
const DROP_ROWS = [live.id, loose.id];

/**
 * One representative name per prefix family. The project representative opens the archived
 * project (an archived project still opens from the sidebar's archived list); a family without
 * an entry falls back to "x".
 */
const REPRESENTATIVE_NAME: Partial<Record<ViewIdPrefix, string>> = {
  "project:": oldProject.id,
  "label:": "x",
  "view:": "v1",
};

interface ViewCase {
  id: ViewId;
  /** Where the id came from, for the test name and the failure message. */
  source: string;
  /** The test's expectation map that must carry the decision. */
  map: "EXPECTED_IDS" | "EXPECTED_PREFIXES";
  expected: ArchivePolicy | undefined;
}

// Each prefix family is exercised twice: a named representative and the bare prefix. The bare
// `label:` is a real call site — `useLabels` asks for the label badge scope with no name.
const CASES: ViewCase[] = [
  ...VIEW_IDS.map((id): ViewCase => ({ id, source: "VIEW_IDS", map: "EXPECTED_IDS", expected: EXPECTED_IDS[id] })),
  ...VIEW_ID_PREFIXES.flatMap((prefix): ViewCase[] => {
    const expected = EXPECTED_PREFIXES[prefix];
    const source = `VIEW_ID_PREFIXES "${prefix}"`;
    return [
      { id: `${prefix}${REPRESENTATIVE_NAME[prefix] ?? "x"}`, source, map: "EXPECTED_PREFIXES", expected },
      { id: prefix, source: `${source}, bare`, map: "EXPECTED_PREFIXES", expected },
    ];
  }),
];

/** Every enumerated case whose decision is recorded. Undecided cases fail in their own test below. */
const DECIDED = CASES.filter((c): c is ViewCase & { expected: ArchivePolicy } => c.expected !== undefined);

const undecided = (c: ViewCase) =>
  `View id "${c.id}" (from ${c.source}) has no archived-policy decision. Record "drop" or "keep" in three places: ` +
  `a row in ARCHIVE_POLICY in apps/desktop/src/lib/archive.ts, a row in the table in ` +
  `docs/design/archive-working-set.md § 4, and a row in ${c.map} in apps/desktop/src/lib/archive.test.ts`;

const rowsOf = (view: ViewId) => workingSetOf(tasks, projects, view).tasks.map((t) => t.id);

describe("every manifest view id declares its archived working set", () => {
  it("enumerates every literal id and two ids per prefix family", () => {
    expect(CASES).toHaveLength(VIEW_IDS.length + 2 * VIEW_ID_PREFIXES.length);
  });

  for (const c of CASES) {
    it(`${c.id} (${c.source})`, () => {
      expect(c.expected, undecided(c)).toBeOneOf(["drop", "keep"]);

      const rows = rowsOf(c.id);
      const mismatch = `View id "${c.id}" should ${c.expected} archived rows; if ARCHIVE_POLICY changed on purpose, update docs/design/archive-working-set.md § 4 and ${c.map} too`;
      if (c.expected === "drop") {
        expect(rows, mismatch).not.toContain(archived.id);
        expect(rows, mismatch).toEqual(DROP_ROWS);
      } else {
        expect(rows, mismatch).toContain(archived.id);
        expect(rows, mismatch).toEqual(ALL_ROWS);
      }
    });
  }

  it("covers both directions", () => {
    const policies = new Set(DECIDED.map((c) => c.expected));
    expect([...policies].sort()).toEqual(["drop", "keep"]);
  });

  it("drops archived rows from waiting, the id the old viewDropsArchived omitted", () => {
    const omitted = Object.keys(OMITTED_BY_VIEW_DROPS_ARCHIVED) as LiteralViewId[];
    expect(omitted).toHaveLength(1);
    for (const id of omitted) {
      expect(VIEW_IDS).toContain(id);
      expect(EXPECTED_IDS[id], id).toBe("drop");
      expect(rowsOf(id), id).not.toContain(archived.id);
      expect(rowsOf(id), id).toEqual(DROP_ROWS);
    }
  });
});

describe("archivePolicyFor", () => {
  it("falls to drop for an id outside the table", () => {
    // Object.prototype names (`constructor`, `toString`, `__proto__`, ...) are never own keys of the
    // policy table, so they probe the fallback and the prototype trap at once.
    const outside = Object.getOwnPropertyNames(Object.prototype) as ViewId[];
    expect(outside).toContain("constructor");
    for (const v of outside) {
      expect(CASES.map((c) => c.id), v).not.toContain(v);
      expect(archivePolicyFor(v), v).toBe("drop");
      expect(rowsOf(v), v).toEqual(DROP_ROWS);
    }
  });
});

describe("workingSetOf", () => {
  it("flags only the archived-project task; a task with no project is never archived", () => {
    for (const c of CASES) {
      const ws = workingSetOf(tasks, projects, c.id);
      expect(ws.isArchived(archived), c.id).toBe(true);
      expect(ws.isArchived(live), c.id).toBe(false);
      expect(ws.isArchived(loose), c.id).toBe(false);
      expect([...ws.archivedIds], c.id).toEqual([oldProject.id]);
    }
  });

  it("is not ready while projects are undefined, and a drop view then returns no rows", () => {
    for (const c of DECIDED) {
      const ws = workingSetOf(tasks, undefined, c.id);
      expect(ws.ready, c.id).toBe(false);
      expect(ws.archivedIds.size, c.id).toBe(0);
      expect(
        ws.tasks.map((t) => t.id),
        c.id,
      ).toEqual(c.expected === "drop" ? [] : ALL_ROWS);
    }
  });

  it("is ready once projects load, even when none is archived", () => {
    for (const c of CASES) {
      const ws = workingSetOf(tasks, [], c.id);
      expect(ws.ready, c.id).toBe(true);
      expect(ws.tasks, c.id).toHaveLength(3);
    }
  });

  it("treats undefined tasks as an empty pool", () => {
    for (const c of CASES) expect(workingSetOf(undefined, projects, c.id).tasks, c.id).toEqual([]);
  });

  it("does not mutate its inputs", () => {
    const pool = [...tasks];
    for (const c of CASES) {
      const ws = workingSetOf(pool, projects, c.id);
      expect(ws.tasks, c.id).not.toBe(pool);
    }
    expect(pool).toEqual(tasks);
  });
});

describe("selectableProjects (the offer rule, not the working set)", () => {
  const otherOld = { id: "p-older", archived: true };
  const offered = (current?: string | null) => selectableProjects([...projects, otherOld], current).map((p) => p.id);

  it("keeps a memory's current archived project and still drops another archived project", () => {
    expect(offered(oldProject.id)).toEqual([liveProject.id, oldProject.id]);
    expect(offered(oldProject.id)).not.toContain(otherOld.id);
  });

  it("offers no archived project when the current value is live or empty", () => {
    expect(offered(liveProject.id)).toEqual([liveProject.id]);
    expect(offered(null)).toEqual([liveProject.id]);
    expect(offered()).toEqual([liveProject.id]);
    expect(selectableProjects(undefined, oldProject.id)).toEqual([]);
  });
});
