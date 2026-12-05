import { describe, expect, it } from "vitest";
import type { Task } from "@/lib/types";
import { droppedFields, inverseOf, optimisticClaim, toPreview, toWire, undoFor } from "./patch";

function task(over: Partial<Task> = {}): Task {
  return {
    id: "t-1",
    type: "task",
    title: "T",
    tags: ["a"],
    owner: "lennard",
    created: null,
    updated: null,
    status: "open",
    priority: "high",
    claimed_by: null,
    project: null,
    blocks: [],
    blocked_by: [],
    ...over,
  };
}

describe("toWire", () => {
  it("turns null on clearable keys into the core's empty-string clear", () => {
    expect(toWire({ due: null, section: null, project: "", order: null })).toEqual({ due: "", section: "", project: "", order: "" });
  });
  it("drops null on non-clearable keys and keeps values", () => {
    expect(toWire({ title: "x", priority: undefined, due: "2026-10-16" })).toEqual({ title: "x", due: "2026-10-16" });
  });
});

describe("toPreview", () => {
  it("shows an empty-string clear as unset", () => {
    expect(toPreview({ due: "", title: "x" })).toEqual({ due: null, title: "x" });
  });
});

describe("inverseOf", () => {
  it("restores unset fields with an empty string, set fields with their value", () => {
    const before = task({ due: "2026-10-15", section: undefined });
    expect(inverseOf(before, { due: null, section: "api", tags: "+b" })).toEqual({ due: "2026-10-15", section: "", tags: "=a" });
  });
  it("restores priority and skips status", () => {
    expect(inverseOf(task({ priority: null }), { priority: "urgent", status: "open" })).toEqual({ priority: "normal" });
  });
});

describe("droppedFields", () => {
  it("reports set v2 fields the response lacks, never a clear", () => {
    expect(droppedFields({ due: "2026-10-16", section: "" }, task())).toEqual(["due"]);
    expect(droppedFields({ due: "2026-10-16" }, task({ due: "2026-10-16" }))).toEqual([]);
  });
});

describe("undoFor (owner cannot be cleared through the core)", () => {
  it("is null when the drop only sets owner on an unowned task", () => {
    expect(undoFor(task({ owner: null }), { owner: "ann" })).toBeNull();
  });
  it("restores a previous owner", () => {
    expect(undoFor(task({ owner: "lennard" }), { owner: "ann" })).toEqual({ owner: "lennard" });
  });
  it("keeps the restorable part of a mixed drop", () => {
    expect(undoFor(task({ owner: null, due: "2026-10-15" }), { owner: "ann", due: null })).toEqual({ due: "2026-10-15" });
  });
});

describe("optimisticClaim", () => {
  const base = { claim_harness: "opencode", claim_session: "s1", claim_label: "x", claim_link: "l" };
  const cleared = { claim_harness: null, claim_session: null, claim_label: null, claim_link: null };
  it("release clears claim_* keys", () => {
    const x = optimisticClaim({ ...task(), status: "claimed", claimed_by: "a", ...base } as Task, true, null);
    expect(x).toMatchObject({ status: "open", claimed_by: null, ...cleared });
  });
  it("claim sets claim_* keys to null", () => {
    const x = optimisticClaim({ ...task(), status: "open", ...base } as Task, false, "me");
    expect(x).toMatchObject({ status: "claimed", claimed_by: "me", ...cleared });
  });
});
