// @vitest-environment jsdom
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { OPEN_ARGS } from "@/lib/hooks";
import { qk } from "@/lib/query";
import { CallError } from "@/lib/transport";
import { StaleReadBanner } from "./StaleReadBanner";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const fail = new CallError("internal", "simulated failure: vault read failed");
let host: HTMLDivElement;
let root: Root;
let client: QueryClient;

function Probe({ fn }: { fn: () => Promise<string> }) {
  const q = useQuery({ queryKey: ["p"], queryFn: fn });
  return <p>{q.data}</p>;
}
const mount = (fn: () => Promise<string>) =>
  act(async () => root.render(
    <QueryClientProvider client={client}><Probe fn={fn} /><StaleReadBanner /></QueryClientProvider>,
  ));

beforeEach(() => {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("StaleReadBanner", () => {
  it("keeps cached data and offers a retry when a re-read fails", async () => {
    const fn = vi.fn<() => Promise<string>>().mockResolvedValueOnce("cached").mockRejectedValueOnce(fail).mockResolvedValue("fresh");
    await mount(fn);
    await act(() => client.refetchQueries());
    await vi.waitFor(() => expect(host.textContent).toContain("Couldn’t refresh"));
    expect(host.textContent).toContain("cached");
    expect(host.textContent).toContain("simulated failure: vault read failed");
    await act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent?.includes("Retry"))!.click());
    await vi.waitFor(() => expect(host.textContent).toContain("fresh"));
    expect(host.textContent).not.toContain("Couldn’t refresh");
  });

  it("stays out of the way of a first read that fails", async () => {
    await mount(() => Promise.reject(fail));
    await vi.waitFor(() => expect(client.getQueryState(["p"])?.status).toBe("error"));
    expect(host.textContent).not.toContain("Couldn’t refresh");
  });

  it("reports an offline re-read when OfflineBanner is not showing", async () => {
    const offline = new CallError("network", "host unreachable");
    const fn = vi.fn<() => Promise<string>>().mockResolvedValueOnce("cached").mockRejectedValue(offline);
    await mount(fn);
    await act(() => client.refetchQueries());
    await vi.waitFor(() => expect(host.textContent).toContain("host unreachable"));
  });

  it("leaves offline to OfflineBanner while the tasks read is offline", async () => {
    const offline = new CallError("network", "host unreachable");
    const fn = vi.fn<() => Promise<string>>().mockResolvedValueOnce("cached").mockRejectedValue(offline);
    await mount(fn);
    await client.fetchQuery({ queryKey: qk.tasks.list(OPEN_ARGS), queryFn: () => Promise.reject(offline) }).catch(() => {});
    await act(() => client.refetchQueries({ queryKey: ["p"] }));
    await vi.waitFor(() => expect(client.getQueryState(["p"])?.status).toBe("error"));
    expect(host.textContent).not.toContain("Couldn’t refresh");
  });
});
