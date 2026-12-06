import { beforeEach, describe, expect, it, vi } from "vitest";

const toastMock = vi.hoisted(() => vi.fn(() => 1));
vi.mock("sonner", () => ({ toast: toastMock }));

import { TOAST_MS, TOAST_VISIBLE, actorToast, actorToastText } from "./actor-toast";

beforeEach(() => toastMock.mockClear());

describe("actor toast", () => {
  it("puts the actor first and joins the unblock report with a middle dot", () => {
    expect(actorToastText({ actor: "claude-code", verb: "finished", id: "t-XV9Q", unblocked: ["t-H99K"] })).toBe("claude-code finished t-XV9Q · unblocked t-H99K");
    expect(actorToastText({ actor: "ops-agent", verb: "claimed", id: "t-1" })).toBe("ops-agent claimed t-1");
  });
  it("shows one toast for 4 seconds", () => {
    expect(TOAST_VISIBLE).toBe(1);
    expect(TOAST_MS).toBe(4000);
  });
  it("toasts other actors only", () => {
    expect(actorToast({ actor: "lennard", verb: "finished", id: "t-1" }, "lennard")).toBeNull();
    expect(toastMock).not.toHaveBeenCalled();
    actorToast({ actor: "claude-code", verb: "finished", id: "t-1" }, "lennard");
    expect(toastMock).toHaveBeenCalledWith("claude-code finished t-1", { duration: 4000 });
  });
});
