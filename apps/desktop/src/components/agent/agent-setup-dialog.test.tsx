// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Member } from "@/lib/types";
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({ status: null as { vault: string; config_path: string } | null, tasks: [] as Record<string, unknown>[] }));
vi.mock("@/lib/hooks", () => ({ useHostStatus: () => ({ data: h.status, isSuccess: true }), useTasks: () => ({ data: h.tasks }) }));
vi.mock("@/components/ui/dialog", () => ({ Dialog: ({ children }: { children: ReactNode }) => <div>{children}</div>, DialogContent: ({ children }: { children: ReactNode }) => <div>{children}</div>, DialogTitle: ({ children }: { children: ReactNode }) => <h2>{children}</h2>, DialogDescription: ({ children }: { children: ReactNode }) => <p>{children}</p> }));
import { AgentSetupDialog } from "./AgentSetupDialog";

const key = "shards-agent-setup-verified";
const A: Member = { id: "a", name: "A", kind: "agent" };
const B: Member = { id: "b", name: "B", kind: "agent" };
const savedB = JSON.stringify(["Codex", "/vault", "/config.toml", "b"]);
const host = document.createElement("div");
document.body.append(host);
const root = createRoot(host);
const open = (initialMember: Member | null = null) => act(() => root.render(<AgentSetupDialog members={[A, B]} initialMember={initialMember} open onOpenChange={vi.fn()} />));
const selects = () => [...host.querySelectorAll("select")];

beforeEach(() => { h.status = { vault: "/vault", config_path: "/config.toml" }; h.tasks = []; sessionStorage.setItem(key, savedB); });
afterEach(() => { act(() => root.render(null)); sessionStorage.clear(); });

describe("agent setup dialog", () => {
  it("restores the verified agent and host on reopen", () => {
    open();
    expect(selects()[0].value).toBe("b");
    expect(host.textContent).toContain("Setup verified for Codex, b");
    expect(sessionStorage.getItem(key)).toBe(savedB);
  });
  it("keeps the confirmation when opened for another agent or when the status read fails", () => {
    open(A);
    expect(host.textContent).not.toContain("Setup verified");
    expect(sessionStorage.getItem(key)).toBe(savedB);
    act(() => root.render(null));
    h.status = null;
    open();
    expect(host.textContent).not.toContain("Setup verified");
    expect(sessionStorage.getItem(key)).toBe(savedB);
  });
  it("clears the confirmation when the vault changes", () => {
    h.status = { vault: "/other", config_path: "/config.toml" };
    open();
    expect(sessionStorage.getItem(key)).toBeNull();
  });
  it("checks session pickup on a task claimed before the dialog opened", () => {
    h.tasks = [{ id: "t-1", title: "Held", owner: "b", status: "claimed", claimed_by: "b", claim_harness: "codex", claim_session: "s-1" }];
    open();
    const assignment = selects()[2];
    act(() => { assignment.value = "t-1"; assignment.dispatchEvent(new Event("change", { bubbles: true })); });
    expect(selects()[2].querySelectorAll('option[value="t-1"]')).toHaveLength(1);
    expect(host.textContent).toContain("Session ID reported by the host");
    expect(host.textContent).toContain("Session pickup unverified.");
  });
});
