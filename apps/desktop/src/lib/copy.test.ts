/** Shared clipboard and warning copy. */
import { describe, expect, it } from "vitest";
import { changedOnDisk, copied, notSaved, refusedSave } from "./copy";

describe("copied", () => {
  it.each([undefined, null, ""])("uses the bare confirmation for %s", (noun) => {
    expect(copied(noun)).toBe("Copied");
  });

  it.each(["path", "body", "id", "wikilink"])("names the copied %s", (noun) => {
    expect(copied(noun)).toBe(`Copied the ${noun}`);
  });
});

describe("notSaved", () => {
  it("names the dropped fields and one reason", () => {
    expect(notSaved(["recur"])).toBe("Not saved: recur. This vault’s core is older than the app.");
    expect(notSaved(["due", "labels"])).toContain("due, labels");
  });
});

describe("refusedSave", () => {
  it("names the writer whose newer text was kept", () => {
    expect(refusedSave("description", "claude")).toBe("Can’t save — claude changed this description since");
    expect(refusedSave("description", null)).toBe("Can’t save — this description changed on disk since you started");
  });
});

describe("changedOnDisk", () => {
  it("names who moved the source on, and when", () => {
    expect(changedOnDisk("claude", "10:42")).toBe("Changed on disk by claude · 10:42");
    expect(changedOnDisk(null, "10:42")).toBe("Changed on disk · 10:42");
    expect(changedOnDisk(null, null)).toBe("Changed on disk");
  });
});
