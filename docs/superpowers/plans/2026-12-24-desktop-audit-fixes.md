# Desktop UI Audit Fixes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix all 15 findings of the 2026-12-24 desktop UI audit.

**Architecture:** Frontend fixes in the shared layers where the cause lives (hotkey layer, overlay primitives, failed-read component), one small Tauri shell change for zoom and the close prompt, and spec changes ahead of the code that needs them. No core, CLI, MCP or host verb changes.

**Tech Stack:** React 19, TypeScript, Tailwind 4, Radix, TanStack Query, vitest, Playwright + axe, Tauri 2 (Rust).

**Spec:** [docs/superpowers/specs/2026-12-24-desktop-audit-fixes-design.md](../specs/2026-12-24-desktop-audit-fixes-design.md)

## Global Constraints

- Work only in this worktree, on branch `claude/fervent-faraday-329d5a`. No pull request, no push to `main`, no release.
- Spec work goes through the `spec` skill; bump `updated:`; `vibe-spec validate` stays at 0 errors.
- React/TypeScript in the frontend, Rust in the shell; the UI reaches the core only through `Host::call`. Tauri 2, never 3.
- No illustrations in empty or error states; the small status icons stay.
- No note creation or editing in the app (R22).
- Minimum window width stays 760px. Verified widths: 1280, 900, 720, 390px, light and dark.
- Throwaway vault only (`bash scripts/demo-vault.sh --force /tmp/shards-demo`); never a real one.
- Do not run `playwright install`; a11y needs `PLAYWRIGHT_BROWSERS_PATH=<scratch>/pw` (if `<scratch>/pw` is gone, recreate it: symlink each entry of `/opt/pw-browsers` into it and add the build number Playwright asks for as a symlink to the installed one).
- Commits: `type(scope): subject`, imperative lowercase, at most 50 characters, ending with the session's `Co-Authored-By` and `Claude-Session` lines.
- macOS and Windows behaviour is reported as unverified.

## Execution

**Dispatch rule (mandatory):** a task brief holds only the task. Every implementer and reviewer prompt also carries the batch preamble, meaning all lines between the batch heading and its first task (test harness, shared commands, ports, path base, screenshot rule), plus this plan's Global Constraints. Paths in a task are relative to the base its preamble names, otherwise to `apps/desktop/src/`.

Order (one implementer at a time; the batches share files):

1. Spec first: **E1**, then **C1**.
2. **A1–A5** (data loss and input).
3. **B1–B5** (visible breakage).
4. **C2–C10** (loading and error states).
5. **D1–D6** (accessibility).
6. **E2–E16** (desktop, palette, polish).
7. Final gate, then whole-branch review.

Models (owner's choice): each task's `**Tier:**` line picks the implementer, **Haiku** or **Sonnet**. Every task review and the final whole-branch review run on **Opus**.

Shared files, so later tasks must read them as already changed: `lib/hotkeys.ts` (A2, E6, E8), `components/ui/sidebar.tsx` (A3), `a11y/run.mjs` (B, D), `views/tasks/SearchView.tsx` (B2, D1), `components/memory/MemoryDetail.tsx` (C6, D3, E5), `views/settings/SettingsView.tsx` (C10, D6), `views/tasks/ProjectView.tsx` (C10, E13: E13 keeps C10's pending and failed-read branches above "Project not found"), `index.css` (D6, E). Line numbers in a task refer to the branch before any task ran; locate by symbol.

Final gate, all run and reported as they are: `pnpm -C apps/desktop build`, `lint`, `test`, `a11y`; `cargo fmt --all --check`; `cargo clippy -p shards-desktop --all-targets --locked -- -D warnings`; `cargo test -p shards-host`; `vibe-spec validate`; a Tauri window pass on Linux (zoom, close prompt, context menu, theme); before and after screenshots of every visible change.

## Review Focus

1. A shortcut that should work inside an overlay goes dead (narrow detail sheet keys, `?` and `mod+k` closing themselves). A2, A5.
2. A dialog or close prompt discards typed text on Enter, Escape or a repeated close, or a stale unsaved flag prompts for ever. A1, E4, E5.
3. A failed or pending read wipes content, flashes "Nobody yet" / "No such project", or turns a real `not_found` into endless Retry. C4, C6, C10.
4. A crowded header or table group loses a control or its name at 390/720px. B3, B5.
5. A palette action acts on a different task than the one its group names. E11.

---

## Batch A: Data loss and input (findings 1, 3, 4, 11)

Paths are under `apps/desktop/` in `/home/user/shards-ui-audit`. Line numbers are from before any batch A edit.
No spec change: the design's "Spec changes" list has none for this batch.
Order: A1, A2, A3 (needs A2's `modal` option), A4, A5.
The code below was run once on a scratch copy of the app: new tests failed without the fix and passed with it,
`tsc -b` was clean, the 1788 existing tests passed, and the A5 browser script passed.
(`src/lib/appearance.test.ts` could not load there because `public/` was not copied yet.)

### Task A1: scratch conflict keeps the draft by default
**Files:** Modify `src/components/scratch/ScratchViewer.tsx:322-349` / Create test `src/components/scratch/scratch-conflict.test.tsx`
**Interfaces:** Consumes the `scratch-editing` and `scratch-conflict` draft keys, `AlertDialogCancel`, `AlertDialogAction` (has a `variant` prop). Produces no new API.
**Tier:** haiku

- [ ] Step 1: failing test, new file

```tsx
// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createDetailDraftStore, DraftContext } from "@/app/detail-draft-state";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ScratchViewer } from "./ScratchViewer";

const pad = vi.hoisted(() => ({
  type: "scratch", name: "plan", agent: "claude-code", tags: [], created: "2026-12-24T09:00:00Z",
  updated: "2026-12-24T10:00:00Z", path: "/vault/scratch/claude-code/plan.md", body: "agent text",
}));
vi.mock("./hooks", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./hooks")>()),
  useScratch: () => ({ data: pad, isLoading: false, error: null }),
}));
vi.mock("@/lib/hooks", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/hooks")>()),
  useMemberMap: () => new Map(),
}));
vi.mock("@/components/memory/MemoryDialog", () => ({ MemoryDialog: () => null }));

let root: Root;
let store: ReturnType<typeof createDetailDraftStore>;
beforeEach(async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("matchMedia", () => ({ matches: true, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  root = createRoot(document.body.appendChild(document.createElement("div")));
  store = createDetailDraftStore();
  store.write("scratch-editing", { draft: "MY DRAFT", base: "2026-12-24T09:30:00Z" });
  store.write("scratch-conflict", pad);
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
```

- [ ] Step 2: `pnpm -C apps/desktop test src/components/scratch/scratch-conflict.test.tsx`. Expected: 3 fail (button list is `Discard & reload, Overwrite anyway`; Enter drops the draft), the Escape case already passes.
- [ ] Step 3: replace the whole `<AlertDialog open={!!conflict}>` block with

```tsx
      <AlertDialog open={!!conflict} onOpenChange={(o) => !o && setConflict(null)}>
        <AlertDialogContent className="data-[size=default]:sm:max-w-lg">
          <AlertDialogHeader>
            <AlertDialogTitle>{who} wrote to this file since you started editing</AlertDialogTitle>
            <AlertDialogDescription>
              Their latest version was saved <RelTime iso={conflict?.updated} />. Overwrite replaces it with your draft. Discard & reload drops your draft and shows their changes.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            {/* Cancel takes the initial focus, so Enter and Escape both keep the draft. */}
            <AlertDialogCancel>Keep editing</AlertDialogCancel>
            <AlertDialogAction variant="outline" onClick={() => setEditing(null)}>
              Discard & reload
            </AlertDialogAction>
            <AlertDialogAction
              onClick={() => {
                if (editing) save(editing.draft, undefined);
              }}
            >
              Overwrite anyway
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
```

- [ ] Step 4: `pnpm -C apps/desktop test src/components/scratch/scratch-conflict.test.tsx src/views/scratch/scratch-manager.test.tsx`. Expected: all pass (the manager test still finds "Overwrite anyway").
- [ ] Step 5: commit both files: `fix(scratch): keep the draft by default`

### Task A2: no hotkeys behind a modal
**Files:** Modify `src/lib/hotkeys.ts:11-20,91-121,148-156`; `src/components/task/TaskView.tsx:148-329`; `src/components/memory/MemoryDetail.tsx:30,69-71`; `src/components/scratch/ScratchViewer.tsx:32,73-75`; `src/components/shared/open-in.ts:6,50-56`; `src/app/AppShell.tsx:16,295-299`; `src/app/CommandPalette.tsx:95`; `src/app/ShortcutsDialog.tsx:22`; `src/components/agent/AssignTaskDialog.tsx:41` / Create test `src/lib/hotkeys.test.ts`
**Interfaces:** Produces `HotkeyDef.modal?: string` (also accepted by `useHotkey` opts) and `export const DETAIL_MODAL = "[data-detail-root]"`.
**Tier:** sonnet

- [ ] Step 1: failing test, new file

```ts
// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DETAIL_MODAL, registerHotkey } from "./hotkeys";

const press = (key: string, init: KeyboardEventInit = {}) => {
  const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  document.body.dispatchEvent(e);
  return e;
};
const open = (role: string, attrs = "") => {
  document.body.insertAdjacentHTML("beforeend", `<div role="${role}" data-state="open" ${attrs}></div>`);
};
let off: (() => void)[] = [];
const bind = (keys: string, modal?: string) => {
  const handler = vi.fn();
  off.push(registerHotkey({ keys, handler, modal }));
  return handler;
};

beforeEach(() => {
  document.body.innerHTML = "";
});
afterEach(() => {
  off.forEach((f) => f());
  off = [];
});

describe("hotkeys while a modal is open", () => {
  it.each(["dialog", "alertdialog", "menu"])("stay silent behind an open %s", (role) => {
    const chord = bind("g i");
    const del = bind("mod+backspace");
    open(role);
    press("g");
    press("i");
    const e = press("Backspace", { ctrlKey: true });
    expect(chord).not.toHaveBeenCalled();
    expect(del).not.toHaveBeenCalled();
    expect(e.defaultPrevented).toBe(false);
  });

  it("drops a sequence that a modal interrupts", () => {
    const chord = bind("g i");
    press("g");
    open("dialog");
    press("i");
    expect(chord).not.toHaveBeenCalled();
  });

  it("fires a key in the modal it names, only while that modal is on top", () => {
    const palette = bind("mod+k", "[data-palette]");
    open("dialog", "data-palette");
    press("k", { ctrlKey: true });
    expect(palette).toHaveBeenCalledTimes(1);
    open("alertdialog");
    press("k", { ctrlKey: true });
    expect(palette).toHaveBeenCalledTimes(1);
  });

  it("keeps the detail pane's own keys inside its sheet", () => {
    const own = bind("e", DETAIL_MODAL);
    const other = bind("q");
    open("dialog", "data-detail-root");
    press("e");
    press("q");
    expect(own).toHaveBeenCalledTimes(1);
    expect(other).not.toHaveBeenCalled();
  });

  it("ignores popovers, non-modal dialogs and closed dialogs", () => {
    const q = bind("q");
    document.body.innerHTML =
      '<div data-radix-popper-content-wrapper><div role="dialog" data-state="open"></div></div>' +
      '<div role="dialog" data-state="open" data-nonmodal></div><div role="dialog" data-state="closed"></div>';
    press("q");
    expect(q).toHaveBeenCalledTimes(1);
  });
});
```

- [ ] Step 2: `pnpm -C apps/desktop test src/lib/hotkeys.test.ts`. Expected: every case fails except "ignores popovers, non-modal dialogs and closed dialogs".
- [ ] Step 3: implement in `hotkeys.ts`.

In `HotkeyDef`:
```ts
  /**
   * Selector of the modal(s) this key belongs to. While a modal is open a key fires only when
   * the topmost one matches (or contains a match); keys without it are silent.
   */
  modal?: string;
```
Above the registry section:
```ts
/** The detail pane, which is a sheet (a modal) on narrow windows. */
export const DETAIL_MODAL = "[data-detail-root]";

/** The topmost open dialog, sheet or menu. Popovers and `data-nonmodal` dialogs are not modal. */
function topModal(): Element | null {
  const open = document.querySelectorAll(
    '[role="dialog"][data-state="open"]:not([data-nonmodal]), [role="alertdialog"][data-state="open"], [role="menu"][data-state="open"]',
  );
  return [...open].filter((el) => el.getAttribute("role") !== "dialog" || !el.closest("[data-radix-popper-content-wrapper]")).at(-1) ?? null;
}
```

In `onKeyDown`, replace the `const list = ...` line with:
```ts
  const top = topModal();
  const reachable = (en: Entry) => !top || (!!en.modal && (top.matches(en.modal) || !!top.querySelector(en.modal)));
  const list = [...entries.values()].reverse().filter(reachable);
```

and filter a pending sequence the same way: `pending.entries.filter((en) => reachable(en) && en.steps[step] && matches(en.steps[step], e))`.
`useHotkey` destructures `modal`, passes it to `registerHotkey` and lists it in the effect dependencies.

Then give each key that belongs to a modal its `modal` value (import `DETAIL_MODAL` where used). The narrow detail pane is a sheet, so its own keys must opt in:

| File | Keys | `modal` |
|---|---|---|
| `AppShell.tsx` | `mod+k` | `` `[data-palette], ${DETAIL_MODAL}` `` |
| `AppShell.tsx` | `shift+?` | `` `[data-shortcuts], ${DETAIL_MODAL}` `` |
| `AppShell.tsx` | `mod+z` | `DETAIL_MODAL` |
| `AppShell.tsx` | `[` | `'[data-mobile="true"]'` |
| `MemoryDetail.tsx` | `e`, `shift+s`, `mod+backspace` | `DETAIL_MODAL` |
| `ScratchViewer.tsx` | `e`, `v`, `a` | `DETAIL_MODAL` |
| `open-in.ts` | `mod+shift+o` | `DETAIL_MODAL` |
| `TaskView.tsx` | all 30 `useHotkey` calls inside `useTaskKeyboard` (not the `mod+\\` one at line 77) | via `useTaskKey` below |

In `TaskView.tsx` add this above `useTaskKeyboard` and rename the 30 calls inside it to `useTaskKey`:
```ts
/** A task key: it also works inside the detail sheet, which is a modal on narrow windows. */
function useTaskKey(keys: string, handler: (e: KeyboardEvent) => void, opts: Parameters<typeof useHotkey>[2]) {
  useHotkey(keys, handler, { ...opts, modal: DETAIL_MODAL });
}
```

Markers: `<Command data-palette="" loop …>` in `CommandPalette.tsx`; `data-shortcuts=""` on the grid `div` in `ShortcutsDialog.tsx`; `data-nonmodal=""` on the `DialogContent` of the `modal={false}` dialog in `AssignTaskDialog.tsx:41`.
Leave the other `escape` handlers and `BulkBar`'s capture blocker as they are.

- [ ] Step 4: `pnpm -C apps/desktop test` then `pnpm -C apps/desktop build`. Expected: all pass, no type errors.
- [ ] Step 5: commit the ten files above: `fix(hotkeys): stay silent behind modals`

### Task A3: Ctrl/Cmd+B skips text fields and is listed
**Files:** Modify `src/components/ui/sidebar.tsx:31,96-110` / Create test `src/components/ui/sidebar-hotkey.test.tsx`
**Interfaces:** Consumes `useHotkey` with `modal` (A2). Produces no new API.
**Tier:** haiku

- [ ] Step 1: failing test, new file

```tsx
// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useHotkeyList } from "@/lib/hotkeys";
import { SidebarProvider, useSidebar } from "./sidebar";

let root: Root;
let state = "";
let listed: string[] = [];
function Probe() {
  state = useSidebar().state;
  listed = useHotkeyList().map((h) => h.keys);
  return <input />;
}
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  root = createRoot(document.body.appendChild(document.createElement("div")));
  act(() => root.render(<SidebarProvider><Probe /></SidebarProvider>));
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});
const modB = (target: Element) =>
  act(() => void target.dispatchEvent(new KeyboardEvent("keydown", { key: "b", ctrlKey: true, bubbles: true, cancelable: true })));

describe("sidebar Ctrl/Cmd+B", () => {
  it("leaves text fields alone, toggles elsewhere and is listed", () => {
    modB(document.querySelector("input")!);
    expect(state).toBe("expanded");
    modB(document.body);
    expect(state).toBe("collapsed");
    expect(listed).toContain("mod+b");
  });
});
```

- [ ] Step 2: `pnpm -C apps/desktop test src/components/ui/sidebar-hotkey.test.tsx`. Expected: FAIL, state is `collapsed` after mod+b in the input.
- [ ] Step 3: delete `const SIDEBAR_KEYBOARD_SHORTCUT = "b"` and the whole "Adds a keyboard shortcut" `useEffect`; add `import { useHotkey } from "@/lib/hotkeys"`; in its place:

```tsx
  // Through the shared registry: silent while typing, listed in the shortcut sheet.
  useHotkey("mod+b", toggleSidebar, { description: "Toggle sidebar", group: "General", allowInInput: false, modal: '[data-mobile="true"]' })
```
- [ ] Step 4: `pnpm -C apps/desktop test src/components/ui/sidebar-hotkey.test.tsx src/app`. Expected: all pass.
- [ ] Step 5: commit both files: `fix(sidebar): skip mod+b while typing`

### Task A4: overlays return focus when they close
**Files:** Create `src/lib/focus-return.ts`, `src/components/ui/focus-return.test.tsx` / Modify `src/components/ui/dialog.tsx:25,54-90`, `alert-dialog.tsx:22,55-80`, `sheet.tsx:25,47-90`
**Interfaces:** Produces
`useFocusOrigin(open: boolean | undefined): HTMLElement[]`,
`FocusOriginContext: React.Context<HTMLElement[]>`,
`useFocusReturn(onCloseAutoFocus?: (e: Event) => void): { onFocusCapture; onCloseAutoFocus }`.
**Tier:** sonnet

Cause: Radix returns focus only to a `DialogTrigger`; these overlays are opened by state.
`app/DetailPane.tsx` needs no edit: its `onCloseAutoFocus` runs first and its `preventDefault` still wins.

- [ ] Step 1: failing test, new file

```tsx
// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogTitle } from "./alert-dialog";
import { Dialog, DialogContent, DialogTitle } from "./dialog";
import { Sheet, SheetContent, SheetTitle } from "./sheet";

let container: HTMLDivElement;
let root: Root;
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("matchMedia", () => ({ matches: true, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  container = document.body.appendChild(document.createElement("div"));
  root = createRoot(container);
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

const byText = (text: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === text)!;
const click = (text: string) => act(async () => void byText(text).click());
const escape = () => act(async () => void document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
const focused = (text: string) => vi.waitFor(() => expect(document.activeElement).toBe(byText(text)), { timeout: 3000 });

const KINDS = {
  dialog: [Dialog, DialogContent, DialogTitle],
  "alert dialog": [AlertDialog, AlertDialogContent, AlertDialogTitle],
  sheet: [Sheet, SheetContent, SheetTitle],
} as const;

describe("closing an overlay returns focus", () => {
  it.each(Object.keys(KINDS) as (keyof typeof KINDS)[])("from a %s opened without a trigger", async (kind) => {
    const [Root_, Content, Title] = KINDS[kind] as typeof KINDS.dialog;
    function Demo() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button onClick={() => setOpen(true)}>opener</button>
          <Root_ open={open} onOpenChange={setOpen}>
            <Content>
              <Title>T</Title>
              <input autoFocus />
              {kind === "alert dialog" && <AlertDialogCancel>no</AlertDialogCancel>}
            </Content>
          </Root_>
        </>
      );
    }
    act(() => root.render(<Demo />));
    byText("opener").focus();
    await click("opener");
    expect(document.activeElement).not.toBe(byText("opener"));
    await escape();
    await focused("opener");
  });

  it("goes back to the menu's trigger when a menu item opened the dialog", async () => {
    function Demo() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button id="t">menu trigger</button>
          {!open && <div role="menu" aria-labelledby="t"><button onClick={() => setOpen(true)}>item</button></div>}
          <Dialog open={open} onOpenChange={setOpen}>
            <DialogContent><DialogTitle>T</DialogTitle></DialogContent>
          </Dialog>
        </>
      );
    }
    act(() => root.render(<Demo />));
    byText("item").focus();
    await click("item");
    await escape();
    await focused("menu trigger");
  });

  it("goes back to the first opener when one dialog replaces another", async () => {
    function Demo() {
      const [open, setOpen] = useState<"a" | "b" | null>(null);
      return (
        <>
          <button onClick={() => setOpen("a")}>opener</button>
          <Dialog open={open === "a"} onOpenChange={(v) => !v && setOpen((o) => (o === "a" ? null : o))}>
            <DialogContent><DialogTitle>A</DialogTitle><button onClick={() => setOpen("b")}>next</button></DialogContent>
          </Dialog>
          <Dialog open={open === "b"} onOpenChange={(v) => !v && setOpen(null)}>
            <DialogContent><DialogTitle>B</DialogTitle><input autoFocus /></DialogContent>
          </Dialog>
        </>
      );
    }
    act(() => root.render(<Demo />));
    byText("opener").focus();
    await click("opener");
    byText("next").focus();
    await click("next");
    await vi.waitFor(() => expect(byText("next")).toBeUndefined(), { timeout: 3000 });
    expect(document.activeElement?.tagName).toBe("INPUT");
    await escape();
    await focused("opener");
  });
});
```

- [ ] Step 2: `pnpm -C apps/desktop test src/components/ui/focus-return.test.tsx`. Expected: all 5 FAIL (timeout, focus on `body`).
- [ ] Step 3: new `src/lib/focus-return.ts`

```ts
/**
 * Where focus goes when a dialog or sheet closes (the shared primitives use this). Radix only
 * returns focus to a `Trigger`; most of our overlays are opened by state, so we remember it.
 */
import { createContext, useContext, useState, type FocusEvent } from "react";

const OVERLAY = '[role="dialog"], [role="alertdialog"]';
/** Open overlay element → the candidates it will restore to, for overlays opened from inside it. */
const origins = new WeakMap<Element, HTMLElement[]>();

/** `el` first, then what to use once `el` is gone: its menu's trigger, or its overlay's own origin. */
function candidates(el: Element | null): HTMLElement[] {
  if (!(el instanceof HTMLElement) || el === document.body) return [];
  const menu = el.closest('[role="menu"]');
  if (menu) return candidates(document.getElementById(menu.getAttribute("aria-labelledby") ?? ""));
  const overlay = el.closest(OVERLAY);
  return [el, ...((overlay && origins.get(overlay)) || [])];
}

/** Call in the overlay's root: reads the focused element in the render that opens it, before any `autoFocus`. */
export function useFocusOrigin(open: boolean | undefined): HTMLElement[] {
  const [state, setState] = useState<{ open: boolean; origin: HTMLElement[] }>({ open: false, origin: [] });
  if (!!open !== state.open) {
    setState({ open: !!open, origin: open ? candidates(document.activeElement) : state.origin });
  }
  return state.origin;
}

export const FocusOriginContext = createContext<HTMLElement[]>([]);

/** Handlers for the overlay's content element. A caller that prevents the close event keeps control. */
export function useFocusReturn(onCloseAutoFocus?: (e: Event) => void) {
  const origin = useContext(FocusOriginContext);
  return {
    onFocusCapture: (e: FocusEvent) => void origins.set(e.currentTarget, origin),
    onCloseAutoFocus: (e: Event) => {
      onCloseAutoFocus?.(e);
      if (e.defaultPrevented) return;
      const target = origin.find((el) => el.isConnected);
      if (!target) return;
      e.preventDefault();
      // Focus already moved into another overlay (palette → Quick add): leave it there.
      if (!document.activeElement?.closest(OVERLAY)) target.focus({ preventScroll: true });
    },
  };
}
```

Wire the three primitives the same way. Root (`Dialog`, `AlertDialog`, `Sheet`):
```tsx
function Dialog(props: React.ComponentProps<typeof DialogRoot>) {
  const origin = useFocusOrigin(props.open)
  return (
    <FocusOriginContext.Provider value={origin}>
      <DialogRoot {...props} />
    </FocusOriginContext.Provider>
  )
}
```

Content (`DialogContent`, `AlertDialogContent`, `SheetContent`): destructure `onCloseAutoFocus`, call `const focusReturn = useFocusReturn(onCloseAutoFocus)`, and spread `{...focusReturn}` after `{...props}` on the `*ContentPrimitive`.

- [ ] Step 4: `pnpm -C apps/desktop test` then `pnpm -C apps/desktop lint` and `build`. Expected: all pass, no new lint warnings in these files.
- [ ] Step 5: commit the five files: `fix(ui): return focus when overlays close`

### Task A5: browser check for focus and hotkeys
**Files:** Create `a11y/focus-input.mjs`
**Interfaces:** Consumes `a11y/fixtures.json` and the built app. Run by hand, not part of `run.mjs`.
**Tier:** haiku

jsdom has no real focus traversal, exit animation or Enter-to-click, so these need a browser.

- [ ] Step 1: create the script

```js
// Browser check for audit findings 3, 4 and 11: run with `node a11y/focus-input.mjs` after `pnpm build`.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const dir = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(dir, "..");
const fixtures = JSON.parse(await readFile(path.join(dir, "fixtures.json"), "utf8"));
const base = "http://127.0.0.1:5397";
const app = spawn(process.execPath, [path.join(root, "node_modules/vite/bin/vite.js"), "preview", "--host", "127.0.0.1", "--port", "5397", "--strictPort"], {
  cwd: root, stdio: "ignore", env: { ...process.env, SHARDS_HOST_URL: "http://127.0.0.1:9" },
});
let browser;
try {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(base)).ok) break; } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
  browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const calls = [];
  await page.route("**/api/**", (route) => {
    const url = new URL(route.request().url());
    calls.push(url.pathname.split("/").at(-1));
    if (url.pathname === "/api/capabilities") return route.fulfill({ json: fixtures.discovery });
    if (url.pathname === "/api/health") return route.fulfill({ json: { status: "ok" } });
    if (url.pathname === "/api/events") return route.fulfill({ status: 204 });
    const tool = url.pathname.split("/").at(-1);
    const value = tool === "shards_task_list" ? fixtures.tasks
      : tool === "shards_task_get" ? fixtures.tasks[0]
      : tool === "host_projects" ? [fixtures.project]
      : tool === "host_members" ? fixtures.members
      : tool === "host_status" ? { vault: "/fixture", config_path: null, me: "codex", version: "test", spaces: {}, counts: {} }
      : tool === "host_dashboard" ? {} : [];
    return route.fulfill({ json: { value, list: Array.isArray(value) } });
  });
  await page.goto(`${base}/#/today`);
  const row = page.locator('[data-task-row="t-a11y1"]');
  await row.waitFor();
  const mod = (await page.evaluate(() => /Mac/.test(navigator.platform))) ? "Meta" : "Control";
  const marked = () => page.evaluate(() => document.activeElement?.hasAttribute("data-origin") ?? false);
  const mark = (locator) => locator.evaluate((el) => { document.querySelector("[data-origin]")?.removeAttribute("data-origin"); el.setAttribute("data-origin", ""); el.focus(); });
  const returns = async (name, open, dialog) => {
    await open();
    await page.getByRole("dialog", { name: dialog }).waitFor();
    await page.waitForTimeout(500);
    await page.keyboard.press("Escape");
    await page.getByRole("dialog", { name: dialog }).waitFor({ state: "detached" });
    await page.waitForTimeout(100);
    assert.ok(await marked(), `${name}: focus did not return, it is on ${await page.evaluate(() => document.activeElement?.outerHTML.slice(0, 100))}`);
    console.log("ok", name);
  };
  const button = page.getByRole("button", { name: "Add project" }).first();

  await mark(button);
  await returns("quick add", () => page.keyboard.press("q"), "Quick add task");
  await returns("command menu", () => page.keyboard.press(`${mod}+k`), "Command menu");
  await returns("shortcut sheet", () => page.keyboard.press("Shift+?"), "Keyboard shortcuts");
  await returns("add project", () => page.keyboard.press("Enter"), /project/i);
  await returns("palette then quick add", async () => {
    await page.keyboard.press(`${mod}+k`);
    await page.getByRole("option", { name: /^Add task/ }).click();
  }, "Quick add task");

  await page.keyboard.press("Shift+?");
  await page.getByRole("dialog", { name: "Keyboard shortcuts" }).waitFor();
  assert.ok((await page.getByRole("dialog").innerText()).includes("Toggle sidebar"));
  await page.keyboard.press("g");
  await page.keyboard.press("i");
  await page.keyboard.press("q");
  await page.waitForTimeout(300);
  assert.match(page.url(), /#\/today/);
  assert.equal(await page.getByRole("dialog", { name: "Quick add task" }).count(), 0);
  await page.keyboard.press("Shift+?");
  await page.getByRole("dialog").waitFor({ state: "detached" });
  console.log("ok hotkeys silent behind a dialog, ? closes its own sheet");

  await page.setViewportSize({ width: 900, height: 800 });
  await mark(row);
  await returns("task detail sheet", async () => {
    await page.keyboard.press("j");
    await mark(row);
    await page.keyboard.press("Enter");
  }, "Details");

  // The sheet is a modal: task keys still work in it, shell keys do not.
  await page.keyboard.press("Enter");
  await page.getByRole("dialog", { name: "Details" }).waitFor();
  await page.waitForTimeout(500);
  // The sheet may focus a text field; plain keys need a button.
  await page.getByRole("dialog", { name: "Details" }).getByRole("button", { name: "Close" }).focus();
  await page.keyboard.press("q");
  await page.keyboard.press("4"); // not "1": the fixture task is already urgent
  await page.waitForTimeout(500);
  assert.equal(await page.getByRole("dialog", { name: "Quick add task" }).count(), 0);
  assert.ok(calls.includes("shards_task_update"), "priority key did nothing inside the detail sheet");
  console.log("ok detail sheet keys");

  await page.goto(`${base}/#/search`);
  const field = page.getByRole("main").locator("input").first();
  await field.focus();
  const sidebar = () => page.locator('[data-slot="sidebar"][data-state]').getAttribute("data-state");
  const before = await sidebar();
  await page.keyboard.press(`${mod}+b`);
  assert.equal(await sidebar(), before);
  await field.blur();
  await page.keyboard.press(`${mod}+b`);
  assert.notEqual(await sidebar(), before);
  console.log("ok mod+b");
} finally {
  await browser?.close();
  app.kill("SIGTERM");
}
```

- [ ] Step 2: no separate red run: the script lands after A2-A4. Without A4 it fails at "quick add" (focus on `body`).
- [ ] Step 3: no app code.
- [ ] Step 4: `pnpm -C apps/desktop build && PLAYWRIGHT_BROWSERS_PATH=/tmp/claude-0/s/551075806980/scratchpad/pw node apps/desktop/a11y/focus-input.mjs`. Expected: nine `ok` lines, exit 0.
- [ ] Step 5: commit `apps/desktop/a11y/focus-input.mjs`: `test(a11y): check focus return and hotkeys`

### Review focus

1. A key that should still work inside a modal goes dead: task keys in the narrow detail sheet, or `mod+k`/`?` closing their own overlay. Covered by A2 step 1 ("fires a key in the modal it names", "keeps the detail pane's own keys") and A5 ("? closes its own sheet", "detail sheet keys").
2. Focus returns to the wrong place or is stolen when one overlay replaces another (palette to Quick add, menu item to dialog). Covered by A4 step 1 (menu trigger, replaced dialog) and A5 ("palette then quick add").
3. A conflict dialog choice loses the draft: Enter or Escape discards it. Covered by A1 step 1.

### Open issues

- "No hotkey outside that modal fires" meets the narrow detail pane, which is a modal sheet while task keys are registered by the list behind it. The plan reads "that modal's own keys" as including them (`DETAIL_MODAL`). `g …`, `q`, `/` and view keys are silent there.
- Open dropdown and context menus count as modal (they are modal in Radix). Popovers and `modal={false}` dialogs do not.
- Focus cannot return to an element that no longer exists (for example a deleted row's button); it then stays on `body` as today.
- Design row 4 lists `app/DetailPane.tsx`; the shared `Sheet` covers it, so the file is unchanged.

---

## Batch B: visible breakage (findings 2, 6, 10)

No spec change: the design's "Spec changes" list has no item for these findings. All paths are under `apps/desktop/`.

Every test below was run in a scratch copy of the repo (`/tmp/claude-0/s/551075806980/scratchpad/planB/apps/desktop`): each failed before its fix and passed after. With all fixes: vitest 1778/1778, `tsc -b` clean, full `node a11y/run.mjs` 0 violations, 0 zoom findings, flint 47 + 62 passed. That copy holds the finished code.

Order: B1, B2, then B3, B4, B5. B2 to B5 append to one file, so run them one after another. Batch D also edits `a11y/run.mjs`.

### Task B1: sidebar counts step by layout height
**Files:** Modify `src/components/animate-ui/primitives/texts/sliding-number.tsx:47`; Create `src/components/animate-ui/primitives/texts/sliding-number.test.tsx`
**Interfaces:** Consumes `useMeasure` from `react-use-measure` 2.1.7 (option `offsetSize`). Produces: no API change.
**Tier:** haiku
- [ ] Step 1: failing test, the whole new file:
```tsx
// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SlidingNumber } from "./sliding-number";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
});

describe("SlidingNumber", () => {
  it("steps digits by layout height, not by the transformed box", async () => {
    vi.stubGlobal("ResizeObserver", class {
      cb: () => void;
      constructor(cb: () => void) { this.cb = cb; }
      observe() { this.cb(); }
      unobserve() {}
      disconnect() {}
    });
    vi.stubGlobal("IntersectionObserver", class {
      observe() {}
      unobserve() {}
      disconnect() {}
    });
    // Mid-animation: the painted box is 6.4px tall while the layout box is 12px.
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 6, 6.4));
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(12);
    const host = document.body.appendChild(document.createElement("div"));
    const root = createRoot(host);
    await act(async () => root.render(<SlidingNumber number={5} fromNumber={5} initiallyStable />));
    const digit = (n: string) => [...host.querySelectorAll<HTMLElement>('[data-slot="sliding-number-display"]')].find((el) => el.textContent === n)!;
    await vi.waitFor(() => expect(digit("6").style.transform).toBe("translateY(12px)"));
    act(() => root.unmount());
  });
});
```
- [ ] Step 2: `pnpm -C apps/desktop test src/components/animate-ui` fails: expected `translateY(12px)`, received `translateY(6.4px)`.
- [ ] Step 3: line 47 becomes `const [measureRef, { height }] = useMeasure({ offsetSize: true });`
- [ ] Step 4: same command, 1 passed.
- [ ] Step 5: commit both files; `fix(desktop): measure sidebar digits by layout`

The design's fallback (plain number) is not needed: the browser check in B2 confirms the rolling number holds.

### Task B2: page surface under sticky strips and table
**Files:** Create `a11y/visible-breakage.mjs`; Modify `a11y/run.mjs:10,227-236`, `src/views/tasks/SearchView.tsx:115`, `src/components/task/table/HeaderCell.tsx:38`, `src/components/task/table/TaskTable.tsx:176,345,364`, `src/components/task/table/GroupRow.tsx:58,61`
**Interfaces:** Consumes `installFixtures(page, { data })` from `run.mjs`. Produces `export async function runVisibleBreakage({ browser, baseUrl, fixtures, installFixtures, screenshotDir })` and the flag `--breakage-only`.
**Tier:** sonnet
- [ ] Step 1: failing test. New `a11y/visible-breakage.mjs`:
```js
import assert from "node:assert/strict";

/** Browser-only geometry for UI audit findings 2, 6 and 10: jsdom has no layout. */
export async function runVisibleBreakage({ browser, baseUrl, fixtures: source, installFixtures, screenshotDir }) {
  const fixtures = structuredClone(source);
  const failures = [];
  const check = async (name, { width = 1280, theme = "light", motion = "reduce", seed }, fn) => {
    const context = await browser.newContext({ viewport: { width, height: 820 }, colorScheme: theme, reducedMotion: motion });
    const page = await context.newPage();
    await page.addInitScript(([mode, entries]) => {
      localStorage.setItem("shards-theme", mode);
      for (const [key, value] of Object.entries(entries)) localStorage.setItem(key, value);
    }, [theme, seed ?? {}]);
    await installFixtures(page, { data: fixtures });
    try { await fn(page); console.log(`Visible breakage PASS ${name}`); }
    catch (error) { failures.push(`${name}: ${error.message}`); }
    // Before and after evidence, also for a failing check.
    if (screenshotDir) await page.screenshot({ path: `${screenshotDir}/breakage-${name.replaceAll(" ", "-")}.png` });
    await context.close();
  };
  const table = { "shards.view.project:n-project1": JSON.stringify({ v: 2, layout: "table" }) };

  await check("sidebar counts", { motion: "no-preference" }, async (page) => {
    // A badge measured while scaled, as the audit saw: the transform must not set the digit step.
    await page.addInitScript(() => addEventListener("DOMContentLoaded", () => {
      const style = document.createElement("style");
      style.id = "shrink-badges";
      style.textContent = '[data-sidebar="menu-badge"] { scale: 0.5; }';
      document.head.append(style);
    }));
    await page.goto(`${baseUrl}/#/inbox`);
    await page.locator('[data-slot="sliding-number-roller"]').first().waitFor();
    await page.waitForTimeout(1500);
    await page.evaluate(() => document.getElementById("shrink-badges").remove());
    await page.waitForTimeout(1000);
    const rollers = await page.locator('[data-slot="sliding-number-roller"]').evaluateAll((els) => els.map((el) => ({
      height: el.offsetHeight,
      steps: [...el.querySelectorAll('[data-slot="sliding-number-display"]')]
        .map((digit) => Math.abs(new DOMMatrix(getComputedStyle(digit).transform).m42))
        .filter((y) => y > 0.5),
    })));
    assert.ok(rollers.length > 0, "no rolling counts rendered");
    for (const { height, steps } of rollers) assert.ok(Math.abs(Math.min(...steps) - height) < 0.5, `digit step ${Math.min(...steps)} != line height ${height}`);
  });

  const surfaces = (page, selector) => page.evaluate((sel) => ({
    page: getComputedStyle(document.querySelector('[data-slot="sidebar-inset"]')).backgroundColor,
    strips: [...document.querySelectorAll(sel)].map((el) => getComputedStyle(el).backgroundColor),
  }), selector);
  for (const theme of ["light", "dark"]) {
    await check(`search strip surface ${theme}`, { theme }, async (page) => {
      await page.goto(`${baseUrl}/#/search?q=accessibility`);
      await page.getByText("Review accessibility evidence").first().waitFor();
      const s = await surfaces(page, "#main .sticky.top-0");
      assert.ok(s.strips.length > 0, "no sticky strip");
      for (const bg of s.strips) assert.equal(bg, s.page);
    });
    await check(`table header and group surface ${theme}`, { theme, seed: table }, async (page) => {
      await page.goto(`${baseUrl}/#/project/n-project1`);
      await page.locator("[data-task-table] [data-group-row]").first().waitFor();
      const s = await surfaces(page, "[data-task-table] thead th, [data-task-table] [data-group-row] th");
      assert.ok(s.strips.length > 1, "no header cells");
      for (const bg of s.strips) assert.equal(bg, s.page);
    });
  }

  assert.equal(failures.length, 0, `\n${failures.join("\n")}`);
}
```
In `a11y/run.mjs`:
  - add `import { runVisibleBreakage } from "./visible-breakage.mjs";` after line 10;
  - before `for (const runSuite of suites) {` (line 228) add:
```js
  if (process.argv.includes("--breakage-only")) suites.splice(0, suites.length, runVisibleBreakage);
  else if (!process.argv.some(arg => arg === "--flint-only" || arg === "--visual-only")) suites.push(runVisibleBreakage);
```
  - in the theme loop (line 236) replace the condition with `process.argv.some(arg => ["--flint-only", "--visual-only", "--breakage-only"].includes(arg)) ? [] : ["light", "dark"]`.
- [ ] Step 2: `PLAYWRIGHT_BROWSERS_PATH=/tmp/claude-0/s/551075806980/scratchpad/pw pnpm -C apps/desktop a11y --breakage-only` fails 4 checks (search strip and table surface, both themes): light `rgb(255, 255, 255)` != `rgb(237, 234, 228)`, dark `rgb(23, 22, 20)` != `rgb(16, 15, 13)`. "sidebar counts" passes (B1). Before-shots for the whole batch are the audit's `ev/` images.
- [ ] Step 3: implement.
  - `SearchView.tsx:115`: on the sticky wrapper only, `bg-background` -> `bg-(--sh-frame)`. The input box on line 116 keeps `bg-background`.
  - `HeaderCell.tsx:38`, `TaskTable.tsx:176`, `TaskTable.tsx:345`, `TaskTable.tsx:364`, `GroupRow.tsx:58`: `bg-background` -> `bg-(--sh-frame)`.
  - `GroupRow.tsx:61` (level-1 pill): `bg-surface-header` -> `bg-(--sh-tray)`. `surface-header` equals the frame, so the pill would vanish. `GroupHeader.tsx` (List view) is not changed.
- [ ] Step 4: same command, all `Visible breakage PASS`; `pnpm -C apps/desktop test src/components/task/table` passes.
- [ ] Step 5: commit the six files above; `fix(desktop): paint sticky rows on page surface`

### Task B3: view actions take a second header row
**Files:** Modify `src/app/AppShell.tsx:120-152`, `a11y/visible-breakage.mjs`
**Interfaces:** Consumes `HEADER_ACTIONS_ID`, `setHeaderActionsEl` (`src/app/header.tsx`), unchanged, so `AgentsView`, `MemoriesView` and `ScratchView` need no edit.
**Tier:** sonnet
- [ ] Step 1: failing test. After `const fixtures = structuredClone(source);` add:
```js
  fixtures.scratch = [{ type: "scratch", name: "run-log", agent: "codex", tags: [], created: null, updated: "2026-10-19T09:00:00Z", bytes: 12, body: "cursor: 1" }];
```
(an empty scratch list renders no header action). Before the final `assert.equal(failures.length, ...)` add the loop; B4 and B5 add their checks inside it:
```js
  for (const width of [390, 720]) {
    for (const [route, title] of [["agents", "Agents"], ["memories", "Memories"], ["scratch", "Scratchpads"]]) {
      await check(`${route} header ${width}`, { width }, async (page) => {
        await page.goto(`${baseUrl}/#/${route}`);
        const header = page.locator("header", { has: page.getByRole("navigation", { name: "Breadcrumb" }) });
        await header.locator("#shards-header-actions button").first().waitFor();
        const label = header.getByRole("navigation", { name: "Breadcrumb" }).locator(".truncate");
        assert.equal(await label.innerText(), title);
        assert.ok(await label.evaluate((el) => el.scrollWidth <= el.clientWidth + 1), "title is truncated");
        const boxes = await header.locator("button, a[href], [data-slot=button]").evaluateAll((els) => els
          .map((el) => { const r = el.getBoundingClientRect(); return { name: el.getAttribute("aria-label") || el.textContent.trim(), l: r.left, r: r.right, t: r.top, b: r.bottom }; })
          .filter((b) => b.r - b.l > 1));
        boxes.push(await label.evaluate((el) => { const r = el.getBoundingClientRect(); return { name: "title", l: r.left, r: r.right, t: r.top, b: r.bottom }; }));
        for (const b of boxes) assert.ok(b.l >= 0 && b.r <= width + 1, `${b.name} outside viewport (${b.l}..${b.r})`);
        for (const [i, a] of boxes.entries()) for (const b of boxes.slice(i + 1)) {
          assert.ok(!(a.l < b.r - 1 && b.l < a.r - 1 && a.t < b.b - 1 && b.t < a.b - 1), `${a.name} overlaps ${b.name}`);
        }
      });
    }
  }
```
- [ ] Step 2: `PLAYWRIGHT_BROWSERS_PATH=/tmp/claude-0/s/551075806980/scratchpad/pw pnpm -C apps/desktop a11y --breakage-only` fails `agents header 390`, `memories header 390`, `scratch header 390` with "title is truncated". The 720 checks pass (guard).
- [ ] Step 3: implement in `Header`:
```tsx
<header data-tauri-drag-region="deep"
  className="titlebar-drag sticky top-0 z-20 flex min-h-12 shrink-0 flex-wrap items-center gap-x-2 gap-y-1 bg-transparent px-3 max-sm:py-2">
  {/* toggle and breadcrumb unchanged */}
  <div className="ml-auto flex items-center gap-1 max-sm:contents">
    {/* Below 640px the view's actions take their own row, so the title keeps the first one. */}
    <div id={HEADER_ACTIONS_ID} ref={setHeaderActionsEl} className="flex items-center gap-1 empty:hidden max-sm:order-last max-sm:basis-full max-sm:flex-wrap max-sm:justify-end" />
    <div className="flex items-center gap-1 max-sm:ml-auto">
      {/* the existing Search link and AddTaskButton, unchanged */}
    </div>
  </div>
</header>
```
- [ ] Step 4: same command, all pass. Run with `A11Y_SCREENSHOT_DIR=<dir>` in front to keep after-shots.
- [ ] Step 5: commit both files; `fix(desktop): wrap header actions on narrow`

### Task B4: note actions wrap under the title
**Files:** Modify `src/components/note/NoteFileReader.tsx:44-72`, `a11y/visible-breakage.mjs`
**Interfaces:** `NoteFileReader` props unchanged.
**Tier:** haiku
- [ ] Step 1: failing test, inside the `for (const width of [390, 720])` loop:
```js
    await check(`note header ${width}`, { width }, async (page) => {
      await page.goto(`${baseUrl}/#/notes?p=notes%2Fplan.md`);
      const title = page.getByRole("heading", { level: 2, name: "Accessibility plan" });
      await title.waitFor();
      const box = await title.boundingBox();
      assert.ok(box.width >= 250, `note title column is ${box.width}px`);
    });
```
- [ ] Step 2: `PLAYWRIGHT_BROWSERS_PATH=/tmp/claude-0/s/551075806980/scratchpad/pw pnpm -C apps/desktop a11y --breakage-only` fails `note header 390: note title column is 137.90625px`.
- [ ] Step 3: three edits.
  - `<header>` class: `flex shrink-0 items-start gap-3` -> `flex shrink-0 flex-wrap items-start gap-3`.
  - title block: `min-w-0 flex-1` -> `min-w-0 flex-[1_1_16rem]`.
  - wrap `<OpenInButton ... />` and the `{onClose && (...)}` button together in `<div className="ml-auto flex shrink-0 items-center gap-1">`.
- [ ] Step 4: same command, all pass.
- [ ] Step 5: commit both files; `fix(desktop): wrap note actions under title`

### Task B5: table group names stay readable
**Files:** Modify `src/components/task/table/GroupRow.tsx:62-83`, `a11y/visible-breakage.mjs`
**Interfaces:** `GroupRowProps` unchanged. Consumes the `@container/tt` scroller set in `TaskTable.tsx:144`.
**Tier:** haiku
- [ ] Step 1: failing test. After `const fixtures = structuredClone(source);` add (these give the group all three roll-ups):
```js
  const base = fixtures.tasks[0];
  fixtures.tasks.push(
    { ...base, id: "t-a11y3", title: "Wait for rate limit answer", status: "claimed", claimed_by: "codex", tags: ["needs-input"], order: 3 },
    { ...base, id: "t-a11y4", title: "Ship the report", status: "claimed", claimed_by: "codex", tags: [], order: 4 },
  );
```
Inside the width loop add:
```js
    await check(`table group name ${width}`, { width, seed: table }, async (page) => {
      await page.goto(`${baseUrl}/#/project/n-project1`);
      const names = page.locator("[data-task-table] [data-group-row] th span.min-w-0.truncate");
      await names.first().waitFor();
      const clipped = await names.evaluateAll((els) => els.filter((el) => el.scrollWidth > el.clientWidth + 1 || el.clientWidth < 1).map((el) => el.textContent));
      assert.deepEqual(clipped, []);
    });
```
- [ ] Step 2: `PLAYWRIGHT_BROWSERS_PATH=/tmp/claude-0/s/551075806980/scratchpad/pw pnpm -C apps/desktop a11y --breakage-only` fails `table group name 390` listing `'In progress'`.
- [ ] Step 3: in the level-1 branch, wrap the three roll-ups (`r.overdue`, `r.working`, `r.needs` blocks) in `<span className="hidden items-center gap-4 @[30rem]/tt:flex">...</span>`. `{def?.actions}` stays outside that span, after it, so actions remain at every width.
- [ ] Step 4: same command, all pass; `pnpm -C apps/desktop test src/components/task/table`, `pnpm -C apps/desktop lint` and `pnpm -C apps/desktop build` pass. Then the full `a11y` (same env, no flag): 0 new violations, 0 zoom findings.
- [ ] Step 5: commit both files; `fix(desktop): keep table group names readable`

### Review focus
1. The digit step is still taken from a transformed box, so counts overlap again. Covered: B1 test and the B2 "sidebar counts" check.
2. A sticky cell keeps a card background, or only light mode is fixed. Covered: B2 computed-colour checks in both themes.
3. A header control is pushed off screen or overlaps the title at 390/720px. Covered: B3 bounding-box checks.

### Open issues
- None blocking. Judgement calls for review: below 480px of table width the level-1 roll-up counts (overdue, working, needs you) are hidden, not moved; the level-1 table pill moves to the tray colour, so it differs slightly from the List view header.
- The Board needs no change for finding 10. The design's `views/agents/AgentsView.tsx` is fixed from `AppShell.tsx` without editing it.

---

## Batch C: loading and error states (findings 7 and 8)

All paths are under `apps/desktop/` unless they start with `docs/`. Order: C1, C2, C3, then the rest.
No illustrations are added; `EmptyState` keeps only its small status `icon`.

**View test harness** (C4 to C10, "the harness" below). Each new test file starts with
`// @vitest-environment jsdom`, sets `globalThis.IS_REACT_ACT_ENVIRONMENT = true`, mocks data hooks
with `vi.mock` from a `vi.hoisted` state object, and renders with `createRoot` inside `act`, as in
`src/app/sidebar-views.test.tsx`. Stub `window.matchMedia` where a view reads it (NotesView,
MemoriesView, ScratchView):
`window.matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} }) as never;`
`const fail = new CallError("internal", "simulated failure: vault read failed");`
`const off = new CallError("validation", "space 'memories' is disabled in [spaces]");` (swap the space name)

---

### Task C1: spec the loading and failed-read rules

**Files:** Modify `docs/spec/features/desktop-app/product.md` (R28, line 632; `updated:`), `docs/spec/tech/design-system/design-empty-states.md` (`updated:`).
**Interfaces:** Produces the contract for C2 to C10.
**Tier:** sonnet

- [ ] Step 1: invoke the `spec` skill (required by `AGENTS.md`).
- [ ] Step 2: in R28, old: `A failed write MUST show a toast with the reason and leave the view as it was before the write.` New (keep that sentence and add after it):
  `While loading, a view MUST NOT show counts, empty text or a placeholder identity. A failed read MUST NOT read as empty, zero or "not found". When the view already holds data, a failed re-read keeps the data and shows an inline banner with "Retry".`
- [ ] Step 3: in design-empty-states, old: `Error states keep a plain status icon, explicit wording and a recovery action.` New:
  `Error states keep a plain status icon, explicit wording and a recovery action. Skeletons use the --sh-skeleton token, at least 1.25:1 against every surface in both modes. "Turned off" states link to Settings.`
- [ ] Step 4: set `updated: 2026-12-24` in both files; run `vibe-spec validate`. Expected: no errors.
- [ ] Step 5: commit those two files: `docs(spec): define loading and failed reads`

### Task C2: make skeletons visible in both themes

**Files:** Modify `src/styles/flint.css` (`:root` and `.dark` blocks), `src/components/ui/skeleton.tsx:7`. Test `src/lib/contrast.test.ts`.
**Interfaces:** Produces CSS token `--sh-skeleton`.
**Tier:** haiku

- [ ] Step 1: failing test, appended to `contrast.test.ts` (reuses its `palette`, `contrast`, `toRgb`, `luminance`):
```ts
describe("skeleton visibility", () => {
  for (const dark of [false, true]) it(dark ? "dark" : "light", () => {
    const resolve = palette(dark);
    for (const surface of ["sh-card", "sh-tray", "sh-frame", "sh-sheet"])
      expect(contrast(resolve, "sh-skeleton", surface), surface).toBeGreaterThanOrEqual(1.25);
    // animate-pulse drops to 50% opacity: the trough must still beat the old dark block (1.12:1).
    const card = toRgb(resolve("--sh-card"), "--sh-card");
    const bar = toRgb(resolve("--sh-skeleton"), "--sh-skeleton");
    const mid = card.map((c, i) => (c + bar[i]) / 2) as Rgb;
    const [hi, lo] = [luminance(mid), luminance(card)].sort((a, b) => b - a);
    expect((hi + 0.05) / (lo + 0.05)).toBeGreaterThanOrEqual(1.12);
  });
  it("is what Skeleton paints", () => {
    expect(readFileSync(new URL("../components/ui/skeleton.tsx", import.meta.url), "utf8")).toContain("bg-(--sh-skeleton)");
  });
});
```
- [ ] Step 2: `pnpm -C apps/desktop test src/lib/contrast.test.ts`. Expected: FAIL `Missing token --sh-skeleton`.
- [ ] Step 3: add `--sh-skeleton: #D3CEC5;` to `:root` and `--sh-skeleton: #38342F;` to `.dark` (next to `--sh-line-strong`); in `skeleton.tsx` replace `bg-muted` with `bg-(--sh-skeleton)`.
- [ ] Step 4: same command. Expected: PASS.
- [ ] Step 5: commit the three files: `fix(desktop): make loading skeletons visible`

### Task C3: one failed-read component

**Files:** Create `src/components/shared/ReadError.tsx`, `src/components/shared/ReadError.test.tsx`. Modify `src/lib/errors.ts:43-45`, `src/components/task/TaskView.tsx:112-133`.
**Interfaces:** Consumes `explainError(e, what)`, `EmptyState`, `paths.settings()`. Produces:
```ts
export function ReadError(p: { error: unknown; what: string; onRetry: () => void; compact?: boolean; className?: string }): JSX.Element;
export function isNotFound(e: unknown): boolean; // in src/lib/errors.ts: CallError with kind "not_found"
```
**Tier:** sonnet

- [ ] Step 1: failing test (`renderToStaticMarkup`, no DOM needed):
```tsx
const html = (error: unknown, what: string) => renderToStaticMarkup(<ReadError error={error} what={what} onRetry={() => {}} />);
it("shows the message and Retry", () => {
  const h = html(new CallError("internal", "vault read failed"), "notes");
  expect(h).toContain("Couldn’t load notes"); expect(h).toContain("vault read failed"); expect(h).toContain("Retry");
});
it("links a turned-off space to Settings, without Retry", () => {
  const h = html(new CallError("validation", "space 'memories' is disabled in [spaces]"), "memories");
  expect(h).toContain("Memories are turned off in this vault");
  expect(h).toContain(`href="#${paths.settings()}"`); expect(h).not.toContain("Retry");
  expect(html(new CallError("validation", "space 'scratch' is disabled in [spaces]"), "scratchpads")).toContain("Scratch is turned off in this vault");
});
it("knows a missing record from a failed read", () => {
  expect(isNotFound(new CallError("not_found", "memory not found: m-x"))).toBe(true);
  expect(isNotFound(new CallError("internal", "x"))).toBe(false);
});
```
- [ ] Step 2: `pnpm -C apps/desktop test src/components/shared/ReadError.test.tsx`. Expected: FAIL, module not found.
- [ ] Step 3: in `explainError` the disabled title becomes `` `${what === "scratchpads" ? "Scratch is" : `${Cap} are`} turned off in this vault` `` (`Cap` = capitalised `what`). Move the body of `TaskQueryError` into `ReadError` (same icons, hint and raw `<code>`), add `compact`/`className` pass-through; for `kind === "disabled"` the action is `<Button asChild variant="outline" size="sm"><a href={`#${paths.settings()}`}>Open Settings</a></Button>`, else the Retry button. `TaskQueryError` keeps its signature and returns `<ReadError error={error} what="tasks" onRetry={onRetry} />`.
- [ ] Step 4: same command, then `pnpm -C apps/desktop test`. Expected: PASS.
- [ ] Step 5: commit the four files: `feat(desktop): add shared failed-read state`

### Task C4: banner when a re-read fails over cached data

**Files:** Create `src/components/shared/StaleReadBanner.tsx`, `src/components/shared/StaleReadBanner.test.tsx`. Modify `src/app/AppShell.tsx:359` (render after `<OfflineBanner />`).
**Interfaces:** Consumes `useQueryClient`, `Banner` (`@/components/agent/primitives`), `isNotFound` (C3). Produces `export function StaleReadBanner(): JSX.Element | null`.
**Tier:** sonnet

- [ ] Step 1: failing test (harness, real `QueryClient` with `retry: false`; a `Probe` runs `useQuery({ queryKey: ["p"], queryFn: fn })` and renders `data`, next to `<StaleReadBanner />`):
```tsx
// fn resolves "cached", then rejects `fail`, then resolves "fresh"
await mount(); await act(() => client.refetchQueries());
expect(host.textContent).toContain("cached");
expect(host.textContent).toContain("Couldn’t refresh");
expect(host.textContent).toContain("simulated failure: vault read failed");
await act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent?.includes("Retry"))!.click());
await vi.waitFor(() => expect(host.textContent).toContain("fresh"));
expect(host.textContent).not.toContain("Couldn’t refresh");
```
Second case: a query that only ever rejects shows no banner (`not.toContain("Couldn’t refresh")`).
- [ ] Step 2: `pnpm -C apps/desktop test src/components/shared/StaleReadBanner.test.tsx`. Expected: FAIL, module not found.
- [ ] Step 3: the selector decides what counts:
```ts
const stale = (q: Query) => q.state.status === "error" && q.state.data !== undefined
  && !(q.state.error instanceof CallError && q.state.error.offline) // OfflineBanner owns offline
  && !isNotFound(q.state.error);
```
Read `client.getQueryCache().findAll({ type: "active", predicate: stale })[0]?.state.error ?? null` through `useSyncExternalStore` subscribed to the cache, passing `() => null` as the third (server snapshot) argument: `palette-selection.test.tsx` renders `AppShell` without a DOM and fails without it. Render `<Banner tone="warning" icon={TriangleAlertIcon}>` with text `Couldn’t refresh; showing what loaded before. {message}` and a Retry button calling `client.refetchQueries({ type: "active", predicate: stale })`.
- [ ] Step 4: same command, then `pnpm -C apps/desktop test src/app`. Expected: PASS.
- [ ] Step 5: commit the three files: `feat(desktop): keep data when a re-read fails`

### Task C5: Memories loading, error and off states

**Files:** Modify `src/views/memories/MemoriesView.tsx:123,148-151,162,190-197`, `src/components/memory/FilterRail.tsx:65,139-222`, `src/components/memory/RecallPlayground.tsx:245`. Test `src/views/memories/memories-states.test.tsx`.
**Interfaces:** Consumes `ReadError` (C3). Produces `FilterRail({ all, filters, pending, className }: { …; pending?: boolean })`.
**Tier:** sonnet

- [ ] Step 1: failing tests (harness; mock `useAllMemories` to return the state `{ data, isLoading, error, refetch }`):
```tsx
it("shows no counts while loading", async () => {
  state.q = { data: undefined, isLoading: true, error: null, refetch };
  await mount();
  expect(host.textContent).not.toMatch(/\d+ memories/);
  expect(host.querySelector('[aria-label="Memory filters"]')!.textContent).not.toMatch(/\d/);
});
it("offers Retry on a failed read", async () => { /* error: fail, data undefined */
  expect(host.textContent).toContain("Couldn’t load memories"); click("Retry"); expect(refetch).toHaveBeenCalled();
  expect(host.textContent).not.toMatch(/\d+ memories/);
});
it("keeps cached rows when a re-read fails", async () => { /* data: [memory "Deploy runs from main"], error: fail */
  expect(host.textContent).toContain("Deploy runs from main"); expect(host.textContent).not.toContain("Couldn’t load");
});
it("links to Settings when turned off", async () => { /* error: off */
  expect(host.textContent).toContain("Memories are turned off in this vault");
  expect(host.querySelector('a[href="#/settings"]')).not.toBeNull();
});
```
Mock `MemoryRow` to render `memory.title`.
- [ ] Step 2: `pnpm -C apps/desktop test src/views/memories/memories-states.test.tsx`. Expected: FAIL (digits present, no Retry, no link).
- [ ] Step 3: `const pending = !memories.data;` pass it to both `FilterRail`s; in `FilterRail` suppress all six count sources (kind, scope, owner, project, Expired, Superseded) when `pending`. Render the "N memories" span only when `memories.data`. Replace the error branch with `memories.error && !memories.data ? <ReadError error={memories.error} what="memories" onRetry={() => void memories.refetch()} />`. In RecallPlayground add `action={<Button variant="outline" size="sm" onClick={() => void recall.refetch()}>Retry</Button>}` to "Recall failed".
- [ ] Step 4: `pnpm -C apps/desktop test src/views/memories`. Expected: PASS (manager tests included).
- [ ] Step 5: commit the four files: `fix(desktop): show honest memory load states`

### Task C6: a failed detail read is not "not found"

**Files:** Modify `src/components/memory/MemoryDetail.tsx:73-86`, `src/components/scratch/ScratchViewer.tsx:85-101`, `src/components/note/NoteFileReader.tsx:30-38,~80` (body skeleton), `src/components/note/register.tsx:10-13`, `src/components/task/TaskDetail.tsx:~89-105`. Test `src/components/shared/detail-read-errors.test.tsx`.
**Interfaces:** Consumes `ReadError`, `isNotFound` (C3).
**Tier:** sonnet

- [ ] Step 1: failing tests (harness; table over the four panes `<MemoryDetail id="m-x" …/>`, `<ScratchViewer agent="a" name="n" …/>`, `<NoteFileReader path="x.md"/>`, `<TaskDetail id="t-x" …/>`, mocking `useMemory`, `useScratch`, `useNoteFile`, `useTask`):
```tsx
it.each(panes)("%s: failed read offers Retry", async (_n, el, missing) => {
  state.q = { data: undefined, isLoading: false, error: fail, refetch };
  await mount(el);
  expect(host.textContent).toContain("Couldn’t load"); expect(host.textContent).not.toContain(missing);
  click("Retry"); expect(refetch).toHaveBeenCalled();
});
it.each(panes)("%s: a missing record still says so", async (_n, el, missing) => {
  state.q = { data: undefined, isLoading: false, error: new CallError("not_found", "not found"), refetch };
  await mount(el); expect(host.textContent).toContain(missing);
});
```
`missing` = "Memory not found", "Scratchpad not found", "File not found", "Task not found". Plus: `NoteFileReader` with a `fallback` and `error: fail` contains "Couldn’t load notes" (today: endless skeleton). `MemoryDetail` with the id present in `all` but `error: fail` shows "Couldn’t load memories", not an empty body editor.
- [ ] Step 2: `pnpm -C apps/desktop test src/components/shared/detail-read-errors.test.tsx`. Expected: FAIL with "not found" text.
- [ ] Step 3: in each pane, `const failed = q.error && !q.data && !isNotFound(q.error);` and render `<ReadError compact error={q.error} what="memories"|"scratchpads"|"notes"|"tasks" onRetry={() => void q.refetch()} />` inside the existing frame (PanelBar, Bar, Shell keep their close button). MemoryDetail's early return becomes `if (!memory || failed)`. NoteFileReader uses it both for `!file` and in place of the body skeleton. NotePane: `if (!file && files.error && !files.data)` renders the same with `files.refetch`.
- [ ] Step 4: same command, then `pnpm -C apps/desktop test src/views`. Expected: PASS.
- [ ] Step 5: commit the six files: `fix(desktop): retry failed detail reads`

### Task C7: Notes loading, error, off and filtered states

**Files:** Modify `src/views/notes/NotesView.tsx:218-257`. Test `src/views/notes/notes-states.test.tsx`.
**Interfaces:** Consumes `ReadError` (C3).
**Tier:** sonnet

- [ ] Step 1: failing tests (harness; mock `useNoteFiles`, `useNoteSearch`):
```tsx
// isLoading
expect(host.querySelector('[data-testid="notes-count"]')).toBeNull();
// error: fail
expect(host.textContent).toContain("Couldn’t load notes"); click("Retry"); expect(refetch).toHaveBeenCalled();
expect(host.textContent).not.toContain("0 files");
// error: off("notes")
expect(host.querySelector('a[href="#/settings"]')).not.toBeNull();
// data: [a.md], route ?q=zzzz
expect(host.textContent).toContain("No files match"); expect(host.textContent).toContain("“zzzz”"); expect(host.textContent).toContain("Clear filters");
```
- [ ] Step 2: `pnpm -C apps/desktop test src/views/notes/notes-states.test.tsx`. Expected: FAIL.
- [ ] Step 3: render `notes-count` only when `files.data`; error branch becomes `files.error && !files.data ? <ReadError compact error={files.error} what="notes" onRetry={() => void files.refetch()} />`; give "No files match" `description={[text && `“${text}”`, treeLabel].filter(Boolean).join(" · ")}`.
- [ ] Step 4: `pnpm -C apps/desktop test src/views/notes`. Expected: PASS.
- [ ] Step 5: commit both files: `fix(desktop): show honest notes load states`

### Task C8: Scratchpads error, off and filtered states

**Files:** Modify `src/views/scratch/ScratchView.tsx:99,148-163`. Test `src/views/scratch/scratch-states.test.tsx`.
**Interfaces:** Consumes `ReadError` (C3).
**Tier:** sonnet

- [ ] Step 1: failing tests (harness; mock `useScratchList`, `useScratchBodies`):
```tsx
// error: fail → "Couldn’t load scratchpads"; click("Retry"); expect(refetch).toHaveBeenCalled()
// error: off("scratch") → a[href="#/settings"] exists
// data: [pad "plan"], error: fail → text contains "plan", not "Couldn’t load"
// data: [pad "plan"]; type "zzzz" into input[aria-label="Filter scratchpads"] (native value setter + "input" event)
expect(host.textContent).toContain("No scratchpads match"); expect(host.textContent).toContain("“zzzz”");
await act(async () => click("Clear filters")); expect(host.textContent).toContain("plan");
```
- [ ] Step 2: `pnpm -C apps/desktop test src/views/scratch/scratch-states.test.tsx`. Expected: FAIL (no Retry, no Clear).
- [ ] Step 3: `const empty = list.data !== undefined && scopedPads.length === 0;`; error branch `list.error && !list.data ? <ReadError error={list.error} what="scratchpads" onRetry={() => void list.refetch()} />`; "No scratchpads match" gets `description={[text && `“${text}”`, hideStale && "Hide stale"].filter(Boolean).join(" · ")}` and a "Clear filters" button doing `setText(""); setHideStale(false)`.
- [ ] Step 4: `pnpm -C apps/desktop test src/views/scratch`. Expected: PASS.
- [ ] Step 5: commit both files: `fix(desktop): retry and clear scratchpad states`

### Task C9: Agents board states

**Files:** Modify `src/components/agent/hooks.ts:19-62`, `src/views/agents/AgentsView.tsx:37,49-51,113-114`. Test `src/components/agent/board-states.test.tsx`.
**Interfaces:** Consumes `ReadError` (C3), `isSpaceDisabled`. Produces:
```ts
type BoardFailure = { error: unknown; what: "tasks" | "members" | "memories" | "scratchpads" | "activity"; retry: () => void };
useBoard(now): { board; me; memories; loading: boolean; error: BoardFailure | null; partial: BoardFailure | null }
```
**Tier:** sonnet

- [ ] Step 1: failing tests (harness; mock `useTasks`, `useMembers`, `useMe`, `useAllMemories`, `useScratchList`; `useActivity` runs on a mocked `recentActivity`; render `<AgentsView />`):
```tsx
// memories loading only → no "Crew0"/"0 memories": expect(host.textContent).not.toMatch(/Crew\d|0 memories/); [aria-label="Loading agents"] exists
// open tasks error: fail → "Couldn’t load tasks" + Retry calls open.refetch
// members error: fail, no data → "Couldn’t load members" + Retry; not "No agents yet"
// scratch error: fail → board still renders "Crew", plus "Couldn’t load scratchpads" + Retry
// memories error: off("memories") → board renders, no "Couldn’t load"
// open tasks data + error: fail → "Crew" renders, no "Couldn’t load"
```
Write each comment as one `it` with those `expect`s.
- [ ] Step 2: `pnpm -C apps/desktop test src/components/agent/board-states.test.tsx`. Expected: FAIL.
- [ ] Step 3: `loading` = any of open, members, memories, scratch `.isLoading`. `error` = first of open, members with `error && !data`. `partial` = first of memories, scratch, activity with `error && !data && !isSpaceDisabled(error)`. View: error branch renders `<ReadError error={error.error} what={error.what} onRetry={error.retry} />`; `partial` renders the same with `compact` at the top of the overview column; show the Crew count only when `!loading`.
- [ ] Step 4: `pnpm -C apps/desktop test src/components/agent`. Expected: PASS.
- [ ] Step 5: commit the three files: `fix(desktop): recover from agent board failures`

### Task C10: Settings and project loading facts

**Files:** Modify `src/views/settings/SettingsView.tsx:298,306-338`, `src/views/tasks/ProjectView.tsx:141-146`. Test `src/views/settings/settings-states.test.tsx`, `src/views/tasks/project-states.test.tsx`.
**Interfaces:** Consumes `ReadError` (C3), `Skeleton`, `TaskListSkeleton`.
**Tier:** sonnet

- [ ] Step 1: failing tests (harness; mock the `@/lib/hooks` reads, `useAllMemories`, `useScratchList`, `./TodoistSettings`, `@/app/theme`):
```tsx
// Settings: host status isLoading, members {isPending: true, isLoading: false, data: undefined}
expect(host.textContent).not.toMatch(/Unknown|Nobody yet|does not report an identity/);
expect(host.querySelector("#settings-identity [data-slot=skeleton]")).not.toBeNull();
expect(host.querySelector("#settings-members [data-slot=skeleton]")).not.toBeNull();
// Settings: members error: fail → "Couldn’t load members", Retry calls members.refetch, no "Nobody yet"
// ProjectView: tasks data [], projects {data: undefined, isPending: true, isError: false} → no "No such project"
// ProjectView: projects {data: undefined, isError: true, error: fail} → "Couldn’t load projects" + Retry, no "No such project"
```
- [ ] Step 2: `pnpm -C apps/desktop test src/views/settings/settings-states.test.tsx src/views/tasks/project-states.test.tsx`. Expected: FAIL.
- [ ] Step 3: Settings: tiles show `<Skeleton className="h-6 w-8" />` while `status.isLoading`; Identity content is a skeleton row while `status.isLoading`; Members is skeleton while `members.isPending && !members.isError`, then `<ReadError compact … what="members">` if `members.isError && !members.data`. ProjectView, before the `!known` branch: `!known && projects.isError && !projects.data` → `<ReadError error={projects.error} what="projects" onRetry={() => void projects.refetch()} />`; `!known && projects.isPending` → `<TaskListSkeleton groups={2} rows={3} />`.
- [ ] Step 4: `pnpm -C apps/desktop test`, `pnpm -C apps/desktop lint`, `pnpm -C apps/desktop build`, `PLAYWRIGHT_BROWSERS_PATH=/tmp/claude-0/s/551075806980/scratchpad/pw pnpm -C apps/desktop a11y`. Expected: PASS. Then rerun the audit's `/tmp/claude-0/s/551075806980/scratchpad/audit/states.cjs` in light and dark (servers as it expects: 5198 empty vault, 5199 demo vault) from a copy whose `shots/` path keeps the "before" images: every `loading-*` shot shows visible blocks and no zero, "Unknown" or "Nobody yet"; every `error-*` shot shows Retry.
- [ ] Step 5: commit the four files: `fix(desktop): hold facts until data arrives`

### Review focus

1. A failed background re-read wipes content, or leaves it silently stale (C4 test; cached-data cases in C5, C8, C9).
2. A disabled-but-pending query (`isLoading` false, `isPending` true) flashes "Nobody yet" or "No such project" (C10).
3. A real missing record turns into an endless "Retry" (C6 `not_found` cases).

### Open issues

- R28 asks "turned off" states to link to Settings, but Settings only shows the space as "Off"; turning it on is a config edit. The link is as designed.
- Audit finding 8 cites `ProjectView.tsx:145`; the task-error branch there is already correct. The real gap is a pending or failed projects read (C10). Batch E's "Project not found" (finding 15) edits the same `!known` branch and must keep C10's two branches above it.
- One shell banner (C4) covers cached-data errors for every view, rather than a banner per view. It skips `not_found`, so a record deleted underneath an open pane behaves as today.

---

## Batch D: Accessibility (findings 9 and 14)

No spec change: the design's "Spec changes" list has nothing for this batch.

Order: D1 to D6. D1 builds the audit-state mechanism the later tasks extend. All paths are under `/home/user/shards-ui-audit`. Line numbers are from commit `1600367`; batches B and C also touch `SearchView.tsx`, `MemoryDetail.tsx`, `SettingsView.tsx` and `index.css`, so locate by the quoted text.

"Run states" below means:

```bash
PLAYWRIGHT_BROWSERS_PATH=/tmp/claude-0/s/551075806980/scratchpad/pw pnpm -C apps/desktop a11y --states-only
```

It builds first, so it always tests the current source. Before every commit: `pnpm -C apps/desktop build && pnpm -C apps/desktop lint && pnpm -C apps/desktop test`.

Before the first source edit, save "before" screenshots: after D1 step 1, run states with `A11Y_SCREENSHOT_DIR=/tmp/claude-0/s/551075806980/scratchpad/a11y-shots/D-before`; after D6 run again into `.../D-after`.

### Task D1: audit states and muted text contrast
**Files:** Modify `apps/desktop/a11y/run.mjs` (flags near :16, `overlays` :199, suites :224, route loop :236, overlay loop :280); `apps/desktop/src/views/tasks/SearchView.tsx` (:30, :245); `apps/desktop/src/components/scratch/ScratchCard.tsx` (:29, :53); `apps/desktop/src/components/agent/HarnessChip.tsx` (:20). Test: the new a11y states.
**Interfaces:** Produces the `--states-only` flag, the `auditData` fixture object, and the overlay entry shape `{ name, hash?, data?, context?, init?, open?(page), ready(page), check?(page): Promise<string[]>, disableRules?: string[], skipAxe?: boolean }`.
**Tier:** sonnet

- [ ] Step 1: failing test. In `run.mjs` add:

```js
const statesOnly = process.argv.includes("--states-only");
// Audit finding 9: data the route list does not reach. fixtures.json stays as the other suites expect it.
const auditData = structuredClone(fixtures);
Object.assign(auditData.tasks[0], { status: "claimed", claim_harness: "other-tool", claim_session: "abcdef123456", claim_label: "session" });
auditData.scratch = [{ type: "scratch", name: "empty-pad", agent: "codex", tags: [], created: "2026-10-01T00:00:00Z", updated: "2026-10-01T00:00:00Z", body: "" }];
auditData.search = [...fixtures.search, { id: "m-a11y1", type: "memory", title: "Keyboard accessibility notes", score: 0.8, path: "memories/m-a11y1.md", tags: [], owner: "codex", updated: "2026-10-19T09:00:00Z", snippet: "Keyboard accessibility matters", space: "memories" }];
```

Append to `overlays`:

```js
  { name: "search-hits", hash: "#/search?q=accessibility", data: auditData, ready: (page) => page.getByRole("heading", { name: "Notes & memories" }) },
  { name: "scratch-list", hash: "#/scratch", data: auditData, ready: (page) => page.getByText("empty-pad").first() },
  { name: "harness-row", data: auditData, ready: (page) => page.getByText("self-reported").first() },
```

Change the loops: `if (statesOnly)` push no suites (guard every `suites.push` line, including the one B2 added); iterate `statesOnly ? [] : routes` in the route loop. Replace the body of the overlay loop so that it:
1. creates the context with `{ colorScheme: theme, viewport: { width: 1440, height: 1000 }, ...overlay.context }`;
2. adds the theme init script, then `overlay.init` if set;
3. calls `installFixtures(page, { data: overlay.data ?? fixtures })` and goes to `overlay.hash ?? "#/today"`;
4. waits for "Review accessibility evidence" only when there is no `overlay.hash`, then for the Breadcrumb navigation, then settles;
5. runs `await overlay.open?.(page)`, waits for `overlay.ready(page)`, settles, screenshots as today;
6. unless `overlay.skipAxe`, runs `new AxeBuilder({ page }).withTags(rules).disableRules(overlay.disableRules ?? [])` and collects as today;
7. collects check results:

```js
for (const problem of (await overlay.check?.(page)) ?? []) collected.push({ view: overlay.name, theme, rule: "state-check", target: problem, impact: "serious", help: problem, detail: "", html: "" });
```

- [ ] Step 2: run states. Expected: FAIL with `color-contrast` new violations: `search-hits` (highlight `mark` 4.11:1, "Updated" line 3.01:1, light), `scratch-list` ("Empty" 2.52:1, the stale card's time, size and "stale" chip 3.37 to 3.81:1), `harness-row` and `search-hits` ("self-reported" 2.51:1 light, 3.67:1 dark).
- [ ] Step 3: implement.
  - `SearchView.tsx:30`: in the `mark` class replace `text-inherit` with `text-foreground`.
  - `SearchView.tsx:245`: `text-muted-foreground/70` becomes `text-muted-foreground`.
  - `ScratchCard.tsx:29`: delete the line `live === "stale" && "opacity-75",` (the "stale" chip still marks the state).
  - `ScratchCard.tsx:53`: `text-muted-foreground/70` becomes `text-muted-foreground`.
  - `HarnessChip.tsx:20`: delete `text-muted-foreground/60 ` (the span inherits the chip's muted colour).
- [ ] Step 4: run states. Expected: `new violations: 0`.
- [ ] Step 5: commit the four files. `fix(desktop): raise muted text to 4.5:1`

### Task D2: full-strength placeholders
**Files:** Create `apps/desktop/src/lib/placeholder.test.ts`. Modify `apps/desktop/src/index.css` (`@layer base`, after `::selection`), `views/tasks/SearchView.tsx:131`, `components/memory/MemoryDetail.tsx:450`, `components/task/pickers.tsx:110,243`, `components/task/TaskDetail.tsx:1095`, `components/task/TaskComposer.tsx:241,257`, `app/QuickAddForm.tsx:418,451`, `apps/desktop/a11y/run.mjs`.
**Interfaces:** Consumes D1's `check`. Produces `placeholderProblems(page): Promise<string[]>` in `run.mjs`.
**Tier:** haiku

- [ ] Step 1: failing tests. `placeholder.test.ts`:

```ts
/// <reference types="node" />
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const SRC = fileURLToPath(new URL("..", import.meta.url));
const files = (readdirSync(SRC, { recursive: true }) as string[]).filter((f) => f.endsWith(".tsx") && !f.endsWith(".test.tsx"));

describe("placeholder contrast", () => {
  it("never dims a placeholder", () => {
    expect(files.filter((f) => /placeholder:text-[\w-]+\/\d/.test(readFileSync(join(SRC, f), "utf8")))).toEqual([]);
  });
  it("defaults every placeholder to the muted text colour", () => {
    expect(readFileSync(join(SRC, "index.css"), "utf8")).toMatch(/::placeholder\s*\{\s*color:\s*var\(--muted-foreground\);/);
  });
});
```

(`muted-foreground` is already held at 4.5:1 on every surface by `lib/contrast.test.ts`.)

In `run.mjs` add above `overlays`, set `check: placeholderProblems` on the `search-hits` and `quick-add` entries:

```js
// Axe does not measure placeholders. A translucent one serialises with an alpha channel.
const placeholderProblems = (page) => page.evaluate(() => [...document.querySelectorAll("input[placeholder], textarea[placeholder]")]
  .filter((el) => el.getClientRects().length)
  .map((el) => [el.getAttribute("placeholder"), getComputedStyle(el, "::placeholder").color])
  .filter(([, color]) => color.includes("/") || color.startsWith("rgba("))
  .map(([text, color]) => `dim placeholder "${text}": ${color}`));
```

- [ ] Step 2: run `pnpm -C apps/desktop test src/lib/placeholder.test.ts` (2 failures: the listed files; no `::placeholder` rule) and run states (`state-check` "dim placeholder" on `search-hits` and `quick-add`, alpha `/ 0.7`).
- [ ] Step 3: implement. In `index.css` `@layer base`:

```css
  /* Tailwind's preflight paints placeholders at half strength, below 4.5:1. */
  ::placeholder {
    color: var(--muted-foreground);
  }
```

In the listed `.tsx` lines replace `placeholder:text-muted-foreground/70` and `/60` with `placeholder:text-muted-foreground`. Change nothing else.
- [ ] Step 4: same two commands. Expected: 2 tests pass; `new violations: 0`.
- [ ] Step 5: commit all files above. `fix(desktop): use full-strength placeholders`

### Task D3: name the unlabelled memory controls
**Files:** Create `apps/desktop/src/components/note/tag-editor.test.tsx`. Modify `components/note/TagEditor.tsx:91-95`, `components/memory/MemoryDetail.tsx:198,370`, `components/memory/MemoryDialog.tsx:183,199,216`, `apps/desktop/a11y/run.mjs`.
**Interfaces:** Consumes D1's overlay shape. No signature changes.
**Tier:** sonnet

- [ ] Step 1: failing tests. Vitest:

```tsx
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { TagEditor } from "./TagEditor";

describe("TagEditor", () => {
  it("names the add button when it shows only the icon", () => {
    expect(renderToStaticMarkup(<TagEditor value={["a11y"]} onChange={() => {}} />)).toContain('aria-label="Add tag"');
  });
});
```

Add to `overlays`:

```js
  { name: "memory-detail", hash: "#/memories/m-a11y1", ready: (page) => page.getByRole("button", { name: "Supersede" }) },
  { name: "add-memory", hash: "#/memories", open: (page) => page.getByRole("button", { name: /Add memory/ }).first().click(), ready: (page) => page.getByRole("dialog", { name: "Add memory" }) },
```

- [ ] Step 2: run `pnpm -C apps/desktop test src/components/note/tag-editor.test.tsx` (fails: no `aria-label`) and run states (`button-name`: 3 nodes in `memory-detail`, 3 in `add-memory`, each theme).
- [ ] Step 3: implement. A Radix `SelectTrigger` is a `combobox`, which takes no name from its content.
  - `TagEditor` add button: `aria-label={placeholder}`.
  - `MemoryDetail.tsx`: `aria-label="Kind"` on the trigger at :198; `aria-label="Project"` on the trigger in `ProjectSelect` at :370.
  - `MemoryDialog.tsx`: `aria-label="Author"` (:183), `aria-label="Project"` (:199), `aria-label="Expires"` (:216).
- [ ] Step 4: `pnpm -C apps/desktop test src/components/note/tag-editor.test.tsx src/components/memory` passes; run states, `new violations: 0`.
- [ ] Step 5: commit those five files. `fix(desktop): name unlabelled memory controls`

### Task D4: scroll the shortcut sheet by keyboard
**Files:** Modify `apps/desktop/src/app/ShortcutsDialog.tsx:24`, `apps/desktop/a11y/run.mjs`.
**Interfaces:** Produces a region named "Shortcut list".
**Tier:** sonnet

- [ ] Step 1: failing test. Add to `overlays`:

```js
  {
    name: "shortcuts",
    open: (page) => page.keyboard.press("Shift+?"),
    ready: (page) => page.getByRole("dialog", { name: "Keyboard shortcuts" }),
    check: async (page) => {
      const list = page.getByRole("region", { name: "Shortcut list" });
      if (!(await list.count())) return ["no shortcut list region"];
      await list.focus();
      await page.keyboard.press("PageDown");
      await page.waitForTimeout(300);
      return (await list.evaluate((el) => el.scrollTop)) > 0 ? [] : ["shortcut list did not scroll by keyboard"];
    },
  },
```

- [ ] Step 2: run states. Expected: `scrollable-region-focusable` and `state-check` "no shortcut list region" for `shortcuts`, both themes.
- [ ] Step 3: implement. On the scrolling `div` add `role="region"`, `aria-label="Shortcut list"`, `tabIndex={0}`, and to its classes `focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring` (the same ring as `ScrollPane`).
- [ ] Step 4: run states. Expected: `new violations: 0`.
- [ ] Step 5: commit both files. `fix(desktop): scroll shortcut list by keyboard`

### Task D5: record the assign menu's hidden-focus check
**Files:** Modify `apps/desktop/a11y/run.mjs`.
**Interfaces:** Consumes D1's `check` and `disableRules`.
**Tier:** sonnet

Result of the hand check (drafting, both themes): axe reports `aria-hidden-focus` on the sidebar and `main` while "Assign to agent" is open. The Radix modal menu keeps focus inside the menu (4 Tabs stayed in `[role="menu"]`) and the hidden content has `pointer-events: none`, so nothing hidden is reachable. It is a false positive; no product code changes. The rule is disabled for this one state, and the behaviour that makes it safe is asserted instead.

- [ ] Step 1: add to `overlays`, first **without** the `disableRules` line:

```js
  {
    name: "assign-menu",
    hash: "#/agents",
    open: (page) => page.getByRole("button", { name: "Assign to agent" }).click(),
    ready: (page) => page.getByRole("menu"),
    // The modal menu traps focus, so the aria-hidden page behind it is unreachable; check() proves that.
    disableRules: ["aria-hidden-focus"],
    check: async (page) => {
      const problems = [];
      for (let i = 0; i < 4; i++) {
        await page.keyboard.press("Tab");
        if (!(await page.evaluate(() => Boolean(document.activeElement?.closest('[role="menu"]'))))) problems.push("Tab left the assign menu");
      }
      await page.keyboard.press("Escape");
      await page.getByRole("menu").waitFor({ state: "hidden" });
      if (await page.locator("main[aria-hidden]").count()) problems.push("main stays aria-hidden after the menu closes");
      return problems;
    },
  },
```

- [ ] Step 2: run states. Expected: only `aria-hidden-focus` new violations for `assign-menu`, no `state-check` entry.
- [ ] Step 3: add the `disableRules` line and its comment.
- [ ] Step 4: run states. Expected: `new violations: 0`.
- [ ] Step 5: commit `run.mjs`. `test(desktop): check assign menu hidden focus`

### Task D6: honour reduced motion
**Files:** Create `apps/desktop/src/lib/scroll-behavior.ts`, `apps/desktop/src/lib/scroll-behavior.test.ts`. Modify `src/index.css:126-133`, `src/views/settings/SettingsView.tsx:247`, `src/views/tasks/UpcomingView.tsx:90`, `a11y/run.mjs`.
**Interfaces:** Produces `export function scrollBehavior(): ScrollBehavior`.
**Tier:** sonnet

- [ ] Step 1: failing tests. `scroll-behavior.test.ts`:

```ts
/// <reference types="node" />
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import { scrollBehavior } from "./scroll-behavior";

const SRC = fileURLToPath(new URL("..", import.meta.url));
const motion = (reduce: boolean) => vi.stubGlobal("window", { matchMedia: (query: string) => ({ matches: reduce && query === "(prefers-reduced-motion: reduce)" }) });

describe("reduced motion", () => {
  afterEach(() => { vi.unstubAllGlobals(); });
  it("scrolls smoothly by default and jumps under reduced motion", () => {
    motion(false);
    expect(scrollBehavior()).toBe("smooth");
    motion(true);
    expect(scrollBehavior()).toBe("auto");
  });
  it("has no hard-coded smooth scroll", () => {
    const hits = (readdirSync(SRC, { recursive: true }) as string[])
      .filter((f) => /\.tsx?$/.test(f) && !/\.test\./.test(f))
      .filter((f) => /behavior:\s*["']smooth["']/.test(readFileSync(join(SRC, f), "utf8")));
    expect(hits).toEqual([]);
  });
  it("runs each CSS animation once instead of looping it very fast", () => {
    const block = /@media \(prefers-reduced-motion: reduce\) \{\s*\*,[\s\S]*?\}/.exec(readFileSync(join(SRC, "index.css"), "utf8"))?.[0] ?? "";
    expect(block).toContain("animation-iteration-count: 1 !important;");
  });
});
```

Add to `overlays` (loops and the settings jump, in a real browser):

```js
  {
    name: "reduced-motion",
    hash: "#/settings",
    context: { reducedMotion: "reduce" },
    init: () => {
      window.__scrolls = [];
      const scroll = Element.prototype.scrollIntoView;
      Element.prototype.scrollIntoView = function (options) { window.__scrolls.push(options?.behavior); return scroll.call(this, options); };
    },
    ready: (page) => page.getByRole("navigation", { name: "Settings sections" }),
    skipAxe: true,
    check: async (page) => {
      await page.getByRole("navigation", { name: "Settings sections" }).getByRole("button", { name: "Keyboard" }).click();
      return page.evaluate(() => {
        const problems = window.__scrolls.includes("smooth") ? ["smooth scroll under reduced motion"] : [];
        for (const name of ["animate-pulse", "animate-ping", "animate-spin", "animate-pulse-dot"]) {
          const el = document.body.appendChild(document.createElement("div"));
          el.className = name;
          if (getComputedStyle(el).animationIterationCount !== "1") problems.push(`${name} still loops`);
          el.remove();
        }
        return problems;
      });
    },
  },
```

- [ ] Step 2: run `pnpm -C apps/desktop test src/lib/scroll-behavior.test.ts` (fails: module missing) and run states (`state-check`: smooth scroll, and all four classes "still loops").
- [ ] Step 3: implement.

```ts
/** CSS cannot override a smooth scroll requested from script, so callers ask here. */
export function scrollBehavior(): ScrollBehavior {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth";
}
```

Use `behavior: scrollBehavior()` at `SettingsView.tsx:247` and `UpcomingView.tsx:90`. In the `index.css` reduced-motion rule add `animation-iteration-count: 1 !important;`.
- [ ] Step 4: the test file passes (3 tests); run states, `new violations: 0`. Then the full suite: `PLAYWRIGHT_BROWSERS_PATH=/tmp/claude-0/s/551075806980/scratchpad/pw pnpm -C apps/desktop a11y` (about 4 minutes): `new violations: 0`, `zoom findings: 0`.
- [ ] Step 5: commit the six files. `fix(desktop): honour reduced motion`

### Review focus

1. A muted or placeholder colour is dimmed again by an alpha or opacity class, which axe misses for placeholders: D2 step 1 (source scan and computed `::placeholder` colour), D1 states.
2. Disabling `aria-hidden-focus` hides a real trap failure: the rule is off for `assign-menu` only, and D5 step 1 asserts Tab containment and cleanup on close.
3. Reduced motion leaves a loop running at 0.01ms, which flickers instead of stopping: D6 step 1 (CSS test and computed iteration count).

### Open issues

- The design says the assign menu report is "checked by hand". The check shows an axe false positive, so finding 9 gets no product change for it (D5).
- D1 removes the 75% dimming on stale scratchpad cards, a visible change the design does not name. It cannot stay: it puts the card's muted text below 4.5:1.

---

## Batch E — Desktop behaviour, palette and polish (findings 5, 12, 13, 15 + all spec changes)

Paths are relative to `apps/desktop/` unless they start with `docs/` or `scripts/`. Repo: `/home/user/shards-ui-audit`.
Common setup for desktop cargo tasks (once, from repo root): `pnpm -C apps/desktop build && node scripts/release/desktop.mjs stage`.
Browser checks need a demo vault, host and Vite dev server (from repo root):
`bash scripts/demo-vault.sh --force /tmp/claude-0/s/551075806980/scratchpad/demo-e`, then
`cargo run -p shards-host --bin shards-host -- --config <that dir>/config.toml --port 7911`, then
`SHARDS_HOST_URL=http://127.0.0.1:7911 pnpm -C apps/desktop dev --port 5199 --strictPort`; run scripts with
`PLAYWRIGHT_BROWSERS_PATH=/tmp/claude-0/s/551075806980/scratchpad/pw`. Stop only the processes you started.

Order: E1 first. E3 → E4 → E5 are sequential. E9 → E10 → E11 share `CommandPalette.tsx` (sequential).

---

### Task E1: Spec changes (must land before any E code, and before other batches' code that depends on R14/R25)

**Files:** Modify `docs/spec/features/desktop-app/product.md` (R14 ~342-366, "Complete with undo" ~249, R25 ~563, R29 ~645, R35 ~750-788, R41 ~961, R45 ~1131), `docs/spec/tech/design-system/{design-layout,design-components}.md`. Bump `updated:` to `2026-12-24` in each. Use the `spec` skill; the design is already approved.
**Interfaces:** Produces the contract E2–E15 cite.
**Tier:** sonnet

- [ ] Step 1: apply these replacements (re-wrap to the file's width).

| Where | Old | New |
|---|---|---|
| R14 | `actions (new task, new memory, new note, toggle theme, open`<br>`settings, recall playground)` | `actions (new task, new memory, toggle theme, open settings, recall playground)` |
| R14 | `actions on it (complete, set priority, set due, assign, delegate, move, duplicate,`<br>`delete).` | `actions on it (complete, set priority, set due, assign, move, duplicate, delete).` |
| R14 note | `> **Delivered (2026-10-16):** duplicate exists in the task "…" menu with undo; it is not yet in`<br>`> the palette.` | delete the two lines |
| R14 scenario "Act on the selection" | `chooses "Delegate to… › claude"` / `the task is delegated to claude and the palette closes` | `chooses "Hand off to Claude"` / `the task is assigned to claude and the palette closes` |
| "Complete with undo" | `appears for six seconds` | `appears for seven seconds` |
| R25 | `from its toast (six seconds; ten for`<br>`deletions)` | `from its toast (seven seconds; ten for deletions and for toasts that carry a second action)` |
| R27 | `Focus MUST always be visible.` | `Focus MUST always be visible; the main pane as a whole is the one exception and draws no ring around itself.` |
| `features/desktop-app/design.md` ~692 | `Show in Finder` | `Show in <file manager>` |
| R35 | `give it a colour`<br>`from the 10-name palette (red, orange, yellow,`<br>`green, teal, sky, blue, violet, pink, gray) or none;` | `give it one of the eight neutral shard icons, or keep the default one;` |
| R35 delivered note | `create (\`AddProjectDialog\`), rename, colour, archive` | `create (\`AddProjectDialog\`), rename, icon, archive` |
| R35 delivered note | `The dialog offers the ten colour`<br>`> swatches and writes the colour in the same step` | `The dialog offers the eight icons and writes the icon in a second step` |
| R35 scenario "Create from the palette" | `types "Garden" and picks green` / `with a green dot and opens empty` | `types "Garden" and picks an icon` / `with that icon and opens empty` |
| R35 scenario "Rename and recolour" | whole scenario (title, "coloured blue", "picks orange", `"House" in orange`) | title `Rename and change icon`; `a project "Home"`; `renames it to "House" and picks another icon`; `show "House" with that icon, and its tasks still belong to it` |
| R41 | `default app and "Show in Finder" in the desktop app` | `default app and "Show in <file manager>" (Finder on macOS, File Explorer on Windows, "file manager" elsewhere) in the desktop app` |
| R45 | `All four stones SHALL work in light and dark.` | `Light and dark SHALL both work.` |

After the R29 paragraph (before its Delivered note) add:

```
The window MUST NOT be narrower than 760px. In the native app, Cmd/Ctrl with plus, minus and 0
MUST zoom, Cmd/Ctrl+, MUST open Settings and Cmd/Ctrl+N MUST open quick add. The browser context
menu MUST appear only on text fields and selected text. The main pane MUST NOT draw a focus ring
around itself. The native window MUST follow the in-app theme, and MUST drop the space reserved for
the window buttons in full screen. Closing the window or quitting while the app holds unsaved text
MUST ask before discarding it; otherwise close and quit behave as usual.
```

Design docs:

| File | Old | New |
|---|---|---|
| design-layout.md | `Global Search Shards (⌘K) and Add task` | `Global Search (⌘K) and Add task` |
| design-layout.md | `Task detail shows a subtle down chevron without a glow while more content`<br>`sits below, and activating it scrolls the detail body down.` | `A scrolling pane shows a "More below ↓" control while more content sits below, and activating it scrolls one page down.` |
| design-components.md | `\| Toast \| Other actors only, one at a time, 4s; errors say what failed and the next action \|` | `\| Toast \| Other actors one at a time, 4s; the operator's own changes offer Undo for 7s (10s with a second action); errors say what failed and the next action \|` |
| design-components.md | `destructive is ghost, ellipsis and confirm, never red` | `destructive is ghost, ellipsis and confirm; the confirming button may use carnelian, never a separate red` |
| design-components.md | `done is a chalk-filled circle with an ink check and muted struck title` | `done is a muted-green filled circle with a check and muted struck title; selection surfaces are a warm neutral` (and change `selection is raise with a line-strong ring` to `selection is a warm neutral raise with a line-strong ring`) |

- [ ] Step 2: `cd docs/spec && vibe-spec validate` → expect `Errors: 0  Warnings: 0`.
- [ ] Step 3: `grep -rn "new note\|six seconds\|four stones\|Search Shards\|down chevron" docs/spec/features/desktop-app/product.md docs/spec/tech/design-system` → no hit in the edited sentences.
- [ ] Step 4: commit the changed spec files; `docs(spec): record desktop audit behaviour`

### Task E2: Window zoom (finding 5)

**Files:** Modify `src-tauri/tauri.conf.json` (window `main`), `src-tauri/capabilities/default.json`; Test create `src/lib/desktop-config.test.ts`.
**Tier:** haiku

- [ ] Step 1:
```ts
import { describe, expect, it } from "vitest";
import conf from "../../src-tauri/tauri.conf.json?raw";
import cap from "../../src-tauri/capabilities/default.json?raw";

describe("desktop window config", () => {
  it("enables zoom shortcuts with their permission, and keeps the minimum width", () => {
    const window = JSON.parse(conf).app.windows[0];
    expect(window.zoomHotkeysEnabled).toBe(true);
    expect(window.minWidth).toBe(760);
    expect(JSON.parse(cap).permissions).toContain("core:webview:allow-set-webview-zoom");
  });
});
```
- [ ] Step 2: `pnpm -C apps/desktop test src/lib/desktop-config.test.ts` → FAIL `expected undefined to be true`.
- [ ] Step 3: add `"zoomHotkeysEnabled": true` to the window object; add `"core:webview:allow-set-webview-zoom"` to `permissions`; append ` Zoom shortcuts set the webview zoom.` to the capability `description`.
- [ ] Step 4: same command → PASS; `cargo clippy -p shards-desktop --all-targets --locked -- -D warnings` → clean (tauri-build rejects unknown permissions).
- [ ] Step 5: commit the three files; `feat(desktop): zoom with keyboard shortcuts`

### Task E3: Unsaved-text registry

**Files:** Create `src/lib/unsaved.ts`; Test create `src/lib/unsaved.test.tsx`.
**Interfaces:** Produces
```ts
export function setUnsaved(key: string, dirty: boolean): void;
export function hasUnsaved(): boolean;
export function subscribeUnsaved(listener: () => void): () => void; // fires only when hasUnsaved() flips
/** retained: the draft outlives the component (per-target draft store); the flag stays on unmount.
 *  Otherwise the key is made unique per mount (useId) and cleared on unmount. */
export function useUnsaved(key: string, dirty: boolean, opts?: { retained?: boolean }): void;
/** Calls send(hasUnsaved()) at once and on every flip; returns unsubscribe. */
export function startUnsavedSync(send: (dirty: boolean) => unknown): () => void;
/** Clears every flag whose key starts with `prefix` (the item is gone, its draft unreachable). */
export function clearUnsaved(prefix: string): void;
export function resetUnsaved(): void; // tests only
```
**Tier:** sonnet

- [ ] Step 1: tests (file starts `// @vitest-environment jsdom`, `globalThis.IS_REACT_ACT_ENVIRONMENT = true`, `createRoot` + `act`; `afterEach(resetUnsaved)`):
  - `"reports flips only"`: listener spy; `setUnsaved("a",true)`, `setUnsaved("b",true)`, `setUnsaved("a",false)` → spy called once, `hasUnsaved()` true; `setUnsaved("b",false)` → called twice, false.
  - `"a mount-scoped flag clears on unmount"`: probe `useUnsaved("q", true)`; unmount → `hasUnsaved()` false. Two probes with the same key, one unmounted → still true.
  - `"a retained flag survives unmount and a later clean mount clears it"`: `useUnsaved("t:1", true, {retained:true})`, unmount → true; mount with `false` → false.
  - `"clearing a prefix drops only that item"`: set `task:1:title`, `task:1:comment`, `task:12:title`; `clearUnsaved("task:1:")` → `hasUnsaved()` true; `clearUnsaved("task:12:")` → false.
  - `"sync sends the initial value and each flip"`: `send` spy → calls `[[false],[true],[false]]`.
- [ ] Step 2: `pnpm -C apps/desktop test src/lib/unsaved.test.tsx` → FAIL, cannot resolve `./unsaved`.
- [ ] Step 3: implement (a module `Set<string>` plus listener set; `useUnsaved` uses `useEffect`).
- [ ] Step 4: same → PASS.
- [ ] Step 5: commit both files; `feat(desktop): track unsaved text`

### Task E4: Ask before close or quit discards text (finding 12)

**Files:** Modify `src-tauri/src/lib.rs` (command, state, `on_window_event`, macOS quit item, `generate_handler!`, tests), `src-tauri/build.rs` (add `"shards_set_unsaved"` to `commands`), `src-tauri/capabilities/default.json` (`"allow-shards-set-unsaved"` + description), `src/main.tsx`; `src-tauri/permissions/autogenerated/shards_set_unsaved.toml` is generated by the build and is committed.
**Interfaces:** Consumes `startUnsavedSync`. Produces command `shards_set_unsaved(dirty: bool)` and
```rust
#[derive(Default)] struct Unsaved { dirty: AtomicBool, asking: AtomicBool }
#[derive(Debug, PartialEq)] enum OnClose { Allow, Ask, Wait }
fn on_close(dirty: bool, asking: bool) -> OnClose
```
**Tier:** sonnet

- [ ] Step 1: in `lib.rs` `#[cfg(test)]`:
```rust
#[test]
fn close_asks_once_and_only_with_unsaved_text() {
    assert_eq!(on_close(false, false), OnClose::Allow);
    assert_eq!(on_close(true, false), OnClose::Ask);
    assert_eq!(on_close(true, true), OnClose::Wait);
    assert_eq!(on_close(false, true), OnClose::Allow);
}
```
- [ ] Step 2: `cargo test -p shards-desktop close_asks` → FAIL, `on_close` not found.
- [ ] Step 3: implement.
  - `.manage(Unsaved::default())`; command stores `dirty`.
  - `.on_window_event`: on `WindowEvent::CloseRequested { api, .. }`: `Allow` → nothing; otherwise `api.prevent_close()`; on `Ask` set `asking`, then
    `window.dialog().message("Closing now discards text you have not saved.").title("Discard unsaved text?").kind(MessageDialogKind::Warning).parent(window)` with buttons by platform, shown non-blocking (never `blocking_show`: this runs on the main thread). The callback always resets `asking`; only "Discard" calls `window.destroy()` (no second close event).
    - macOS (`cfg!(target_os = "macos")`): NSAlert makes the first button the Enter default, so use `OkCancelCustom("Keep editing".into(), "Discard".into())` with `.show_with_result(cb)` and discard only on `MessageDialogResult::Custom(label)` where `label == "Discard"`.
    - Elsewhere: `OkCancelCustom("Discard".into(), "Keep editing".into())` with `.show(cb)`, discarding only on `true`, so Escape (Cancel) keeps the text.
  - Cmd+Q on macOS uses `terminate:`, which cannot be vetoed. In `setup`, inside `if cfg!(target_os = "macos")` (runtime `cfg!`, so Linux still type-checks it): take `Menu::default(app.handle())`, in its first submenu `remove_at(items.len() - 1)` (the predefined Quit) and append `MenuItem::with_id(app, "shards-quit", "Quit Shards", true, Some("CmdOrCtrl+Q"))`; `app.set_menu`; `app.on_menu_event` → for `"shards-quit"` call `close()` on window `main`. Linux and Windows have no default menu to change.
  - `src/main.tsx`: `if (isTauri()) startUnsavedSync((dirty) => void invoke("shards_set_unsaved", { dirty }).catch(() => {}));` — the initial call also resets the flag after a webview reload.
- [ ] Step 4: `cargo test -p shards-desktop close_asks` → PASS; `cargo clippy -p shards-desktop --all-targets --locked -- -D warnings` clean; `pnpm -C apps/desktop build` passes. Then, before committing, run the app on Linux under Xvfb with a demo vault, type into quick add, close the window with `xdotool`, and check that Enter and Escape both keep the window and the text. If either one discards, do not commit: report BLOCKED with which key and which button had focus.
- [ ] Step 5: commit the files listed; `feat(desktop): confirm before discarding text`

### Task E5: Register every editor's unsaved text

**Files:** Modify `src/components/task/TaskDetail.tsx` (TitleEditor ~228, Description ~368-580, Activity ~975), `src/components/task/TaskRow.tsx` (InlineTitle ~112), `src/components/task/TaskComposer.tsx` (~97), `src/app/QuickAddForm.tsx` (~182), `src/components/task/AddProjectDialog.tsx`, `src/components/memory/{MemoryDetail,MemoryDialog}.tsx`, `src/components/scratch/ScratchViewer.tsx`, `src/views/scratch/ScratchView.tsx`, `src/views/tasks/WaitingView.tsx`; Test create `a11y/unsaved-check.mjs`.
**Interfaces:** Consumes `useUnsaved`, `setUnsaved`.
**Tier:** sonnet

Retained (`{retained:true}`, draft lives in the detail draft store):

| key | dirty |
|---|---|
| `task:<id>:title` | `focused && draft !== base` |
| `task:<id>:description` | `!!controller()?.dirty() \|\| !!conflict` |
| `task:<id>:comment` | `text.trim() !== ""` |
| `scratch:<agent>/<name>:body` | `editing !== null && editing.draft !== s.body` |
| `scratch:<agent>/<name>:note` | `note.trim() !== ""` |
| `memory:<id>:title` | `draft !== null && draft !== base` |
| `memory:<id>:field:<placeholder>` | `draft !== null && draft !== value` |
| `memory:<id>:body` | `mode !== "view" && (mode === "append" ? draft.trim() !== "" : draft !== base)` |

`EditableTitle` and `InlineInput` get an `unsavedKey: string` prop from the caller that holds `memory.id`. A save can finish after the pane unmounted, so every success path that clears a retained draft also calls `setUnsaved(key, false)`: comment `send()`, scratch `save`/`sendNote`, memory body and title save, and the description `onEvent` `saved` branch (only when `!ctl.dirty()`).

Mount-scoped: InlineTitle `value !== task.title`; TaskComposer `(text + desc).trim() !== ""`; QuickAddForm `text.trim() !== (defaults.text ?? "").trim() || desc.trim() !== ""`; AddProjectDialog `open && title.trim() !== ""`; MemoryDialog `open &&` title or body differs from what the open prefilled; new-scratch dialog `open && (name + body).trim() !== ""`; ScratchView note field `text.trim() !== ""`; WaitingView AnswerBox `text.trim() !== ""`.

Deleted items: after a successful task delete, memory forget or scratch clear, call `clearUnsaved("task:<id>:")`, `clearUnsaved("memory:<id>:")` or `clearUnsaved("scratch:<agent>/<name>:")`, or every later close asks about text nobody can reach.

Also mount-scoped, dirty when the trimmed input differs from what it opened with: the project rename, section name, label name, new-view and agent-setup inputs (find each with `grep -rn "<Input\|<textarea\|<Textarea" src`; search and filter boxes are excluded).

- [ ] Step 1: `a11y/unsaved-check.mjs <base-url>`: chromium page; `const dirty = () => page.evaluate(() => import("/src/lib/unsaved.ts").then((m) => m.hasUnsaved()))` (same Vite module instance); `node:assert/strict`:
  1. load `/#/inbox` → `false`; press `q`, type `abc` in quick add → `true`; Escape to close (confirm the dialog is gone) → `false`.
  2. open the first task, type `note` in the comment box → `true`; close the detail → still `true`; reopen, clear the box → `false`.
  3. type in the comment box, submit with the send control, close the detail immediately → `await` until `false` (poll 3 s).
  4. click into the description, append `x` → `true`; wait for the "saved" status → `false`.
  5. on `/#/memories/<first id>` start "Append" in the body, type → `true`; cancel → `false`.
- [ ] Step 2: `node apps/desktop/a11y/unsaved-check.mjs http://127.0.0.1:5199` (servers as above) → FAIL at assertion 1 (`false !== true`).
- [ ] Step 3: add the `useUnsaved` calls from the tables. Call hooks unconditionally, before any early return.
- [ ] Step 4: script exits 0; `pnpm -C apps/desktop test` passes; `pnpm -C apps/desktop build` passes.
- [ ] Step 5: commit the listed files; `feat(desktop): register unsaved editor text`

### Task E6: Desktop shortcuts, context menu, pane ring

**Files:** Create `src/lib/context-menu.ts`, `src/lib/context-menu.test.ts`, `a11y/native-check.mjs`; Modify `src/app/AppShell.tsx` (`GlobalHotkeys` ~292), `src/main.tsx`, `src/index.css`, `src/views/settings/SettingsView.tsx` (REFERENCE ~48-100).
**Interfaces:** Produces `export function keepsContextMenu(target: EventTarget | null, selection: string): boolean;` and `export function installContextMenuGuard(doc?: Document): () => void;`
**Tier:** sonnet

- [ ] Step 1: jsdom test:
```ts
const el = (html: string) => { document.body.innerHTML = html; return document.body.firstElementChild!; };
expect(keepsContextMenu(el("<input>"), "")).toBe(true);
expect(keepsContextMenu(el("<textarea></textarea>"), "")).toBe(true);
expect(keepsContextMenu(el('<div contenteditable="true"></div>'), "")).toBe(true);
expect(keepsContextMenu(el('<input type="checkbox">'), "")).toBe(false);
expect(keepsContextMenu(el("<div>row</div>"), "")).toBe(false);
expect(keepsContextMenu(el("<div>row</div>"), "picked")).toBe(true);
```
  plus: after `installContextMenuGuard()`, a cancelable `contextmenu` event on a div has `defaultPrevented === true`, on an input `false`.
- [ ] Step 2: `pnpm -C apps/desktop test src/lib/context-menu.test.ts` → FAIL, module missing.
- [ ] Step 3: implement; in `main.tsx` call `installContextMenuGuard()` only when `isTauri()`. In `GlobalHotkeys`: `const desktop = runtime() === "tauri";` then `useHotkey("mod+,", () => navigate(paths.settings()), { description: "Open settings", group: "General", enabled: desktop, allowInInput: false, modal: DETAIL_MODAL })` (not while typing: navigating unmounts editors and would drop their text) and `useHotkey("mod+n", () => openQuickAdd(), { description: "Quick add", group: "General", enabled: desktop, modal: DETAIL_MODAL })` (`modal` and `DETAIL_MODAL` come from A2). Add `["mod+,", "Settings (desktop app)"]`, `["mod+n", "Quick add (desktop app)"]` to the General group of REFERENCE. In `index.css`, unlayered: `#main:focus-visible { outline: none; }`.
  `a11y/native-check.mjs <base>`: open `/#/today`, press `g` then `,`, assert `await page.locator("#main").evaluate(e => { e.focus(); return getComputedStyle(e).outlineStyle })` is `"none"`; assert pressing `Control+Comma` on `/#/inbox` leaves the hash `#/inbox` (browser build: not bound).
- [ ] Step 4: test PASS; `node apps/desktop/a11y/native-check.mjs http://127.0.0.1:5199` exits 0.
- [ ] Step 5: commit the listed files; `feat(desktop): native shortcuts and menus`

### Task E7: Window follows theme and full screen; file manager name

**Files:** Create `src/lib/window-chrome.ts`, `src/lib/window-chrome.test.ts`; Modify `src/app/theme.ts` (`apply`/`startThemeSync`), `src/main.tsx`, `src/app/AppShell.tsx` (`WindowToolbar`: add `data-window-toolbar`), `src/index.css` (~157), `src-tauri/capabilities/default.json`, `src/lib/open.ts` (~14), `src/components/shared/open-in.ts` (~11), `src/lib/open.test.ts`.
**Interfaces:** Produces
```ts
export function windowTheme(mode: "system" | "light" | "dark"): "light" | "dark" | null; // system -> null
export function syncFullscreen(win: { isFullscreen(): Promise<boolean>; onResized(cb: () => void): Promise<() => void> }, root: HTMLElement): void;
export function fileManagerName(platform?: string): "Finder" | "File Explorer" | "file manager"; // in open.ts
```
**Tier:** sonnet

- [ ] Step 1: tests:
```ts
expect([windowTheme("system"), windowTheme("dark")]).toEqual([null, "dark"]);
// jsdom: fake win whose isFullscreen resolves true then false; after syncFullscreen the root has
// data-fullscreen; after calling the captured resize callback it does not.
expect(fileManagerName("MacIntel")).toBe("Finder");
expect(fileManagerName("Win32")).toBe("File Explorer");
expect(fileManagerName("Linux x86_64")).toBe("file manager");
```
- [ ] Step 2: `pnpm -C apps/desktop test src/lib/window-chrome.test.ts src/lib/open.test.ts` → FAIL, missing exports.
- [ ] Step 3: implement. `theme.ts`: whenever the mode is applied and `isTauri()`, `void getCurrentWindow().setTheme(windowTheme(mode)).catch(() => {})` (null keeps the OS theme driving `matchMedia`). `main.tsx`: when the macOS overlay title bar is set, `syncFullscreen(getCurrentWindow(), document.documentElement)`. CSS: `html[data-fullscreen] [data-window-toolbar] { padding-left: 12px; }` (unlayered, so it beats `pl-[84px]`). Capability: add `core:window:allow-set-theme`, `core:window:allow-is-fullscreen`. `OPEN_TARGET_LABEL.reveal = fileManagerName()`; `openLabel("reveal")` returns `` `Show in ${fileManagerName()}` ``. Run `grep -rn "Finder" src` and replace any other user-visible literal the same way.
- [ ] Step 4: tests PASS; `pnpm -C apps/desktop build` and clippy for `shards-desktop` pass.
- [ ] Step 5: commit the listed files; `feat(desktop): match native window and naming`

### Task E8: Assign key in task lists (R27)

**Files:** Modify `src/components/task/selection.ts` (`RowPicker`), `src/components/task/TaskView.tsx` (~318-328), `src/components/task/TaskRow.tsx` (`RowPickerPopover` ~545-590), `src/views/settings/SettingsView.tsx` (Tasks group); Test `src/components/task/selection-registry.test.tsx`.
**Interfaces:** Produces `RowPicker = "project" | "date" | "labels" | "assign"`; consumes `MemberPickerContent` (`pickers.tsx:352`), `actions.setOwner(task, id)`.
**Tier:** sonnet

- [ ] Step 1: in `selection-registry.test.tsx`, add `MemberPickerContent: () => null` (as a recording stub like its siblings) to the `./pickers` mock (next to `LabelPickerContent: () => null`, but recording its props), then a case: with a selected row, press `a`; assert the row renders the member picker, and picking `"claude"` calls `actions.setOwner(task, "claude")` and closes it.
- [ ] Step 2: `pnpm -C apps/desktop test src/components/task/selection-registry.test.tsx` → FAIL, no `a` binding.
- [ ] Step 3: add `"assign"` to `RowPicker`; `useTaskKey("a", picker("assign"), { description: "Assign…", group })` (the helper A2 introduced, so the key also works in the narrow detail sheet; add `"assign"` to the parameter type of `picker`); in the popover `{kind === "assign" && <MemberPickerContent value={task.owner} onPick={(id) => { close(); actions.setOwner(task, id); }} />}`; add `["a", "Assign"]` to REFERENCE.
- [ ] Step 4: same → PASS; `pnpm -C apps/desktop build` passes (check `value`/`onPick` types against `MemberPickerContent`).
- [ ] Step 5: commit the listed files; `feat(tasks): assign the selected task with a`

### Task E9: Palette creation and navigation actions (R14)

**Files:** Modify `src/app/CommandPalette.tsx` (Actions group ~139), `src/views/memories/MemoriesView.tsx` (~64); Test `src/app/palette-selection.test.tsx`.
**Interfaces:** Produces route `/memories?new=1` (opens the memory dialog, then drops the param).
**Tier:** sonnet

- [ ] Step 1: in `palette-selection.test.tsx`, using its recorder mocks, assert: item `add memory create new` navigates to `/memories?new=1`; item `recall playground` navigates to `/memories?tab=recall`; the existing Go item for settings is listed (label contains "Settings"); no item value contains `new note`.
- [ ] Step 2: `pnpm -C apps/desktop test src/app/palette-selection.test.tsx` → FAIL, items missing.
- [ ] Step 3: add the two items labelled "New memory" and "Recall playground" after "add task", both via `run(() => navigate(...))`; if `palette-cli.ts` has a hint pattern for actions, give `shards remember` / `shards recall` hints only after checking `shards --help` lists them. In MemoriesView:
```ts
const wantsNew = query.get("new") === "1";
useEffect(() => { if (wantsNew) { setNewOpen(true); setRouteQuery({ new: null }); } }, [wantsNew]);
```
- [ ] Step 4: same → PASS; `pnpm -C apps/desktop test src/views/memories` PASS.
- [ ] Step 5: commit the three files; `feat(palette): add memory and recall actions`

### Task E10: Palette finds notes and memories by title

**Files:** Modify `src/app/CommandPalette.tsx`, `src/lib/hooks.ts:52` (`useNoteFiles`); Test `src/app/palette-selection.test.tsx`, `src/app/palette-views.test.tsx` (mocks).
**Interfaces:** Produces `useNoteFiles(opts?: { enabled?: boolean })`; consumes `useAllMemories({ enabled })` (`components/memory/hooks.ts:26`), `paths.notes`, `paths.memories(id)`.
**Tier:** sonnet

- [ ] Step 1: mock both hooks in both palette tests (note `{path:"ideas/garden plan.md",title:"Garden plan",id:null,folder:"ideas",abs_path:"/v/ideas/garden plan.md"}`, memory `{id:"m-1",title:"Likes short commits"}`). With search text `gar`: a "Notes" item `note Garden plan ideas/garden plan.md` navigates to `/notes?p=ideas%2Fgarden%20plan.md`; a "Memories" item `memory Likes short commits m-1` navigates to `/memories/m-1`. With empty search neither group renders and both hooks receive `enabled: false`.
- [ ] Step 2: `pnpm -C apps/desktop test src/app/palette-selection.test.tsx` → FAIL.
- [ ] Step 3: `enabled = open && needle !== ""`; render the two groups after "Tasks", capped like the Tasks group. `NotesView.tsx:114` reads the selected path from `p`.
- [ ] Step 4: `pnpm -C apps/desktop test src/app` → PASS.
- [ ] Step 5: commit the four files; `feat(palette): find notes and memories`

### Task E11: Palette actions on the selected task

**Files:** Modify `src/app/CommandPalette.tsx`; Test `src/app/palette-selection.test.tsx`.
**Interfaces:** Consumes `useTaskActions()` (`reopen`, `complete`, `setPriority`, `schedule`, `moveTo(task, project, null, label)`, `duplicate`, `remove`), `quickDates()` (`components/task/pickers.tsx:38`), `moveDueToDay` (`@/lib/dates`), `selectNeighbourOf`, `closeDetail`. Item values start `task-action:`.
**Tier:** sonnet

- [ ] Step 1: extend the actions mock with those functions. With a context task assert the values `task-action:complete`, `task-action:priority:urgent|high|normal|low`, `task-action:due:<each quickDates label>`, `task-action:move:<projectId>` and `task-action:move:inbox`, `task-action:duplicate`, `task-action:delete`; selecting each calls the matching function once with the task. For a `done` task, complete is labelled "Reopen" and calls `reopen`. For delete: `selectNeighbourOf(id)`, then `closeDetail()` only if the detail shows that task, then `remove(task)`. Without a context task, no `task-action:` value exists. "assign" stays the existing `handoff:` results (no new items).
- [ ] Step 2: `pnpm -C apps/desktop test src/app/palette-selection.test.tsx` → FAIL.
- [ ] Step 3: a group headed with the task title, before the general Actions group, only when `contextTask`. Complete mirrors `TaskView.tsx:200` (`completeAnimated(t, actions.complete)`); due uses `actions.schedule(t, q.date ? moveDueToDay(t.due, q.date) : null)` (`QuickDate` is `{label, date: Date | null, …}`, `pickers.tsx:31`). Give each item `keywords` naming its verb and target (move items: the project name or "inbox"; priority and due: the label). Do not boost: in the `filter` prop use weight 1 for `handoff:`, 0.25 for `task-action:`, 0.5 for everything else, so typing a destination or "task" plus Enter never changes the selected task. Test: with a context task, for the searches "inbox", "today", "task" and a project title, the first item is not a `task-action:` value.
- [ ] Step 4: `pnpm -C apps/desktop test src/app` → PASS; `pnpm -C apps/desktop build` passes.
- [ ] Step 5: commit both files; `feat(palette): act on the selected task`

### Task E12: One name for search (finding 15)

**Files:** Modify `src/app/AppShell.tsx` (~97-102), `src/app/Sidebar.tsx` (~577-582), `src/app/CommandPalette.tsx` ("Search everywhere for", ~103 and ~160), `src/app/sidebar-views.test.tsx` (~270), `a11y/flint-regressions.mjs` (lines 67, 131, 263, 442).
**Tier:** sonnet

- [ ] Step 1: in `sidebar-views.test.tsx` change `button[aria-label="Command menu"]` to `button[aria-label="Search"]` and rename the enclosing test so its title says the palette button is named Search.
- [ ] Step 2: `pnpm -C apps/desktop test src/app/sidebar-views.test.tsx` → FAIL (null button).
- [ ] Step 3: `"Search Shards"` → `"Search"` (label and tooltip); sidebar palette button `aria-label` and tooltip `"Command menu"` → `"Search"`; `Search everywhere for “{q}”` → `Search for “{q}”`. Do not rename the dialog title or the shortcut entry "Command menu" (`a11y/run.mjs:203`). In `flint-regressions.mjs`, `name: "Search Shards"` → `name: "Search", exact: true` scoped to the header/toolbar locator, and the sidebar button at 442 likewise (the sidebar also has a "Search" link; use role `button`).
- [ ] Step 4: `pnpm -C apps/desktop test src/app` PASS; `PLAYWRIGHT_BROWSERS_PATH=… pnpm -C apps/desktop a11y` PASS.
- [ ] Step 5: commit the five files; `fix(desktop): call every search entry Search`

### Task E13: Missing project and repeated empty text

**Files:** Modify `src/views/tasks/ProjectView.tsx`, `InboxView.tsx`, `LabelView.tsx` (~75), `SavedViewPage.tsx` (~165), `TodayView.tsx` ("No tasks" span), `CompletedView.tsx` (~65), `src/app/AppShell.tsx` (`useBreadcrumb` project fallback); Test `src/views/tasks/project-view-layout.test.tsx`, `saved-view-page.test.tsx` (~161).
**Tier:** sonnet

- [ ] Step 1: in `project-view-layout.test.tsx`: set `h.route.id = "n-missing"`, render; assert `host.textContent` contains `Project not found` once, contains neither `n-missing` nor `No such project`, has exactly one button "Go to Inbox" which navigates to `/inbox`, and `TaskView` was not rendered. In `saved-view-page.test.tsx` replace the `"No open tasks"` subtitle expectation with an empty `data-subtitle`.
- [ ] Step 2: `pnpm -C apps/desktop test src/views/tasks/project-view-layout.test.tsx src/views/tasks/saved-view-page.test.tsx` → FAIL.
- [ ] Step 3: in ProjectView, when `!known && projects.data && q.data`: header title and page title "Project not found", one button "Go to Inbox" (`navigate(paths.inbox())`), no toolbar, no composer. Never show the raw id as a title; breadcrumb fallback `"Project"`. Subtitles: when the count is zero pass `null`/nothing instead of "Nothing waiting" / "No open tasks" / "No tasks"; CompletedView keeps only `last 30 days`.
- [ ] Step 4: `pnpm -C apps/desktop test src/views src/app` → PASS.
- [ ] Step 5: commit the listed files; `fix(desktop): clearer missing and empty views`

### Task E14: Text size, shadows, subtitle font

**Files:** Modify `src/components/task/table/ColumnMenu.tsx:48`, `src/components/agent/HarnessChip.tsx:14`, `src/components/task/TaskRow.tsx` (368, 479), `src/views/settings/SettingsView.tsx:232`, `src/views/tasks/UpcomingView.tsx:151`, `TodayView.tsx` (ScopeToggle in subtitle), `ProjectView.tsx` (Archived button); Test create `src/lib/design-rules.test.ts`.
**Tier:** haiku

- [ ] Step 1:
```ts
import { describe, expect, it } from "vitest";
const files = import.meta.glob(["../components/{task,agent}/**/*.tsx", "!../**/*.test.tsx"], { query: "?raw", import: "default", eager: true }) as Record<string, string>;
describe("design rules on task and agent surfaces", () => {
  it.each(Object.entries(files))("%s", (_path, src) => {
    expect(src).not.toMatch(/text-\[(\d|1[01])(\.\d+)?px\]/);
    expect(src).not.toMatch(/\bshadow-(xs|sm|md|lg|xl)\b/);
  });
});
```
- [ ] Step 2: `pnpm -C apps/desktop test src/lib/design-rules.test.ts` → FAIL for ColumnMenu, HarnessChip, TaskRow.
- [ ] Step 3: `text-[11px]` → `text-xs`; `text-[10px]` → `text-xs`; TaskRow 368 both `shadow-lg` → `ring-1 ring-(--sh-line-strong)`; 479 `shadow-xs` → `ring-1 ring-border`; add `font-sans` to the prose/control subtitle content in SettingsView:232, both ScopeToggle wrappers and the Archived button (counts and dates stay mono). If the test names another file, apply the same two substitutions there.
- [ ] Step 4: same → PASS; `pnpm -C apps/desktop test` PASS.
- [ ] Step 5: commit the listed files; `fix(desktop): align type and depth with design`

### Task E15: Remove the two console errors

**Files:** Modify `src/components/shared/ProjectDot.tsx:30`, `src/components/animate-ui/primitives/radix/switch.tsx`; Test create `src/components/shared/console-errors.test.tsx`.
**Tier:** sonnet

- [ ] Step 1: jsdom; `const err = vi.spyOn(console, "error")`; render `<ProjectDot …/>` (props from its signature) inside a `QueryClientProvider`, and `<Switch checked={false} onCheckedChange={() => {}} />` from `@/components/ui/switch`; assert `err` not called. Second case: `client.setQueryData(qk.host.projects, [project with an icon])` after mount → the marker updates.
- [ ] Step 2: `pnpm -C apps/desktop test src/components/shared/console-errors.test.tsx` → FAIL with "No queryFn was passed" / "Unknown event handler property `onCheckedChange`".
- [ ] Step 3: ProjectDot reads the cache without creating a query: `useSyncExternalStore(cb => client.getQueryCache().subscribe(cb), () => client.getQueryData<Project[]>(qk.host.projects))` (third argument `() => undefined` for renders without a DOM; do not use `skipToken`, which changes the shared query's options). In the switch primitive destructure `onCheckedChange, checked, defaultChecked` out of the props spread onto `motion.button`; the Radix `Root` still receives them.
- [ ] Step 4: same → PASS; `pnpm -C apps/desktop test` PASS; `lint` and `build` pass.
- [ ] Step 5: commit the three files; `fix(desktop): silence projects and switch errors`

### Task E16: delete toasts stay ten seconds (R25)

**Files:** Modify `src/lib/query.ts` (`UndoToastOptions`, `toastWithUndo`) and every caller that toasts an undo for a delete (task delete and bulk delete, note delete, memory forget, scratch clear, project delete; find them with `grep -rn "toastWithUndo\|undoToast" src`); Test create `src/lib/undo-toast.test.ts`.
**Interfaces:** Produces `UndoToastOptions.deletion?: boolean`.
**Tier:** sonnet

- [ ] Step 1: test mocking `sonner`'s `toast`: `toastWithUndo("x", undo)` → `duration` 7000; with `{ deletion: true }` → 10000; with `secondary` → 10000.
- [ ] Step 2: `pnpm -C apps/desktop test src/lib/undo-toast.test.ts` → FAIL (7000 for a deletion).
- [ ] Step 3: `duration: opts.secondary || opts.deletion ? 10_000 : 7000`; pass `deletion: true` from every delete caller.
- [ ] Step 4: same → PASS; `pnpm -C apps/desktop test` and `build` pass.
- [ ] Step 5: commit; `fix(desktop): keep delete undo for ten seconds`

### Batch gate (after E16, no commit)

`pnpm -C apps/desktop test`, `lint`, `build`, `a11y`; `cargo test -p shards-desktop`. Then a Linux Tauri pass under Xvfb (`SHARDS_CONFIG_PATH=<demo>/config.toml pnpm -C apps/desktop tauri dev`, drive with `xdotool`, screenshot each):
Ctrl+plus/minus/0 change the zoom; Ctrl+, opens Settings; Ctrl+N opens quick add; right-click on a row shows no menu, on a text field shows one; window decoration follows the theme toggle; with typed quick-add text, `xdotool` window close shows the dialog, Escape and Enter keep the window (record which button GTK focuses), "Discard" closes; with no text it closes at once. Report macOS behaviour as not tested.

### Review focus

1. A retained unsaved flag stays set after its draft was saved while the pane was closed, so close always prompts — covered by E5 step 1 assertion 3 and E3's "later clean mount clears it".
2. The close dialog discards on anything but "Discard", or stacks a second dialog on a repeated close — covered by E4 step 1 (`Wait`) and the batch gate's Escape/Enter check.
3. Palette delete/complete acting on a different task than the one named in the group heading — covered by E11 step 1 (each function called with the context task; delete order asserted).

### Open issues

- Design 15 "coloured agent tile borders follow design docs": `Avatar.tsx:53` already matches design-shapes (outline only for a configured member colour; neutral tile). No code change planned.
- R25 keeps ten seconds for deletions, which the app does not do today; E16 fixes the app.
- R35 still specified a 10-colour palette, contradicting the design docs; E1 changes the requirement itself, a little beyond the design's "stale colour swatch text".
- macOS: Dock "Quit" and logout still use `terminate:` and cannot be intercepted; the custom Quit item and full-screen padding cannot be tested here.
- "All search entry points are called Search" leaves two sidebar controls with that name (palette button, Search page link). The dialog and shortcut entry stay "Command menu".
- R14 "open settings" is already met by the palette's Go group; no second item is added.

---

