import { describe, expect, it } from "vitest";
import { PALETTE_CLI, ROUTE_CLI } from "./palette-cli";
import { PALETTE_ROUTES } from "./nav-lists";

describe("palette CLI hints", () => {
  it("names real `shards` verbs for the task commands", () => {
    expect(PALETTE_CLI.addTask).toBe("shards task new");
    expect(PALETTE_CLI.takeBack).toBe("shards task release");
    expect(PALETTE_CLI.searchEverywhere).toBe("shards search");
  });
  it("starts every hint with the shards binary and only maps routes that exist", () => {
    for (const hint of [...Object.values(PALETTE_CLI), ...Object.values(ROUTE_CLI)]) expect(hint.startsWith("shards ")).toBe(true);
    for (const route of Object.keys(ROUTE_CLI)) expect(PALETTE_ROUTES).toContain(route);
  });
});
