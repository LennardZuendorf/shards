// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { HostStatus } from "@/lib/types";
import { HandoffComposer } from "./HandoffComposer";
import { useOpenHandoff } from "./handoff-context";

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
