// @vitest-environment jsdom
/**
 * The Todoist panel in Settings, over the real hooks and a recorded wire. The token is typed into
 * a masked, write-only field: it must reach `host_todoist_token_set` and nothing else, and the
 * field must be empty afterwards.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TodoistStatus } from "@/lib/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const wire = vi.hoisted(() => {
  const calls: [string, unknown][] = [];
  const state: { status: unknown; replies: Record<string, () => Promise<unknown>> } = { status: {}, replies: {} };
  return {
    calls,
    state,
    call: (tool: string, args: unknown) => {
      calls.push([tool, args]);
      return state.replies[tool]?.() ?? Promise.resolve(tool === "host_todoist_status" ? state.status : {});
    },
  };
});
vi.mock("@/lib/transport", async (importOriginal) => ({ ...(await importOriginal<typeof import("@/lib/transport")>()), call: wire.call }));
vi.mock("sonner", () => ({ toast: Object.assign(() => {}, { success: () => {}, error: () => {}, warning: () => {}, info: () => {} }) }));

import { CallError } from "@/lib/transport";
import { TodoistSettings } from "./TodoistSettings";

const NOW = new Date("2026-11-30T12:00:00Z");
const status = (over: Partial<TodoistStatus> = {}): TodoistStatus => ({
  state: "idle",
  last_started: "2026-11-30T11:57:55Z",
  last_ok: "2026-11-30T11:58:00Z",
  last_error: null,
  next_due: null,
  consecutive_failures: 0,
  last_report: { pulled: 3, pushed: 1, conflicts: 0, failed: 0 },
  source: "watch",
  token: { present: true, source: "keychain" },
  config: { configured: true, interval_secs: 300, background: true, allow_list: ["Work", "Home"] },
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
        <TodoistSettings />
      </QueryClientProvider>,
    ),
  );
  await settle();
}
const text = () => host.textContent ?? "";
const byLabel = (name: string) => host.querySelector<HTMLInputElement>(`input[aria-label="${name}"]`);
const btn = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === name);
async function type(input: HTMLInputElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  wire.calls.length = 0;
  wire.state.replies = {};
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.useRealTimers();
});

describe("TodoistSettings states", () => {
  it("renders nothing on a host without the Todoist tools", async () => {
    wire.state.replies.host_todoist_status = () => Promise.reject(new CallError("validation", "unknown tool host_todoist_status"));
    await mount();
    expect(host.innerHTML).toBe("");
  });

  it("idle: shows the last sync, its counts and where the token lives", async () => {
    await mount();
    expect(text()).toContain("Synced 2 min ago");
    expect(text()).toContain("2 min ago · 3 pulled, 1 pushed");
    expect(text()).toContain("Stored in the macOS keychain");
  });

  it("never synced: says so", async () => {
    await mount({ last_ok: null, last_report: null });
    expect(text()).toContain("Not synced yet");
    expect(text()).toContain("Never");
  });

  it("error: shows the last error as text and keeps Sync now usable", async () => {
    await mount({ state: "error", last_error: "Todoist answered 503", consecutive_failures: 3 });
    expect(text()).toContain("Sync failed");
    expect(text()).toContain("Todoist answered 503");
    expect(btn("Sync now")?.hasAttribute("disabled")).toBe(false);
  });

  it("running: disables Sync now and marks it busy", async () => {
    await mount({ state: "running" });
    expect(text()).toContain("Syncing…");
    expect(btn("Sync now")?.hasAttribute("disabled")).toBe(true);
    expect(btn("Sync now")?.getAttribute("aria-busy")).toBe("true");
  });

  it("no token: says so and tells what to do", async () => {
    await mount({ token: { present: false, source: "none" } });
    expect(text()).toContain("No token");
    expect(text()).toContain("No token stored");
    expect(btn("Remove token")?.hasAttribute("disabled")).toBe(true);
  });

  it("off: says background sync is off, read-only, and never names a command", async () => {
    await mount({ state: "off", config: { configured: true, interval_secs: 0, background: true, allow_list: [] } });
    expect(text()).toContain("Sync off");
    expect(text()).toContain("Off (interval 0)");
    expect(text()).toContain("Background sync is off on this device.");
    expect(text()).not.toContain("shards config");
  });

  it("not configured: explains the [todoist] section and still takes a token", async () => {
    await mount({ config: { configured: false, interval_secs: 300, background: true, allow_list: [] } });
    expect(text()).toContain("Not set up");
    expect(text()).toContain("[todoist]");
    expect(byLabel("Todoist API token")).not.toBeNull();
    expect(btn("Sync now")?.hasAttribute("disabled")).toBe(true);
  });

  it("shows the interval, background flag and allow-list read-only as current state", async () => {
    await mount();
    expect(text()).toContain("On · every 5 min");
    expect(text()).toContain("Work");
    expect(text()).toContain("Home");
    expect(text()).not.toContain("shards config");
    // Read-only: the only inputs are the token field.
    expect([...host.querySelectorAll("input")].map((i) => i.getAttribute("aria-label"))).toEqual(["Todoist API token"]);
  });

  it("describes background sync as running while Shards is open, not as a daemon", async () => {
    await mount();
    expect(text()).toContain("while Shards is open");
    expect(text()).toContain("at the interval below");
    expect(text()).not.toContain("daemon");
    expect(text()).not.toContain("shards watch");
  });

  it("an empty allow-list means nothing is pushed", async () => {
    await mount({ config: { configured: true, interval_secs: 300, background: true, allow_list: [] } });
    expect(text()).toContain("None: every project is pulled, nothing is pushed");
  });
});

describe("TodoistSettings connect", () => {
  it("pressing Save connects, schedules and shows the first sync without a manual step", async () => {
    wire.state.replies.host_todoist_connect = () => {
      // The host stored the token, wrote `[todoist]` and synced: the next status poll says so.
      wire.state.status = status({ last_report: { pulled: 2, pushed: 0, conflicts: 0, failed: 0 }, next_due: "2026-11-30T12:05:00Z" });
      return Promise.resolve({
        token: { present: true, source: "keychain" },
        config: { configured: true, interval_secs: 300, background: true, allow_list: [] },
        first_sync: { busy: false, report: { pulled: 2, pushed: 0, conflicts: 0, failed: 0 }, error: null },
      });
    };
    await mount({ config: { configured: false, interval_secs: 300, background: true, allow_list: [] }, token: { present: false, source: "none" } });
    expect(text()).toContain("Not set up");

    await type(byLabel("Todoist API token")!, "tok-test-123");
    await act(async () => btn("Save token")?.click());
    await settle();

    expect(wire.calls.filter((call: [string, unknown]) => call[0] === "host_todoist_connect")).toEqual([["host_todoist_connect", { token: "tok-test-123" }]]);
    expect(wire.calls.some((call: [string, unknown]) => call[0] === "host_todoist_token_set")).toBe(false);
    // No manual step: the same screen now reports the configured, scheduled integration.
    expect(text()).not.toContain("Not set up");
    expect(text()).toContain("On · every 5 min");
    expect(text()).toContain("2 pulled");
    expect(text()).toContain("Connected");
    expect(host.innerHTML).not.toContain("tok-test-123");
  });

  it("shows a first-sync failure inline and still reports the integration as connected", async () => {
    wire.state.replies.host_todoist_connect = () => {
      wire.state.status = status({ state: "error", last_ok: null, last_report: null, last_error: "todoist: could not reach the API" });
      return Promise.resolve({
        token: { present: true, source: "keychain" },
        config: { configured: true, interval_secs: 300, background: true, allow_list: [] },
        first_sync: { busy: false, report: null, error: "todoist: could not reach the API" },
      });
    };
    await mount({ config: { configured: false, interval_secs: 300, background: true, allow_list: [] }, token: { present: false, source: "none" } });
    await type(byLabel("Todoist API token")!, "tok-test-123");
    await act(async () => btn("Save token")?.click());
    await settle();
    expect(text()).toContain("On · every 5 min");
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("could not reach the API");
  });

  it("never tells the reader to run a config command, in any state", async () => {
    const states: Partial<TodoistStatus>[] = [
      {},
      { state: "off", config: { configured: true, interval_secs: 0, background: true, allow_list: [] } },
      { config: { configured: false, interval_secs: 300, background: true, allow_list: [] }, token: { present: false, source: "none" } },
      { state: "error", last_error: "boom" },
      { config: { configured: true, interval_secs: 0, background: false, allow_list: [] } },
    ];
    for (const over of states) {
      await mount(over);
      expect(text()).not.toContain("shards config");
      expect(host.innerHTML).not.toContain("shards config");
    }
  });
});

describe("TodoistSettings token field", () => {
  it("is masked, write-only and not autofilled", async () => {
    await mount();
    const input = byLabel("Todoist API token");
    expect(input?.type).toBe("password");
    expect(input?.autocomplete).toBe("off");
    expect(input?.value).toBe("");
  });

  it("keeps Save disabled until something is typed", async () => {
    await mount();
    expect(btn("Save token")?.hasAttribute("disabled")).toBe(true);
    await type(byLabel("Todoist API token")!, "abc");
    expect(btn("Save token")?.hasAttribute("disabled")).toBe(false);
  });

  it("sends the token once through connect, clears the field and never prints it", async () => {
    wire.state.replies.host_todoist_connect = () =>
      Promise.resolve({
        token: { present: true, source: "keychain" },
        config: { configured: true, interval_secs: 300, background: true, allow_list: [] },
        first_sync: { busy: false, report: null, error: null },
      });
    await mount({ token: { present: false, source: "none" } });
    await type(byLabel("Todoist API token")!, "  secret-123  ");
    await act(async () => btn("Save token")?.click());
    await settle();
    expect(wire.calls.filter(([t]) => t === "host_todoist_connect")).toEqual([["host_todoist_connect", { token: "secret-123" }]]);
    expect(wire.calls.some(([t]) => t === "host_todoist_token_set")).toBe(false);
    expect(byLabel("Todoist API token")?.value).toBe("");
    expect(host.innerHTML).not.toContain("secret-123");
  });

  it("clears the field even when the save fails, and shows the host's reason", async () => {
    wire.state.replies.host_todoist_connect = () => Promise.reject(new CallError("validation", "token is too long"));
    await mount();
    await type(byLabel("Todoist API token")!, "secret-123");
    await act(async () => btn("Save token")?.click());
    await settle();
    expect(byLabel("Todoist API token")?.value).toBe("");
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("token is too long");
    expect(host.innerHTML).not.toContain("secret-123");
  });

  it("saves on Enter", async () => {
    await mount();
    await type(byLabel("Todoist API token")!, "abc");
    await act(async () => void host.querySelector("form")?.requestSubmit());
    await settle();
    expect(wire.calls.some(([t]) => t === "host_todoist_connect")).toBe(true);
  });

  it("removes a stored token", async () => {
    wire.state.replies.host_todoist_token_clear = () => Promise.resolve({ present: false, source: "none" });
    await mount();
    await act(async () => btn("Remove token")?.click());
    await settle();
    expect(wire.calls.filter(([t]) => t === "host_todoist_token_clear")).toHaveLength(1);
  });

  it("explains that an environment token cannot be removed here", async () => {
    await mount({ token: { present: true, source: "env" } });
    expect(btn("Remove token")?.hasAttribute("disabled")).toBe(true);
    expect(text()).toContain("Set by an environment variable");
    expect(text()).toContain("Unset it where it is defined");
  });
});

describe("TodoistSettings on a linked vault", () => {
  const linked: Partial<TodoistStatus> = {
    source: "hub",
    hub_reported: false,
    state: "idle",
    last_ok: null,
    last_report: null,
    token: { present: false, source: "none" },
    config: { configured: false, interval_secs: 300, background: true, allow_list: [] },
  };
  // Everything that would send the person to a field or a local setting the screen does not have.
  const LOCAL = ["Save a token", "Saving a token", "Not set up", "[todoist]", "background run"];

  it("without a [todoist] section: says Todoist is managed on the hub, and nothing else", async () => {
    await mount(linked);
    expect(text()).toContain("Managed on the hub");
    expect(text()).toContain("Runs on the remote server.");
    for (const words of LOCAL) expect(text()).not.toContain(words);
    expect(text()).not.toContain("syncs with Todoist");
    expect(byLabel("Todoist API token")).toBeNull();
    expect(btn("Sync now")?.hasAttribute("disabled")).toBe(true);
  });

  it("with a [todoist] section but no run from the hub: does not claim the hub syncs", async () => {
    await mount({ ...linked, config: { configured: true, interval_secs: 300, background: true, allow_list: ["Work"] } });
    expect(text()).toContain("The remote server manages the Todoist token.");
    expect(text()).not.toContain("syncs with Todoist");
    for (const words of LOCAL) expect(text()).not.toContain(words);
  });

  it.each(["idle", "running", "error"] as const)("keeps a previous local %s run out of Hub status", async (state) => {
    await mount({
      ...linked, hub_reported: false, state, last_ok: "2026-11-30T11:58:00Z",
      last_error: "Previous local run failed",
      config: { configured: true, interval_secs: 300, background: true, allow_list: [] },
    });
    expect(text()).toContain("Not synced yet");
    for (const local of ["Previous local run failed", "Synced 2 min ago", "Sync failed", "Syncing…"]) {
      expect(text()).not.toContain(local);
    }
  });

  it("once the hub has run it: Status and Token rows both show that, and Sync now asks the hub", async () => {
    wire.state.replies.host_todoist_sync = () => Promise.resolve({ busy: false, report: null });
    await mount({ ...linked, hub_reported: true, last_ok: "2026-11-30T11:58:00Z" });
    expect(text()).toContain("Synced 2 min ago");
    expect(text()).toContain("The remote server manages the Todoist token.");
    for (const words of LOCAL) expect(text()).not.toContain(words);
    await act(async () => btn("Sync now")?.click());
    await settle();
    expect(host.querySelector('[role="status"]')?.textContent).toContain("Asked the hub to sync with Todoist.");
  });

  it("when the hub reports no token: both rows say so", async () => {
    await mount({ ...linked, hub_reported: true, state: "no_token" });
    expect(text()).toContain("No token");
    expect(text()).toContain("Todoist sync paused · the remote server needs a token.");
    expect(text()).not.toContain("holds the token");
  });

  it("recognizes the current server's missing credential error as paused", async () => {
    await mount({ ...linked, hub_reported: true, state: "error", last_error: "Todoist: set TODOIST_TOKEN or save a credential on the hub" });
    expect(text()).toContain("No token");
    expect(text()).toContain("Todoist sync paused · the remote server needs a token.");
  });

  it("when Todoist is switched off on the hub: no row claims that it syncs", async () => {
    await mount({ ...linked, hub_reported: true, state: "off" });
    expect(text()).toContain("Sync off");
    expect(text()).toContain("Todoist sync is switched off on the remote server.");
    expect(text()).not.toContain("syncs with Todoist");
  });
});

describe("TodoistSettings Sync now", () => {
  it("syncs and reports the counts inline", async () => {
    wire.state.replies.host_todoist_sync = () => Promise.resolve({ busy: false, report: { pulled: 2, pushed: 0, conflicts: 0, failed: 0 } });
    await mount();
    await act(async () => btn("Sync now")?.click());
    await settle();
    expect(wire.calls.filter(([t]) => t === "host_todoist_sync")).toHaveLength(1);
    expect(host.querySelector('[role="status"]')?.textContent).toContain("Synced: 2 pulled");
  });

  it("doubles as the connection test: a failure shows the typed error inline", async () => {
    wire.state.replies.host_todoist_sync = () =>
      Promise.reject(new CallError("domain", JSON.stringify({ kind: "todoist_no_token", message: "no token" })));
    await mount();
    await act(async () => btn("Sync now")?.click());
    await settle();
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("No Todoist token. Add one in Settings.");
  });

  it("says another sync holds the lock", async () => {
    wire.state.replies.host_todoist_sync = () => Promise.resolve({ busy: true, report: null });
    await mount();
    await act(async () => btn("Sync now")?.click());
    await settle();
    expect(host.querySelector('[role="status"]')?.textContent).toContain("Another sync is already running");
  });
});
