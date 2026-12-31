// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MotionGlobalConfig } from "motion/react";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createDetailDraftStore, DraftContext } from "@/app/detail-draft-state";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ScratchConflict } from "./hooks";
import { ScratchViewer } from "./ScratchViewer";

const pad = vi.hoisted(() => ({
  type: "scratch", name: "plan", agent: "claude-code", tags: [], created: "2026-12-24T09:00:00Z",
  updated: "2026-12-24T10:00:00Z", path: "/vault/scratch/claude-code/plan.md", body: "agent text",
}));
const save = vi.hoisted(() => vi.fn());
vi.mock("./hooks", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./hooks")>()),
  useSetScratch: () => ({ mutateAsync: save, mutate: vi.fn() }),
  useScratch: () => ({ data: pad, isLoading: false, error: null }),
}));
vi.mock("@/lib/hooks", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/hooks")>()),
  useMemberMap: () => new Map(),
}));
vi.mock("@/components/memory/MemoryDialog", () => ({ MemoryDialog: () => null }));

let root: Root;
let store: ReturnType<typeof createDetailDraftStore>;
MotionGlobalConfig.skipAnimations = true;
beforeEach(async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("matchMedia", () => ({ matches: true, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  root = createRoot(document.body.appendChild(document.createElement("div")));
  store = createDetailDraftStore();
  store.write("scratch-editing", { draft: "MY DRAFT", base: "2026-12-24T09:30:00Z" });
  await act(async () => root.render(
    <QueryClientProvider client={new QueryClient()}>
      <DraftContext.Provider value={store}>
        <TooltipProvider><ScratchViewer agent="claude-code" name="plan" onClose={() => {}} /></TooltipProvider>
      </DraftContext.Provider>
    </QueryClientProvider>,
  ));
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

const dialogButtons = () => [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')];

describe("scratch conflict dialog", () => {
  beforeEach(async () => {
    await act(async () => store.write("scratch-conflict", pad));
    // Base UI schedules initial focus after mounting the portal.
    await vi.waitFor(() => expect(document.activeElement).toBe(dialogButtons()[0]));
  });

  it("offers three separate choices with Keep editing focused", () => {
    expect(dialogButtons().map((b) => b.textContent)).toEqual(["Keep editing", "Discard & reload", "Overwrite anyway"]);
    expect(document.activeElement?.textContent).toBe("Keep editing");
  });

  it.each(["Enter (click on the default)", "Escape"])("keeps the draft on %s", async (how) => {
    const el = document.activeElement as HTMLElement;
    // jsdom does not turn Enter into a click; a browser does, for the focused button.
    await act(async () => void (how === "Escape" ? el.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })) : el.click()));
    expect(store.read("scratch-conflict", null)).toBeNull();
    expect(store.read<{ draft: string } | null>("scratch-editing", null)?.draft).toBe("MY DRAFT");
  });

  it("drops the draft only on Discard & reload", async () => {
    await act(async () => dialogButtons()[1].click());
    expect(store.read("scratch-editing", "unset")).toBeNull();
    expect(store.read("scratch-conflict", null)).toBeNull();
  });
});

it("returns to the editor after Keep editing on a conflict raised by the Save button", async () => {
  save.mockRejectedValueOnce(new ScratchConflict(pad as unknown as ScratchConflict["latest"]));
  const button = [...document.querySelectorAll("button")].find((b) => b.textContent === "Save")!;
  button.focus();
  await act(async () => {
    button.click();
    button.blur(); // a browser drops focus from the button that disables itself while saving
  });
  await act(async () => dialogButtons()[0].click());
  await act(async () => void (await new Promise((r) => setTimeout(r, 50))));
  expect(document.activeElement?.getAttribute("data-detail-field")).toBe("scratch-body");
});
