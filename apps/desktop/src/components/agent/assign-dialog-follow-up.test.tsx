// @vitest-environment jsdom
import { act, useState, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Member } from "@/lib/types";
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({ vault: undefined as string | undefined, mutate: vi.fn() }));
vi.mock("@/lib/hooks", () => ({ useHostStatus: () => ({ data: { vault: h.vault } }), useTasks: () => ({ data: [{ id: "t-1", title: "Task", status: "open", owner: null, priority: null, project: null }] }), useProjects: () => ({ data: [] }), useMemberMap: () => new Map() }));
vi.mock("@/lib/query", () => ({ useUpdateTask: () => ({ mutate: h.mutate }) }));
vi.mock("@/components/shared/Avatar", () => ({ MemberAvatar: () => null }));
vi.mock("@/components/shared/DueChip", () => ({ DueChip: () => null }));
vi.mock("@/components/shared/PriorityFlag", () => ({ PriorityFlag: () => null }));
vi.mock("@/components/ui/command", () => ({ CommandDialog: ({ children }: { children: ReactNode }) => <div>{children}</div>, Command: ({ children }: { children: ReactNode }) => <div>{children}</div>, CommandInput: () => null, CommandList: ({ children }: { children: ReactNode }) => <div>{children}</div>, CommandEmpty: () => null, CommandGroup: ({ children }: { children: ReactNode }) => <div>{children}</div>, CommandItem: ({ children, onSelect }: { children: ReactNode; onSelect: () => void }) => <button onClick={onSelect}>{children}</button> }));
vi.mock("@/components/ui/dialog", () => ({ Dialog: ({ children }: { children: ReactNode }) => <div role="dialog">{children}</div>, DialogContent: ({ children }: { children: ReactNode }) => <div>{children}</div>, DialogTitle: ({ children }: { children: ReactNode }) => <h2>{children}</h2>, DialogDescription: ({ children }: { children: ReactNode }) => <p>{children}</p> }));
import { AssignTaskDialog } from "./AssignTaskDialog";
const host = document.createElement("div");
document.body.append(host);
const root = createRoot(host);
afterEach(() => { act(() => root.render(null)); h.mutate.mockReset(); });
function Scene({ person }: { person: Member }) { const [member, setMember] = useState<Member | null>(person); return <AssignTaskDialog member={member} open={!!member} onOpenChange={(open) => { if (!open) setMember(null); }} onSetup={vi.fn()} />; }
function assign(person: Member) {
  h.mutate.mockImplementation((_vars, callbacks) => callbacks.onSuccess({ owner: person.id }));
  act(() => root.render(<Scene person={person} />));
  const button = [...host.querySelectorAll("button")].find((item) => item.textContent?.includes("Task"));
  expect(button).toBeTruthy();
  act(() => button?.click());
}
describe("assignment follow-up", () => {
  it("does not show an agent follow-up after assigning a person", () => {
    h.vault = "/vault";
    assign({ id: "maya", name: "Maya", kind: "human" });
    expect(h.mutate).toHaveBeenCalledOnce();
    expect(host.querySelector('[role="dialog"]')).toBeNull();
  });
  it("copies the originating vault even if host status changes before the response", async () => {
    h.vault = "/original-vault";
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    let complete: ((result: { owner: string }) => void) | undefined;
    h.mutate.mockImplementation((_vars, callbacks) => { complete = callbacks.onSuccess; });
    const person: Member = { id: "bot", name: "Bot", kind: "agent" };
    act(() => root.render(<Scene person={person} />));
    const task = [...host.querySelectorAll("button")].find((item) => item.textContent?.includes("Task"));
    expect(task).toBeTruthy();
    act(() => task?.click());
    h.vault = "/other-vault";
    act(() => root.render(<Scene person={person} />));
    act(() => complete?.({ owner: "bot" }));
    const copy = [...host.querySelectorAll("button")].find((item) => item.textContent?.includes("Copy handoff"));
    expect(copy).toBeTruthy();
    expect(host.textContent).not.toContain("Set up agent");
    await act(async () => { copy?.click(); });
    expect(writeText).toHaveBeenCalledOnce();
    expect(writeText.mock.calls[0][0]).toContain("/original-vault");
    expect(writeText.mock.calls[0][0]).not.toContain("/other-vault");
  });
  it("explains missing original vault without offering an unscoped handoff", () => {
    h.vault = undefined;
    assign({ id: "bot", name: "Bot", kind: "agent" });
    expect(host.textContent).toContain("assignment was saved");
    expect(host.textContent).toContain("vault could not be identified");
    expect(host.textContent).not.toContain("Copy handoff");
    expect(host.textContent).toContain("Open the agent’s queue in the original vault to continue.");
    expect(host.textContent).toContain("Close");
  });
});
