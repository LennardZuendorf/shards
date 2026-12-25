// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type React from "react";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CallError } from "@/lib/transport";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} }) as never;

const refetch = vi.fn();
const fail = new CallError("internal", "simulated failure: vault read failed");
const s = vi.hoisted(() => ({ projects: {} }) as Record<string, unknown>);

vi.mock("@/lib/hooks", async (orig) => ({
  ...(await orig<object>()),
  useProjects: () => s.projects,
  useTasks: () => ({ data: s.tasks ?? [], isLoading: false, error: null, refetch: () => {} }),
}));
vi.mock("@/components/task/hooks", async (orig) => ({ ...(await orig<object>()), useViewOptions: () => ({ stored: undefined, state: { layout: "list", grouping: ["section"] }, setState: () => {}, options: { filters: {} }, set: () => {}, setFilters: () => {}, ctx: {} }) }));
vi.mock("@/components/task/section-store", () => ({ useSectionStore: () => ({ sections: [], setOrder: () => {}, ensurePersisted: () => {} }) }));
vi.mock("./layout", () => ({ useSectionedModel: () => ({ delivered: [], model: null }) }));
vi.mock("@/components/task/TaskView", async (orig) => ({ ...(await orig<object>()), TaskView: ({ title, subtitle, children }: { title: string; subtitle?: React.ReactNode; children?: React.ReactNode }) => <div><h1>{title}</h1>{subtitle != null && <p data-subtitle>{subtitle}</p>}{children}</div> }));
vi.mock("@/components/task/SectionedList", () => ({ SectionedList: () => null }));
vi.mock("@/components/task/TaskComposer", () => ({ TaskComposer: () => null }));
vi.mock("@/app/header", () => ({ HeaderActions: () => null, useHeaderTitle: () => {} }));

import { ProjectView } from "./ProjectView";

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  refetch.mockClear();
  s.tasks = undefined;
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});
const mount = () => act(async () => root.render(<QueryClientProvider client={new QueryClient()}><ProjectView /></QueryClientProvider>));
const click = (label: string) => act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === label)!.click());

describe("project load states", () => {
  beforeEach(() => {
    window.location.hash = "#/project/p-x";
  });
  it("does not deny a project while projects load", async () => {
    s.projects = { data: undefined, isPending: true, isLoading: false, isError: false, refetch };
    await mount();
    expect(host.textContent).not.toContain("No such project");
  });
  it("retries a failed project read", async () => {
    s.projects = { data: undefined, isPending: false, isLoading: false, isError: true, error: fail, refetch };
    await mount();
    expect(host.textContent).toContain("Couldn’t load projects");
    expect(host.textContent).not.toContain("No such project");
    await click("Retry");
    expect(refetch).toHaveBeenCalled();
  });

  const heading = () => host.querySelector("h1")?.textContent;
  const openTask = { id: "t-1", title: "Left behind", project: "p-x", status: "open" };
  const settled = (data: unknown[]) => ({ data, isPending: false, isLoading: false, isError: false, refetch });

  it("heads a failed project read with Project", async () => {
    s.projects = { data: undefined, isPending: false, isLoading: false, isError: true, error: fail, refetch };
    await mount();
    expect(heading()).toBe("Project");
  });
  it("heads a project the list does not know with Project", async () => {
    s.projects = settled([]);
    s.tasks = [openTask];
    await mount();
    expect(heading()).toBe("Project");
  });
  it("does not head a deleted project with its raw id", async () => {
    s.projects = settled([{ id: "p-x", title: "p-x", open_count: 1 }]);
    s.tasks = [openTask];
    await mount();
    expect(heading()).toBe("Project");
  });
  it("has no subtitle without open tasks or an archive badge", async () => {
    s.projects = settled([{ id: "p-x", title: "Garden", open_count: 0 }]);
    await mount();
    expect(heading()).toBe("Garden");
    expect(host.querySelector("[data-subtitle]")).toBeNull();
  });
});
