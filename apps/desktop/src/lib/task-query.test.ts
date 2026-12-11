import { describe, expect, it } from "vitest";
import { chipsToQuery, compileQuery, filtersToQuery, parseQuery, printQuery, queryToChips, suggest, tokenize, type QueryContext, type QueryNode } from "./task-query";
import { filterTasks } from "./view-options";
import { FILTER_SETS, NOW, OPEN_IDS, POOL } from "./golden-fixtures";
import type { Task } from "./types";

const ME = "lennard";

function task(id: string, over: Partial<Task> = {}): Task {
  return {
    id,
    type: "task",
    title: `Task ${id}`,
    tags: [],
    owner: null,
    created: null,
    updated: null,
    status: "open",
    priority: "normal",
    claimed_by: null,
    project: null,
    blocks: [],
    blocked_by: [],
    ...over,
  };
}

/** Thu 15 Oct 2026, 09:00 local. */
const now = NOW;

const T = {
  urgent: task("urgent", { priority: "urgent" }),
  high: task("high", { priority: "high" }),
  normal: task("normal", { priority: null }),
  low: task("low", { priority: "low" }),
  overdue: task("overdue", { due: "2026-10-14" }),
  today: task("today", { due: "2026-10-15" }),
  todayTimed: task("todayTimed", { due: "2026-10-15T07:00" }),
  tomorrow: task("tomorrow", { due: "2026-10-16" }),
  week: task("week", { due: "2026-10-20" }),
  later: task("later", { due: "2026-10-22" }),
  noDate: task("noDate"),
  deadline: task("deadline", { deadline: "2026-10-30" }),
  alpha: task("alpha", { project: "p-alpha" }),
  beta: task("beta", { project: "p-beta" }),
  inbox: task("inbox"),
  admin: task("admin", { tags: ["Admin", "ops"] }),
  mine: task("mine", { owner: "lennard" }),
  anas: task("anas", { owner: "ana", claimed_by: "claude", status: "claimed" }),
  blocked: task("blocked", { blocked_by: ["b1"] }),
  blockerGone: task("blockerGone", { blocked_by: ["zz"] }),
  claimed: task("claimed", { status: "claimed", claimed_by: "codex" }),
  done: task("done", { status: "done" }),
  titled: task("titled", { title: "Write the Shards launch plan" }),
};
const ALL = Object.values(T);

const ctx: QueryContext = {
  now,
  me: ME,
  openIds: new Set(["b1"]),
  projects: [
    { id: "p-alpha", title: "Alpha" },
    { id: "p-beta", title: "Shards launch" },
  ],
  resolveMember: (n) => ({ ana: "ana", claude: "claude" })[n.toLowerCase()] ?? null,
};

function parse(src: string): QueryNode {
  const r = parseQuery(src);
  if (!r.ok) throw new Error(`${src}: ${r.error.message}`);
  return r.ast;
}

const select = (src: string, c: QueryContext = ctx, tasks: readonly Task[] = ALL) => {
  const f = compileQuery(parse(src), c);
  return tasks.filter(f).map((t) => t.id);
};

describe("ttv/6 task query terms", () => {
  const cases: [string, string[]][] = [
    ["p1", ["urgent"]],
    ["P2", ["high"]],
    ["p3", ALL.filter((t) => !["urgent", "high", "low"].includes(t.id)).map((t) => t.id)],
    ["p4", ["low"]],
    ["overdue", ["overdue"]],
    ["today", ["today", "todayTimed"]],
    ["TOMORROW", ["tomorrow"]],
    ["next 7 days", ["week"]],
    ["Next   7  Days", ["week"]],
    ["later", ["later"]],
    ["no date", ALL.filter((t) => !t.due).map((t) => t.id)],
    ["has deadline", ["deadline"]],
    ["no deadline", ALL.filter((t) => t.id !== "deadline").map((t) => t.id)],
    ["due before: 2026-10-15", ["overdue"]],
    ["due before: today", ["overdue"]],
    ["due before: tomorrow", ["overdue", "today", "todayTimed"]],
    ["due after: 2026-10-16", ["week", "later"]],
    ["due after: today", ["tomorrow", "week", "later"]],
    ["#Alpha", ["alpha"]],
    ["#alpha", ["alpha"]],
    ['#"Shards launch"', ["beta"]],
    ["#Shards launch", ["beta"]],
    ["#p-beta", ["beta"]],
    ["#Inbox", ALL.filter((t) => !t.project).map((t) => t.id)],
    ["#Nowhere", []],
    ["@admin", ["admin"]],
    ["@OPS", ["admin"]],
    ["@missing", []],
    ["assigned to: me", ["mine"]],
    ["assigned to: ME", ["mine"]],
    ["assigned to: ana", ["anas"]],
    ["assigned to: Ana", ["anas"]],
    ["assigned to: none", ALL.filter((t) => !t.owner).map((t) => t.id)],
    ["held by: claude", ["anas"]],
    ["held by: any", ["anas", "claimed"]],
    ["held by: none", ALL.filter((t) => !t.claimed_by).map((t) => t.id)],
    ["status: open", ALL.filter((t) => t.status === "open").map((t) => t.id)],
    ["status: claimed", ["anas", "claimed"]],
    ["status: blocked", ["blocked"]],
    ["status: ready", ALL.filter((t) => t.status === "open" && t.id !== "blocked").map((t) => t.id)],
    ["search: shards", ["titled"]],
    ['search: "LAUNCH plan"', ["titled"]],
    ["search: the shards launch", ["titled"]],
  ];
  it.each(cases)("%s", (src, ids) => {
    expect(select(src)).toEqual(ids);
  });

  it("assigned to: me matches nothing without a known me", () => {
    expect(select("assigned to: me", { ...ctx, me: null })).toEqual([]);
  });

  it("falls back to the typed name as the member id", () => {
    const { resolveMember: _drop, ...bare } = ctx;
    expect(select("assigned to: ana", bare)).toEqual(["anas"]);
  });

  it("treats a quoted member as a literal name", () => {
    const tasks = [task("a", { owner: "none" }), task("b")];
    expect(select('assigned to: "none"', ctx, tasks)).toEqual(["a"]);
    expect(select("assigned to: none", ctx, tasks)).toEqual(["b"]);
  });

  it("ready needs no open blocker, blocked needs one", () => {
    const open = { ...ctx, openIds: new Set(["b1"]) };
    expect(select("status: ready", open, [T.blocked, T.blockerGone])).toEqual(["blockerGone"]);
    expect(select("status: blocked", open, [T.blocked, T.blockerGone])).toEqual(["blocked"]);
  });

  it("dates compare by day, timed or not", () => {
    expect(select("due before: 2026-10-16", ctx, [T.today, T.todayTimed, T.tomorrow])).toEqual(["today", "todayTimed"]);
    expect(select("due after: 2026-10-15", ctx, [T.today, T.todayTimed, T.tomorrow])).toEqual(["tomorrow"]);
  });
});

describe("ttv/6 task query operators", () => {
  const cases: [string, string[]][] = [
    ["p1 & today", []],
    ["p1 | p2", ["urgent", "high"]],
    ["!p3", ["urgent", "high", "low"]],
    ["!!p1", ["urgent"]],
    ["(today | overdue) & !has deadline", ["overdue", "today", "todayTimed"]],
    ["p1 | p2 & @admin", ["urgent"]],
    ["(p1 | p2) & @admin", []],
    ["!(p1 | p2) & later", ["later"]],
    ["!p1 & !p2 & !p3 & !p4", []],
    ["today & p3 | p1", ["urgent", "today", "todayTimed"]],
    ["p1 | today & p3", ["urgent", "today", "todayTimed"]],
    ["((p1))", ["urgent"]],
    ["  p1\t|\n p2  ", ["urgent", "high"]],
    ["", ALL.map((t) => t.id)],
    ["   ", ALL.map((t) => t.id)],
  ];
  it.each(cases)("%s", (src, ids) => {
    expect(select(src)).toEqual(ids);
  });

  it("binds | weaker than & and ! tightest in the AST", () => {
    expect(parse("p1 | p2 & p3")).toEqual({
      kind: "or",
      args: [
        { kind: "term", term: { type: "priority", level: 1 } },
        {
          kind: "and",
          args: [
            { kind: "term", term: { type: "priority", level: 2 } },
            { kind: "term", term: { type: "priority", level: 3 } },
          ],
        },
      ],
    });
    expect(parse("!p1 & p2")).toMatchObject({ kind: "and", args: [{ kind: "not" }, { kind: "term" }] });
  });

  it("empty or blank source is a match-all AST", () => {
    expect(parse("")).toEqual({ kind: "all" });
    expect(parse(" \n\t")).toEqual({ kind: "all" });
  });

  it("names may hold spaces up to the next operator and may be quoted", () => {
    expect(parse("#Shards launch & p1")).toMatchObject({ kind: "and", args: [{ term: { type: "project", name: "Shards launch" } }, {}] });
    expect(parse('#"Shards & co" | @"a b"')).toMatchObject({ kind: "or", args: [{ term: { type: "project", name: "Shards & co" } }, { term: { type: "label", name: "a b" } }] });
    expect(parse('search: "say \\"hi\\""')).toMatchObject({ term: { type: "search", text: 'say "hi"' } });
    expect(parse('search: 5" pipe')).toMatchObject({ term: { type: "search", text: '5" pipe' } });
  });
});

describe("ttv/6 task query errors", () => {
  const cases: [string, string, number, number][] = [
    ["(p1 & p2", "Missing closing parenthesis", 0, 1],
    ["p1 & (p2 | p3", "Missing closing parenthesis", 5, 1],
    ["p1 & p2)", "Unexpected closing parenthesis", 7, 1],
    [")", "Unexpected closing parenthesis", 0, 1],
    ["()", "Empty parentheses", 0, 2],
    ["p1 &", 'Expected a term after "&"', 3, 1],
    ["p1 | ", 'Expected a term after "|"', 3, 1],
    ["!", 'Expected a term after "!"', 0, 1],
    ["(p1 &)", 'Expected a term after "&"', 4, 1],
    ["& p1", 'Expected a term before "&"', 0, 1],
    ["p1 & | p2", 'Expected a term before "|"', 5, 1],
    ["p1 ! p2", 'Expected "&" or "|" before "!"', 3, 1],
    ["(p1) (p2)", 'Expected "&" or "|" before "("', 5, 1],
    ["(p1 ! p2)", 'Expected "&" or "|" before "!"', 4, 1],
    ["p1 & foo", 'Unknown term "foo"', 5, 3],
    ["today overdue", 'Unknown term "today overdue"', 0, 13],
    ["p5", 'Unknown term "p5"', 0, 2],
    ["bogus: x", 'Unknown term "bogus: x"', 0, 8],
    ["#", "Expected a project name after #", 0, 1],
    ["p1 & # | p2", "Expected a project name after #", 5, 1],
    ["@ ", "Expected a label name after @", 0, 1],
    ['#""', "Expected a project name after #", 0, 1],
    ["search:", 'Expected a value after "search:"', 0, 7],
    ["assigned to:", 'Expected a value after "assigned to:"', 0, 12],
    ["due before: 2026-13-01", 'Expected a date like 2026-12-31, "today" or "tomorrow"', 12, 10],
    ["due after: soon", 'Expected a date like 2026-12-31, "today" or "tomorrow"', 11, 4],
    ["status: done", 'Unknown status "done": use open, claimed, blocked or ready', 8, 4],
    ['#"Shards', "Missing closing quote", 1, 7],
    ['#"a" b', "Unexpected text after the closing quote", 5, 1],
  ];
  it.each(cases)("%s", (src, message, pos, length) => {
    const r = parseQuery(src);
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toEqual({ message, pos, length });
  });
});

describe("ttv/6 task query fuzz", () => {
  const ALPHABET = ["&", "|", "!", "(", ")", "#", "@", ":", '"', "\\", " ", " ", "p1", "p9", "today", "overdue", "no date", "next 7 days", "has deadline", "due before", "due after", "assigned to", "held by", "status", "search", "me", "none", "any", "open", "blocked", "2026-10-15", "Alpha", "x", "é", "\n"];

  function rng(seed: number) {
    let s = seed;
    return () => {
      s = (s * 1664525 + 1013904223) % 4294967296;
      return s / 4294967296;
    };
  }

  it("never throws and ok results round-trip through print and parse", () => {
    const rand = rng(7);
    let ok = 0;
    for (let i = 0; i < 1000; i++) {
      const len = 1 + Math.floor(rand() * 14);
      let src = "";
      for (let k = 0; k < len; k++) src += ALPHABET[Math.floor(rand() * ALPHABET.length)];
      const r = parseQuery(src);
      tokenize(src);
      suggest(src, Math.floor(rand() * (src.length + 1)), { projects: [{ id: "a", title: "Alpha" }], labels: ["x"], members: ["ana"] });
      if (!r.ok) {
        expect(r.error.message).not.toBe("");
        expect(r.error.pos).toBeGreaterThanOrEqual(0);
        expect(r.error.length).toBeGreaterThanOrEqual(1);
        continue;
      }
      ok++;
      const printed = printQuery(r.ast);
      const again = parseQuery(printed);
      expect(again, `${JSON.stringify(src)} -> ${JSON.stringify(printed)}`).toEqual({ ok: true, ast: r.ast });
      compileQuery(r.ast, ctx)(T.mine);
    }
    expect(ok).toBeGreaterThan(50);
  });

  it("round-trips hand-built shapes and awkward names", () => {
    const srcs = ["(p1 | p2) & (today | overdue)", "!(p1 & p2)", "(p1 & p2) & p3", "(p1 | p2) | p3", "!!today", '#"a \\" b" & @"x|y"', 'assigned to: "me" | held by: "any"', 'search: " padded "', "due before: 2026-02-28", "no date | has deadline | next 7 days"];
    for (const src of srcs) {
      const ast = parse(src);
      expect(parse(printQuery(ast)), src).toEqual(ast);
    }
  });
});

describe("ttv/6 task query tokenize", () => {
  const kinds = (src: string) => tokenize(src).map((t) => `${t.kind}:${t.text}`);

  it("classifies operators, terms, names and text", () => {
    expect(kinds("(today | overdue) & assigned to: me")).toEqual(["operator:(", "term:today", "operator:|", "term:overdue", "operator:)", "operator:&", "term:assigned to:", "name:me"]);
    expect(kinds("#Shards launch & search: hello world")).toEqual(["term:#", "name:Shards launch", "operator:&", "term:search:", "text:hello world"]);
  });

  it("marks the rejected range as an error", () => {
    expect(kinds("p1 & foo")).toEqual(["term:p1", "operator:&", "error:foo"]);
    expect(kinds("(p1")).toEqual(["error:(", "term:p1"]);
    expect(kinds('#"abc')).toContainEqual('error:"abc');
  });

  it("ranges index into the source", () => {
    const src = "p1  &  #A b";
    for (const t of tokenize(src)) expect(src.slice(t.start, t.end)).toBe(t.text);
  });
});

describe("ttv/6 task query suggest", () => {
  const sctx: QueryContext = { projects: [{ id: "p1", title: "Alpha" }, { id: "p2", title: "Shards launch" }], labels: ["admin", "ops"], members: ["Ana", "Claude"] };
  const apply = (src: string, s: { from: number; to: number; text: string }) => src.slice(0, s.from) + s.text + src.slice(s.to);

  it("offers every term at the start and after an operator", () => {
    expect(suggest("", 0, sctx).map((s) => s.label)).toContain("overdue");
    const after = suggest("p1 & ", 5, sctx);
    expect(after.map((s) => s.label)).toEqual(expect.arrayContaining(["today", "#", "status:"]));
  });

  it("filters terms by what is typed", () => {
    expect(suggest("p1 & ov", 7, sctx).map((s) => s.text)).toEqual(["overdue"]);
    expect(suggest("no", 2, sctx).map((s) => s.text)).toEqual(["no date", "no deadline"]);
  });

  it("completes projects, labels and members", () => {
    const p = suggest("#sha", 4, sctx);
    expect(p.map((s) => s.label)).toEqual(["Shards launch"]);
    expect(apply("#sha", p[0])).toBe("#Shards launch");
    expect(suggest("@", 1, sctx).map((s) => s.label)).toEqual(["admin", "ops"]);
    const m = suggest("assigned to: ", 13, sctx).map((s) => s.label);
    expect(m).toEqual(["me", "none", "Ana", "Claude"]);
    expect(suggest("held by: a", 10, sctx).map((s) => s.label)).toEqual(["any", "Ana", "Claude"]);
    expect(suggest("status: bl", 10, sctx).map((s) => s.text)).toEqual(["blocked"]);
  });

  it("replaces the whole term under the cursor and quotes awkward names", () => {
    const s = suggest("#al & p1", 3, { projects: [{ id: "x", title: "A & B" }, { id: "y", title: "Alpha" }] });
    expect(s.map((x) => x.label)).toEqual(["Alpha"]);
    expect(apply("#al & p1", s[0])).toBe("#Alpha & p1");
    const q = suggest("#a", 2, { projects: [{ id: "x", title: "A & B" }] });
    expect(apply("#a", q[0])).toBe('#"A & B"');
  });

  it("offers operators after a finished term and nothing for unknown keys", () => {
    expect(suggest("p1 ", 3, sctx).map((s) => s.label)).toEqual(["&", "|"]);
    expect(suggest("(p1) ", 5, sctx).map((s) => s.label)).toEqual(["&", "|"]);
    expect(suggest("zzz: ", 5, sctx)).toEqual([]);
  });

  it("clamps the cursor", () => {
    expect(() => suggest("p1", 99, sctx)).not.toThrow();
    expect(() => suggest("p1", -4, sctx)).not.toThrow();
  });
});

describe("ttv/6 task query chips", () => {
  const chips = (src: string) => queryToChips(parse(src));

  it("shows a conjunction of single-field OR groups as chips", () => {
    const c = chips("(p1 | p2) & @admin & status: blocked");
    expect(c?.map((x) => x.label)).toEqual(["Priority: P1, P2", "Label: admin", "Status: Blocked"]);
    expect(c?.map((x) => x.field)).toEqual(["priority", "label", "status"]);
  });

  it("is null for anything more complex", () => {
    expect(chips("p1 | @admin")).toBeNull();
    expect(chips("(p1 | today) & @admin")).toBeNull();
    expect(chips("!(p1 | p2)")).toBeNull();
    expect(chips("(p1 & p2) & p3")).toBeNull();
  });

  it("allows a single negated term and the empty query", () => {
    expect(chips("!status: blocked")?.map((x) => x.label)).toEqual(["Not Status: Blocked"]);
    expect(chips("")).toEqual([]);
  });

  it("removing a chip rewrites the query text", () => {
    const src = "(p1 | p2) & @admin & status: blocked";
    const c = chips(src) ?? [];
    expect(c[0].remove(src)).toBe("@admin & status: blocked");
    expect(c[1].remove(parse(src))).toBe("(p1 | p2) & status: blocked");
    expect(c[2].remove(src)).toBe("(p1 | p2) & @admin");
    expect(chips("p1")?.[0].remove("p1")).toBe("");
  });

  it("round-trips: chipsToQuery of the chips parses back to the same AST", () => {
    const srcs = ["p1", "(p1 | p2) & (today | overdue) & @admin", "#Shards launch & assigned to: me & !status: blocked", "due before: today & due after: 2026-01-01 & has deadline", "(has deadline | no deadline) & search: x"];
    for (const src of srcs) {
      const ast = parse(src);
      const c = queryToChips(ast);
      expect(c, src).not.toBeNull();
      expect(parse(chipsToQuery(c ?? []))).toEqual(ast);
    }
  });

  it("removing every chip in turn ends at the empty query", () => {
    let text = "(p1 | p2) & @admin & #Alpha";
    for (let guard = 0; guard < 5 && text !== ""; guard++) {
      const c = queryToChips(parse(text));
      expect(c).not.toBeNull();
      text = (c ?? [])[0].remove(text);
    }
    expect(text).toBe("");
  });

  it("chips keep their own semantics: selecting with all chips equals the query", () => {
    const src = "(p1 | p2 | p3) & (overdue | today)";
    const ast = parse(src);
    const viaChips = parse(chipsToQuery(queryToChips(ast) ?? []));
    expect(select(printQuery(viaChips))).toEqual(select(src));
  });
});

describe("ttv/6 task query v1 filter migration", () => {
  const qctx: QueryContext = { now: NOW, me: ME, openIds: OPEN_IDS };

  it.each(Object.entries(FILTER_SETS))("filtersToQuery selects what filterTasks selects: %s", (_name, f) => {
    const q = filtersToQuery(f);
    const parsed = parseQuery(q);
    expect(parsed.ok, q).toBe(true);
    if (!parsed.ok) return;
    const viaQuery = POOL.filter(compileQuery(parsed.ast, qctx)).map((t) => t.id);
    const viaFilter = filterTasks(POOL, f, { now: NOW, openIds: OPEN_IDS }).map((t) => t.id);
    expect(viaQuery).toEqual(viaFilter);
  });

  it("covers every single filter and the negated blocked", () => {
    const sets = [{ priority: ["low"] as const }, { due: ["none"] as const }, { due: ["later", "week"] as const }, { labels: ["home"] }, { assignees: [""] }, { assignees: ["lennard", "zed"] }, { hasDeadline: false }, { blocked: false }, { blocked: true, hasDeadline: false }];
    for (const raw of sets) {
      const f = JSON.parse(JSON.stringify(raw)) as Parameters<typeof filtersToQuery>[0];
      const parsed = parseQuery(filtersToQuery(f));
      expect(parsed.ok).toBe(true);
      if (!parsed.ok) continue;
      expect(POOL.filter(compileQuery(parsed.ast, qctx)).map((t) => t.id), JSON.stringify(f)).toEqual(filterTasks(POOL, f, { now: NOW, openIds: OPEN_IDS }).map((t) => t.id));
    }
  });

  it("prints the migrated text readably", () => {
    expect(filtersToQuery({})).toBe("");
    expect(filtersToQuery(FILTER_SETS["priority+due"])).toBe("(p1 | p2) & (overdue | today | tomorrow | next 7 days)");
    expect(filtersToQuery(FILTER_SETS["labels+assignees"])).toBe("(@admin | @ops) & (assigned to: claude | assigned to: ana | assigned to: none)");
    expect(filtersToQuery(FILTER_SETS["deadline+blocked"])).toBe("has deadline & status: blocked");
    expect(filtersToQuery({ blocked: false })).toBe("!status: blocked");
  });

  it("prints me and display names when given", () => {
    const q = filtersToQuery({ assignees: ["lennard", "ana"] }, { me: "lennard", memberName: (id) => (id === "ana" ? "Ana Smith" : id) });
    expect(q).toBe("assigned to: me | assigned to: Ana Smith");
    expect(filtersToQuery({ priority: ["normal"] })).toBe("p3");
  });

  it("migrated filters show as chips", () => {
    const c = queryToChips(parse(filtersToQuery(FILTER_SETS["priority+due"])));
    expect(c?.map((x) => x.label)).toEqual(["Priority: P1, P2", "Due: Overdue, Today, Tomorrow, Next 7 days"]);
  });
});

describe("ttv/6 task query performance", () => {
  it("evaluates a 4-term query over 2,000 tasks under 8 ms", () => {
    const tasks: Task[] = [];
    for (let i = 0; i < 2000; i++) {
      tasks.push(
        task(`t${i}`, {
          priority: (["urgent", "high", "normal", "low"] as const)[i % 4],
          due: i % 5 === 0 ? null : `2026-10-${String(1 + (i % 28)).padStart(2, "0")}${i % 3 === 0 ? "T10:30" : ""}`,
          tags: i % 7 === 0 ? ["admin"] : [],
          owner: i % 3 === 0 ? "lennard" : null,
          title: `Task number ${i}`,
        }),
      );
    }
    const ast = parse("(today | overdue) & (p1 | p2) & assigned to: me & !@admin");
    const run = () => tasks.filter(compileQuery(ast, ctx)).length;
    run();
    let best = Infinity;
    for (let k = 0; k < 5; k++) {
      const t0 = performance.now();
      run();
      best = Math.min(best, performance.now() - t0);
    }
    expect(best).toBeLessThan(8);
  });
});

describe("review-fix project term matches ids before titles", () => {
  const pool = [task("a", { project: "p-1" }), task("b", { project: "p-2" }), task("c", { project: "p-3" }), task("d", { project: null })];
  const pctx: QueryContext = {
    projects: [
      { id: "p-1", title: "Personal" },
      { id: "p-2", title: "Personal" },
      { id: "p-3", title: "p-1" },
    ],
  };

  it("an id selects that project alone when titles repeat", () => {
    expect(select("#p-1", pctx, pool)).toEqual(["a"]);
    expect(select("#p-2", pctx, pool)).toEqual(["b"]);
  });

  it("an id wins over another project's title", () => {
    expect(select("#p-1", pctx, pool)).toEqual(["a"]);
    expect(select("#P-3", pctx, pool)).toEqual(["c"]);
  });

  it("a title shared by several projects still selects them all", () => {
    expect(select("#Personal", pctx, pool)).toEqual(["a", "b"]);
  });

  it("an id that is not a known project is not an inbox", () => {
    expect(select("#p-9", pctx, pool)).toEqual([]);
  });
});

describe("authoritative readiness projection", () => {
  it("uses full-graph blockers and recurring rest for status filters", () => {
    const blocked = task("reverse", { blocked_by_unsatisfied: ["outside"], available_ready: false });
    const resting = task("resting", { blocked_by_unsatisfied: [], available_ready: false });
    const ready = task("ready", { blocked_by: ["finished"], blocked_by_unsatisfied: [], available_ready: true });
    const rows = [blocked, resting, ready];
    expect(select("status:blocked", ctx, rows)).toEqual(["reverse"]);
    expect(select("status:ready", ctx, rows)).toEqual(["ready"]);
  });
});
