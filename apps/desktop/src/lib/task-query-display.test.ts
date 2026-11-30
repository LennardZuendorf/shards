import { describe, expect, it } from "vitest";
import { displayQuery, parseQuery, printQuery, queryProjectRefs } from "./task-query";

const PROJECTS = [
  { id: "n-ab12cd", title: "Shards launch" },
  { id: "n-ee99ff", title: "Ops" },
];

describe("re-review project ids in read-only query display", () => {
  it("shows a project id as its title and leaves everything else alone", () => {
    expect(displayQuery("#n-ab12cd & p1", PROJECTS)).toBe('#Shards launch & p1');
    expect(displayQuery("(#n-ab12cd | #n-ee99ff) & @ops", PROJECTS)).toBe('(#Shards launch | #Ops) & @ops');
    expect(displayQuery("!#n-ee99ff", PROJECTS)).toBe("!#Ops");
  });

  it("matches ids case-insensitively, as the evaluator does, and keeps unknown names", () => {
    expect(displayQuery("#N-AB12CD", PROJECTS)).toBe('#Shards launch');
    expect(displayQuery("#Inbox & #n-unknown", PROJECTS)).toBe("#Inbox & #n-unknown");
  });

  it("returns the query byte for byte when no project id is in it or it does not parse", () => {
    for (const q of ["p1   &   @ops", "#Ops", "", "p1 &", "#n-ab12cd &"]) expect(displayQuery(q, PROJECTS), q).toBe(q);
  });

  it("lists each referenced project once, in query order", () => {
    expect(queryProjectRefs("#n-ee99ff & #n-ab12cd & !#n-ee99ff", PROJECTS)).toEqual([PROJECTS[1], PROJECTS[0]]);
    expect(queryProjectRefs("#Ops & p1", PROJECTS)).toEqual([]);
    expect(queryProjectRefs("#n-ab12cd &", PROJECTS)).toEqual([]);
  });

  it("the display text is for reading only: the canonical id form still round-trips", () => {
    const canonical = "#n-ab12cd & p1";
    const parsed = parseQuery(canonical);
    if (!parsed.ok) throw new Error("parse");
    expect(printQuery(parsed.ast)).toBe(canonical);
    displayQuery(canonical, PROJECTS);
    expect(parseQuery(canonical)).toEqual(parsed);
  });
});
