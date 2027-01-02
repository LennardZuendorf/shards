// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CallError } from "@/lib/transport";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} }) as never;

const refetch = vi.fn();
const fail = new CallError("internal", "simulated failure: vault read failed");
const s = vi.hoisted(() => ({ status: {}, members: {} }) as Record<string, unknown>);
vi.mock("@/lib/api/hub", async (orig) => ({
  ...(await orig<object>()),
  hostHubStatus: () => Promise.reject(new Error("unknown tool: host_hub_status")),
}));

vi.mock("@/lib/hooks", async (orig) => ({
  ...(await orig<object>()),
  useHostStatus: () => s.status,
  useMembers: () => s.members,
  useMe: () => null,
  useTasks: () => ({ data: undefined }),
  useNotes: () => ({ data: undefined }),
  useNoteFiles: () => ({ data: undefined }),
  useTodoistStatus: () => ({ data: undefined }),
}));
vi.mock("@/components/memory/hooks", async (orig) => ({ ...(await orig<object>()), useAllMemories: () => ({ data: undefined }) }));
vi.mock("@/components/scratch/hooks", async (orig) => ({ ...(await orig<object>()), useScratchList: () => ({ data: undefined }) }));
vi.mock("./TodoistSettings", () => ({
  TodoistSettings: ({ onRemoteToken }: { onRemoteToken?: () => void }) =>
    onRemoteToken ? <button onClick={onRemoteToken}>Open remote credential editor</button> : null,
}));
vi.mock("@/app/theme", () => ({ useTheme: () => ({ theme: "system", setTheme: () => {} }) }));

import { SettingsView } from "./SettingsView";

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  refetch.mockClear();
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});
const mount = () => act(async () => root.render(<QueryClientProvider client={new QueryClient()}><SettingsView /></QueryClientProvider>));
const click = (label: string) => act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === label)!.click());

describe("settings load states", () => {
  it("states no facts while loading", async () => {
    s.status = { data: undefined, isLoading: true };
    s.members = { data: undefined, isPending: true, isLoading: false, isError: false, refetch };
    await mount();
    expect(host.textContent).not.toMatch(/Unknown|Nobody yet|does not report an identity/);
    expect(host.querySelector("#settings-identity [data-slot=skeleton]")).not.toBeNull();
    expect(host.querySelector("#settings-members [data-slot=skeleton]")).not.toBeNull();
  });
  it("retries a failed member read", async () => {
    s.status = { data: undefined, isLoading: false };
    s.members = { data: undefined, isPending: false, isLoading: false, isError: true, error: fail, refetch };
    await mount();
    expect(host.textContent).toContain("Couldn’t load members");
    expect(host.textContent).not.toContain("Nobody yet");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
  });
  it("retries a failed identity read instead of blaming the host", async () => {
    s.status = { data: undefined, isLoading: false, error: fail, refetch };
    s.members = { data: [], isPending: false, isLoading: false, isError: false, refetch };
    await mount();
    expect(host.textContent).toContain("Couldn’t load identity");
    expect(host.textContent).not.toContain("does not report an identity");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
  });
  it("retries a failed vault read instead of blaming the host", async () => {
    s.status = { data: undefined, isLoading: false, error: fail, refetch };
    s.members = { data: [], isPending: false, isLoading: false, isError: false, refetch };
    await mount();
    const vault = host.querySelector("#settings-vault")!;
    expect(vault.textContent).toContain("Couldn’t load vault");
    expect(vault.textContent).toContain("Live updates");
    expect(vault.textContent).toContain("Runtime");
    expect(vault.textContent).not.toMatch(/Not reported|host_status not available/);
    await act(async () => [...vault.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Retry")!.click());
    expect(refetch).toHaveBeenCalled();
  });

  it.each([
    ["/agent homes", "/agent homes"],
    [null, "Disabled"],
    [undefined, "Not reported by this host"],
  ])("shows agent storage %s", async (agentsDir, expected) => {
    s.status = { data: { vault: "/fixture", spaces: {}, counts: {}, agents_dir: agentsDir }, isLoading: false, refetch };
    s.members = { data: [], isPending: false, isLoading: false, isError: false, refetch };
    await mount();
    const row = [...host.querySelectorAll("#settings-vault div")].find((el) => el.textContent?.startsWith("Agents folder") && el.textContent?.includes(expected));
    expect(row).toBeDefined();
    const button = row?.querySelector("button");
    if (agentsDir != null) {
      const writeText = vi.fn().mockResolvedValue(undefined);
      const descriptor = Object.getOwnPropertyDescriptor(navigator, "clipboard");
      Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
      try {
        expect(button).not.toBeNull();
        await act(async () => button!.click());
        expect(writeText).toHaveBeenCalledWith(agentsDir);
      } finally {
        if (descriptor) Object.defineProperty(navigator, "clipboard", descriptor);
        else Reflect.deleteProperty(navigator, "clipboard");
      }
    } else {
      expect(button).toBeNull();
    }
  });

  it("shows the daemon upgrade message and withholds the remote credential shortcut", async () => {
    s.status = { data: { vault: "/fixture", spaces: {}, counts: {} }, isLoading: false, refetch };
    s.members = { data: [], isPending: false, isLoading: false, isError: false, refetch };
    await mount();
    await act(async () => vi.waitFor(() => {
      expect(host.textContent).toContain("Remote server settings need a newer Shards daemon.");
    }));
    expect(host.textContent).not.toContain("Open remote credential editor");
  });
});

describe("settings about links", () => {
  it.each([
    ["GitHub repository", "https://github.com/LennardZuendorf/shards"],
    ["Report a bug", "https://github.com/LennardZuendorf/shards/issues/new"],
  ])("opens %s outside the app", async (name, href) => {
    s.status = { data: undefined, isLoading: false };
    s.members = { data: undefined, isPending: true, isLoading: false, isError: false, refetch };
    await mount();
    const link = [...host.querySelectorAll<HTMLAnchorElement>("#settings-about a")].find((a) => a.textContent?.trim() === name);
    expect(link?.getAttribute("href")).toBe(href);
    expect(link?.getAttribute("target")).toBe("_blank");
    expect(link?.getAttribute("rel")).toBe("noopener noreferrer");
  });
});
