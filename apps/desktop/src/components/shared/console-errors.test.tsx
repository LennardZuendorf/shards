// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Switch } from "@/components/ui/switch";
import { qk } from "@/lib/query";
import { ProjectDot } from "./ProjectDot";

let root: Root;
let host: HTMLElement;
let client: QueryClient;

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  client = new QueryClient();
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.restoreAllMocks();
});

const render = (node: ReactNode) => act(() => root.render(<QueryClientProvider client={client}>{node}</QueryClientProvider>));

describe("console errors", () => {
  it("renders the project marker and the switch without errors", () => {
    const err = vi.spyOn(console, "error");
    render(
      <>
        <ProjectDot id="n-1" />
        <Switch checked={false} onCheckedChange={() => {}} />
      </>,
    );
    expect(err).not.toHaveBeenCalled();
  });

  it("updates the marker when the projects cache fills", async () => {
    render(<ProjectDot id="n-1" />);
    const before = host.innerHTML;
    const icons = ["whole", "chip"].map((icon) => {
      const div = document.createElement("div");
      const r = createRoot(div);
      act(() => r.render(<QueryClientProvider client={client}><ProjectDot id="n-1" icon={icon} /></QueryClientProvider>));
      const html = div.innerHTML;
      act(() => r.unmount());
      return { icon, html };
    });
    const other = icons.find((i) => i.html !== before)!;
    await act(async () => {
      client.setQueryData(qk.host.projects, [{ id: "n-1", title: "Launch", sections: [], open_count: 0, icon: other.icon }]);
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(host.innerHTML).toBe(other.html);
  });
});
