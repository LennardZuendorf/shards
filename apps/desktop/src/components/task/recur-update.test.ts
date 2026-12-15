import { describe, expect, it } from "vitest";
import { recurUpdate } from "./actions";

describe("recurrence update", () => {
  it("changes the anchor without rewriting the existing raw rule", () => {
    const raw = "rrule:freq=monthly;bymonthday=1,-1";
    expect(recurUpdate(raw, raw, "completion")).toEqual({ recur_from: "completion" });
    expect(recurUpdate(raw, "FREQ=DAILY", "due")).toEqual({ recur: "FREQ=DAILY", recur_from: "due" });
    expect(recurUpdate(raw, null, null)).toEqual({ recur: null, recur_from: null });
  });
});
