// @vitest-environment jsdom
import { act, useState, type ReactElement, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ViewOptions } from "@/lib/ui-contract";
import { DEFAULT_VIEW_OPTIONS } from "@/lib/ui-contract";
import { legacyOptionsOf, storedViewState } from "@/lib/view-options";
import { DEFAULT_VIEW_STATE, parseViewState, type ViewStateV2 } from "@/lib/view-state";

vi.mock("@/components/ui/popover", () => ({
  Popover: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  PopoverTrigger: ({ children }: { children: ReactNode }) => <>{children}</>,
  PopoverContent: ({ children, className: _c, align: _a, ...rest }: { children: ReactNode; className?: string; align?: string }) => <div {...rest}>{children}</div>,
}));

// Radix Select needs pointer geometry jsdom lacks: a native select with the same label and options.
vi.mock("@/components/ui/select", () => {
  const Trigger = () => null;
  const Content = () => null;
  const Item = ({ value, children }: { value: string; children: ReactNode }) => <option value={value}>{children}</option>;
  const Select = ({ value, onValueChange, children }: { value: string; onValueChange: (v: string) => void; children: ReactNode }) => {
    const kids = (Array.isArray(children) ? children : [children]) as ReactElement<{ children?: ReactNode; "aria-label"?: string }>[];
    const trigger = kids.find((k) => k.type === Trigger);
    const content = kids.find((k) => k.type === Content);
    return (
      <select aria-label={trigger?.props["aria-label"]} value={value} onChange={(e) => onValueChange(e.target.value)}>
        {content?.props.children}
      </select>
    );
  };
  return { Select, SelectTrigger: Trigger, SelectContent: Content, SelectItem: Item, SelectValue: () => null };
});

import { DisplayMenu } from "./DisplayMenu";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement | null = null;
let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  host = root = null;
  window.localStorage.clear();
});

const KEY = "shards.view.project:p-alpha";

/** The menu over a state held the way `useViewOptions` holds it: parsed on read, stored with the v1 mirror. */
function V2Harness({ initial, sections = true, onState }: { initial?: ViewStateV2; sections?: boolean; onState?: (s: ViewStateV2) => void }) {
  const [state, setState] = useState<ViewStateV2>(initial ?? DEFAULT_VIEW_STATE);
  onState?.(state);
  const options: ViewOptions = legacyOptionsOf(state, undefined);
  return (
    <DisplayMenu
      options={options}
      onChange={() => {}}
      state={state}
      setState={(patch) =>
        setState((s) => {
          const next = { ...s, ...patch };
          window.localStorage.setItem(KEY, JSON.stringify(storedViewState(next, "asc")));
          return next;
        })
      }
      defaultLabel="Sections"
      sections={sections}
    />
  );
}

function mount(node: ReactElement) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

const q = (sel: string) => host?.querySelector<HTMLElement>(sel) ?? null;
const byLabel = (label: string) => q(`[aria-label="${label}"]`);
const click = (el: Element | null) => {
  expect(el, "element exists").not.toBeNull();
  act(() => {
    (el as HTMLElement).dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
};
function choose(label: string, value: string) {
  const el = byLabel(label) as HTMLSelectElement | null;
  expect(el, label).not.toBeNull();
  const setter = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")?.set;
  act(() => {
    setter?.call(el, value);
    (el as HTMLSelectElement).dispatchEvent(new Event("change", { bubbles: true }));
  });
}
const button = (text: string) => [...(host?.querySelectorAll("button") ?? [])].find((b) => b.textContent?.trim() === text) ?? null;
const stored = () => JSON.parse(window.localStorage.getItem(KEY) ?? "null") as Record<string, unknown>;
const optionValues = (label: string) => [...(byLabel(label)?.querySelectorAll("option") ?? [])].map((o) => (o as HTMLOptionElement).value);

describe("ttv/11 Display menu: group levels", () => {
  it("starts on the delivered grouping with Add level disabled until a grouping is chosen", () => {
    mount(<V2Harness />);
    expect((byLabel("Group by level 1") as HTMLSelectElement).value).toBe("default");
    expect(byLabel("Group by level 2")).toBeNull();
    expect((button("Add level") as HTMLButtonElement).disabled).toBe(true);
    expect(q("[data-active-dot]")).toBeNull();
  });

  it("adds, retargets, reorders and removes levels, writing the v2 grouping and the v1 mirror", () => {
    let seen = DEFAULT_VIEW_STATE;
    mount(<V2Harness onState={(s) => (seen = s)} />);
    choose("Group by level 1", "section");
    expect(seen.grouping).toEqual(["section"]);
    click(button("Add level"));
    expect(seen.grouping).toEqual(["section", "due"]);
    choose("Group by level 2", "priority");
    expect(seen.grouping).toEqual(["section", "priority"]);
    click(byLabel("Move level 2 up"));
    expect(seen.grouping).toEqual(["priority", "section"]);
    expect(stored()).toMatchObject({ v: 2, grouping: ["priority", "section"], group: "priority" });
    click(byLabel("Remove level 1"));
    expect(seen.grouping).toEqual(["section"]);
    click(byLabel("Remove level 1"));
    expect(seen.grouping).toEqual(["default"]);
    expect(stored()).toMatchObject({ grouping: ["default"], group: "default" });
  });

  it("stops at three levels and offers no dimension twice", () => {
    let seen = DEFAULT_VIEW_STATE;
    mount(<V2Harness initial={{ ...DEFAULT_VIEW_STATE, grouping: ["due", "priority"] }} onState={(s) => (seen = s)} />);
    expect(optionValues("Group by level 2")).not.toContain("due");
    expect(optionValues("Group by level 2")).toContain("priority");
    expect(optionValues("Group by level 1")).not.toContain("priority");
    click(button("Add level"));
    expect(seen.grouping).toHaveLength(3);
    expect((button("Add level") as HTMLButtonElement).disabled).toBe(true);
    expect(byLabel("Group by level 4")).toBeNull();
  });

  it("offers default and none at level 1 only, and status at every level", () => {
    mount(<V2Harness initial={{ ...DEFAULT_VIEW_STATE, grouping: ["due", "priority"] }} />);
    expect(optionValues("Group by level 1")).toEqual(expect.arrayContaining(["default", "none", "status"]));
    expect(optionValues("Group by level 2")).not.toContain("default");
    expect(optionValues("Group by level 2")).not.toContain("none");
    expect(optionValues("Group by level 2")).toContain("status");
  });

  it("picking default at level 1 drops the other levels", () => {
    let seen = DEFAULT_VIEW_STATE;
    mount(<V2Harness initial={{ ...DEFAULT_VIEW_STATE, grouping: ["due", "priority"] }} onState={(s) => (seen = s)} />);
    choose("Group by level 1", "default");
    expect(seen.grouping).toEqual(["default"]);
  });

  it("offers section only in project views", () => {
    mount(<V2Harness sections={false} />);
    expect(optionValues("Group by level 1")).not.toContain("section");
    act(() => root?.unmount());
    host?.remove();
    mount(<V2Harness sections />);
    expect(optionValues("Group by level 1")).toContain("section");
  });

  it("every grouping it writes survives the reader", () => {
    mount(<V2Harness />);
    choose("Group by level 1", "section");
    click(button("Add level"));
    click(button("Add level"));
    const parsed = parseViewState(stored(), "project:p-alpha");
    expect(parsed.grouping).toEqual(["section", "due", "priority"]);
  });
});

describe("ttv/11 Display menu: sort keys", () => {
  it("adds, retargets, flips and removes keys, up to three", () => {
    let seen = DEFAULT_VIEW_STATE;
    mount(<V2Harness onState={(s) => (seen = s)} />);
    expect(q("[data-manual-off]")).toBeNull();
    click(button("Add sort"));
    expect(seen.sorting).toEqual([{ by: "due", dir: "asc" }]);
    expect(q("[data-manual-off]")?.textContent).toBe("Manual order is off while sorted");
    click(button("Add sort"));
    click(button("Add sort"));
    expect(seen.sorting.map((s) => s.by)).toEqual(["due", "deadline", "priority"]);
    expect((button("Add sort") as HTMLButtonElement).disabled).toBe(true);
    choose("Sort by key 2", "owner");
    expect(seen.sorting[1]).toEqual({ by: "owner", dir: "asc" });
    click(byLabel("Key 2 ascending; switch to descending"));
    expect(seen.sorting[1]).toEqual({ by: "owner", dir: "desc" });
    click(byLabel("Remove sort key 1"));
    expect(seen.sorting.map((s) => s.by)).toEqual(["owner", "priority"]);
    click(byLabel("Remove sort key 1"));
    click(byLabel("Remove sort key 1"));
    expect(seen.sorting).toEqual([]);
    expect(q("[data-manual-off]")).toBeNull();
  });

  it("offers every column sort key, each once, and the section key in project views only", () => {
    mount(<V2Harness initial={{ ...DEFAULT_VIEW_STATE, sorting: [{ by: "due", dir: "asc" }, { by: "title", dir: "asc" }] }} />);
    expect(optionValues("Sort by key 1")).toEqual(["due", "deadline", "priority", "who", "owner", "heldBy", "section", "created", "updated"].filter((k) => k !== "title"));
    expect(optionValues("Sort by key 1")).not.toContain("title");
    expect(optionValues("Sort by key 2")).toContain("title");
    act(() => root?.unmount());
    host?.remove();
    mount(<V2Harness sections={false} initial={{ ...DEFAULT_VIEW_STATE, sorting: [{ by: "due", dir: "asc" }] }} />);
    expect(optionValues("Sort by key 1")).not.toContain("section");
  });

  it("keeps the legacy mirror to legacy keys", () => {
    mount(<V2Harness />);
    click(button("Add sort"));
    choose("Sort by key 1", "owner");
    expect(stored()).toMatchObject({ sorting: [{ by: "owner", dir: "asc" }], sort: "manual" });
    click(button("Add sort"));
    expect(stored()).toMatchObject({ sorting: [{ by: "owner", dir: "asc" }, { by: "due", dir: "asc" }], sort: "due", dir: "asc" });
  });
});

describe("ttv/11 Display menu: dot, density, reset", () => {
  it("shows the dot for grouping, sorting or density and clears it on reset", () => {
    mount(<V2Harness />);
    expect(q("[data-active-dot]")).toBeNull();
    expect(button("Reset to defaults")).toBeNull();
    choose("Group by level 1", "priority");
    expect(q("[data-active-dot]")).not.toBeNull();
    click(button("Reset to defaults"));
    expect(q("[data-active-dot]")).toBeNull();
    click(button("Add sort"));
    expect(q("[data-active-dot]")).not.toBeNull();
    click(button("Reset to defaults"));
    expect(q("[data-active-dot]")).toBeNull();
    click(button("Compact"));
    expect(q("[data-active-dot]")).not.toBeNull();
    click(button("Reset to defaults"));
    expect(q("[data-active-dot]")).toBeNull();
  });

  it("resets grouping, sorting and density together to the stored defaults", () => {
    let seen = DEFAULT_VIEW_STATE;
    mount(<V2Harness initial={{ ...DEFAULT_VIEW_STATE, grouping: ["due", "label"], sorting: [{ by: "title", dir: "desc" }], density: "compact" }} onState={(s) => (seen = s)} />);
    click(button("Reset to defaults"));
    expect(seen).toMatchObject({ grouping: ["default"], sorting: [], density: "comfortable" });
    expect(stored()).toMatchObject({ grouping: ["default"], sorting: [], density: "comfortable", group: "default", sort: "manual" });
  });
});

describe("ttv/11 Display menu: v1 options without an engine state", () => {
  function LegacyHarness({ onPatch }: { onPatch: (p: Partial<ViewOptions>) => void }) {
    const [o, setO] = useState<ViewOptions>(DEFAULT_VIEW_OPTIONS);
    return (
      <DisplayMenu
        options={o}
        onChange={(p) => {
          onPatch(p);
          setO((x) => ({ ...x, ...p }));
        }}
        defaultLabel="Days"
      />
    );
  }

  it("edits one level and one key through onChange, with no status and no extra levels", () => {
    const patches: Partial<ViewOptions>[] = [];
    mount(<LegacyHarness onPatch={(p) => patches.push(p)} />);
    expect(optionValues("Group by level 1")).not.toContain("status");
    expect(button("Add level")).toBeNull();
    choose("Group by level 1", "due");
    expect(patches.at(-1)).toEqual({ group: "due" });
    click(button("Add sort"));
    expect(patches.at(-1)).toEqual({ sort: "due", dir: "asc" });
    expect((button("Add sort") as HTMLButtonElement).disabled).toBe(true);
    expect(optionValues("Sort by key 1")).not.toContain("owner");
    click(byLabel("Key 1 ascending; switch to descending"));
    expect(patches.at(-1)).toEqual({ sort: "due", dir: "desc" });
    click(button("Reset to defaults"));
    expect(patches.at(-1)).toEqual({ group: "default", sort: "manual", dir: "asc", density: "comfortable" });
  });
});

it("keeps the View label visible at narrow widths", () => {
  mount(<V2Harness />);
  const label = byLabel("View options")?.querySelector("span");
  expect(label?.textContent).toBe("View");
  expect(label?.classList.contains("hidden")).toBe(false);
});
