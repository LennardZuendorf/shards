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
