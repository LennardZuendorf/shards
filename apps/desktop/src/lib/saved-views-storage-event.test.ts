// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { createSavedViewsStore, type ViewsKV } from "./saved-views";

const kv: ViewsKV = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
const offs: (() => void)[] = [];

afterEach(() => {
  for (const off of offs.splice(0)) off();
});

function subscribed() {
  const store = createSavedViewsStore(() => kv, () => 0.5);
  let n = 0;
  offs.push(store.subscribe(() => n++));
  return () => n;
}

describe("ttv/16 saved views storage events", () => {
  it("a storage event without a key (localStorage.clear(), a bare Event) notifies instead of throwing", () => {
    const calls = subscribed();
    expect(() => window.dispatchEvent(new Event("storage"))).not.toThrow();
    expect(calls()).toBe(1);
    window.dispatchEvent(new StorageEvent("storage", { key: null }));
    expect(calls()).toBe(2);
  });

  it("ignores another list's key and follows the views document and working copies", () => {
    const calls = subscribed();
    window.dispatchEvent(new StorageEvent("storage", { key: "shards.view.today" }));
    expect(calls()).toBe(0);
    window.dispatchEvent(new StorageEvent("storage", { key: "shards.views" }));
    window.dispatchEvent(new StorageEvent("storage", { key: "shards.view.view:abc" }));
    expect(calls()).toBe(2);
  });
});
