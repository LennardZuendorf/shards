// @vitest-environment jsdom
/**
 * R36 — bulk delete of two or more tasks confirms with the count before anything is written
 * (product.md § Multi-select and bulk actions: "Bulk delete of two or more tasks MUST confirm
 * with the count first"; design.md § Design Intent lists bulk delete among the five actions
 * that confirm; design.md § Language & Copy fixes the sentence).
 *
 * The bar is the trigger and the confirm, so this mounts the real `BulkBar` in jsdom and
 * replaces only what is not under test: the batch runner (`./bulk`) and the selection store
 * (`./selection`). The assertions are the acceptance:
 *   - choosing Delete writes nothing and shows the count;
 *   - confirming writes the batch once;
 *   - Cancel and Esc write nothing and restore the bar.
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({
  count: 3,
  remove: vi.fn(),
  complete: vi.fn(),
  hotkey: vi.fn(),
}));

vi.mock("./bulk", () => ({
  useBulkActions: () => ({
    schedule: vi.fn(),
    setPriority: vi.fn(),
    moveTo: vi.fn(),
    addLabel: vi.fn(),
    assign: vi.fn(),
    complete: h.complete,
    remove: h.remove,
  }),
}));

vi.mock("./selection", () => ({
  useMultiCount: () => h.count,
  clearMulti: () => {},
}));

import { BulkBar } from "./BulkBar";
import { useHotkey } from "@/lib/hotkeys";

let root: Root;
let host: HTMLDivElement;

beforeEach(() => {
  h.count = 3;
  h.remove.mockReset();
  h.complete.mockReset();
  h.hotkey.mockReset();
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

/** The bar plus one list shortcut, so the confirm's isolation from the key map is observable. */
function Scene() {
  useHotkey("1", h.hotkey, { allowDefault: true });
  return <BulkBar />;
}

const draw = () => act(() => root.render(<Scene />));
const q = <T extends Element = HTMLElement>(sel: string) => document.querySelector<T>(sel);
const click = (el: Element | null | undefined) =>
  act(() => void el?.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true })));
const pressEscape = (el: Element) =>
  act(() => void el.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })));

function openConfirm() {
  draw();
  click(q('[aria-label="Delete"]'));
}

describe("bulk delete confirms with the count (R36)", () => {
  it("choosing Delete writes nothing and asks with the count", () => {
    openConfirm();

    expect(h.remove).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("Delete 3 tasks? They move to the Trash. Undo for 10 s.");
    expect(q('[role="alertdialog"]')).not.toBeNull();
  });

  it("confirming writes the batch once", () => {
    openConfirm();

    click(q("[data-bulk-confirm-delete]"));

    expect(h.remove).toHaveBeenCalledTimes(1);
    expect(document.body.textContent).not.toContain("They move to the Trash");
  });

  it("Cancel writes nothing and restores the bar", () => {
    openConfirm();

    click(q("[data-bulk-confirm-cancel]"));

    expect(h.remove).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("3 selected");
    expect(q('[role="alertdialog"]')).toBeNull();
  });

  it("Esc writes nothing and restores the bar", () => {
    openConfirm();

    const dialog = q('[role="alertdialog"]');
    expect(dialog).not.toBeNull();
    pressEscape(dialog as Element);

    expect(h.remove).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("3 selected");
  });

  it("the count in the question is the live selection", () => {
    h.count = 7;
    openConfirm();

    expect(document.body.textContent).toContain("Delete 7 tasks? They move to the Trash. Undo for 10 s.");
  });

  it("list shortcuts cannot edit the rows while the question is open", () => {
    openConfirm();

    act(() => void document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "1", bubbles: true, cancelable: true })));
    expect(h.hotkey).not.toHaveBeenCalled();

    click(q("[data-bulk-confirm-cancel]"));
    act(() => void document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "1", bubbles: true, cancelable: true })));
    expect(h.hotkey).toHaveBeenCalledTimes(1);
  });

  it("a selection that shrinks below two does not bring the question back", () => {
    openConfirm();

    h.count = 1;
    draw();
    h.count = 4;
    draw();

    expect(document.body.textContent).toContain("4 selected");
    expect(q('[role="alertdialog"]')).toBeNull();
  });
});
