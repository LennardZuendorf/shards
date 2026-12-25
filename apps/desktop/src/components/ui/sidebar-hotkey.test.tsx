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
