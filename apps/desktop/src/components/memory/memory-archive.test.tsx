/**
 * R35 in the memory surface: an archived project is hidden from the pickers.
 *
 * The rule under test is the requirement's own sentence, "Archive MUST hide the project from the
 * sidebar and the pickers", applied where the memories surface offers a project: the new-memory
 * dialog, the detail panel's Project select, and the list's Project facet. Resolution is the other
 * half of the rule and is asserted too: a memory that already points at an archived project keeps
 * its title, and can keep that value.
 *
 * Like the rest of this app's component tests there is no DOM on this host, so each component is
 * rendered with `renderToStaticMarkup`. Radix's `Select` content only exists when its portal is
 * open and a `Dialog` renders into a portal, so those two primitives are replaced with recorders
 * that render their children verbatim — the `SelectItem`s below are the shipped ones.
 */
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Memory, Project } from "@/lib/types";

/* ---------------------------------------------------------------- fixtures */

const projects: Project[] = [
  { id: "p-garden", title: "Garden", color: null, sections: [], open_count: 2, order: 0 },
  { id: "p-old", title: "Old launch", color: null, sections: [], open_count: 0, archived: true, order: 1 },
];

/** What `useProjects()` answers; a test can set it to `undefined` for the loading window. */
let projectRows: Project[] | undefined = projects;

function mem(over: Partial<Memory> & { id: string }): Memory {
  return {
    type: "memory",
    title: over.id,
    tags: [],
    owner: "claude-code",
    created: "2026-10-01T00:00:00Z",
    updated: "2026-10-15T12:00:00Z",
    kind: "fact",
    scope: "shared",
    project: null,
    importance: 3,
    source: null,
    expires: null,
    superseded_by: null,
    ...over,
  };
}

/* ------------------------------------------------------------------ mocks */

vi.mock("@/components/ui/select", () => {
  const Pass = ({ children }: { children?: unknown }) => <div>{children as never}</div>;
  return {
    Select: Pass,
    SelectTrigger: Pass,
    SelectValue: Pass,
    SelectContent: Pass,
    SelectItem: ({ value, children }: { value: string; children?: unknown }) => (
      <div data-select-value={value}>{children as never}</div>
    ),
  };
});

vi.mock("@/components/ui/dialog", () => {
  const Pass = ({ children }: { children?: unknown }) => <div>{children as never}</div>;
  return {
    Dialog: Pass,
    DialogContent: Pass,
    DialogDescription: Pass,
    DialogFooter: Pass,
    DialogHeader: Pass,
    DialogTitle: Pass,
  };
});

vi.mock("@/lib/hooks", () => ({
  useMe: () => "lennard",
  useMembers: () => ({ data: [{ id: "lennard", name: "Lennard", kind: "human" }], isLoading: false }),
  useMemberMap: () => new Map([["lennard", { id: "lennard", name: "Lennard", kind: "human" }]]),
  useProjects: () => ({ data: projectRows, isLoading: false }),
}));

vi.mock("./hooks", () => ({
  useCreateMemory: () => ({ mutate: vi.fn(), isPending: false }),
  useMemory: () => ({ data: null, isLoading: false }),
  useUpdateMemory: () => ({ mutate: vi.fn(), isPending: false }),
  useForgetMemory: () => ({ mutate: vi.fn(), isPending: false }),
  useSetMemoryBody: () => ({ mutate: vi.fn(), isPending: false }),
  useAppendMemory: () => ({ mutate: vi.fn(), isPending: false }),
}));

vi.mock("@/lib/router", () => ({
  useRouteQuery: () => new URLSearchParams(),
  setRouteQuery: vi.fn(),
}));

vi.mock("@/lib/now", () => ({ useNow: () => new Date("2026-12-04T08:00:00Z") }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { FilterRail } from "./FilterRail";
import type { MemoryFilters } from "./memory-utils";
import { MemoryDetail, ProjectSelect } from "./MemoryDetail";
import { MemoryDialog } from "./MemoryDialog";

/** The route's default state for the memory list — no filter applied. */
const NO_FILTERS: MemoryFilters = {
  text: "",
  kinds: [],
  scope: null,
  project: null,
  owner: null,
  minImportance: 0,
  includeExpired: false,
  includeSuperseded: false,
};

beforeEach(() => {
  vi.clearAllMocks();
  projectRows = projects;
});

/* ------------------------------------------------------------------ tests */

describe("R35 — the new-memory dialog's Project picker", () => {
  it("offers the active projects and never an archived one", () => {
    const html = renderToStaticMarkup(<MemoryDialog open onOpenChange={() => {}} />);
    expect(html).toContain("Garden");
    expect(html).not.toContain("Old launch");
  });
});

describe("R35 — the memory detail's Project select", () => {
  it("does not offer an archived project for a memory that has none", () => {
    const html = renderToStaticMarkup(<ProjectSelect value={null} onChange={() => {}} />);
    expect(html).toContain("Garden");
    expect(html).not.toContain("Old launch");
  });

  it("still shows the title of an archived project the memory already points at", () => {
    const html = renderToStaticMarkup(<ProjectSelect value="p-old" onChange={() => {}} />);
    expect(html).toContain("Old launch");
  });
});

describe("R35 — the memory list's Project facet", () => {
  it("lists an active project as a filter value, not an archived one", () => {
    const all = [mem({ id: "m-garden", project: "p-garden" }), mem({ id: "m-old", project: "p-old" })];
    const html = renderToStaticMarkup(<FilterRail all={all} filters={NO_FILTERS} />);
    expect(html).toContain("Garden");
    expect(html).not.toContain("Old launch");
  });

  it("keeps an archived project visible while it is the active filter (resolution)", () => {
    const all = [mem({ id: "m-old", project: "p-old" })];
    const html = renderToStaticMarkup(
      <FilterRail all={all} filters={{ ...NO_FILTERS, project: "p-old" }} />,
    );
    expect(html).toContain("Old launch");
  });

  it("still offers a project id the project list does not know (not archived, so not hidden)", () => {
    const all = [mem({ id: "m-gone", project: "p-gone" }), mem({ id: "m-old", project: "p-old" })];
    const html = renderToStaticMarkup(<FilterRail all={all} filters={NO_FILTERS} />);
    expect(html).toContain("p-gone");
    expect(html).not.toContain("Old launch");
  });

  it("offers nothing but the active filter while the project list has not loaded", () => {
    projectRows = undefined;
    const all = [mem({ id: "m-garden", project: "p-garden" }), mem({ id: "m-old", project: "p-old" })];
    const html = renderToStaticMarkup(<FilterRail all={all} filters={NO_FILTERS} />);
    // An id cannot be classified before the project list arrives, and a raw id is not a project.
    expect(html).not.toContain("p-garden");
    expect(html).not.toContain("p-old");
  });
});

// Keep the named imports honest: MemoryDetail must still export the panel it always did.
void MemoryDetail;
