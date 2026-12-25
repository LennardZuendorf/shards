// @vitest-environment jsdom
import { MotionGlobalConfig } from "motion/react";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from "@/components/ui/context-menu";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { useState } from "react";
import { FocusOriginContext, useFocusReturn } from "./focus-return";

let root: Root;
MotionGlobalConfig.skipAnimations = true;
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  root = createRoot(document.body.appendChild(document.createElement("div")));
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});
const settle = () => act(async () => void (await new Promise((r) => setTimeout(r, 50))));

it("moves to the next candidate when the origin cannot take focus", () => {
  const disabled = document.body.appendChild(document.createElement("button"));
  disabled.disabled = true;
  const fallback = document.body.appendChild(document.createElement("button"));
  let close!: (e: Event) => void;
  function Probe() {
    close = useFocusReturn().onCloseAutoFocus;
    return null;
  }
  act(() => root.render(<FocusOriginContext.Provider value={[disabled, fallback]}><Probe /></FocusOriginContext.Provider>));
  const event = new Event("close", { cancelable: true });
  close(event);
  expect(document.activeElement).toBe(fallback);
  expect(event.defaultPrevented).toBe(true);
});

describe("a dialog opened from a context menu", () => {
  function Row() {
    const [open, setOpen] = useState(false);
    return (
      <>
        <ContextMenu>
          <ContextMenuTrigger asChild><div tabIndex={0} id="row">row</div></ContextMenuTrigger>
          <ContextMenuContent><ContextMenuItem onSelect={() => setOpen(true)}>Edit…</ContextMenuItem></ContextMenuContent>
        </ContextMenu>
        <Dialog open={open} onOpenChange={setOpen}>
          <DialogContent aria-describedby={undefined}><DialogTitle>Edit</DialogTitle></DialogContent>
        </Dialog>
      </>
    );
  }

  it("returns focus to the context menu trigger", async () => {
    act(() => root.render(<Row />));
    const row = document.getElementById("row")!;
    row.focus();
    await act(async () => void row.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true })));
    await settle();
    const item = document.querySelector<HTMLElement>('[role="menuitem"]')!;
    item.focus();
    await act(async () => item.click());
    await settle();
    await act(async () => void document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    await settle();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(document.activeElement).toBe(row);
  });
});
