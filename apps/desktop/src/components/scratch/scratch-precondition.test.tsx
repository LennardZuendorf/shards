// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CallError } from "@/lib/transport";
import { useSetScratch } from "./hooks";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const api = vi.hoisted(() => ({ get: vi.fn(), set: vi.fn() }));
vi.mock("@/lib/api", async (orig) => ({ ...(await orig<object>()), scratchGet: api.get, scratchSet: api.set }));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn() } }));

async function save() {
  let mutate!: ReturnType<typeof useSetScratch>["mutateAsync"];
  function Probe() {
    mutate = useSetScratch().mutateAsync;
    return null;
  }
  const root = createRoot(document.createElement("div"));
  await act(async () => root.render(<QueryClientProvider client={new QueryClient()}><Probe /></QueryClientProvider>));
  let error: unknown;
  await act(async () => void await mutate({ agent: "a", name: "n", body: "mine", expectUpdated: "t1" }).catch((e: unknown) => { error = e; }));
  act(() => root.unmount());
  return error;
}

describe("scratch save precondition", () => {
  beforeEach(() => { api.get.mockReset(); api.set.mockReset().mockResolvedValue({}); });

  it("does not write when the pre-save read fails", async () => {
    const fail = new CallError("internal", "vault read failed");
    api.get.mockRejectedValue(fail);
    expect(await save()).toBe(fail);
    expect(api.set).not.toHaveBeenCalled();
  });
  it("still writes a pad that no longer exists", async () => {
    api.get.mockRejectedValue(new CallError("not_found", "gone"));
    expect(await save()).toBeUndefined();
    expect(api.set).toHaveBeenCalled();
  });
});
