// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogTitle } from "./alert-dialog";
import { Dialog, DialogContent, DialogTitle } from "./dialog";
import { DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuItem } from "./dropdown-menu";
import { Popover, PopoverTrigger, PopoverContent } from "./popover";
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

it("dismisses a task menu before the popover and restores focus to each trigger", async () => {
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  await act(async () => root.render(
    <Popover>
      <PopoverTrigger render={<button>Task details</button>} />
      <PopoverContent>
        <DropdownMenu>
          <DropdownMenuTrigger render={<button>Actions</button>} />
          <DropdownMenuContent><DropdownMenuItem>Rename</DropdownMenuItem></DropdownMenuContent>
        </DropdownMenu>
      </PopoverContent>
    </Popover>,
  ));
  byText("Task details").focus();
  await click("Task details");
  await focused("Actions");
  await click("Actions");
  const item = document.querySelector<HTMLElement>('[role="menuitem"]')!;
  expect(item.textContent).toBe("Rename");
  act(() => item.focus());
  await escape();
  await focused("Actions");
  expect(document.querySelector('[role="menu"]')).toBeNull();
  await escape();
  await focused("Task details");
  expect(document.querySelector("[data-shards-floating]")).toBeNull();
});
