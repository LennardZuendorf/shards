import { describe, expect, it } from "vitest";
import type { Task } from "./types";
import { compileQuery, memberDirectory, parseQuery, queryToChips, suggest } from "./task-query";
import { chipLabel, composeMenuQuery, splitMenuFilters } from "./view-options";

const task = (id: string, over: Partial<Task> = {}): Task => ({
  id,
  type: "task",
  title: id,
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

const MEMBERS = [
  { id: "ann", name: "Xavier" },
  { id: "y", name: "Ann" },
];

function pipeline(members: { id: string; name: string }[], pick: (s: { label: string; text: string }[]) => { text: string }, typed: string, key = "assigned to: ") {
  const dir = memberDirectory(members);
  const q = { resolveMember: dir.resolveMember, members: members.map((m) => ({ name: m.name, ref: dir.memberRef(m.id) })) };
  const src = `${key}${typed}`;
  const chosen = pick(suggest(src, src.length, q));
  const query = `${key}${chosen.text}`;
  const parsed = parseQuery(query);
  if (!parsed.ok) throw new Error(parsed.error.message);
  const chips = queryToChips(parsed.ast) ?? [];
  return { dir, query, parsed, chips, labels: chips.map((c) => chipLabel(c, dir.memberLabel)), q };
}

describe("re-review member names that collide with another member's id", () => {
  const tasks = [task("t-x", { owner: "ann", claimed_by: "ann" }), task("t-y", { owner: "y", claimed_by: "y" })];

  it("the suggestion for Ann inserts the id, so query, chip, menu and list all mean Ann", () => {
    const r = pipeline(MEMBERS, (s) => s.find((x) => x.label.startsWith("Ann")) as { text: string }, "A");
    expect(r.query).toBe("assigned to: y");
    expect(r.dir.resolveMember("y")).toBe("y");
    expect(r.labels).toEqual(["Assignee: Ann"]);
    expect(splitMenuFilters(r.query, { me: null, ...r.dir }).filters.assignees).toEqual(["y"]);
    expect(tasks.filter(compileQuery(r.parsed.ast, r.q)).map((t) => t.id)).toEqual(["t-y"]);
  });

  it("the same holds for held by", () => {
    const r = pipeline(MEMBERS, (s) => s.find((x) => x.label.startsWith("Ann")) as { text: string }, "A", "held by: ");
    expect(r.query).toBe("held by: y");
    expect(r.labels).toEqual(["Held by: Ann"]);
    expect(tasks.filter(compileQuery(r.parsed.ast, r.q)).map((t) => t.id)).toEqual(["t-y"]);
  });

  it("a hand-typed ambiguous name resolves to one member everywhere, and the chip names that member", () => {
    const dir = memberDirectory(MEMBERS);
    const parsed = parseQuery("assigned to: Ann");
    if (!parsed.ok) throw new Error("parse");
    const chips = queryToChips(parsed.ast) ?? [];
    expect(chips.map((c) => chipLabel(c, dir.memberLabel))).toEqual(["Assignee: Xavier"]);
    expect(splitMenuFilters("assigned to: Ann", { me: null, ...dir }).filters.assignees).toEqual(["ann"]);
    expect(tasks.filter(compileQuery(parsed.ast, { resolveMember: dir.resolveMember })).map((t) => t.id)).toEqual(["t-x"]);
  });

  it("a name that no id collides with is still suggested by name", () => {
    const r = pipeline([{ id: "m1", name: "Maya" }], (s) => s[0], "Ma");
    expect(r.query).toBe("assigned to: Maya");
    expect(r.labels).toEqual(["Assignee: Maya"]);
  });

  it("two members with one name show apart in the list and insert their ids", () => {
    const members = [
      { id: "a1", name: "Sam" },
      { id: "a2", name: "Sam" },
    ];
    const dir = memberDirectory(members);
    const list = suggest("assigned to: S", 14, { members: members.map((m) => ({ name: m.name, ref: dir.memberRef(m.id) })) });
    expect(list.map((s) => s.text)).toEqual(["a1", "a2"]);
    expect(new Set(list.map((s) => s.label)).size).toBe(2);
  });
});

describe("re-review member ids with capitals", () => {
  const members = [
    { id: "Ann-Agent", name: "Ann" },
    { id: "Bot-1", name: "Helper" },
    { id: "Bot-2", name: "Helper" },
  ];
  const dir = memberDirectory(members);
  const ctx = { me: null, ...dir };

  it("memberName, memberRef and memberLabel look an id up case-insensitively", () => {
    expect(dir.memberName("ann-agent")).toBe("Ann");
    expect(dir.memberRef("ann-agent")).toBe("Ann");
    expect(dir.memberRef("bot-1")).toBe("Bot-1");
    expect(dir.memberLabel("ANN-AGENT")).toBe("Ann");
  });

  it("menu to query to menu to query is stable for a unique name", () => {
    const q1 = composeMenuQuery({ assignees: ["Ann-Agent"] }, [], ctx);
    expect(q1).toBe("assigned to: Ann");
    const f = splitMenuFilters(q1, ctx).filters;
    expect(composeMenuQuery(f, [], ctx)).toBe(q1);
  });

  it("menu to query to menu to query is stable for an ambiguous name and keeps the id", () => {
    const q1 = composeMenuQuery({ assignees: ["Bot-1"] }, [], ctx);
    expect(q1).toBe("assigned to: Bot-1");
    const f = splitMenuFilters(q1, ctx).filters;
    expect(composeMenuQuery(f, [], ctx)).toBe(q1);
    expect(composeMenuQuery(splitMenuFilters(composeMenuQuery(f, [], ctx), ctx).filters, [], ctx)).toBe(q1);
  });

  it("the chip of the second edit still names the member", () => {
    const f = splitMenuFilters(composeMenuQuery({ assignees: ["Ann-Agent"] }, [], ctx), ctx).filters;
    const q = composeMenuQuery(f, [], ctx);
    const parsed = parseQuery(q);
    if (!parsed.ok) throw new Error("parse");
    expect((queryToChips(parsed.ast) ?? []).map((c) => chipLabel(c, dir.memberLabel))).toEqual(["Assignee: Ann"]);
  });
});
