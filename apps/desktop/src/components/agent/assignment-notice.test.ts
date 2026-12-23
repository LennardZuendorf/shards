import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Member, Task } from "@/lib/types";
import { assignmentContext, assignmentNotice } from "./assignment-notice";

const notices = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }));
vi.mock("sonner", () => ({ toast: notices }));
const agent = { id: "triage", name: "Triage", kind: "agent" } as Member;
const human = { id: "human", name: "Human", kind: "human" } as Member;
const task = { id: "t-1234", owner: "triage" } as Task;

describe("assignment handoff notification", () => {
  beforeEach(() => vi.clearAllMocks());
  it("requires a known vault and agent identity", () => {
    expect(assignmentContext("triage", [agent], null)).toBeNull();
    expect(assignmentContext("human", [human], "/vault")).toBeNull();
    expect(assignmentContext("unknown", [agent], "/vault")).toBeNull();
  });
  it("offers a copy action only after the returned owner matches the snapshot", async () => {
    const context = assignmentContext("triage", [agent], "/vault one");
    expect(assignmentNotice({ ...task, owner: "human" }, context)).toEqual({});
    expect(assignmentNotice(task, null)).toEqual({});
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const notice = assignmentNotice(task, context);
    expect(notice.description).toContain("Assigned to Triage");
    expect(notice.secondary?.label).toBe("Copy handoff");
    notice.secondary?.onClick();
    await vi.waitFor(() => expect(writeText).toHaveBeenCalledOnce());
    expect(writeText.mock.calls[0][0]).toContain('"/vault one"');
    expect(writeText.mock.calls[0][0]).toContain('"t-1234"');
    vi.unstubAllGlobals();
  });
});
