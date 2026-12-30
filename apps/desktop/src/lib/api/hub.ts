import { isUnknownToolError } from "../errors";
import { CallError } from "../transport";
import { invokeTool } from "./util";

interface HubIssue { what: string; reason: string }
interface LostClaim { id: string; holder: string; at: string }
export interface HubStatus {
  vault: string;
  hub: string | null;
  linked: boolean;
  device: string | null;
  default_device: string;
  owner: string | null;
  todoist_configured: boolean;
  last_success: string | null;
  last_error: string | null;
  unsynced: number;
  conflicts: number;
  refused: HubIssue[];
  skipped: HubIssue[];
  held_deletes: string[];
  lost_claims: LostClaim[];
}

export interface HubCheck {
  health: "healthy" | "unreachable";
  authorization: "authorized" | "unauthorized" | "unknown";
}

export interface HubToken {
  id: string;
  agent: string;
  scopes: string[];
  created?: number | null;
  expires: number | null;
  revoked?: number | null;
}

export interface IssuedHubToken {
  token: string;
  metadata: HubToken | null;
  warning: boolean;
  rebind_required: boolean;
}
export interface HubTodoistCredential {
  present: boolean;
  source: "deployment" | "managed" | "none";
  writable: boolean;
}

export interface HubTarget { url: string; vault: string }
interface AdminInput { url: string; admin_secret: string; vault?: string }

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;
const nullableText = (v: unknown) => v === null || typeof v === "string";
const isText = (v: unknown) => typeof v === "string";
const isIssue = (v: unknown) => isObject(v) && isText(v.what) && isText(v.reason);
const isLostClaim = (v: unknown) => isObject(v) && isText(v.id) && isText(v.holder) && isText(v.at);
const isTimestamp = (v: unknown) => v === null || (typeof v === "number" && Number.isFinite(v));
const isOptionalTimestamp = (v: unknown) => v === undefined || isTimestamp(v);

function isTokenMetadata(v: unknown): v is HubToken {
  return isObject(v) && typeof v.id === "string" && !!v.id.trim() && typeof v.agent === "string" && !!v.agent.trim() &&
    Array.isArray(v.scopes) && v.scopes.every(isText) && isOptionalTimestamp(v.created) &&
    isTimestamp(v.expires) && isOptionalTimestamp(v.revoked);
}

function hasStatusShape(v: unknown): v is HubStatus {
  return isObject(v) && typeof v.vault === "string" && typeof v.linked === "boolean" &&
    nullableText(v.hub) && (!v.linked || !!v.hub) && nullableText(v.owner) &&
    nullableText(v.device) && typeof v.default_device === "string" &&
    typeof v.todoist_configured === "boolean" && nullableText(v.last_success) &&
    nullableText(v.last_error) && typeof v.unsynced === "number" && typeof v.conflicts === "number" &&
    Array.isArray(v.refused) && v.refused.every(isIssue) && Array.isArray(v.skipped) && v.skipped.every(isIssue) &&
    Array.isArray(v.held_deletes) && v.held_deletes.every(isText) &&
    Array.isArray(v.lost_claims) && v.lost_claims.every(isLostClaim);
}

export async function hostHubStatus(): Promise<HubStatus> {
  const status = await invokeTool<unknown>("host_hub_status");
  if (!hasStatusShape(status)) throw new Error("The daemon returned an invalid remote server status.");
  return status;
}

export function hubToolUnavailable(error: unknown): boolean {
  return isUnknownToolError(error) || (error instanceof CallError && error.kind === "unknown_tool");
}

export async function hostHubCheck(url?: string): Promise<HubCheck> {
  const result = await invokeTool<unknown>("host_hub_check", { url });
  if (!isObject(result) || (result.health !== "healthy" && result.health !== "unreachable") ||
    (result.authorization !== "authorized" && result.authorization !== "unauthorized" && result.authorization !== "unknown")) {
    throw new Error("The daemon returned an invalid remote server connection check.");
  }
  return { health: result.health, authorization: result.authorization };
}
export const hostHubLink = (args: HubTarget & AdminInput & { device: string; expected_owner: string; todoist_configured: boolean }) =>
  invokeTool("host_hub_link", args);
export const hostHubSyncNow = (target: HubTarget) => invokeTool("host_hub_sync_now", target);
export const hostHubUnlink = (args: HubTarget & { force?: boolean }) =>
  invokeTool<{ notice?: string | null }>("host_hub_unlink", args);

export async function hostHubTokenList(args: AdminInput): Promise<HubToken[]> {
  const result = await invokeTool<unknown>("host_hub_token_list", args);
  if (!Array.isArray(result)) throw new Error("The daemon returned an invalid token list.");
  const rows = result.filter((row) => !(isObject(row) && typeof row.device === "string" && !row.agent));
  if (!rows.every(isTokenMetadata)) throw new Error("The daemon returned an invalid token list.");
  return rows;
}

export async function hostHubTokenCreate(args: HubTarget & AdminInput & { agent: string; read_only: boolean; days: number }): Promise<IssuedHubToken> {
  const result = await invokeTool<unknown>("host_hub_token_create", args);
  if (!isObject(result) || typeof result.token !== "string" || !result.token.trim()) {
    throw new CallError("outcome_unknown", "The daemon did not confirm the issued token.");
  }
  const { token, id, agent, scopes, created, expires } = result;
  const metadata = { id, agent, scopes, created, expires };
  return {
    token,
    metadata: isTokenMetadata(metadata) ? metadata : null,
    warning: typeof result.warning === "string" && !!result.warning,
    rebind_required: result.rebind_required === true,
  };
}
export const hostHubTokenRevoke = (args: HubTarget & AdminInput & { id: string }) =>
  invokeTool("host_hub_token_revoke", args);
function readTodoistCredential(value: unknown): HubTodoistCredential {
  if (!isObject(value) || typeof value.present !== "boolean" || typeof value.writable !== "boolean" ||
    (value.source !== "deployment" && value.source !== "managed" && value.source !== "none") ||
    value.present !== (value.source !== "none")) throw new Error("The daemon returned an invalid Todoist credential status.");
  return { present: value.present, source: value.source, writable: value.writable };
}

export const hostHubTodoistStatus = (args: AdminInput) =>
  invokeTool<unknown>("host_hub_todoist_credential_status", args).then(readTodoistCredential);
export const hostHubTodoistSet = (args: HubTarget & AdminInput & { token: string; override_deployment?: boolean }) =>
  invokeTool<unknown>("host_hub_todoist_set_credential", args).then((value) => {
    try {
      return readTodoistCredential(value);
    } catch {
      throw new CallError("outcome_unknown", "The daemon did not confirm the Todoist credential save.");
    }
  });

export function todoistCredentialAction(status: HubTodoistCredential | undefined, missing: boolean) {
  if (status) return status.present ? "Replace Todoist API token" : "Enter Todoist API token";
  return missing ? "Enter Todoist API token" : "Manage Todoist API token";
}

export function todoistCredentialLabel(status: HubTodoistCredential) {
  const source = { deployment: "Token from deployment settings", managed: "Token managed by Shards", none: "No token on the server" };
  return `${source[status.source]} · ${status.writable ? "Editable in Shards" : "Manage in deployment settings"}`;
}
