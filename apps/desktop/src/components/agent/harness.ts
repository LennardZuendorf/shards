import type { Task } from "@/lib/types";

export interface HarnessBadge {
  slug: string;
  icon: string;
  label: string | null;
  sessionShort: string | null;
  selfReported: boolean;
}

const MONOGRAMS: Record<string, string> = {
  "claude-code": "CC",
  "claude-desktop": "CD",
  cowork: "CW",
  codex: "CX",
  opencode: "OC",
};

/**
 * Hosts whose claim data is treated as verified. Documented limit: a project
 * without the host's hooks installed on these hosts is also unverifiable, so
 * "not self-reported" means "hook-capable host", not "proven".
 */
const VERIFIED = new Set(["claude-code", "codex"]);

const nonEmpty = (v: string | null | undefined): v is string => typeof v === "string" && v.trim() !== "";

/** Badge for the harness holding a claim; null unless claimed with a harness. */
export function harnessBadge(
  task: Pick<Task, "status" | "claimed_by" | "claim_harness" | "claim_session" | "claim_label">,
): HarnessBadge | null {
  if (task.status !== "claimed" || !nonEmpty(task.claim_harness)) return null;
  const slug = task.claim_harness;
  const session = nonEmpty(task.claim_session) ? Array.from(task.claim_session).slice(0, 8).join("") : null;
  return {
    slug,
    icon: Object.hasOwn(MONOGRAMS, slug) ? MONOGRAMS[slug]! : "?",
    label: nonEmpty(task.claim_label) ? task.claim_label.trim() : null,
    sessionShort: session,
    selfReported: !VERIFIED.has(slug),
  };
}
