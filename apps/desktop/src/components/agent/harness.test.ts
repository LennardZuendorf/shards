import { describe, expect, it } from "vitest";
import { harnessBadge } from "./harness";

type In = Parameters<typeof harnessBadge>[0];
const t = (over: Partial<In> = {}): In => ({
  status: "claimed",
  claimed_by: "lennarddib",
  claim_harness: "claude-code",
  claim_session: "abcdef1234567890",
  claim_label: null,
  ...over,
});

describe("harnessBadge", () => {
  it("badge_null_without_session_keys", () => {
    expect(harnessBadge({ status: "claimed", claimed_by: "x" })).toBeNull();
    expect(harnessBadge(t({ claim_harness: null }))).toBeNull();
    expect(harnessBadge(t({ claim_harness: "" }))).toBeNull();
  });
  it("badge_null_when_not_claimed", () => {
    expect(harnessBadge(t({ status: "open" }))).toBeNull();
    expect(harnessBadge(t({ status: "done" }))).toBeNull();
  });
  it("badge_known_slug_monogram", () => {
    const icon = (h: string) => harnessBadge(t({ claim_harness: h }))?.icon;
    expect(icon("claude-code")).toBe("CC");
    expect(icon("claude-desktop")).toBe("CD");
    expect(icon("cowork")).toBe("CW");
    expect(icon("codex")).toBe("CX");
    expect(icon("opencode")).toBe("OC");
  });
  it("badge_unknown_slug_generic_icon_with_raw_string", () => {
    const b = harnessBadge(t({ claim_harness: "other:zed" }));
    expect(b?.icon).toBe("?");
    expect(b?.slug).toBe("other:zed");
    expect(harnessBadge(t({ claim_harness: "weird" }))?.icon).toBe("?");
  });
  it("badge_inherited_object_keys_get_the_generic_icon", () => {
    const icon = (h: string) => harnessBadge(t({ claim_harness: h }))?.icon;
    expect(icon("__proto__")).toBe("?");
    expect(icon("constructor")).toBe("?");
    expect(icon("toString")).toBe("?");
  });
  it("badge_self_reported_for_opencode", () => {
    expect(harnessBadge(t({ claim_harness: "opencode" }))?.selfReported).toBe(true);
    expect(harnessBadge(t({ claim_harness: "cowork" }))?.selfReported).toBe(true);
    expect(harnessBadge(t({ claim_harness: "claude-code" }))?.selfReported).toBe(false);
    expect(harnessBadge(t({ claim_harness: "codex" }))?.selfReported).toBe(false);
  });
  it("badge_short_session_is_8_chars", () => {
    expect(harnessBadge(t())?.sessionShort).toBe("abcdef12");
    expect(harnessBadge(t({ claim_session: "abc" }))?.sessionShort).toBe("abc");
    expect(harnessBadge(t({ claim_session: null }))?.sessionShort).toBeNull();
    expect(harnessBadge(t({ claim_session: "ééééééééééé" }))?.sessionShort).toBe("éééééééé");
    expect(harnessBadge(t({ claim_session: "😀😀😀😀😀😀😀😀😀😀" }))?.sessionShort).toBe("😀".repeat(8));
  });
  it("label is trimmed and blank becomes null", () => {
    expect(harnessBadge(t({ claim_label: "  fix bug  " }))?.label).toBe("fix bug");
    expect(harnessBadge(t({ claim_label: "   " }))?.label).toBeNull();
    expect(harnessBadge(t({ claim_label: null }))?.label).toBeNull();
  });
});
