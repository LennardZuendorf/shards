// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentSnapshot } from "@/lib/api/native-agent";
import { hasUnsaved } from "@/lib/unsaved";
import type { HostStatus } from "@/lib/types";
import { HandoffComposer } from "./HandoffComposer";
import { useOpenHandoff } from "./handoff-context";

type NativeRequest = { op: string; vault: string; role: string | null; linkId?: string; requestId?: string; turn?: number; prompt?: string };
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn<(command: string, args: { request: NativeRequest }) => Promise<unknown>>() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => Boolean(Reflect.get(globalThis, "isTauri")) }));

const olderHost: HostStatus = {
  vault: "/work",
  config_path: "/work.toml",
  me: "person",
  version: "older",
  counts: {},
  spaces: {},
};

const currentHost: HostStatus = {
  ...olderHost,
  agents_dir: "/agents",
  agent_roles: [{ name: "assistant", skills: ["skills/review/SKILL.md"] }],
};

function Entries() {
  const open = useOpenHandoff();
  return (
    <>
      <button onClick={() => open()}>Toolbar</button>
      <button onClick={() => open({ role: "assistant" })}>Agents</button>
      <button onClick={() => open({ task: { id: "t-1", title: "Budget", body: "Saved description" } })}>Task</button>
    </>
  );
}

let root: Root;
const writeText = vi.fn<(text: string) => Promise<void>>();
const clipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("matchMedia", () => ({ matches: true, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  root = createRoot(document.body.appendChild(document.createElement("div")));
  writeText.mockReset().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
  vi.useRealTimers();
  if (clipboard) Object.defineProperty(navigator, "clipboard", clipboard);
  else Reflect.deleteProperty(navigator, "clipboard");
});

const render = (status: HostStatus | undefined, refresh?: () => Promise<HostStatus | null>) => act(async () => root.render(
  <HandoffComposer status={status} refresh={refresh}><Entries /></HandoffComposer>,
));
const sheet = () => document.querySelector<HTMLElement>("[data-handoff-composer][data-open]");
const message = () => sheet()?.querySelector("textarea");
const preview = () => sheet()?.querySelector("pre")?.textContent;
const button = (text: string, scope: ParentNode = document) => {
  const found = [...scope.querySelectorAll("button")].find((item) => item.textContent?.trim() === text || item.getAttribute("aria-label") === text);
  if (!found) throw new Error(`Missing button: ${text}`);
  return found;
};
const click = (element: HTMLButtonElement) => act(async () => {
  element.focus();
  element.click();
});
const type = (text: string) => act(async () => {
  const field = message();
  if (!field) throw new Error("Missing message field");
  Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(field, text);
  field.dispatchEvent(new Event("input", { bubbles: true }));
});
const chooseRecipient = async (label: string) => {
  await click(button("Recipient", sheet()!));
  const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((item) => item.textContent?.trim() === label);
  expect(option).toBeDefined();
  await act(async () => option?.click());
};

it("copies the exact preview on older hosts and restores the opener's focus", async () => {
  await render(olderHost);
  const opener = button("Toolbar");
  await click(opener);
  expect(sheet()?.textContent).toContain("Shards Assistant");
  await type("  Preserve spacing.\nNext line.  ");
  expect(preview()).toContain("  Preserve spacing.\nNext line.  ");
  expect(writeText).not.toHaveBeenCalled();
  await click(button("Copy handoff", sheet()!));
  expect(writeText).toHaveBeenCalledExactlyOnceWith(preview());
  expect(sheet()?.textContent).toContain("Copied to clipboard.");
  await click(button("Research", sheet()!));
  expect(sheet()?.textContent).not.toContain("Copied to clipboard.");
  await click(button("Close", sheet()!));
  await vi.waitFor(() => expect(document.activeElement).toBe(opener));
});

it("isolates live drafts across recipients and bindings", async () => {
  await render(currentHost);
  await click(button("Toolbar"));
  await type("Built-in draft");
  await chooseRecipient("assistant");
  expect(message()?.value).toBe("");
  await type("Folder draft");
  await render({ ...currentHost, vault: "/other" });
  expect(sheet()).toBeNull();
  await click(button("Agents"));
  expect(message()?.value).toBe("");
  await render(currentHost);
  await click(button("Agents"));
  expect(message()?.value).toBe("Folder draft");
});

it("requires explicit skill selection and keeps the reference with its role", async () => {
  await render(currentHost);
  await click(button("Agents"));
  const path = "skills/review/SKILL.md";
  expect(preview()).not.toContain(path);
  const summary = [...sheet()!.querySelectorAll("summary")].find((item) => item.textContent?.includes("Skill references"));
  await act(async () => summary?.click());
  const checkbox = sheet()?.querySelector<HTMLButtonElement>('[role="checkbox"]');
  expect(checkbox).toBeDefined();
  await click(checkbox!);
  expect(preview()).toContain(path);
  await chooseRecipient("Shards Assistant");
  expect(preview()).not.toContain(path);
  await chooseRecipient("assistant");
  expect(preview()).toContain(path);
});

it("keeps a removed role's draft visible without substituting a recipient", async () => {
  await render(currentHost);
  await click(button("Agents"));
  await type("Only for this role");
  await render({ ...currentHost, agent_roles: [] });
  expect(message()?.value).toBe("Only for this role");
  expect(sheet()?.textContent).toContain("This role is unavailable");
  expect(preview()).toBeUndefined();
  expect(button("Copy handoff", sheet()!).disabled).toBe(true);
});

it("removes task context without exposing it through generic reopening", async () => {
  await render(currentHost);
  await click(button("Task"));
  await type("Question");
  expect(preview()).toContain("Task context (t-1): Budget\nSaved description");
  await click(button("Remove task context", sheet()!));
  expect(preview()).not.toContain("Saved description");
  await click(button("Add task context", sheet()!));
  expect(preview()).toContain("Saved description");
  await click(button("Close", sheet()!));
  await click(button("Toolbar"));
  expect(message()?.value).toBe("Question");
  expect(preview()).not.toContain("Saved description");
});

it("refreshes role discovery on each open and withholds cached previews until verification", async () => {
  let resolve!: (status: HostStatus) => void;
  const refresh = vi.fn(() => new Promise<HostStatus>((done) => { resolve = done; }));
  await render(currentHost, refresh);
  await click(button("Agents"));
  expect(refresh).toHaveBeenCalledOnce();
  expect(sheet()?.textContent).toContain("Reading the workspace");
  expect(preview()).toBeUndefined();
  await act(async () => resolve(currentHost));
  await type("Role-only draft");
  await click(button("Close", sheet()!));
  await click(button("Agents"));
  expect(refresh).toHaveBeenCalledTimes(2);
  expect(preview()).toBeUndefined();
  await act(async () => resolve({ ...currentHost, agent_roles: [] }));
  expect(message()?.value).toBe("Role-only draft");
  expect(button("Copy handoff", sheet()!).disabled).toBe(true);
});

it("requires a fresh task entry when the request opened before the binding was available", async () => {
  let resolve!: (status: HostStatus) => void;
  const refresh = () => new Promise<HostStatus>((done) => { resolve = done; });
  await render(undefined, refresh);
  await click(button("Task"));
  await act(async () => resolve(currentHost));
  await render(currentHost, refresh);
  expect(sheet()?.textContent).toContain("Reopen Ask about task to include its excerpt.");
  expect(message()).toBeNull();
  expect(preview()).toBeUndefined();
  await click(button("Close", sheet()!));
  await click(button("Task"));
  await act(async () => resolve(currentHost));
  expect(preview()).toContain("Task context (t-1): Budget\nSaved description");
});

describe("native chat", () => {
  const snapshot = (patch: Partial<AgentSnapshot> = {}): AgentSnapshot => ({
    state: "unlinked", turn: 0, text: "", linkId: null, requestId: null, adapter: null, reason: null, error: null, ...patch,
  });
  const linked = { linkId: "link-1", adapter: "/local/adapter" };
  function desktop(handler: (request: NativeRequest) => unknown | Promise<unknown>, capabilities = ["native.agent.v1"]) {
    vi.stubGlobal("isTauri", true);
    invoke.mockImplementation(async (command, args) => {
      if (command === "shards_call") return { value: capabilities, list: false };
      if (command === "shards_agent") return handler(args.request);
      throw new Error(`Unexpected command: ${command}`);
    });
  }

  it("uses capability discovery and keeps the text-only prompt scoped to selected content", async () => {
    const control = vi.fn((request: NativeRequest) => {
      if (request.op === "link") return snapshot({ ...linked, state: "linked" });
      if (request.op === "ask") return snapshot({ ...linked, requestId: request.requestId, turn: 1, state: "ready", text: "The revised estimate is ready." });
      return snapshot();
    });
    desktop(control);
    await render(currentHost);
    await click(button("Task"));
    expect(sheet()?.querySelector("[data-native-transcript]")).toBeTruthy();
    await type("Estimate the cost");
    expect(control.mock.calls.map(([request]) => request.op)).toEqual(["inspect"]);
    await click(button("Link adapter", sheet()!));
    await click(button("Send", sheet()!));
    const request = control.mock.calls.find(([call]) => call.op === "ask")?.[0];
    expect(request).toMatchObject({ vault: "/work", role: null, linkId: "link-1", turn: 0 });
    expect(request?.requestId).toMatch(/^[a-f0-9-]{36}$/);
    expect(request?.prompt).toContain("Answer the question directly.");
    expect(request?.prompt).toContain("Task context (t-1): Budget\nSaved description");
    expect(request?.prompt).toContain("Estimate the cost");
    expect(request?.prompt).not.toContain("/work");
    expect(sheet()?.querySelector("[data-native-transcript]")?.textContent).toContain("The revised estimate is ready.");
    expect(message()?.value).toBe("");
    expect(hasUnsaved()).toBe(false);
  });

  it("streams across closing and keeps turns in order for follow-up", async () => {
    let current = snapshot();
    let polls = 0;
    desktop((request) => {
      switch (request.op) {
        case "link": current = snapshot({ ...linked, state: "linked" }); break;
        case "ask": {
          expect(request.turn).toBe(current.turn);
          current = snapshot({ ...linked, requestId: request.requestId, turn: Number(request.turn) + 1, state: "running" });
          break;
        }
        case "poll":
          if (current.turn === 1) {
            polls++;
            current = { ...current, state: polls === 1 ? "running" : "ready", text: polls === 1 ? "First" : "First confirmed answer" };
          } else current = { ...current, state: "ready", text: "Second answer" };
          break;
      }
      return current;
    });
    await render(currentHost);
    await click(button("Toolbar"));
    await click(button("Link adapter", sheet()!));
    await type("First question");
    await click(button("Send", sheet()!));
    await act(async () => vi.waitFor(() => expect(polls).toBe(1)));
    expect(sheet()?.querySelector("[data-native-transcript]")?.textContent).toContain("First");
    await click(button("Close", sheet()!));
    await act(async () => vi.waitFor(() => expect(polls).toBe(2)));
    await click(button("Toolbar"));
    expect(sheet()?.querySelector("[data-native-transcript]")?.textContent).toContain("First confirmed answer");
    await type("Second question");
    await click(button("Send", sheet()!));
    await act(async () => vi.waitFor(() => expect(current.text).toBe("Second answer")));
    expect(sheet()?.querySelector("[data-native-transcript]")?.textContent).toMatch(/First question.*First confirmed answer.*Second question.*Second answer/s);
  });

  it("registers an unsent message even after chat closes", async () => {
    desktop(() => snapshot());
    await render(currentHost);
    await click(button("Toolbar"));
    expect(hasUnsaved()).toBe(false);
    await type("A draft with no linked adapter");
    await click(button("Close", sheet()!));
    expect(hasUnsaved()).toBe(true);
    await click(button("Toolbar"));
    await type("   ");
    expect(hasUnsaved()).toBe(false);
  });

  it("keeps a removed role’s name on its existing conversation", async () => {
    let current = snapshot();
    const planner = { ...currentHost, agent_roles: [{ name: "planner", skills: [] }] };
    desktop((request) => {
      if (request.op === "link") current = snapshot({ ...linked, state: "linked" });
      if (request.op === "ask") current = snapshot({ ...linked, state: "ready", requestId: request.requestId, turn: 1, text: "Planning response" });
      return current;
    });
    await render(planner);
    await click(button("Toolbar"));
    await chooseRecipient("planner");
    await click(button("Link adapter", sheet()!));
    await type("What comes next?");
    await click(button("Send", sheet()!));
    await render({ ...planner, agent_roles: [] });
    const conversation = sheet()?.querySelector("[data-native-transcript]");
    expect(conversation?.textContent).toMatch(/planner.*Planning response/s);
    expect(conversation?.textContent).not.toContain("Shards Assistant");
    expect(button("Send", sheet()!).disabled).toBe(true);
  });

  it("checks expiry while a ready conversation is visible", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    let current = snapshot();
    let expired = false;
    const control = vi.fn((request: NativeRequest) => {
      if (request.op === "link") current = snapshot({ ...linked, state: "linked" });
      if (request.op === "ask") current = snapshot({ ...linked, state: "ready", requestId: request.requestId, turn: 1, text: "Last answer" });
      if (expired) current = { ...current, state: "stopped", reason: "expired" };
      return current;
    });
    desktop(control);
    await render(currentHost);
    await click(button("Toolbar"));
    await click(button("Link adapter", sheet()!));
    await type("First message");
    await click(button("Send", sheet()!));
    expect(sheet()?.textContent).toContain("Ready for follow-up");
    await click(button("Close", sheet()!));
    await act(async () => vi.advanceTimersByTimeAsync(24_000));
    expect(control.mock.calls.filter(([request]) => request.op === "poll")).toHaveLength(0);
    await click(button("Toolbar"));
    await type("After expiry");
    expired = true;
    await act(async () => vi.advanceTimersByTimeAsync(12_000));
    expect(sheet()?.textContent).toContain("Session expired");
    expect(button("Send", sheet()!).disabled).toBe(true);
    expect(button("Stop", sheet()!).disabled).toBe(false);
  });

  it("keeps the previous response out of another binding after the vault changes", async () => {
    let finish!: () => void;
    desktop((request) => {
      if (request.op === "link") return snapshot({ ...linked, state: "linked" });
      if (request.op === "ask") return new Promise((resolve) => {
        finish = () => resolve(snapshot({ ...linked, requestId: request.requestId, turn: 1, state: "ready", text: "Original vault answer" }));
      });
      return snapshot();
    });
    await render(currentHost);
    await click(button("Toolbar"));
    await click(button("Link adapter", sheet()!));
    await type("Original vault draft");
    await click(button("Send", sheet()!));
    await render({ ...currentHost, vault: "/another" });
    await click(button("Toolbar"));
    await type("New vault draft");
    await act(async () => finish());
    expect(message()?.value).toBe("New vault draft");
    expect(sheet()?.querySelector("[data-native-transcript]")?.textContent).not.toContain("Original vault answer");
    await render(currentHost);
    await click(button("Toolbar"));
    expect(message()?.value).toBe("Original vault draft");
  });

  it("keeps the draft on reconnect and discards late replies from the previous desktop session", async () => {
    let finish!: () => void;
    const original = { ...currentHost, desktop_workspace: "workspace-1", desktop_session: "session-1" };
    desktop((request) => {
      if (request.op === "link") return snapshot({ ...linked, state: "linked" });
      if (request.op === "ask") return new Promise((resolve) => {
        finish = () => resolve(snapshot({ ...linked, requestId: request.requestId, turn: 1, state: "ready", text: "Old session answer" }));
      });
      return snapshot();
    });
    await render(original);
    await click(button("Toolbar"));
    await click(button("Link adapter", sheet()!));
    await type("Keep this draft across reconnect");
    await click(button("Send", sheet()!));
    await render({ ...original, desktop_session: "session-2" });
    await act(async () => finish());
    expect(message()?.value).toBe("Keep this draft across reconnect");
    expect(sheet()?.querySelector("[data-native-transcript]")?.textContent).not.toContain("Old session answer");
    expect(button("Link adapter", sheet()!).disabled).toBe(false);
  });

  it("keeps a replaced workspace's draft private and restores it when that workspace returns", async () => {
    const original = { ...currentHost, desktop_workspace: "workspace-1", desktop_session: "session-1" };
    desktop(() => snapshot());
    await render(original);
    await click(button("Toolbar"));
    await type("Only for the previous vault folder");
    expect(hasUnsaved()).toBe(true);
    await render({ ...original, desktop_workspace: "workspace-2", desktop_session: "session-2" });
    expect(sheet()).toBeNull();
    expect(hasUnsaved()).toBe(true);
    await click(button("Toolbar"));
    expect(message()?.value).toBe("");
    await render({ ...original, desktop_session: "session-3" });
    await click(button("Toolbar"));
    expect(message()?.value).toBe("Only for the previous vault folder");
  });

  it("can stop an in-flight send and ignores a late reply from the ended link", async () => {
    let current = snapshot();
    let finish!: () => void;
    const control = vi.fn((request: NativeRequest) => {
      if (request.op === "link") current = snapshot({ ...linked, state: "linked" });
      if (request.op === "ask") return new Promise((resolve) => {
        finish = () => resolve(snapshot({ ...linked, requestId: request.requestId, turn: 1, state: "running" }));
      });
      if (request.op === "stop") current = snapshot();
      return current;
    });
    desktop(control);
    await render(currentHost);
    await click(button("Toolbar"));
    await click(button("Link adapter", sheet()!));
    await type("Keep this draft if stopped before confirmation");
    await click(button("Send", sheet()!));
    await click(button("Stop", sheet()!));
    await act(async () => finish());
    expect(control.mock.calls.map(([request]) => request.op)).toEqual(["inspect", "link", "ask", "stop"]);
    expect(button("Link adapter", sheet()!).disabled).toBe(false);
    expect(message()?.value).toBe("Keep this draft if stopped before confirmation");
    expect(sheet()?.querySelector("[data-native-transcript]")?.textContent).not.toContain("Keep this draft");
  });

  it("keeps the clipboard fallback on an older desktop host", async () => {
    const control = vi.fn();
    desktop(control, []);
    await render(olderHost);
    await click(button("Toolbar"));
    await type("Use my external session");
    await click(button("Copy handoff", sheet()!));
    expect(writeText).toHaveBeenCalledExactlyOnceWith(preview());
    expect(control).not.toHaveBeenCalled();
  });

  it("reconciles an uncertain send without replaying it or clearing an intervening edit", async () => {
    let current = snapshot();
    let reject!: () => void;
    const control = vi.fn((request: NativeRequest) => {
      if (request.op === "link") current = snapshot({ ...linked, state: "linked" });
      if (request.op === "ask") {
        current = snapshot({ ...linked, requestId: request.requestId, turn: 1, state: "ready", text: "Accepted before disconnect" });
        return new Promise((_resolve, fail) => { reject = () => fail({ message: "Response lost" }); });
      }
      return current;
    });
    desktop(control);
    await render(currentHost);
    await click(button("Toolbar"));
    await click(button("Link adapter", sheet()!));
    await type("Original question");
    await click(button("Send", sheet()!));
    await type("My next draft");
    await act(async () => reject());
    expect(control.mock.calls.map(([request]) => request.op)).toEqual(["inspect", "link", "ask", "inspect"]);
    expect(message()?.value).toBe("My next draft");
    expect(sheet()?.querySelector("[data-native-transcript]")?.textContent).toMatch(/Original question.*Accepted before disconnect/s);
  });
});
