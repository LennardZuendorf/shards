// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { syncFullscreen, windowTheme } from "./window-chrome";

describe("window chrome", () => {
  it("forces the window theme only for a manual choice", () => {
    expect([windowTheme("system"), windowTheme("light"), windowTheme("dark")]).toEqual([null, "light", "dark"]);
  });

  it("marks the root while the window is full screen", async () => {
    let resized = () => {};
    const isFullscreen = vi.fn().mockResolvedValueOnce(true).mockResolvedValue(false);
    const root = document.createElement("div");
    syncFullscreen({ isFullscreen, onResized: async (cb) => ((resized = cb), () => {}) }, root);
    await vi.waitFor(() => expect(root.hasAttribute("data-fullscreen")).toBe(true));
    resized();
    await vi.waitFor(() => expect(root.hasAttribute("data-fullscreen")).toBe(false));
  });
});
