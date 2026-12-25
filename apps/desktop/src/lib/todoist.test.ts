import { describe, expect, it } from "vitest";
import {
  agoLabel,
  intervalLabel,
  reportLabel,
  syncOutcomeMessage,
  syncErrorMessage,
  syncBadge,
  todoistDisplay,
  todoistLabel,
  tokenSourceLabel,
  type TodoistStatusResult,
} from "./todoist";
import type { Task, TodoistStatus } from "./types";

const NOW = new Date("2026-11-30T12:00:00Z");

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
  config: { configured: true, interval_secs: 300, background: true, allow_list: ["Work"] },
  ...over,
});
const ok = (over: Partial<TodoistStatus> = {}): TodoistStatusResult => ({ ok: true, status: status(over) });

describe("agoLabel", () => {
  it.each([
    ["2026-11-30T11:59:40Z", "just now"],
    ["2026-11-30T11:58:00Z", "2 min ago"],
    ["2026-11-30T09:00:00Z", "3 h ago"],
    ["2026-11-27T12:00:00Z", "3 d ago"],
  ])("%s reads %s", (iso, label) => expect(agoLabel(iso, NOW)).toBe(label));

  it("is empty for a missing or unparsable time", () => {
    expect(agoLabel(null, NOW)).toBe("");
    expect(agoLabel("garbage", NOW)).toBe("");
  });

  it("never reads negative when the clock is behind the host", () => {
    expect(agoLabel("2026-11-30T12:05:00Z", NOW)).toBe("just now");
  });
});

describe("todoistDisplay", () => {
  it("is loading before the first answer", () => expect(todoistDisplay(undefined, false)).toBe("loading"));

  it("separates an old host from an unreachable one", () => {
    expect(todoistDisplay({ ok: false, error: "x", unsupported: true, offline: false }, false)).toBe("unsupported");
    expect(todoistDisplay({ ok: false, error: "x", unsupported: false, offline: true }, false)).toBe("unreachable");
  });

  it("reports a vault without a [todoist] section as not configured, whatever else is set", () => {
    const r = ok({ config: { configured: false, interval_secs: 300, background: true, allow_list: [] }, token: { present: true, source: "env" } });
    expect(todoistDisplay(r, false)).toBe("not_configured");
  });

  it("reads no token from the token fact, not from a stale status file", () => {
    expect(todoistDisplay(ok({ state: "idle", token: { present: false, source: "none" } }), false)).toBe("no_token");
    // watch wrote no_token, then the owner stored a token: the sync is simply due.
    expect(todoistDisplay(ok({ state: "no_token" }), false)).toBe("idle");
  });

  it("does not ask for a local token on a linked vault", () => {
    const none = { present: false, source: "none" } as const;
    expect(todoistDisplay(ok({ source: "hub", token: none }), false)).toBe("idle");
    expect(todoistDisplay(ok({ source: "hub", state: "no_token", token: none }), false)).toBe("no_token");
  });

  it("shows the hub's own state on a linked vault that has no [todoist] section", () => {
    const config = { configured: false, interval_secs: 300, background: true, allow_list: [] };
    const none = { present: false, source: "none" } as const;
    const linked = { source: "hub", config, token: none } as const;
    expect(todoistDisplay(ok({ ...linked, hub_reported: false }), false)).toBe("not_configured");
    expect(todoistDisplay(ok({ ...linked, hub_reported: true, state: "error" }), false)).toBe("error");
    // A local run from before the link says nothing about the hub's token.
    expect(todoistDisplay(ok({ source: "hub", hub_reported: false, state: "no_token" }), false)).toBe("idle");
  });

  it.each(["idle", "running", "error", "off"] as const)("passes the %s state through", (state) => {
    expect(todoistDisplay(ok({ state }), false)).toBe(state);
  });

  it("shows running while this window's own sync is in flight", () => {
    expect(todoistDisplay(ok({ state: "error" }), true)).toBe("running");
  });
});

describe("todoistLabel", () => {
  it("says when the last sync finished", () => {
    expect(todoistLabel("idle", status({ last_ok: "2026-11-30T11:58:00Z" }), NOW)).toBe("Synced 2 min ago");
  });
  it("says a vault never synced is not synced yet", () => {
    expect(todoistLabel("idle", status(), NOW)).toBe("Not synced yet");
  });
  it.each([
    ["running", "Syncing…"],
    ["error", "Sync failed"],
    ["no_token", "No token"],
    ["off", "Sync off"],
    ["not_configured", "Not set up"],
    ["unreachable", "Status unavailable"],
    ["loading", "Checking…"],
  ] as const)("labels %s as %s", (display, text) => expect(todoistLabel(display, status(), NOW)).toBe(text));
});

describe("tokenSourceLabel", () => {
  it.each([
    ["keychain", "Stored in the macOS keychain"],
    ["file", "Stored in ~/.shards/secrets/todoist"],
    ["env", "Set by an environment variable"],
    ["dotenv", "Read from a .env file"],
    ["none", "No token stored"],
  ] as const)("%s", (source, text) => expect(tokenSourceLabel(source)).toBe(text));
});

const task = (over: Partial<Task>): Task =>
  ({ id: "t1", type: "task", title: "x", tags: [], owner: null, created: null, updated: null, status: "open", priority: null, claimed_by: null, project: null, blocks: [], blocked_by: [], ...over }) as Task;

describe("syncBadge", () => {
  it("shows nothing for a local task, and for a row from an older host", () => {
    expect(syncBadge(task({ source: "local", sync_state: null }))).toBeNull();
    expect(syncBadge(task({}))).toBeNull();
  });

  it("names the two-way source and its synced state", () => {
    const b = syncBadge(task({ source: "todoist", sync_state: "synced" }));
    expect(b).toMatchObject({ label: "Todoist", tone: "quiet", state: "synced" });
    expect(b?.description).toBe("Todoist, two-way. In sync with Todoist.");
  });

  it("names the read-only source", () => {
    const b = syncBadge(task({ source: "todoist_readonly", sync_state: "synced" }));
    expect(b?.label).toBe("Todoist · read-only");
    expect(b?.description).toContain("read-only");
  });

  it.each([
    ["pending", "Todoist · pending", "info", "The next sync sends your local edit to Todoist."],
    ["diverged", "Todoist · edited here", "warn", "You edited this read-only task here. The edit stays local and is never sent."],
    ["conflict", "Todoist · conflict", "danger", "A copy of this task was kept in tasks/.conflicts/. Compare it, then delete the copy."],
    ["unknown", "Todoist · unknown", "warn", "The sync record for this task is missing or unreadable."],
  ] as const)("flags %s", (state, label, tone, text) => {
    const b = syncBadge(task({ source: "todoist", sync_state: state }));
    expect(b).toMatchObject({ label, tone, state });
    expect(b?.description).toContain(text);
  });

  it("treats a linked task with no sync_state as unknown rather than synced", () => {
    expect(syncBadge(task({ source: "todoist" }))?.state).toBe("unknown");
  });
});

describe("reportLabel", () => {
  it("lists only the counts that are not zero", () => {
    expect(reportLabel({ pulled: 3, pushed: 1, conflicts: 0, failed: 0 })).toBe("3 pulled, 1 pushed");
    expect(reportLabel({ pulled: 0, pushed: 0, conflicts: 2, failed: 1 })).toBe("2 conflicts, 1 failed");
  });
  it("says nothing changed for an all-zero report", () => {
    expect(reportLabel({ pulled: 0, pushed: 0, conflicts: 0, failed: 0 })).toBe("Nothing changed");
  });
});

describe("syncOutcomeMessage", () => {
  it("reports a finished sync", () => {
    expect(syncOutcomeMessage({ busy: false, report: { pulled: 1, pushed: 0, conflicts: 0, failed: 0 } })).toEqual({
      tone: "success",
      text: "Synced: 1 pulled",
    });
  });
  it("is a warning, not a success, when failures happened", () => {
    expect(syncOutcomeMessage({ busy: false, report: { pulled: 1, pushed: 0, conflicts: 0, failed: 2 } }).tone).toBe("warning");
  });
  it("says a linked vault only asked the hub, and reads no counts from the missing report", () => {
    expect(syncOutcomeMessage({ busy: false, report: null })).toEqual({
      tone: "info",
      text: "Asked the hub to sync with Todoist. Results arrive shortly.",
    });
  });
  it("names the other sync when the lock is held", () => {
    expect(syncOutcomeMessage({ busy: true, report: null })).toEqual({
      tone: "info",
      text: "Another sync is already running. Try again in a moment.",
    });
  });
});

describe("syncErrorMessage", () => {
  it("points a missing token at Settings", () => {
    expect(syncErrorMessage("todoist_no_token", "x")).toBe("No Todoist token. Add one in Settings.");
  });
  it("points a missing section at the config", () => {
    expect(syncErrorMessage("todoist_not_configured", "x")).toContain("[todoist]");
  });
  it("keeps the host's own text for anything else", () => {
    expect(syncErrorMessage("validation", "todoist: 503 from Todoist")).toBe("todoist: 503 from Todoist");
  });
});

describe("intervalLabel", () => {
  it.each([
    [300, true, "On · every 5 min"],
    [90, true, "On · every 90 s"],
    [3600, true, "On · every 1 h"],
    [0, true, "Off (interval 0)"],
    [300, false, "Off (background = false)"],
  ] as const)("%s s, background %s reads %s", (secs, background, label) => expect(intervalLabel(secs, background)).toBe(label));
});
