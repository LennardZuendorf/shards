import { describe, expect, it } from "vitest";
import { parseQuickAdd } from "@/lib/quickadd/parse";
import { queueHandoff, shellQuote, taskHandoff, testTaskTitle, verificationPrompt } from "./handoff";

describe("agent handoff", () => {
  it("keeps identity, vault and task explicit and asks before pickup", () => {
    const text = taskHandoff("triage", "t-1234", "/vault one");
    expect(text).toContain('"triage"');
    expect(text).toContain('"/vault one"');
    expect(text).toContain('"t-1234"');
    expect(text).toContain("existing session is unknown");
    expect(text).toContain("both the owner and claimant are the expected identity");
    expect(queueHandoff("triage")).toContain("strict:true");
  });
  it("asks for a read-only queue verification", () => {
    const text = verificationPrompt("triage", "t-1234", "/vault");
    expect(text).toContain("shards_task_list");
    expect(text).toContain("Do not claim or change");
  });
  it("quotes shell arguments containing apostrophes", () => {
    expect(shellQuote("/a b/c'd")).toBe("'/a b/c'\\''d'");
  });
  it("names test tasks uniquely and survives Quick Add parsing", () => {
    const titles = Array.from({ length: 1000 }, testTaskTitle);
    expect(new Set(titles).size).toBe(titles.length);
    for (const title of titles) expect(parseQuickAdd(title)).toMatchObject({ title, due: null, tokens: [] });
  });
});
