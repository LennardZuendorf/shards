// @vitest-environment jsdom
/** Settings, "Change folder…" (R23): desktop only; the choice moves the config and the app. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const tauri = vi.hoisted(() => ({ on: true, calls: [] as string[], reply: (() => Promise.resolve(null)) as () => Promise<unknown> }));
vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => tauri.on,
  invoke: (command: string) => {
    tauri.calls.push(command);
    return tauri.reply();
  },
}));

import { clearQuickAddDraft, quickAddDraft, saveQuickAddDraft } from "@/app/quickadd-store";
import { ChangeVaultButton } from "./ChangeVaultButton";

let root: Root;
let host: HTMLElement;
let client: QueryClient;
beforeEach(() => {
  tauri.on = true;
  tauri.calls = [];
  tauri.reply = () => Promise.resolve(null);
  client = new QueryClient();
  client.setQueryData(["tasks"], ["from the old vault"]);
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

const mount = () => act(async () => root.render(<QueryClientProvider client={client}><ChangeVaultButton /></QueryClientProvider>));
const click = () => act(async () => host.querySelector("button")!.click());

describe("change vault folder", () => {
  it("is not offered in a browser", async () => {
    tauri.on = false;
    await mount();
    expect(host.textContent).toBe("");
  });

  it("says the choice applies to the CLI and agents", async () => {
    await mount();
    expect(host.querySelector("button")?.textContent).toBe("Change folder…");
    expect(host.textContent).toContain("CLI and agents");
  });

  it("drops the old vault's data after a switch", async () => {
    tauri.reply = () => Promise.resolve({ vault: "/new" });
    await mount();
    await click();
    expect(tauri.calls).toEqual(["host_pick_vault"]);
    expect(client.getQueryData(["tasks"])).toBeUndefined();
  });

  const draft = { text: "Pay rent", desc: "before the 1st", over: { due: "2026-01-01", priority: "urgent" as const, project: "p-old" }, dropped: ["admin"] };

  it("keeps the quick add draft but not what pointed into the old vault", async () => {
    saveQuickAddDraft(draft);
    tauri.reply = () => Promise.resolve({ vault: "/new" });
    await mount();
    await click();
    expect(quickAddDraft()).toEqual({ ...draft, over: { due: "2026-01-01", priority: "urgent" }, dropped: [] });
    clearQuickAddDraft();
  });

  it("leaves the quick add draft alone when the dialog is cancelled", async () => {
    saveQuickAddDraft(draft);
    await mount();
    await click();
    expect(quickAddDraft()).toEqual(draft);
    clearQuickAddDraft();
  });

  it("changes nothing when the dialog is cancelled", async () => {
    await mount();
    await click();
    expect(client.getQueryData(["tasks"])).toEqual(["from the old vault"]);
    expect(host.querySelector('[role="alert"]')).toBeNull();
  });

  it("shows why a folder was not used", async () => {
    tauri.reply = () => Promise.reject({ kind: "domain", message: "SHARDS_VAULT is set to /srv" });
    await mount();
    await click();
    expect(host.querySelector('[role="alert"]')?.textContent).toBe("SHARDS_VAULT is set to /srv");
    expect(client.getQueryData(["tasks"])).toEqual(["from the old vault"]);
  });
});
