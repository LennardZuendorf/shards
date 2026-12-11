import { afterEach, expect, it, vi } from "vitest";
import { call } from "./transport";

afterEach(() => vi.unstubAllGlobals());

it("polls a long UI operation without submitting it again", async () => {
  const job = "ab".repeat(32);
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ capabilities: ["host_todoist_sync"] }))
    .mockResolvedValueOnce(Response.json({ job }, { status: 202 }))
    .mockResolvedValueOnce(Response.json({ value: "synced", list: false }));
  vi.stubGlobal("fetch", fetch);
  await expect(call("host_todoist_sync")).resolves.toBe("synced");
  expect(fetch.mock.calls.map(([path]) => path)).toEqual(["/api/capabilities", "/api/call/host_todoist_sync", `/api/jobs/host_todoist_sync/${job}`]);
});

it("reports an unavailable job after admission as an unknown outcome", async () => {
  vi.stubGlobal("fetch", vi.fn()
    .mockResolvedValueOnce(Response.json({ capabilities: ["host_todoist_sync"] }))
    .mockResolvedValueOnce(Response.json({ job: "de".repeat(32) }, { status: 202 }))
    .mockResolvedValueOnce(Response.json({ kind: "job_unavailable" }, { status: 404 })));
  await expect(call("host_todoist_sync")).rejects.toMatchObject({ kind: "outcome_unknown" });
});


it("refuses an unavailable body precondition before submitting a mutation", async () => {
  const fetch = vi.fn().mockResolvedValueOnce(Response.json({ capabilities: ["host_task_set_body"] }));
  vi.stubGlobal("fetch", fetch);
  await expect(call("host_task_set_body", { id: "t-test", body: "edited", expect_sha256: "baseline" })).rejects.toMatchObject({ kind: "unsupported_input" });
  expect(fetch.mock.calls.map(([path]) => path)).toEqual(["/api/capabilities"]);
});

it("reports a lost mutation reply without replaying the write", async () => {
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ capabilities: ["host_task_delete"], read_only: [] }))
    .mockRejectedValueOnce(new Error("response interrupted"));
  vi.stubGlobal("fetch", fetch);
  await expect(call("host_task_delete", { id: "t-test" })).rejects.toMatchObject({ kind: "outcome_unknown" });
  expect(fetch).toHaveBeenCalledTimes(2);
});

it("reports a lost read response as a connection failure", async () => {
  vi.stubGlobal("fetch", vi.fn()
    .mockResolvedValueOnce(Response.json({ capabilities: ["host_members"], read_only: ["host_members"] }))
    .mockRejectedValueOnce(new Error("response interrupted")));
  await expect(call("host_members")).rejects.toMatchObject({ kind: "network" });
});
