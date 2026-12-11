import { describe, expect, it } from "vitest";
import { allowedRequest } from "./ui-proxy";

describe("local browser UI session", () => {
  const local = { host: "localhost:5173", origin: "http://localhost:5173" };
  it("admits only the same browser origin and bound local port", () => {
    expect(allowedRequest("POST", "/api/call/host_members", local, "127.0.0.1", 5173)).toBe(true);
    expect(allowedRequest("POST", "/api/call/host_members", { ...local, origin: "http://127.0.0.1:5174" }, "127.0.0.1", 5173)).toBe(false);
    expect(allowedRequest("GET", "/api/events", { ...local, "sec-fetch-site": "cross-site" }, "127.0.0.1", 5173)).toBe(false);
    expect(allowedRequest("GET", "/api/events", local, "10.0.0.1", 5173)).toBe(false);
  });
  it("keeps bootstrap, daemon lifecycle and non-UI dispatch off the proxy", () => {
    for (const route of ["/api/ui/session", "/api/keep-alive", "/api/shutdown", "/api/call/cli.v1", "/api/call/shards_health?shape=cli"]) {
      expect(allowedRequest("POST", route, local, "127.0.0.1", 5173)).toBe(false);
    }
  });
});
