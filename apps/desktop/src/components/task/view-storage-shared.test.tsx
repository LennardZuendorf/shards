// @vitest-environment jsdom
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { savedViews } from "@/lib/saved-views";
import { useStoredViewState } from "./hooks";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let api: ReturnType<typeof useStoredViewState> | null = null;
function Probe({ view }: { view: "label:ops" }) {
  const stored = useStoredViewState(view);
  useEffect(() => {
    api = stored;
  });
  return null;
}

let root: Root;
let host: HTMLDivElement;
const real = Object.getOwnPropertyDescriptor(window, "localStorage");

beforeEach(() => {
  Object.defineProperty(window, "localStorage", {
    configurable: true,
    value: {
      getItem: () => null,
      setItem: () => {
        throw new Error("QuotaExceededError");
      },
      removeItem: () => {},
    },
  });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  if (real) Object.defineProperty(window, "localStorage", real);
});

describe("review-fix Save as view with blocked storage", () => {
  it("saves the list's in-memory query, grouping and sort", () => {
    act(() => root.render(<Probe view="label:ops" />));
    act(() => {
      api?.setQuery("p1");
      api?.setState({ grouping: ["priority"], sorting: [{ by: "due", dir: "asc" }] });
    });
    expect(api?.state.query).toBe("p1");
    const id = savedViews.saveCurrentAsView("label:ops", "Blocked storage");
    expect(id).not.toBeNull();
    const saved = savedViews.snapshot().byId.get(id as string);
    expect(saved?.state.query).toContain("p1");
    expect(saved?.state.grouping).toEqual(["priority"]);
    expect(saved?.state.sorting).toEqual([{ by: "due", dir: "asc" }]);
  });
});
