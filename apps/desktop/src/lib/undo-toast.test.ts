import { beforeEach, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ toast: Object.assign(vi.fn((_message: string, _options: Record<string, unknown>) => 7), { success: vi.fn(), error: vi.fn(), loading: vi.fn(), warning: vi.fn() }) }));
vi.mock("sonner", () => ({ toast: h.toast }));
import { runLastUndo, toastWithUndo } from "./query";

beforeEach(() => vi.clearAllMocks());

it("puts Undo and the second action on one toast, and Undo clears both", async () => {
  const secondary = { label: "Copy handoff", onClick: vi.fn() };
  const undo = vi.fn();
  toastWithUndo("Assigned to triage", undo, { secondary });
  expect(h.toast).toHaveBeenCalledOnce();
  expect(h.toast.success).not.toHaveBeenCalled();
  expect(h.toast.mock.calls[0][1]).toMatchObject({ action: { label: "Undo" }, cancel: secondary });
  expect(runLastUndo()).toBe(true);
  await vi.waitFor(() => expect(h.toast.success).toHaveBeenCalledOnce());
  expect(undo).toHaveBeenCalledOnce();
  expect(h.toast.loading.mock.calls[0][1]).toMatchObject({ id: 7, action: undefined, cancel: undefined });
});

it("keeps a deletion's Undo for ten seconds, and others for seven", () => {
  const duration = (opts?: Parameters<typeof toastWithUndo>[2]) => {
    h.toast.mockClear();
    toastWithUndo("x", () => {}, opts);
    return h.toast.mock.calls[0][1].duration;
  };
  expect(duration()).toBe(7000);
  expect(duration({ deletion: true })).toBe(10_000);
  expect(duration({ secondary: { label: "Copy", onClick: () => {} } })).toBe(10_000);
});
