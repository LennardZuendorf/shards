// @vitest-environment jsdom
/**
 * The sidebar footer row: state dot, "Synced 2 min ago", click = Sync now. Driven through the
 * real hooks over a recorded wire; only the router and the toast host are stubbed.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CallError } from "@/lib/transport";
import type { TodoistStatus } from "@/lib/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const wire = vi.hoisted(() => {
  const calls: string[] = [];
  const state: { status: unknown; failStatus: Error | null; sync: () => Promise<unknown> } = { status: {}, failStatus: null, sync: () => Promise.resolve({}) };
  return {
    calls,
    state,
    call: (tool: string) => {
      calls.push(tool);
      if (tool === "host_todoist_sync") return state.sync();
      return state.failStatus ? Promise.reject(state.failStatus) : Promise.resolve(state.status);
    },
  };
});
vi.mock("@/lib/transport", async (importOriginal) => ({ ...(await importOriginal<typeof import("@/lib/transport")>()), call: wire.call }));
vi.mock("sonner", () => ({ toast: Object.assign(() => {}, { success: () => {}, error: () => {}, warning: () => {}, info: () => {} }) }));
const nav = vi.hoisted(() => ({ to: [] as string[] }));
vi.mock("@/lib/router", async (importOriginal) => ({ ...(await importOriginal<typeof import("@/lib/router")>()), navigate: (p: string) => void nav.to.push(p) }));

import { TodoistIndicator } from "./TodoistIndicator";

const NOW = new Date("2026-11-30T12:00:00Z");
const status = (over: Partial<TodoistStatus> = {}): TodoistStatus => ({
  state: "idle",
  last_started: null,
  last_ok: "2026-11-30T11:58:00Z",
  last_error: null,
  next_due: null,
  consecutive_failures: 0,
  last_report: null,
  source: "cli",
  token: { present: true, source: "keychain" },
  config: { configured: true, interval_secs: 300, background: true, allow_list: [] },
  ...over,
});

let root: Root;
let host: HTMLElement;
const settle = async () => {
  for (let i = 0; i < 4; i++) await act(async () => void (await vi.advanceTimersByTimeAsync(5)));
};
async function mount(over: Partial<TodoistStatus> = {}) {
  wire.state.status = status(over);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <TodoistIndicator />
      </QueryClientProvider>,
    ),
  );
  await settle();
}
const button = () => host.querySelector("button");

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  wire.calls.length = 0;
  nav.to.length = 0;
  wire.state.failStatus = null;
  wire.state.sync = () => Promise.resolve({ busy: false, report: { pulled: 0, pushed: 0, conflicts: 0, failed: 0 } });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.useRealTimers();
});

describe("TodoistIndicator", () => {
  it("shows nothing until Todoist is set up", async () => {
    await mount({ config: { configured: false, interval_secs: 300, background: true, allow_list: [] } });
    expect(host.innerHTML).toBe("");
  });

  it("stays hidden while the host is unreachable: the footer already says Offline", async () => {
    wire.state.failStatus = new CallError("network", "Shards host unreachable (x)");
    await mount();
    expect(host.innerHTML).toBe("");
  });

  it("stays hidden on a host that predates the Todoist tools", async () => {
    wire.state.failStatus = new CallError("validation", "unknown tool host_todoist_status");
    await mount();
    expect(host.innerHTML).toBe("");
  });

  it("shows the last sync as text, with the action in the accessible name", async () => {
    await mount();
    const b = button();
    expect(b?.textContent).toBe("Todoist · Synced 2 min ago");
    // The visible words come first in the name (label in name), then what a press does.
    expect(b?.getAttribute("aria-label")).toBe("Todoist · Synced 2 min ago. Press to sync now.");
    expect(b?.getAttribute("type")).toBe("button");
    expect(b?.hasAttribute("disabled")).toBe(false);
  });

  it("syncs when pressed and refetches the status", async () => {
    await mount();
    const before = wire.calls.filter((c) => c === "host_todoist_status").length;
    await act(async () => button()?.click());
    await settle();
    expect(wire.calls.filter((c) => c === "host_todoist_sync")).toHaveLength(1);
    expect(wire.calls.filter((c) => c === "host_todoist_status").length).toBe(before + 1);
  });

  it("ignores a second press while a sync runs", async () => {
    let release: (v: unknown) => void = () => {};
    wire.state.sync = () => new Promise((r) => (release = r));
    await mount();
    await act(async () => button()?.click());
    await settle();
    expect(button()?.getAttribute("aria-busy")).toBe("true");
    expect(button()?.textContent).toBe("Todoist · Syncing…");
    await act(async () => button()?.click());
    expect(wire.calls.filter((c) => c === "host_todoist_sync")).toHaveLength(1);
    await act(async () => release({ busy: false, report: { pulled: 0, pushed: 0, conflicts: 0, failed: 0 } }));
    await settle();
    expect(button()?.getAttribute("aria-busy")).toBeNull();
  });

  it("puts a failed sync's error in the name and offers a retry", async () => {
    await mount({ state: "error", last_error: "Todoist answered 503" });
    expect(button()?.textContent).toBe("Todoist · Sync failed");
    expect(button()?.getAttribute("aria-label")).toBe("Todoist · Sync failed. Todoist answered 503. Press to try again.");
  });

  it("sends a missing token to Settings instead of syncing", async () => {
    await mount({ token: { present: false, source: "none" } });
    expect(button()?.textContent).toBe("Todoist · No token");
    expect(button()?.getAttribute("aria-label")).toContain("Press to add one in Settings.");
    await act(async () => button()?.click());
    expect(nav.to).toEqual(["/settings"]);
    expect(wire.calls).not.toContain("host_todoist_sync");
  });

  it("says when background sync is off", async () => {
    await mount({ state: "off" });
    expect(button()?.textContent).toBe("Todoist · Sync off");
  });

  it("draws every state as a dot plus words, and animates only when motion is allowed", async () => {
    await mount({ state: "running" });
    const dot = host.querySelector("[data-todoist-dot]");
    expect(dot?.getAttribute("aria-hidden")).toBe("true");
    expect(dot?.className).toContain("motion-safe:animate-pulse-dot");
    expect(dot?.className.split(/\s+/)).not.toContain("animate-pulse-dot");
  });

  it("can take keyboard focus", async () => {
    await mount();
    button()?.focus();
    expect(document.activeElement).toBe(button());
  });
});
