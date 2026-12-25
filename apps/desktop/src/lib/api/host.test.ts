import { afterEach, describe, expect, it, vi } from "vitest";
import { hasUnsaved, resetUnsaved, setUnsaved } from "../unsaved";
import { hostRestore, hostTaskDelete } from "./host";

vi.mock("./util", () => ({ invokeTool: vi.fn(async (tool: string) => ({ path: "tasks/t-1.md", content: tool })) }));
afterEach(resetUnsaved);

describe("delete and undo of an item with a draft", () => {
  it("drops the flag on delete and brings it back on undo", async () => {
    setUnsaved("task:t-1:comment", true);
    const file = await hostTaskDelete("t-1");
    expect(hasUnsaved()).toBe(false);
    await hostRestore(file);
    expect(hasUnsaved()).toBe(true);
  });
});
