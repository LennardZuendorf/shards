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
