import { beforeEach, describe, expect, it, vi } from "vitest";

/**
 * A plain recorder, not `vi.fn`: vitest tracks the promise a mock returns, so a mock that rejects
 * on purpose is reported as an unhandled rejection even when the code under test handles it.
 */
const wire = vi.hoisted(() => {
  const calls: [string, unknown][] = [];
  const state: { next: () => Promise<unknown> } = { next: () => Promise.resolve({}) };
  return { calls, state, call: (tool: string, args: unknown) => (calls.push([tool, args]), state.next()) };
});
vi.mock("../transport", async (importOriginal) => ({ ...(await importOriginal<typeof import("../transport")>()), call: wire.call }));

import { CallError } from "../transport";
import { hostTodoistConnect, hostTodoistStatus, hostTodoistSync, hostTodoistTokenClear, hostTodoistTokenSet, todoistStatusSafe } from "./todoist";

const resolveWith = (v: unknown) => (wire.state.next = () => Promise.resolve(v));
const rejectWith = (e: Error) => (wire.state.next = () => Promise.reject(e));

beforeEach(() => {
  wire.calls.length = 0;
  resolveWith({});
});

describe("todoist host wrappers", () => {
  it("status takes no arguments", async () => {
    resolveWith({ state: "idle" });
    await hostTodoistStatus();
    expect(wire.calls).toEqual([["host_todoist_status", {}]]);
  });

  it("token set sends the value as the only argument", async () => {
    resolveWith({ present: true, source: "keychain" });
    await expect(hostTodoistTokenSet("abc")).resolves.toEqual({ present: true, source: "keychain" });
    expect(wire.calls).toEqual([["host_todoist_token_set", { token: "abc" }]]);
  });

  it("connect sends the value as the only argument", async () => {
    const outcome = {
      token: { present: true, source: "file" },
      config: { configured: true, interval_secs: 300, background: true, allow_list: [] },
      first_sync: { busy: false, report: null, error: "offline" },
    };
    resolveWith(outcome);
    await expect(hostTodoistConnect("tok-test-123")).resolves.toEqual(outcome);
    expect(wire.calls).toEqual([["host_todoist_connect", { token: "tok-test-123" }]]);
  });

  it("token clear and sync take no arguments", async () => {
    resolveWith({});
    await hostTodoistTokenClear();
    await hostTodoistSync();
    expect(wire.calls).toEqual([
      ["host_todoist_token_clear", {}],
      ["host_todoist_sync", {}],
    ]);
  });
});

describe("todoistStatusSafe", () => {
  it("wraps a good answer", async () => {
    const good = { state: "idle", token: { present: true, source: "file" }, config: { configured: true, interval_secs: 300, background: true, allow_list: [] } };
    resolveWith(good);
    await expect(todoistStatusSafe()).resolves.toEqual({ ok: true, status: good });
  });

  it("turns an unreachable host into an error result, never a throw", async () => {
    rejectWith(new CallError("network", "Shards host unreachable (x)", "host_todoist_status"));
    await expect(todoistStatusSafe()).resolves.toMatchObject({ ok: false, offline: true, unsupported: false });
  });

  it("marks an older host (unknown tool) as unsupported", async () => {
    rejectWith(new CallError("validation", "unknown tool host_todoist_status", "host_todoist_status"));
    await expect(todoistStatusSafe()).resolves.toMatchObject({ ok: false, unsupported: true });
  });

  it.each([[undefined], [null], [{}], [{ state: "idle" }], [{ state: "idle", token: {}, config: null }]])(
    "treats a reply without the status shape (%j) as an error result, not a crash",
    async (reply) => {
      resolveWith(reply);
      await expect(todoistStatusSafe()).resolves.toMatchObject({ ok: false, offline: false, unsupported: false });
    },
  );

  it("keeps any other failure as readable text", async () => {
    rejectWith(new Error("boom"));
    await expect(todoistStatusSafe()).resolves.toEqual({ ok: false, error: "boom", offline: false, unsupported: false });
  });
});
