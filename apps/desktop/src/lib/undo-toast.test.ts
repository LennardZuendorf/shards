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

it("undoes most recent first, one press at a time, and skips what a toast button already undid", async () => {
  while (runLastUndo()) {
    /* entries left by earlier tests */
  }
  await new Promise((r) => setTimeout(r, 0));
  const ran: string[] = [];
  const slow = () => new Promise<void>((done) => setTimeout(done, 5)).then(() => void ran.push("third"));
  for (const [name, fn] of [["first", undefined], ["second", undefined], ["third", slow]] as const) {
    toastWithUndo(name, fn ?? (() => void ran.push(name)));
  }
  (h.toast.mock.calls[1][1].action as { onClick: () => void }).onClick();
  expect(runLastUndo()).toBe(true);
  expect(runLastUndo()).toBe(true);
  expect(runLastUndo()).toBe(false);
  await vi.waitFor(() => expect(ran).toHaveLength(3));
  // Writes are serial: a slow undo is not overtaken by the one pressed after it.
  expect(ran).toEqual(["second", "third", "first"]);
});

it("forgets an undo after thirty seconds and keeps at most fifty", () => {
  vi.useFakeTimers();
  try {
    vi.advanceTimersByTime(60_000);
    for (let i = 0; i < 60; i++) toastWithUndo(`t${i}`, () => {});
    let count = 0;
    while (runLastUndo()) count++;
    expect(count).toBe(50);
    toastWithUndo("old", () => {});
    vi.advanceTimersByTime(30_001);
    expect(runLastUndo()).toBe(false);
  } finally {
    vi.useRealTimers();
  }
});
