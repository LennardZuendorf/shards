// @vitest-environment jsdom
/** Which row Enter runs: the real palette and the real cmdk, with the data hooks stubbed. */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
Element.prototype.scrollIntoView = () => {};

const task = vi.hoisted(() => ({ id: "t-1", title: "Ship the slice", owner: "lennard", status: "open", claimed_by: null, priority: "normal", project: null, tags: [] }));

vi.mock("@/app/ui-store", () => ({ paletteStore: { set: () => {}, toggle: () => {}, use: () => true }, openShortcuts: () => {} }));
vi.mock("@/components/ui/sidebar", () => ({ useSidebar: () => ({ toggleSidebar: () => {} }) }));
vi.mock("@/components/task/selection", () => ({ useSelectedId: () => task.id, visibleRowIds: () => [task.id], rowTask: () => task, selectNeighbourOf: () => {}, completeAnimated: () => {} }));
vi.mock("@/components/task/actions", () => ({ useTaskActions: () => ({ me: "lennard" }) }));
vi.mock("@/lib/hooks", () => ({
  useTasks: () => ({ data: [task], isLoading: false, error: null }),
  useTask: () => ({ data: null, error: null }),
  useProjects: () => ({ data: [] }),
  useProjectCounts: () => null,
  useLabels: () => [],
  useMemberMap: () => new Map([["claude-code", { id: "claude-code", name: "Claude Code", kind: "agent" }]]),
  useNoteFiles: () => ({ data: [] }),
}));
vi.mock("@/components/memory/hooks", () => ({ useAllMemories: () => ({ data: [] }) }));
vi.mock("@/components/shared/Avatar", () => ({ MemberAvatar: () => null }));
vi.mock("@/app/routes", () => ({ ROUTES: new Proxy({}, { get: (_t, n) => ({ title: String(n)[0].toUpperCase() + String(n).slice(1), icon: () => null }) }) }));
vi.mock("@/app/detail", () => ({ useDetail: () => ({ target: null }), openTask: () => {}, closeDetail: () => {} }));
vi.mock("@/app/theme", () => ({ useThemeCycle: () => ({ next: "dark", cycle: () => {} }) }));
vi.mock("@/app/quickadd-store", () => ({ openQuickAdd: () => {} }));
vi.mock("@/app/project-dialog-store", () => ({ openAddProject: () => {} }));

import { CommandPalette } from "./CommandPalette";

let root: Root;
let host: HTMLDivElement;
beforeEach(async () => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await act(async () => root.render(<CommandPalette />));
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

const type = (text: string) =>
  act(async () => {
    const input = document.querySelector<HTMLInputElement>("[cmdk-input]")!;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, text);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
const selected = () => document.querySelector('[cmdk-item][aria-selected="true"]')?.getAttribute("data-value") ?? "";

describe("palette hand-off order", () => {
  it.each(["notes", "agents", "settings", "add", "due"])("Enter after %s does not edit the selected task", async (text) => {
    await type(text);
    expect(selected()).not.toBe("");
    expect(selected()).not.toMatch(/^(handoff|task-action):/);
  });

  it.each(["hand", "handoff", "hand off", "assign", "claude", "claude-code", "Code"])("ranks the hand-off first for %s", async (text) => {
    await type(text);
    expect(selected()).toBe("handoff:claude-code");
  });

  it("moves the hand-off back down when the search stops naming it", async () => {
    await type("hand");
    await type("settings");
    expect(selected()).toBe("search everywhere settings");
  });
});
