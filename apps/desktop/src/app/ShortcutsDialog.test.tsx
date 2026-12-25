// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it } from "vitest";
import { registerHotkey } from "@/lib/hotkeys";
import { ShortcutsDialog } from "./ShortcutsDialog";
import { shortcutsStore } from "./ui-store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe("shortcut sheet", () => {
  it("lists an action bound to two keys once, with both keys", async () => {
    const off = ["[", "mod+b"].map((keys) => registerHotkey({ keys, handler: () => {}, description: "Toggle sidebar", group: "General" }));
    const host = document.body.appendChild(document.createElement("div"));
    const root = createRoot(host);
    await act(async () => root.render(<ShortcutsDialog />));
    await act(async () => shortcutsStore.set(true));
    const rows = [...document.querySelectorAll("[data-shortcuts] li")];
    expect(rows).toHaveLength(1);
    expect([...(rows[0]?.querySelectorAll("kbd") ?? [])].map((k) => k.textContent)).toEqual(["[", "Ctrl", "B"]);
    await act(async () => root.unmount());
    host.remove();
    off.forEach((f) => f());
  });
});
