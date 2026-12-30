/**
 * Pure rules for the Todoist surfaces: which state the sidebar and Settings show, the words they
 * use, and the per-task source badge. No I/O, so every rule is unit-tested.
 */
import type { Task, TaskSyncState, TodoistConnectOutcome, TodoistReport, TodoistStatus, TodoistSyncResult, TodoistTokenSource } from "./types";
import type { TodoistStatusResult } from "./api/todoist";

export type { TodoistStatusResult };

/** Everything a Todoist surface can show. `unsupported` and `not_configured` hide the sidebar row. */
export type TodoistDisplay =
  | "loading"
  | "unsupported"
  | "unreachable"
  | "not_configured"
  | "no_token"
  | "running"
  | "error"
  | "off"
  | "idle";

export function hubTodoistCredentialMissing(status: TodoistStatus): boolean {
  return status.source === "hub" && status.hub_reported !== false &&
    (status.state === "no_token" || (status.state === "error" && !!status.last_error?.includes("set TODOIST_TOKEN")));
}

/**
 * The state to show. The token fact (`token.present`) beats a stale `no_token` in the status
 * file, and this window's own in-flight sync beats the file's last word.
 */
export function todoistDisplay(result: TodoistStatusResult | undefined, syncing: boolean): TodoistDisplay {
  if (!result) return "loading";
  if (!result.ok) return result.unsupported ? "unsupported" : "unreachable";
  const { status } = result;
  // On a linked vault the hub can run Todoist with no local [todoist] section.
  if (!status.config.configured && !status.hub_reported) return "not_configured";
  if (syncing) return "running";
  if (status.source === "hub" && status.hub_reported === false) return "idle";
  if (status.state === "running") return "running";
  // A linked vault's token is the hub's: only the hub can say it is missing, not a local run from
  // before the link.
  if (status.source === "hub" ? hubTodoistCredentialMissing(status) : !status.token.present) return "no_token";
  if (status.state === "error") return "error";
  if (status.state === "off") return "off";
  return "idle";
}

/** "just now", "2 min ago", "3 h ago", "3 d ago". Empty for a missing or unparsable time. */
export function agoLabel(iso: string | null | undefined, now: Date): string {
  if (!iso) return "";
  const t = new Date(iso).getTime();
  if (Number.isNaN(t)) return "";
  const s = Math.max(0, Math.round((now.getTime() - t) / 1000));
  if (s < 45) return "just now";
  if (s < 3600) return `${Math.max(1, Math.round(s / 60))} min ago`;
  if (s < 86_400) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86_400)} d ago`;
}

/** The short line for the sidebar row. */
export function todoistLabel(display: TodoistDisplay, status: TodoistStatus | null, now: Date): string {
  switch (display) {
    case "idle": {
      const ago = agoLabel(status?.source === "hub" && status.hub_reported === false ? null : status?.last_ok, now);
      return ago ? `Synced ${ago}` : "Not synced yet";
    }
    case "running":
      return "Syncing…";
    case "error":
      return "Sync failed";
    case "no_token":
      return "No token";
    case "off":
      return "Sync off";
    case "not_configured":
      return status?.source === "hub" ? "Managed on the hub" : "Not set up";
    case "unreachable":
      return "Status unavailable";
    case "unsupported":
    case "loading":
      return "Checking…";
  }
}

/** Where the token lives. Never says the value. */
export function tokenSourceLabel(source: TodoistTokenSource): string {
  switch (source) {
    case "keychain":
      return "Stored in the macOS keychain";
    case "file":
      return "Stored in ~/.shards/secrets/todoist";
    case "env":
      return "Set by an environment variable";
    case "dotenv":
      return "Read from a .env file";
    case "none":
      return "No token stored";
  }
}

/** The read-only "Background sync" line: on with its period, or why it is off. */
export function intervalLabel(intervalSecs: number, background: boolean): string {
  if (!background) return "Off (background = false)";
  if (intervalSecs <= 0) return "Off (interval 0)";
  if (intervalSecs % 3600 === 0) return `On · every ${intervalSecs / 3600} h`;
  if (intervalSecs % 60 === 0) return `On · every ${intervalSecs / 60} min`;
  return `On · every ${intervalSecs} s`;
}

/* ------------------------------------------------------------ sync outcome */

/** "3 pulled, 1 pushed": only the counts that are not zero. */
export function reportLabel(r: TodoistReport): string {
  const parts: string[] = [];
  if (r.pulled) parts.push(`${r.pulled} pulled`);
  if (r.pushed) parts.push(`${r.pushed} pushed`);
  if (r.conflicts) parts.push(`${r.conflicts} ${r.conflicts === 1 ? "conflict" : "conflicts"}`);
  if (r.failed) parts.push(`${r.failed} failed`);
  return parts.length ? parts.join(", ") : "Nothing changed";
}

export interface SyncOutcomeMessage {
  tone: "success" | "warning" | "info";
  text: string;
}

/** The toast for a sync that returned (a held lock is `busy`, not an error). */
export function syncOutcomeMessage(r: TodoistSyncResult): SyncOutcomeMessage {
  if (r.busy) return { tone: "info", text: "Another sync is already running. Try again in a moment." };
  if (!r.report) return { tone: "info", text: "Asked the hub to sync with Todoist. Results arrive shortly." };
  const label = reportLabel(r.report);
  return { tone: r.report.failed > 0 ? "warning" : "success", text: label === "Nothing changed" ? "Already up to date" : `Synced: ${label}` };
}

export interface ConnectOutcomeMessage {
  /** `error` is a connected integration whose first sync failed; the token is kept. */
  tone: "success" | "warning" | "info" | "error";
  text: string;
}

/** The words for a connect: the settings are live even when the first sync was not. */
export function connectOutcomeMessage(o: TodoistConnectOutcome): ConnectOutcomeMessage {
  if (o.first_sync.error) return { tone: "error", text: `Connected, but the first sync failed: ${o.first_sync.error}` };
  if (o.first_sync.busy) return { tone: "info", text: "Connected. Another sync is already running; it will sync next time." };
  const label = o.first_sync.report ? reportLabel(o.first_sync.report) : "";
  return { tone: "success", text: label && label !== "Nothing changed" ? `Connected. ${label}` : "Connected. Background sync is on." };
}

/** The text for a failed sync. The two typed kinds say what to do; anything else keeps the host's words. */
export function syncErrorMessage(kind: string, message: string): string {
  if (kind === "todoist_no_token") return "No Todoist token. Add one in Settings.";
  if (kind === "todoist_not_configured") return "Todoist sync is not set up. Add a [todoist] section to the config.";
  return message;
}

/* -------------------------------------------------------------- task badge */

export type SyncBadgeTone = "quiet" | "info" | "warn" | "danger";

export interface SyncBadge {
  /** Compact text for a list row. */
  label: string;
  /** Full sentence for the tooltip, the detail pane and assistive tech. */
  description: string;
  tone: SyncBadgeTone;
  state: TaskSyncState;
  readonly: boolean;
}

const STATE: Record<TaskSyncState, { suffix: string; tone: SyncBadgeTone; text: string }> = {
  synced: { suffix: "", tone: "quiet", text: "In sync with Todoist." },
  pending: { suffix: "pending", tone: "info", text: "The next sync sends your local edit to Todoist." },
  diverged: {
    suffix: "edited here",
    tone: "warn",
    text: "You edited this read-only task here. The edit stays local and is never sent.",
  },
  conflict: {
    suffix: "conflict",
    tone: "danger",
    text: "A copy of this task was kept in tasks/.conflicts/. Compare it, then delete the copy.",
  },
  unknown: { suffix: "unknown", tone: "warn", text: "The sync record for this task is missing or unreadable." },
};

/** The source/sync badge for a task, or `null` for a local task and for a row from an older host. */
export function syncBadge(task: Pick<Task, "source" | "sync_state">): SyncBadge | null {
  if (task.source !== "todoist" && task.source !== "todoist_readonly") return null;
  const readonly = task.source === "todoist_readonly";
  // A linked row without a state is a host that did not compute one: say so, never "synced".
  const state: TaskSyncState = task.sync_state ?? "unknown";
  const s = STATE[state];
  const base = readonly ? "Todoist · read-only" : "Todoist";
  // A read-only row says "read-only" while in sync, and the state word when it needs attention.
  const label = state === "synced" ? base : `Todoist · ${s.suffix}`;
  const kind = readonly ? "Todoist, read-only (pull only)." : "Todoist, two-way.";
  return { label, description: `${kind} ${s.text}`, tone: s.tone, state, readonly };
}
