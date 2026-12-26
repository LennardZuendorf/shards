// @vitest-environment jsdom
/** First run (R23): the desktop app with no config file asks for a vault folder and a name. */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const tauri = vi.hoisted(() => ({
  on: true,
  calls: [] as [string, unknown][],
  replies: {} as Record<string, () => Promise<unknown>>,
}));
vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => tauri.on,
  invoke: (command: string, args?: unknown) => {
    tauri.calls.push([command, args]);
    return tauri.replies[command]?.() ?? Promise.reject(new Error(`unexpected ${command}`));
  },
}));

import { SetupGate } from "./SetupGate";

const status = (over: object = {}) => () =>
  Promise.resolve({ configured: false, default_vault: "/home/ada/.shards/vault", env_vault: null, ...over });

let root: Root;
let host: HTMLElement;
beforeEach(() => {
  tauri.on = true;
  tauri.calls = [];
  tauri.replies = { shards_setup_status: status() };
  location.hash = "#/settings";
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

const mount = () => act(async () => root.render(<SetupGate><p>the app</p></SetupGate>));
const button = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === label)!;
const click = (label: string) => act(async () => button(label).click());
const field = (label: string) =>
  document.getElementById([...host.querySelectorAll("label")].find((l) => l.textContent === label)!.htmlFor) as HTMLInputElement;
const type = (label: string, value: string) =>
  act(async () => {
    const input = field(label);
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });

describe("first run", () => {
  it("is never shown in a browser", async () => {
    tauri.on = false;
    await mount();
    expect(host.textContent).toBe("the app");
    expect(tauri.calls).toEqual([]);
  });

  it("is not shown when a config file exists, working or broken", async () => {
    tauri.replies.shards_setup_status = status({ configured: true });
    await mount();
    expect(host.textContent).toBe("the app");
  });

  it("leaves the app to report a status it cannot read", async () => {
    tauri.replies.shards_setup_status = () => Promise.reject(new Error("no such command"));
    await mount();
    expect(host.textContent).toBe("the app");
  });

  it("asks for a folder and a name, then opens the empty Inbox", async () => {
    tauri.replies.shards_pick_folder = () => Promise.resolve("/home/ada/notes");
    tauri.replies.shards_setup = () => Promise.resolve({ vault: "/home/ada/notes" });
    await mount();
    expect(host.querySelector("h1")?.textContent).toBe("Choose your vault and name");
    expect(host.textContent).not.toContain("the app");
    expect(field("Vault folder").value).toBe("/home/ada/.shards/vault");
    expect(button("Start").disabled).toBe(true);

    await click("Choose…");
    expect(field("Vault folder").value).toBe("/home/ada/notes");
    await type("Your name", "Ada");
    await click("Start");

    expect(tauri.calls.at(-1)).toEqual(["shards_setup", { vault: "/home/ada/notes", name: "Ada" }]);
    expect(host.textContent).toBe("the app");
    expect(location.hash).toBe("#/inbox");
  });

  it("keeps the folder when the dialog is cancelled", async () => {
    tauri.replies.shards_pick_folder = () => Promise.resolve(null);
    await mount();
    await click("Choose…");
    expect(field("Vault folder").value).toBe("/home/ada/.shards/vault");
  });

  it("shows an error inline and lets the person retry", async () => {
    tauri.replies.shards_setup = () => Promise.reject({ kind: "domain", message: "enter your name" });
    await mount();
    await type("Your name", "Ada");
    await click("Start");
    expect(host.querySelector('[role="alert"]')?.textContent).toBe("enter your name");
    expect(button("Start").disabled).toBe(false);
    expect(field("Your name").value).toBe("Ada");
  });

  it("says when SHARDS_VAULT fixes the folder", async () => {
    tauri.replies.shards_setup_status = status({ env_vault: "/srv/vault" });
    await mount();
    expect(field("Vault folder").value).toBe("/srv/vault");
    expect(field("Vault folder").readOnly).toBe(true);
    expect(button("Choose…").disabled).toBe(true);
    expect(host.textContent).toContain("SHARDS_VAULT");
  });
});
