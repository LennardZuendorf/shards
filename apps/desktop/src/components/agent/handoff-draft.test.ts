import { describe, expect, it } from "vitest";
import type { HostStatus } from "@/lib/types";
import { handoffDraftKey, handoffRoles, handoffText } from "./handoff-draft";

const oldStatus: HostStatus = {
  vault: "/work",
  config_path: "/config.toml",
  me: "person",
  version: "0.8.0",
  counts: {},
  spaces: {},
};

describe("handoff drafts", () => {
  it("isolates the built-in Assistant from a folder named assistant", () => {
    expect(handoffDraftKey(oldStatus, null)).not.toBe(handoffDraftKey(oldStatus, "assistant"));
  });

  it("isolates drafts across workspace, configuration, operator and agents root bindings", () => {
    const keys = [
      oldStatus,
      { ...oldStatus, vault: "/personal" },
      { ...oldStatus, config_path: "/personal.toml" },
      { ...oldStatus, me: "someone-else" },
      { ...oldStatus, agents_dir: "/roles" },
    ].map((status) => handoffDraftKey(status, "assistant"));
    expect(new Set(keys).size).toBe(keys.length);
  });

  it("keeps Assistant available on hosts that predate role discovery", () => {
    expect(handoffRoles(oldStatus)).toEqual([]);
    expect(handoffText(oldStatus, null, { mode: "Ask", message: "What do I do next?", skills: [], task: null })).toBe(
      "Mode: Ask\nRecipient: Shards Assistant\nWorkspace: /work\n\nAnswer the question directly. Do not claim or edit tasks.\n\nMessage:\nWhat do I do next?",
    );
  });

  it("copies only selected paths of the current role and explicitly attached task data", () => {
    const status: HostStatus = { ...oldStatus, agents_dir: "/roles", agent_roles: [
      { name: "researcher", skills: ["skills/search/SKILL.md", "skills/private/SKILL.md"] },
      { name: "assistant", skills: ["skills/other/SKILL.md"] },
    ] };
    expect(handoffText(status, status.agent_roles![0], {
      mode: "Research",
      message: "  Compare options.\nUse the brief.  ",
      skills: ["skills/search/SKILL.md", "skills/other/SKILL.md"],
      task: { id: "t-123", title: "Protocol brief", excerpt: "Check support." },
    })).toBe([
      "Mode: Research",
      "Recipient: researcher",
      "Workspace: /work",
      "Agent environment: /roles/researcher",
      "",
      "Investigate the question and cite your sources. Do not claim or edit tasks.",
      "",
      "Selected skill references (relative to the agent environment):",
      "- skills/search/SKILL.md",
      "",
      "Task context (t-123): Protocol brief",
      "Check support.",
      "",
      "Message:",
      "  Compare options.\nUse the brief.  ",
    ].join("\n"));
  });

  it("labels a same-named role distinctly and preserves a literal POSIX backslash in its directory", () => {
    const role = { name: "Shards Assistant", skills: [] };
    const text = handoffText({ ...oldStatus, agents_dir: "/roles\\", agent_roles: [role] }, role, {
      mode: "Review", message: "Review this.", skills: [], task: null,
    });
    expect(text).toContain("Recipient: Shards Assistant (role)\nWorkspace: /work\nAgent environment: /roles\\/Shards Assistant");
    expect(text).toContain("Prioritize concrete findings and explain their impact. Do not claim or edit tasks.");
  });
});
