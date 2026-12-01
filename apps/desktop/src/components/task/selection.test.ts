// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Task } from "@/lib/types";
import {
  clearMulti,
  clearVisibleOrder,
  dedupeRowIds,
  extendSelection,
  moveSelection,
  multiIds,
  rangeBetween,
  registerTasks,
  rowTask,
  select,
  selectedId,
  setVisibleOrder,
  stepId,
  toggleMulti,
  unregisterTasks,
  visibleRowIds,
} from "./selection";

describe("rangeBetween", () => {
  const ids = ["a", "b", "c", "d"];
  it("selects inclusively in either direction", () => {
    expect(rangeBetween(ids, "b", "d")).toEqual(["b", "c", "d"]);
    expect(rangeBetween(ids, "d", "b")).toEqual(["b", "c", "d"]);
    expect(rangeBetween(ids, "c", "c")).toEqual(["c"]);
  });
  it("falls back to the target when the anchor left the screen", () => {
    expect(rangeBetween(ids, "zz", "b")).toEqual(["b"]);
    expect(rangeBetween(ids, "a", "zz")).toEqual([]);
  });
});

describe("dedupeRowIds / stepId (a multi-label task repeats under Label grouping)", () => {
  const rows = ["a", "b", "a", "c"];
  it("keeps the first occurrence", () => {
    expect(dedupeRowIds(rows)).toEqual(["a", "b", "c"]);
  });
  it("j from b reaches c instead of bouncing back to a copy of a", () => {
    expect(stepId(dedupeRowIds(rows), "b", 1)).toBe("c");
    expect(stepId(dedupeRowIds(rows), "c", -1)).toBe("b");
  });
});

describe("toggleMulti (x / ⌘-click)", () => {
  beforeEach(() => {
    clearMulti();
    select(null);
  });

  it("adds the focused id and removes it again on a second call", () => {
    select("a");
    expect([...toggleMulti("a")]).toEqual(["a"]);
    expect([...toggleMulti("a")]).toEqual([]);
  });

  it("extends an existing multi-selection instead of replacing it", () => {
    select("a");
    toggleMulti("a");
    expect([...toggleMulti("b")]).toEqual(["a", "b"]);
  });
});

const fixture = (id: string): Task =>
  ({ id, type: "task", title: id, tags: [], status: "open", priority: "normal", blocks: [], blocked_by: [] }) as unknown as Task;

/** jsdom has no layout, so `offsetParent` is always null: treat every row as shown unless `data-hidden`. */
const offsetParent = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetParent");

function mountDom(ids: readonly string[], hidden: readonly string[] = []) {
  document.body.innerHTML = `<div id="main">${ids
    .map((id) => `<div data-task-row="${id}"${hidden.includes(id) ? " data-hidden" : ""}></div>`)
    .join("")}</div>`;
}

beforeEach(() => {
  Object.defineProperty(HTMLElement.prototype, "offsetParent", {
    configurable: true,
    get(this: HTMLElement) {
      return this.hasAttribute("data-hidden") ? null : this.parentNode;
    },
  });
  Element.prototype.scrollIntoView = () => {};
});

afterEach(() => {
  if (offsetParent) Object.defineProperty(HTMLElement.prototype, "offsetParent", offsetParent);
  document.body.innerHTML = "";
  for (const s of ["a", "b", "c"]) {
    clearVisibleOrder(s);
    unregisterTasks(s);
  }
  clearMulti();
  select(null);
});

describe("ttv/8 selection registry: keyboard flow under both sources", () => {
  const ids = ["r1", "r2", "r3", "r4", "r5"];
  const sources = {
    "explicit order": () => {
      mountDom(ids);
      setVisibleOrder("a", ids);
    },
    "DOM fallback": () => mountDom(ids),
  };

  for (const [name, arrange] of Object.entries(sources)) {
    describe(name, () => {
      beforeEach(arrange);

      it("j/k move the cursor and clamp at both ends", () => {
        expect(visibleRowIds()).toEqual(ids);
        moveSelection(1);
        expect(selectedId()).toBe("r1");
        moveSelection(1);
        moveSelection(1);
        expect(selectedId()).toBe("r3");
        moveSelection(-1);
        expect(selectedId()).toBe("r2");
        for (let i = 0; i < 9; i++) moveSelection(1);
        expect(selectedId()).toBe("r5");
      });

      it("Shift+J/K extends and shrinks the range from the anchor", () => {
        select("r2");
        extendSelection(1);
        extendSelection(1);
        expect(multiIds()).toEqual(["r2", "r3", "r4"]);
        extendSelection(-1);
        expect(multiIds()).toEqual(["r2", "r3"]);
      });

      it("x / Cmd-click toggles rows and multiIds keeps display order", () => {
        select("r4");
        toggleMulti("r4");
        toggleMulti("r2");
        expect(multiIds()).toEqual(["r2", "r4"]);
        toggleMulti("r4");
        expect(multiIds()).toEqual(["r2"]);
      });
    });
  }
});

describe("ttv/8 selection registry: sources", () => {
  it("the explicit order wins over the DOM and is deduped (label groups repeat a task)", () => {
    mountDom(["d1", "d2"]);
    setVisibleOrder("a", ["m", "n", "m", "o"]);
    expect(visibleRowIds()).toEqual(["m", "n", "o"]);
  });

  it("falls back to the DOM walk with no source, and skips hidden rows there", () => {
    mountDom(["d1", "d2", "d3"], ["d2"]);
    expect(visibleRowIds()).toEqual(["d1", "d3"]);
    setVisibleOrder("a", []);
    expect(visibleRowIds()).toEqual(["d1", "d3"]);
  });

  it("an explicit order lets collapsed rows stay out and unmounted rows stay in", () => {
    mountDom(["r1", "r2", "r3"]);
    setVisibleOrder("a", ["r1", "r3", "far-below"]);
    expect(visibleRowIds()).toEqual(["r1", "r3", "far-below"]);
    select("r3");
    moveSelection(1);
    expect(selectedId()).toBe("far-below");
  });

  it("the most recently set non-empty source wins; re-setting a source makes it current", () => {
    setVisibleOrder("a", ["a1"]);
    setVisibleOrder("b", ["b1"]);
    expect(visibleRowIds()).toEqual(["b1"]);
    setVisibleOrder("a", ["a2"]);
    expect(visibleRowIds()).toEqual(["a2"]);
    setVisibleOrder("b", []);
    expect(visibleRowIds()).toEqual(["a2"]);
  });

  it("clearing the winning source hands over to the previous one, then to the DOM", () => {
    mountDom(["d1"]);
    setVisibleOrder("a", ["a1"]);
    setVisibleOrder("b", ["b1"]);
    clearVisibleOrder("b");
    expect(visibleRowIds()).toEqual(["a1"]);
    clearVisibleOrder("a");
    expect(visibleRowIds()).toEqual(["d1"]);
    clearVisibleOrder("a");
    expect(visibleRowIds()).toEqual(["d1"]);
  });

  it("rowTask resolves registered tasks, replaced and removed with their source", () => {
    expect(rowTask("t1")).toBeNull();
    registerTasks("a", [fixture("t1"), fixture("t2")]);
    expect(rowTask("t2")?.id).toBe("t2");
    registerTasks("a", [fixture("t1")]);
    expect(rowTask("t2")).toBeNull();
    registerTasks("b", [fixture("t2")]);
    expect(rowTask("t2")?.id).toBe("t2");
    unregisterTasks("a");
    unregisterTasks("b");
    expect(rowTask("t1")).toBeNull();
    expect(rowTask(null)).toBeNull();
  });
});
