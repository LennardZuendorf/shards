import { describe, expect, it } from "vitest";
import { readSidebarOpen, shellRoutes, writeSidebarOpen, type KV } from "./nav";
import { PREF_KEYS, navRoutes } from "./ui-contract";

/** In-memory Storage fake; `fail` simulates blocked storage. */
function store(init: Record<string, string> = {}, fail = false): KV & { data: Record<string, string> } {
  const data = { ...init };
  return {
    data,
    getItem: (k) => {
      if (fail) throw new Error("blocked");
      return k in data ? data[k] : null;
    },
    setItem: (k, v) => {
      if (fail) throw new Error("blocked");
      data[k] = v;
    },
  };
}

describe("shellRoutes", () => {
  it("is navRoutes() with settings last", () => {
    expect(shellRoutes()).toEqual([...navRoutes(), "settings"]);
  });
});

describe("sidebar open state", () => {
  it("defaults to open", () => {
    expect(readSidebarOpen(store())).toBe(true);
    expect(readSidebarOpen(store({}, true))).toBe(true);
  });

  it("round-trips closed under PREF_KEYS.sidebarOpen", () => {
    const s = store();
    writeSidebarOpen(false, s);
    expect(s.data[PREF_KEYS.sidebarOpen]).toBe("0");
    expect(readSidebarOpen(s)).toBe(false);
    writeSidebarOpen(true, s);
    expect(readSidebarOpen(s)).toBe(true);
  });
});
