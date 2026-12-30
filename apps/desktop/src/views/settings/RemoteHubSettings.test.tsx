// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { HubStatus } from "@/lib/api/hub";
import type { TodoistStatus } from "@/lib/types";
import { qk } from "@/lib/query";
import { CallError } from "@/lib/transport";
import { RemoteHubSettings } from "./RemoteHubSettings";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const wire = vi.hoisted(() => ({
  call: vi.fn(),
  toast: vi.fn(),
}));
vi.mock("@/lib/transport", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/transport")>()), call: wire.call,
}));
vi.mock("sonner", () => ({ toast: { success: wire.toast } }));

const endpoint = "https://shards-remote.example.com";
const vault = "/vault/brain";
const status = (overrides: Partial<HubStatus> = {}): HubStatus => ({
  vault, hub: endpoint, linked: true, device: "workstation", default_device: "workstation",
  owner: "owner", todoist_configured: true, unsynced: 2, conflicts: 1,
  last_success: "2026-12-29T10:00:00Z", last_error: null,
  refused: [], held_deletes: [], skipped: [], lost_claims: [], ...overrides,
});
const list = [
  { id: "agent-1", agent: "codex", scopes: ["tasks:read"], created: 1798538400000, expires: null, revoked: null },
  { id: "agent-2", agent: "codex", scopes: ["tasks:write"], created: 1798538400000, expires: null, revoked: null },
  { id: "device-1", device: "workstation", scopes: [], expires: null, revoked: null },
];

let root: Root;
let host: HTMLElement;
let client: QueryClient;
let current: HubStatus;
let replies: Record<string, (args: object) => unknown | Promise<unknown>>;
async function settle() {
  for (let i = 0; i < 4; i++) await act(async () => void (await vi.advanceTimersByTimeAsync(5)));
}
async function mount(selected = vault, request = 0, todoist?: TodoistStatus) {
  await act(async () => root.render(
    <QueryClientProvider client={client}>
      <RemoteHubSettings vault={selected} credentialRequest={request} todoist={todoist} />
    </QueryClientProvider>,
  ));
  await settle();
}
async function remount() {
  await act(async () => root.render(null));
  await mount();
}
function text() { return document.body.textContent ?? ""; }
function button(label: string, scope: ParentNode = host) {
  const match = [...scope.querySelectorAll("button")].find((item) => item.textContent?.trim() === label);
  if (!match) throw new Error(`Missing button: ${label}`);
  return match;
}
function dialog() {
  const match = document.querySelector<HTMLElement>('[role="dialog"]');
  if (!match) throw new Error("Missing dialog");
  return match;
}
function input(name: string) {
  const match = dialog().querySelector<HTMLInputElement>(`input[name="${name}"]`);
  if (!match) throw new Error(`Missing field: ${name}`);
  return match;
}
async function click(label: string, scope?: ParentNode) {
  await act(async () => button(label, scope).click());
  await settle();
}
async function submit() {
  await act(async () => dialog().querySelector("form")?.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
  await settle();
}

async function enterServerUrl() {
  const url = dialog().querySelector<HTMLInputElement>('input[type="url"]')!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(url, endpoint);
    url.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-12-29T10:30:00Z"));
  current = status();
  replies = {};
  wire.call.mockReset().mockImplementation((tool: string, args: object) => Promise.resolve(
    replies[tool]?.(args) ?? (tool === "host_hub_status" ? current : {}),
  ));
  wire.toast.mockReset();
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  client.clear();
  host.remove();
  vi.useRealTimers();
});

it("shows health, authorization and task sync as separate evidence", async () => {
  replies.host_hub_check = () => ({ health: "healthy", authorization: "unauthorized" });
  await mount();
  expect(text()).toContain("Not checked");
  await click("Check connection");
  expect(wire.call).toHaveBeenCalledWith("host_hub_check", { url: endpoint });
  expect(text()).toContain("Healthy");
  expect(text()).toContain("Checked");
  expect(text()).toContain("Unauthorized");
  expect(text()).toContain("Last successful sync");

  replies.host_hub_check = () => ({ health: "unreachable", authorization: "unknown" });
  await click("Check connection");
  expect(text()).toContain("Unhealthy or unreachable");
  expect(text()).toContain("Last successful sync");

  await click("Sync now");
  expect(wire.call).toHaveBeenCalledWith("host_hub_sync_now", { url: endpoint, vault });
});

it("reports an incomplete connection check in the linked panel and setup dialog", async () => {
  replies.host_hub_check = () => ({ health: "healthy" });
  await mount();
  await click("Check connection");
  expect(text()).toContain("The connection check did not complete.");
  current = status({ hub: null, linked: false, device: null });
  await remount();
  await click("Add server");
  await enterServerUrl();
  await click("Check server", dialog());
  expect(dialog().textContent).toContain("Could not check the server.");
});

it("shows that local Todoist background sync is disabled after unlink", async () => {
  current = status({ hub: null, linked: false, device: null });
  await mount(vault, 0, {
    state: "idle", source: null, last_ok: null, last_started: null, last_error: null,
    last_report: null, next_due: null, consecutive_failures: 0,
    token: { present: false, source: "none" },
    config: { configured: true, interval_secs: 300, background: false, allow_list: [] },
  });
  expect(text()).toContain("Local Todoist background sync is off.");
});

it("updates the linked status when background sync reports an error without a task change", async () => {
  await mount();
  expect(text()).not.toContain("Server stopped answering");

  current = status({ last_error: "Server stopped answering" });
  await act(async () => void (await vi.advanceTimersByTimeAsync(30_000)));
  await settle();

  expect(text()).toContain("Server stopped answering");
  expect(text()).toContain("Last successful sync");
});

it("confirms upload and Todoist handoff with one action and resumes a partial link", async () => {
  current = status({ hub: null, linked: false, device: null });
  let rejectLink: ((error: Error) => void) | undefined;
  replies.host_hub_link = () => new Promise((_resolve, reject) => { rejectLink = reject; });
  await mount();
  await click("Add server");
  expect(dialog().textContent).toContain("stops syncing with Todoist");
  expect(dialog().querySelector('input[type="checkbox"]')).toBeNull();

  await enterServerUrl();
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(wire.call).toHaveBeenCalledWith("host_hub_link", {
    url: endpoint, vault, device: "workstation", expected_owner: "owner",
    admin_secret: "fake-admin", todoist_configured: true,
  });

  current = status({ last_success: null });
  await act(async () => { await client.invalidateQueries({ queryKey: qk.hub.status(vault) }); });
  await settle();
  expect(host.textContent).toContain("Linked");
  expect(button("Resume setup").disabled).toBe(true);
  expect(dialog().textContent).toContain("Working…");

  await act(async () => rejectLink?.(new CallError("validation", "partial failure containing fake-admin")));
  await settle();
  expect(text()).toContain("If the vault is linked, use Resume setup to finish the initial sync.");
  expect(text()).toContain("Resume setup");
  expect(text()).not.toContain("fake-admin");
  await click("Resume setup");
  expect(input("admin_secret").value).toBe("");
  expect(input("device").value).toBe("workstation");
  expect(input("device").readOnly).toBe(true);
});

it("requires a fresh link review after the vault owner changes", async () => {
  current = status({ hub: null, linked: false, device: null });
  replies.host_hub_link = () => { throw new CallError("hub_owner_changed", "The vault owner changed"); };
  await mount();
  await click("Add server");
  expect(dialog().textContent).toContain("Link brain as owner.");
  await enterServerUrl();
  input("admin_secret").value = "fake-admin";
  current = { ...current, owner: "new-owner" };
  await submit();

  expect(wire.call).toHaveBeenCalledWith("host_hub_link", expect.objectContaining({ expected_owner: "owner" }));
  expect(text()).toContain("The vault owner changed. Review the current owner before linking.");
  expect(wire.call.mock.calls.filter(([tool]) => tool === "host_hub_link")).toHaveLength(1);

  await click("Add server");
  expect(dialog().textContent).toContain("Link brain as new-owner.");
  expect(input("admin_secret").value).toBe("");
  await enterServerUrl();
  input("admin_secret").value = "fake-admin";
  delete replies.host_hub_link;
  await submit();
  expect(wire.call).toHaveBeenCalledWith("host_hub_link", expect.objectContaining({ expected_owner: "new-owner" }));
});

it("keeps Add server blocked after an unknown link until a successful fresh status read", async () => {
  current = status({ hub: null, linked: false, device: null });
  replies.host_hub_link = () => { throw new CallError("outcome_unknown", "Daemon reply unavailable"); };
  await mount();
  await click("Add server");
  await enterServerUrl();
  input("admin_secret").value = "fake-admin";
  replies.host_hub_status = () => { throw new CallError("network", "Daemon unavailable"); };
  await submit();

  expect(text()).toContain("The result is unknown");
  await remount();
  expect(button("Add server").disabled).toBe(true);
  await click("Check latest status");
  expect(button("Add server").disabled).toBe(true);

  delete replies.host_hub_status;
  await click("Check latest status");
  expect(button("Add server").disabled).toBe(false);
});

it("lists only agent tokens, revokes by ID and shows an issued secret only once", async () => {
  replies.host_hub_token_list = () => list;
  replies.host_hub_token_create = () => ({
    id: "agent-3", agent: "reader", scopes: ["tasks:read"], created: Date.UTC(2026, 11, 29), expires: null, token: "fake-issued-key",
  });
  await mount();
  await click("View tokens");
  expect(input("admin_secret").type).toBe("password");
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(host.querySelector('[aria-label="Revoke token for codex (agent-1)"]')).not.toBeNull();
  expect(host.querySelector('[aria-label^="Revoke token for workstation"]')).toBeNull();

  const second = host.querySelector<HTMLButtonElement>('[aria-label="Revoke token for codex (agent-2)"]');
  expect(second).not.toBeNull();
  await act(async () => second?.click());
  expect(dialog().textContent).toContain("Clients using token agent-2 for codex");
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(wire.call).toHaveBeenCalledWith("host_hub_token_revoke", { url: endpoint, vault, admin_secret: "fake-admin", id: "agent-2" });

  await click("Create token");
  input("agent").value = "reader";
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(wire.call).toHaveBeenCalledWith("host_hub_token_create", {
    url: endpoint, vault, admin_secret: "fake-admin", agent: "reader", read_only: true, days: 90,
  });
  expect(dialog().textContent).toContain("fake-issued-key");
  expect(dialog().textContent).toContain("Bearer <agent token>");
  await click("Done", dialog());
  await act(async () => void (await vi.advanceTimersByTimeAsync(500)));
  expect(text()).not.toContain("fake-issued-key");
  expect(text()).not.toContain("fake-admin");
  expect(host.querySelector('[aria-label="Revoke token for reader (agent-3)"]')?.parentElement?.textContent).toContain("Created");
});

it("keeps the one-time token visible if a status refresh fails", async () => {
  replies.host_hub_token_create = () => ({
    id: "agent-3", agent: "reader", scopes: ["tasks:read"], expires: null, token: "fake-issued-key",
  });
  await mount();
  await click("Create token");
  input("agent").value = "reader";
  input("admin_secret").value = "fake-admin";
  await submit();

  replies.host_hub_status = () => { throw new CallError("network", "Daemon unreachable"); };
  await act(async () => void (await vi.advanceTimersByTimeAsync(30_000)));
  await settle();

  expect(text()).toContain("Could not read the remote server status");
  expect(dialog().textContent).toContain("fake-issued-key");
  await click("Done", dialog());
  await act(async () => void (await vi.advanceTimersByTimeAsync(500)));
  expect(text()).not.toContain("fake-issued-key");
});

it("requires token reconciliation when issuance may have reached the server", async () => {
  replies.host_hub_token_create = () => { throw new CallError("outcome_unknown", "reply unavailable"); };
  await mount();
  await click("Create token");
  input("agent").value = "reader";
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(text()).toContain("Review the token list before retrying");
  await remount();
  expect(text()).toContain("Review the token list before making another change");
  expect(button("Create token").disabled).toBe(true);
  await click("View tokens");
  replies.host_hub_token_list = () => [];
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(button("Create token").disabled).toBe(false);
});

it.each([
  { refused: [null] },
  { skipped: [{ what: "task-1" }] },
  { held_deletes: [42] },
  { lost_claims: [null] },
])("reports invalid sync details as unavailable (%j)", async (details) => {
  replies.host_hub_status = () => ({ ...current, ...details });
  await mount();
  expect(text()).toContain("Could not read the remote server status from the vault daemon.");
  expect(host.textContent).not.toContain("Sync details");
});

it.each([
  { id: null, scopes: ["tasks:read"] },
  { id: "agent-3", scopes: null },
])("shows the one-time token and requires a list refresh when issuance metadata is invalid (%j)", async (metadata) => {
  replies.host_hub_token_list = () => list;
  replies.host_hub_token_create = () => ({
    agent: "reader", expires: null, token: "fake-issued-key", ...metadata,
  });
  await mount();
  await click("View tokens");
  input("admin_secret").value = "fake-admin";
  await submit();
  await click("Create token");
  input("agent").value = "reader";
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(dialog().textContent).toContain("fake-issued-key");
  expect(dialog().textContent).toContain("Refresh the token list to confirm this token’s details.");
  await click("Done", dialog());
  expect(button("Create token").disabled).toBe(true);

  await click("Refresh token list");
  replies.host_hub_token_list = () => [{ agent: "reader", expires: null, ...metadata }];
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(button("Create token").disabled).toBe(true);
  replies.host_hub_token_list = () => [...list, { id: "agent-3", agent: "reader", scopes: ["tasks:read"], expires: null }];
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(button("Create token").disabled).toBe(false);
  expect(host.querySelector('[aria-label="Revoke token for reader (agent-3)"]')).not.toBeNull();
});

it("keeps agent writes available after an initial token-list read fails", async () => {
  replies.host_hub_token_list = () => { throw new CallError("hub_unreachable", "server unavailable"); };
  await mount();
  await click("View tokens");
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(dialog().textContent).toContain("The remote server could not be reached.");
  expect(dialog().textContent).not.toContain("token change may have reached");
  await click("Cancel", dialog());
  expect(button("Create token").disabled).toBe(false);
});

it("keeps token checks and changes blocked after leaving during issuance", async () => {
  let rejectIssue: ((error: Error) => void) | undefined;
  replies.host_hub_token_create = () => new Promise((_resolve, reject) => { rejectIssue = reject; });
  await mount();
  await click("Create token");
  input("agent").value = "reader";
  input("admin_secret").value = "fake-admin";
  await submit();
  await remount();

  expect(button("Create token").disabled).toBe(true);
  expect(button("View tokens").disabled).toBe(true);
  await act(async () => rejectIssue?.(new CallError("outcome_unknown", "reply unavailable")));
  await settle();
  expect(button("Create token").disabled).toBe(true);
  expect(button("View tokens").disabled).toBe(false);
  expect(text()).not.toContain("fake-admin");
});

it("ignores an issued secret received after a vault switch", async () => {
  let complete: ((value: unknown) => void) | undefined;
  replies.host_hub_token_create = () => new Promise((resolve) => { complete = resolve; });
  await mount();
  await click("Create token");
  input("agent").value = "reader";
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(input("admin_secret").value).toBe("");
  current = status({ vault: "/vault/other", hub: null, linked: false, device: null });
  await mount("/vault/other");
  await act(async () => complete?.({ token: "fake-stale-key" }));
  await settle();
  expect(text()).not.toContain("fake-stale-key");
  expect(text()).toContain("Link other");
});

it("requires explicit approval before replacing a deployment Todoist credential", async () => {
  replies.host_hub_todoist_credential_status = () => ({ present: true, source: "deployment", writable: true });
  replies.host_hub_todoist_set_credential = () => ({ present: true, source: "managed", writable: true });
  await mount();
  await click("Manage Todoist API token");
  expect(input("token").value).toBe("");
  expect(input("token").type).toBe("password");
  input("token").value = "fake-new-token";
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(wire.call.mock.calls.some(([tool]) => tool === "host_hub_todoist_set_credential")).toBe(false);
  expect(input("token").value).toBe("");
  expect(input("admin_secret").value).toBe("");
  expect(dialog().textContent).toContain("Override deployment token");

  input("token").value = "fake-new-token";
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(wire.call).toHaveBeenCalledWith("host_hub_todoist_set_credential", {
    url: endpoint, vault, admin_secret: "fake-admin", token: "fake-new-token", override_deployment: true,
  });
  expect(host.textContent).toContain("Replace Todoist API token");
  expect(host.textContent).not.toContain("Last successful Todoist sync");
});

it("reports the server's missing Todoist token as paused", async () => {
  await mount(vault, 0, {
    state: "error", source: "hub", hub_reported: true, last_ok: null, last_started: null,
    last_error: "Todoist: set TODOIST_TOKEN or save a credential on the hub",
    next_due: null, consecutive_failures: 1, last_report: null, token: { present: true, source: "keychain" },
    config: { configured: true, interval_secs: 300, background: true, allow_list: [] },
  });
  expect(text()).toContain("Todoist sync paused");
  expect(button("Enter Todoist API token").disabled).toBe(false);
});

it("requires the admin secret before reporting credential source and writability", async () => {
  replies.host_hub_todoist_credential_status = () => ({ present: true, source: "managed", writable: true });
  await mount();
  expect(wire.call.mock.calls.some(([tool]) => tool === "host_hub_todoist_credential_status")).toBe(false);
  await click("Check credential status");
  expect(dialog().querySelector('input[name="token"]')).toBeNull();
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(wire.call).toHaveBeenCalledWith("host_hub_todoist_credential_status", { url: endpoint, vault, admin_secret: "fake-admin" });
  expect(text()).toContain("Token managed by Shards · Editable in Shards");
  expect(button("Replace Todoist API token").disabled).toBe(false);
});

it.each(["navigation", "vault switch"])("cancels the Todoist save if the preflight outlives a %s", async (leave) => {
  const credential = { present: true, source: "managed", writable: true };
  let finishPreflight: ((value: typeof credential) => void) | undefined;
  replies.host_hub_todoist_credential_status = () => new Promise((resolve) => { finishPreflight = resolve; });
  replies.host_hub_todoist_set_credential = () => credential;
  await mount();
  await click("Manage Todoist API token");
  input("token").value = "fake-old-token";
  input("admin_secret").value = "fake-admin";
  await submit();

  if (leave === "navigation") await remount();
  else {
    current = status({ vault: "/vault/other", hub: null, linked: false, device: null });
    await mount("/vault/other");
    current = status();
    await mount();
  }
  await click("Manage Todoist API token");
  expect(button("Save token", dialog()).disabled).toBe(true);
  await act(async () => finishPreflight?.(credential));
  await settle();
  expect(button("Save token", dialog()).disabled).toBe(false);
  expect(wire.call.mock.calls.filter(([tool]) => tool === "host_hub_todoist_set_credential")).toHaveLength(0);

  replies.host_hub_todoist_credential_status = () => credential;
  input("token").value = "fake-current-token";
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(wire.call.mock.calls.filter(([tool]) => tool === "host_hub_todoist_set_credential")).toEqual([
    ["host_hub_todoist_set_credential", expect.objectContaining({ token: "fake-current-token" })],
  ]);
});

it("blocks another save until a lost Todoist result has been checked successfully", async () => {
  replies.host_hub_todoist_credential_status = () => ({ present: true, source: "managed", writable: true });
  replies.host_hub_todoist_set_credential = () => { throw new CallError("outcome_unknown", "reply unavailable"); };
  await mount();
  await click("Manage Todoist API token");
  input("token").value = "fake-new-token";
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(dialog().textContent).toContain("The token may have been saved.");
  expect(dialog().querySelector('input[name="token"]')).toBeNull();
  await click("Cancel", dialog());
  await remount();
  await click("Manage Todoist API token");
  expect(dialog().textContent).toContain("The last save is unresolved.");
  replies.host_hub_todoist_credential_status = () => { throw new CallError("hub_unreachable", "server unavailable"); };
  input("admin_secret").value = "fake-admin";
  await submit();
  expect(dialog().textContent).toContain("The remote server could not be reached.");
  expect(wire.call.mock.calls.filter(([tool]) => tool === "host_hub_todoist_set_credential")).toHaveLength(1);
  replies.host_hub_todoist_credential_status = () => ({ present: true, source: "managed", writable: true });
  input("admin_secret").value = "fake-admin";
  await submit();
  await click("Replace Todoist API token");
  expect(input("token").value).toBe("");
  expect(wire.call.mock.calls.filter(([tool]) => tool === "host_hub_todoist_set_credential")).toHaveLength(1);
});

it("reports an unlink notice after the linked settings are replaced", async () => {
  replies.host_hub_unlink = () => {
    current = status({ hub: null, linked: false, device: null });
    return { notice: "Another device still owns Todoist sync." };
  };
  await mount();
  await click("Unlink");
  expect(dialog().textContent).toContain("2 pending changes");
  await click("Unlink vault", dialog());
  expect(wire.call).toHaveBeenCalledWith("host_hub_unlink", { url: endpoint, vault });
  expect(text()).toContain("Another device still owns Todoist sync.");
  expect(text()).toContain("Not linked");
});

it("offers forced unlink separately after a graceful unlink fails offline", async () => {
  replies.host_hub_unlink = (args) => {
    if (!("force" in args)) throw new CallError("hub_unreachable", "sync: PUT /sync/todoist failed: no reply from the hub");
    current = status({ hub: null, linked: false, device: null });
    return {};
  };
  await mount();
  await click("Unlink");
  await click("Unlink vault", dialog());
  expect(text()).toContain("The remote server could not be reached.");
  await click("Force unlink");
  expect(dialog().textContent).toContain("The device token remains valid");
  await click("Force unlink", dialog());
  expect(wire.call).toHaveBeenCalledWith("host_hub_unlink", { url: endpoint, vault, force: true });
  expect(text()).toContain("Not linked");
});

it.each(["sync", "unlink"])("blocks changes while an unknown %s result is reconciled", async (action) => {
  const tool = action === "sync" ? "host_hub_sync_now" : "host_hub_unlink";
  replies[tool] = () => { throw new CallError("outcome_unknown", "Daemon result unavailable"); };
  await mount();
  let rejectRefresh: ((error: Error) => void) | undefined;
  replies.host_hub_status = () => new Promise((_resolve, reject) => { rejectRefresh = reject; });
  if (action === "sync") await click("Sync now");
  else {
    await click("Unlink");
    await click("Unlink vault", dialog());
  }

  expect(text()).toContain("The result is unknown");
  expect(text()).not.toContain("Force unlink");
  expect(wire.call.mock.calls.filter(([tool]) => tool === "host_hub_status")).toHaveLength(2);
  expect(button("Sync now").disabled).toBe(true);
  expect(button("Unlink").disabled).toBe(true);
  expect(button("Resume setup").disabled).toBe(true);
  expect(button("Create token").disabled).toBe(true);
  expect(button("Checking status…").disabled).toBe(true);

  await act(async () => rejectRefresh?.(new CallError("network", "Daemon unavailable")));
  await settle();
  replies.host_hub_status = () => { throw new CallError("network", "Daemon unavailable"); };
  await remount();
  expect(button("Sync now").disabled).toBe(true);
  expect(button("Check latest status").disabled).toBe(false);

  delete replies.host_hub_status;
  await click("Check latest status");
  expect(button("Sync now").disabled).toBe(false);
  expect(button("Unlink").disabled).toBe(false);
});
