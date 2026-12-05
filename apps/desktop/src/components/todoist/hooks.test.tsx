// @vitest-environment jsdom
/**
 * `useTodoistStatus` (polls every 10 s and on window focus, never throws) and the sync/token
 * mutations. The wire is a plain recorder (see `lib/api/todoist.test.ts` for why not `vi.fn`).
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TodoistStatusResult } from "@/lib/api";
import type { TodoistStatus } from "@/lib/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const wire = vi.hoisted(() => {
  const calls: [string, unknown][] = [];
  const state: { reply: (tool: string) => Promise<unknown> } = { reply: () => Promise.resolve({}) };
  return { calls, state, call: (tool: string, args: unknown) => (calls.push([tool, args]), state.reply(tool)) };
});
vi.mock("@/lib/transport", async (importOriginal) => ({ ...(await importOriginal<typeof import("@/lib/transport")>()), call: wire.call }));

const toasts = vi.hoisted(() => ({ log: [] as [string, string][] }));
vi.mock("sonner", () => {
  const push = (kind: string) => (text: string) => void toasts.log.push([kind, text]);
  return { toast: Object.assign(push("message"), { success: push("success"), error: push("error"), warning: push("warning"), info: push("info") }) };
});

import { CallError } from "@/lib/transport";
import { useTodoistStatus } from "@/lib/hooks";
import { useTodoistActions, useTodoistSyncing } from "./hooks";

const status = (over: Partial<TodoistStatus> = {}): TodoistStatus => ({
  state: "idle",
  last_started: null,
  last_ok: null,
  last_error: null,
  next_due: null,
  consecutive_failures: 0,
  last_report: null,
  source: null,
  token: { present: true, source: "keychain" },
  config: { configured: true, interval_secs: 300, background: true, allow_list: [] },
  ...over,
});

let root: Root;
let host: HTMLElement;
let client: QueryClient;
let seen: { status?: { data: TodoistStatusResult | undefined; isError: boolean }; actions?: ReturnType<typeof useTodoistActions>; syncing?: boolean } = {};

function Probe({ onRender }: { onRender: (r: typeof seen) => void }) {
  // React Query tracks the fields a render reads: touch them here, or a later change never re-renders.
  const q = useTodoistStatus();
  onRender({ status: { data: q.data, isError: q.isError }, actions: useTodoistActions(), syncing: useTodoistSyncing() });
  return null;
}
const wrap = (child: ReactNode) => <QueryClientProvider client={client}>{child}</QueryClientProvider>;
const statusCalls = () => wire.calls.filter(([t]) => t === "host_todoist_status").length;
// React Query notifies through `setTimeout(0)`, which fake timers hold until advanced.
const flush = async () => {
  for (let i = 0; i < 4; i++) await act(async () => void (await vi.advanceTimersByTimeAsync(5)));
};

beforeEach(() => {
  vi.useFakeTimers();
  wire.calls.length = 0;
  toasts.log.length = 0;
  wire.state.reply = (tool) => Promise.resolve(tool === "host_todoist_status" ? status() : {});
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  seen = {};
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.useRealTimers();
});

describe("useTodoistStatus", () => {
  it("polls every 10 seconds", async () => {
    await act(async () => root.render(wrap(<Probe onRender={(r) => (seen = r)} />)));
    await flush();
    expect(statusCalls()).toBe(1);
    await act(async () => vi.advanceTimersByTimeAsync(9_900));
    expect(statusCalls()).toBe(1);
    await act(async () => vi.advanceTimersByTimeAsync(200));
    expect(statusCalls()).toBe(2);
    await act(async () => vi.advanceTimersByTimeAsync(10_000));
    expect(statusCalls()).toBe(3);
  });

  it("refetches when the window gains focus", async () => {
    await act(async () => root.render(wrap(<Probe onRender={(r) => (seen = r)} />)));
    await flush();
    expect(statusCalls()).toBe(1);
    await act(async () => void window.dispatchEvent(new Event("focus")));
    await flush();
    expect(statusCalls()).toBe(2);
  });

  it("answers with an error result, never a throw, when the host is gone", async () => {
    wire.state.reply = () => Promise.reject(new CallError("network", "Shards host unreachable (x)", "host_todoist_status"));
    await act(async () => root.render(wrap(<Probe onRender={(r) => (seen = r)} />)));
    await flush();
    expect(seen.status?.isError).toBe(false);
    expect(seen.status?.data).toMatchObject({ ok: false, offline: true });
  });

  it("recovers on the next poll", async () => {
    let up = false;
    wire.state.reply = () => (up ? Promise.resolve(status({ state: "error", last_error: "boom" })) : Promise.reject(new CallError("network", "down")));
    await act(async () => root.render(wrap(<Probe onRender={(r) => (seen = r)} />)));
    await flush();
    expect(seen.status?.data?.ok).toBe(false);
    up = true;
    await act(async () => vi.advanceTimersByTimeAsync(10_100));
    expect(seen.status?.data).toMatchObject({ ok: true, status: { state: "error" } });
  });
});

describe("useTodoistActions", () => {
  it("syncs once, refetches the status and the tasks, and toasts the counts", async () => {
    wire.state.reply = (tool) =>
      Promise.resolve(tool === "host_todoist_sync" ? { busy: false, report: { pulled: 2, pushed: 1, conflicts: 0, failed: 0 } } : status());
    await act(async () => root.render(wrap(<Probe onRender={(r) => (seen = r)} />)));
    await flush();
    const before = statusCalls();
    await act(async () => void (await seen.actions?.sync()));
    await flush();
    expect(wire.calls.filter(([t]) => t === "host_todoist_sync")).toHaveLength(1);
    expect(statusCalls()).toBe(before + 1);
    expect(toasts.log).toEqual([["success", "Synced: 2 pulled, 1 pushed"]]);
  });

  it("is syncing for the whole call, in every component that asks", async () => {
    let release: (v: unknown) => void = () => {};
    wire.state.reply = (tool) =>
      tool === "host_todoist_sync" ? new Promise((r) => (release = r)) : Promise.resolve(status());
    await act(async () => root.render(wrap(<Probe onRender={(r) => (seen = r)} />)));
    await flush();
    let done: Promise<unknown> | undefined;
    await act(async () => void (done = seen.actions?.sync()));
    await flush();
    expect(seen.syncing).toBe(true);
    await act(async () => {
      release({ busy: true, report: null });
      await done;
    });
    await flush();
    expect(seen.syncing).toBe(false);
    expect(toasts.log).toEqual([["info", "Another sync is already running. Try again in a moment."]]);
  });

  it("toasts a typed error and keeps the kind for the caller", async () => {
    wire.state.reply = (tool) =>
      tool === "host_todoist_sync"
        ? Promise.reject(new CallError("domain", JSON.stringify({ kind: "todoist_no_token", message: "no token" }), tool))
        : Promise.resolve(status());
    await act(async () => root.render(wrap(<Probe onRender={(r) => (seen = r)} />)));
    await flush();
    await act(async () => void (await seen.actions?.sync()));
    expect(toasts.log).toEqual([["error", "No Todoist token. Add one in Settings."]]);
  });

  it("connects with the value only in the request, then refetches the status", async () => {
    wire.state.reply = (tool) =>
      Promise.resolve(
        tool === "host_todoist_connect"
          ? {
              token: { present: true, source: "keychain" },
              config: { configured: true, interval_secs: 300, background: true, allow_list: [] },
              first_sync: { busy: false, report: { pulled: 2, pushed: 0, conflicts: 0, failed: 0 }, error: null },
            }
          : status(),
      );
    await act(async () => root.render(wrap(<Probe onRender={(r) => (seen = r)} />)));
    await flush();
    const before = statusCalls();
    await act(async () => void (await seen.actions?.connect("secret-123")));
    await flush();
    expect(wire.calls.find(([t]) => t === "host_todoist_connect")).toEqual(["host_todoist_connect", { token: "secret-123" }]);
    expect(wire.calls.some(([t]) => t === "host_todoist_token_set")).toBe(false);
    expect(statusCalls()).toBe(before + 1);
    expect(JSON.stringify(toasts.log)).not.toContain("secret-123");
    expect(toasts.log).toEqual([["success", "Connected. 2 pulled"]]);
  });

  it("removes the token and says when one outlives the clear", async () => {
    wire.state.reply = (tool) => Promise.resolve(tool === "host_todoist_token_clear" ? { present: true, source: "env" } : status());
    await act(async () => root.render(wrap(<Probe onRender={(r) => (seen = r)} />)));
    await flush();
    await act(async () => void (await seen.actions?.removeToken()));
    expect(toasts.log).toEqual([["warning", "Stored token removed. A token is still set: Set by an environment variable"]]);
  });
});
