/**
 * Todoist sync host tools (UI-only `host_todoist_*`; never on the agent MCP table). The token
 * goes in through `hostTodoistConnect` and never comes back: every reply carries facts about the
 * store, the config and the sync only.
 */
import { isUnknownToolError } from "../errors";
import { CallError } from "../transport";
import type { TodoistConnectOutcome, TodoistStatus, TodoistSyncResult, TodoistTokenSource } from "../types";
import { invokeTool } from "./util";

export interface TodoistToken {
  present: boolean;
  source: TodoistTokenSource;
}

export const hostTodoistStatus = () => invokeTool<TodoistStatus>("host_todoist_status");
export const hostTodoistTokenSet = (token: string) => invokeTool<TodoistToken>("host_todoist_token_set", { token });
/** Store the token, create the `[todoist]` defaults and run the first sync, in one call. */
export const hostTodoistConnect = (token: string) => invokeTool<TodoistConnectOutcome>("host_todoist_connect", { token });
export const hostTodoistTokenClear = () => invokeTool<TodoistToken>("host_todoist_token_clear");
/** One blocking sync on the host. Errors: `todoist_no_token`, `todoist_not_configured`, others. */
export const hostTodoistSync = () => invokeTool<TodoistSyncResult>("host_todoist_sync");

export type TodoistStatusResult =
  | { ok: true; status: TodoistStatus }
  | {
      ok: false;
      error: string;
      /** The host predates the Todoist tools: the UI hides every Todoist surface. */
      unsupported: boolean;
      /** The host could not be reached at all. */
      offline: boolean;
    };

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;
function hasStatusShape(v: unknown): v is TodoistStatus {
  return isObject(v) && typeof v.state === "string" && isObject(v.token) && isObject(v.config) && typeof v.config.configured === "boolean";
}

/** The status, or an error result: a poll must show a state, never throw into a render. */
export async function todoistStatusSafe(): Promise<TodoistStatusResult> {
  try {
    const status = await hostTodoistStatus();
    // A host (or a test double) may answer without the shape: that is an error, not a crash.
    if (!hasStatusShape(status)) {
      return { ok: false, error: "The host answered with an unexpected Todoist status.", unsupported: false, offline: false };
    }
    return { ok: true, status };
  } catch (e) {
    return {
      ok: false,
      error: e instanceof Error ? e.message : String(e),
      unsupported: isUnknownToolError(e),
      offline: e instanceof CallError && e.offline,
    };
  }
}
