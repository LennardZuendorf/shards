// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { hasUnsaved, resetUnsaved } from "@/lib/unsaved";
import { QuickAdd } from "./QuickAdd";
import { clearQuickAddDraft, closeQuickAdd, openQuickAdd } from "./quickadd-store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
Element.prototype.scrollIntoView = () => {};

const create = vi.hoisted(() => vi.fn());
vi.mock("@/lib/query", async (orig) => ({ ...(await orig<object>()), useCreateTask: () => ({ mutateAsync: create, isPending: false }), toastWithUndo: vi.fn() }));
vi.mock("@/lib/hooks", async (orig) => ({
  ...(await orig<object>()),
  useProjects: () => ({
    data: [
      { id: "p-home", title: "Home", sections: [], open_count: 0 },
      { id: "p-work", title: "Work", sections: [], open_count: 0 },
    ],
  }),
  useMembers: () => ({
    data: [
      { id: "alex-a", name: "Alex", kind: "human" },
      { id: "alex-b", name: "Alex", kind: "human" },
      { id: "sam", name: "Sam", kind: "human" },
    ],
  }),
  useLabels: () => [{ name: "admin" }, { name: "admin-later" }],
  useProjectCounts: () => undefined,
  useHostStatus: () => ({ data: undefined }),
}));

let host: HTMLDivElement;
let root: Root;
beforeEach(async () => {
  create.mockReset().mockImplementation(async (args: { title: string }) => ({ task: { id: "t-1", title: args.title } }));
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await act(async () => root.render(<QuickAdd />));
});
afterEach(async () => {
  await act(async () => closeQuickAdd());
  clearQuickAddDraft();
  await act(async () => root.unmount());
  host.remove();
  resetUnsaved();
});

const name = () => document.querySelector<HTMLTextAreaElement>('[aria-label="Task name"]')!;
const description = () => document.querySelector<HTMLTextAreaElement>('[placeholder="Description"]');
async function open(defaults?: Parameters<typeof openQuickAdd>[0]) {
  await act(async () => openQuickAdd(defaults));
  await vi.waitFor(() => expect(name()).toBeTruthy(), { timeout: 10_000 });
}
const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent?.trim() === label)!;
const click = (label: string) => act(async () => button(label).click());
async function type(el: HTMLTextAreaElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(el, value);
    el.setSelectionRange(value.length, value.length);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
const press = (key: string, init: KeyboardEventInit = {}) =>
  act(async () => void name().dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init })));
const listOpen = () => name().getAttribute("aria-expanded") === "true";
/** Escape on the dialog itself, as when the autocomplete list is closed. */
const escape = async () => {
  await press("Escape");
  await vi.waitFor(() => expect(name()).toBeNull());
};

describe("Enter with the autocomplete list open", () => {
  it("adds the task when the typed token already names the highlighted entry", async () => {
    await open();
    await type(name(), "Buy stamps @Admin");
    expect(listOpen()).toBe(true);
    await press("Enter");
    expect(create).toHaveBeenCalledTimes(1);
    expect(create.mock.calls[0][0]).toMatchObject({ title: "Buy stamps", tags: ["admin"] });
  });

  it("completes a partial token and adds nothing", async () => {
    await open();
    await type(name(), "Buy stamps @adm");
    await press("Enter");
    expect(name().value).toBe("Buy stamps @admin ");
    expect(create).not.toHaveBeenCalled();
  });

  it("files the task under a typed project, not one picked earlier", async () => {
    await open();
    await act(async () => void button("Inbox").dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })));
    await act(async () => [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((m) => m.textContent?.includes("Home"))!.click());
    await type(name(), "First");
    await press("Enter");
    await type(name(), "Second #work");
    expect(listOpen()).toBe(true);
    await press("Enter");
    expect(create.mock.calls.map((c) => c[0].project)).toEqual(["p-home", "p-work"]);
    // The earlier pick does not come back for the next one.
    await type(name(), "Third");
    await press("Enter");
    expect(create.mock.calls[2][0].project).toBeUndefined();
  });

  it("adds the task for a member name that only one member has", async () => {
    await open();
    await type(name(), "Call bank +Sam");
    await press("Enter");
    expect(create.mock.calls[0][0]).toMatchObject({ title: "Call bank", owner: "sam" });
  });

  it.each([
    ["first", [], "alex-a"],
    ["second", ["ArrowDown"], "alex-b"],
  ])("completes the %s of two members who share the typed name", async (_, keys, id) => {
    await open();
    await type(name(), "Call bank +Alex");
    for (const key of keys) await press(key);
    await press("Enter");
    expect(name().value).toBe(`Call bank +${id} `);
    expect(create).not.toHaveBeenCalled();
  });

  it("still completes a complete token with Tab", async () => {
    await open();
    await type(name(), "Buy stamps @admin");
    await press("Tab");
    expect(name().value).toBe("Buy stamps @admin ");
    expect(create).not.toHaveBeenCalled();
  });
});

describe("the draft", () => {
  it("comes back, title and description, after Escape", async () => {
    await open();
    await type(name(), "Buy stamps");
    await click("Description");
    await type(description()!, "first class");
    await escape();
    expect(hasUnsaved()).toBe(true);
    await open();
    expect(name().value).toBe("Buy stamps");
    expect(description()?.value).toBe("first class");
  });

  it("takes project and due from the context it is reopened in", async () => {
    await open({ due: "2026-01-01" });
    await type(name(), "Buy stamps");
    await escape();
    await open({ project: "p-home" });
    await press("Enter");
    expect(create.mock.calls[0][0]).toMatchObject({ title: "Buy stamps", project: "p-home" });
    expect(create.mock.calls[0][0].due).toBeUndefined();
  });

  it("is gone after the task is added", async () => {
    await open();
    await type(name(), "Buy stamps");
    await press("Enter", { shiftKey: true });
    await open();
    expect(name().value).toBe("");
    expect(hasUnsaved()).toBe(false);
  });

  it("is gone when added after the box was closed during the save", async () => {
    let done!: () => void;
    create.mockImplementationOnce(() => new Promise((r) => (done = () => r({ task: { id: "t-1", title: "Buy stamps" } }))));
    await open();
    await type(name(), "Buy stamps");
    await press("Enter");
    await act(async () => closeQuickAdd());
    await act(async () => done());
    await open();
    expect(name().value).toBe("");
  });

  /** Sends "Buy stamps" with `key` and leaves the save unanswered. */
  async function send(init: KeyboardEventInit = {}) {
    const save = {} as { done: () => Promise<void>; fail: () => Promise<void> };
    create.mockImplementationOnce(
      () =>
        new Promise((resolve, reject) => {
          save.done = () => act(async () => resolve({ task: { id: "t-1", title: "Buy stamps" } }));
          save.fail = () => act(async () => reject(new Error("no vault")));
        }),
    );
    await open();
    await type(name(), "Buy stamps");
    await press("Enter", init);
    return save;
  }
  const close = () => act(async () => closeQuickAdd());

  it("is not copied into a box reopened during the save", async () => {
    const save = await send();
    await close();
    await open();
    expect(name().value).toBe("");
    expect(hasUnsaved()).toBe(true);
    await save.done();
    await press("Enter");
    expect(name().value).toBe("");
    expect(create).toHaveBeenCalledTimes(1);
    expect(hasUnsaved()).toBe(false);
  });

  it("returns to a box reopened during a save that then fails", async () => {
    const save = await send();
    await close();
    await open();
    await save.fail();
    expect(name().value).toBe("Buy stamps");
  });

  it("returns on the next open when a save fails after the box was closed", async () => {
    const save = await send();
    await close();
    await save.fail();
    await open();
    expect(name().value).toBe("Buy stamps");
  });

  it("keeps a failed task when the next one is already being typed in the same box", async () => {
    const save = await send();
    await type(name(), "Call bank");
    await save.fail();
    expect(name().value).toBe("Call bank");
    await press("Enter", { shiftKey: true });
    await open();
    expect(name().value).toBe("Buy stamps");
  });

  it("does not overwrite newer typing when the save fails, and returns after it", async () => {
    const save = await send();
    await close();
    await open();
    await type(name(), "Call bank");
    await save.fail();
    expect(name().value).toBe("Call bank");
    await press("Enter", { shiftKey: true });
    await open();
    expect(name().value).toBe("Buy stamps");
  });

  it("leaves a reopened box open when the earlier Shift+Enter save finishes", async () => {
    const save = await send({ shiftKey: true });
    await close();
    await open();
    await save.done();
    expect(name()).not.toBeNull();
  });

  it("stays when adding fails", async () => {
    create.mockRejectedValueOnce(new Error("no vault"));
    await open();
    await type(name(), "Buy stamps");
    await press("Enter");
    await escape();
    await open();
    expect(name().value).toBe("Buy stamps");
  });

  it("is discarded by Cancel", async () => {
    await open();
    await type(name(), "Buy stamps");
    await click("Cancel");
    expect(hasUnsaved()).toBe(false);
    await open();
    expect(name().value).toBe("");
  });

  const reopen = async (defaults?: Parameters<typeof openQuickAdd>[0]) => {
    await act(async () => closeQuickAdd());
    await vi.waitFor(() => expect(name()).toBeNull());
    await open(defaults);
  };
  const menuKey = async (label: string, item: string) => {
    await act(async () => void button(label).dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })));
    await act(async () => [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((m) => m.textContent?.includes(item))!.click());
  };

  it("keeps the picked date, priority and project", async () => {
    await open();
    await type(name(), "Pay rent tomorrow");
    // With a date typed, the date button shows the date itself.
    await click("Tomorrow");
    await act(async () => [...document.querySelectorAll("button")].find((b) => b.textContent?.startsWith("No date"))!.click());
    await menuKey("Priority", "Urgent");
    await menuKey("Inbox", "Home");
    await reopen({ due: "2026-01-01" });
    await press("Enter");
    expect(create.mock.calls[0][0]).toMatchObject({ title: "Pay rent", priority: "urgent", project: "p-home" });
    expect(create.mock.calls[0][0].due).toBeUndefined();
  });

  it("keeps a removed label removed", async () => {
    await open({ labels: ["admin"] });
    await type(name(), "Buy stamps");
    await act(async () => document.querySelector<HTMLButtonElement>('[aria-label="Remove"]')!.click());
    await escape();
    await open({ labels: ["admin"] });
    await press("Enter");
    expect(create.mock.calls[0][0].tags).toBeUndefined();
  });

  it("forgets the picks with the text they belonged to", async () => {
    await open();
    await type(name(), "Pay rent");
    await menuKey("Inbox", "Home");
    await press("Enter");
    await reopen({ project: "p-work" });
    await type(name(), "Other");
    await press("Enter");
    expect(create.mock.calls[1][0].project).toBe("p-work");
  });

  it("keeps what was typed while the task was being added", async () => {
    let done!: () => void;
    create.mockImplementationOnce(() => new Promise((r) => (done = () => r({ task: { id: "t-1", title: "Buy stamps" } }))));
    await open();
    await type(name(), "Buy stamps");
    await click("Description");
    await type(description()!, "first class");
    await press("Enter");
    await type(name(), "Call bank");
    await act(async () => done());
    expect(name().value).toBe("Call bank");
    expect(description()?.value).toBe("");
    await escape();
    await open();
    expect(name().value).toBe("Call bank");
  });

  it("survives adding an untouched prefilled task", async () => {
    await open();
    await type(name(), "Buy stamps");
    await escape();
    await open({ text: "From search" });
    await press("Enter");
    expect(create.mock.calls[0][0]).toMatchObject({ title: "From search" });
    expect(name().value).toBe("");
    await click("Cancel");
    await open();
    expect(name().value).toBe("Buy stamps");
  });

  it("is not replaced by an untouched prefilled box", async () => {
    await open();
    await type(name(), "Buy stamps");
    await escape();
    await open({ text: "From search" });
    expect(name().value).toBe("From search");
    await click("Cancel");
    expect(hasUnsaved()).toBe(true);
    await open();
    expect(name().value).toBe("Buy stamps");
  });
});
