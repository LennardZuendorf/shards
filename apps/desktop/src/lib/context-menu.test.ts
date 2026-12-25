// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { installContextMenuGuard, keepsContextMenu } from "./context-menu";

const el = (html: string) => {
  document.body.innerHTML = html;
  return document.body.firstElementChild!;
};
const rightClick = (target: Element) => {
  const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
  target.dispatchEvent(e);
  return e;
};

let off: (() => void) | undefined;
afterEach(() => off?.());

describe("native context menu", () => {
  it("stays on editable fields and selected text only", () => {
    expect(keepsContextMenu(el("<input>"), "")).toBe(true);
    expect(keepsContextMenu(el("<textarea></textarea>"), "")).toBe(true);
    expect(keepsContextMenu(el('<div contenteditable="true"></div>'), "")).toBe(true);
    expect(keepsContextMenu(el('<input type="checkbox">'), "")).toBe(false);
    expect(keepsContextMenu(el("<div>row</div>"), "")).toBe(false);
    expect(keepsContextMenu(el("<div>row</div>"), "picked")).toBe(true);
  });

  it("is suppressed elsewhere, after the app's own menus saw the event", () => {
    off = installContextMenuGuard();
    const row = el("<div>row</div>");
    let seenByApp: boolean | null = null;
    row.addEventListener("contextmenu", (e) => (seenByApp = e.defaultPrevented));
    expect(rightClick(row).defaultPrevented).toBe(true);
    expect(seenByApp).toBe(false);
    expect(rightClick(el("<input>")).defaultPrevented).toBe(false);
  });
});
