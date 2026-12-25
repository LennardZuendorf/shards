import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { isNotFound } from "@/lib/errors";
import { paths } from "@/lib/router";
import { CallError } from "@/lib/transport";
import { ReadError } from "./ReadError";

const html = (error: unknown, what: string) => renderToStaticMarkup(<ReadError error={error} what={what} onRetry={() => {}} />);

describe("ReadError", () => {
  it("shows the message and Retry", () => {
    const h = html(new CallError("internal", "vault read failed"), "notes");
    expect(h).toContain("Couldn’t load notes"); expect(h).toContain("vault read failed"); expect(h).toContain("Retry");
  });
  it("links a turned-off space to Settings, without Retry", () => {
    const h = html(new CallError("validation", "space 'memories' is disabled in [spaces]"), "memories");
    expect(h).toContain("Memories are turned off in this vault");
    expect(h).toContain(`href="#${paths.settings()}"`); expect(h).not.toContain("Retry");
    expect(html(new CallError("validation", "space 'scratch' is disabled in [spaces]"), "scratchpads")).toContain("Scratch is turned off in this vault");
  });
  it("knows a missing record from a failed read", () => {
    expect(isNotFound(new CallError("not_found", "memory not found: m-x"))).toBe(true);
    expect(isNotFound(new CallError("internal", "x"))).toBe(false);
  });
});
