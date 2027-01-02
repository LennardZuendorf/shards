/**
 * Domain types for the Shards UI. Shapes mirror the core's JSON rendering (`src/render.rs`,
 * `TASK_FIELDS`, `NOTE_FIELDS`, `MEMORY_FIELDS`, `SCRATCH_FIELDS`). Task-model-v2 fields are
 * optional: the UI must work on a vault that has none of them.
 */
import type { ProjectIcon } from "./shards-icons";

/* ------------------------------------------------------------------ tasks */

export type TaskStatus = "open" | "claimed" | "done" | "cancelled";
export const TASK_STATUSES: readonly TaskStatus[] = ["open", "claimed", "done", "cancelled"];

/** v2 adds `urgent` (Todoist P1). Reads stay free-form, so unknown strings are possible. */
export type Priority = "urgent" | "high" | "normal" | "low";
export const PRIORITIES: readonly Priority[] = ["urgent", "high", "normal", "low"];

export type RecurFrom = "due" | "completion";

/** A task row as `shards_task_list` / `shards_task_get` render it. */
export interface Task {
  id: string;
  type: "task";
  title: string;
  tags: string[];
  owner: string | null;
  created: string | null;
  updated: string | null;
  related?: string[];
  status: TaskStatus;
  priority: Priority | (string & {}) | null;
  claimed_by: string | null;
  /** Optional claim session info written by agents that claim with a harness. */
  claim_harness?: string | null;
  claim_session?: string | null;
  claim_label?: string | null;
  claim_link?: string | null;
  project: string | null;
  blocks: string[];
  blocked_by: string[];
  /* task-model-v2 (all optional) */
  /** `YYYY-MM-DD` or floating local `YYYY-MM-DDTHH:MM`. */
  due?: string | null;
  /** `YYYY-MM-DD` hard limit. */
  deadline?: string | null;
  /** RRULE subset, e.g. `FREQ=WEEKLY;BYDAY=MO,WE`. */
  recur?: string | null;
  recur_from?: RecurFrom | null;
  parent?: string | null;
  section?: string | null;
  order?: number | null;
  /** RFC 3339 `…Z`; set on finish, cleared on reopen. */
  completed?: string | null;
  /**
   * task-model-v2 R19 actor stamps: who last wrote the file. The core does not write them yet
   * (R19 waits on the owner sign-off in `docs/spec/features/task-model-v2/product.md` § Open
   * Questions 2), so a v1 vault carries none and readers must say "unknown" rather than guess.
   */
  created_by?: string | null;
  updated_by?: string | null;
  /* read-time extras */
  ready?: boolean;
  /** Desktop host eligibility for the core Ready list, including resting recurring tasks. */
  available_ready?: boolean;
  /** Desktop host union of both edge directions, including satisfied blocker IDs. */
  effective_blockers?: string[];
  body?: string;
  /** `shards_task_get` only: hash of `body`, the baseline `host_task_set_body` takes as `expect_sha256`. */
  body_sha256?: string;
  path?: string;
  /** finish: ids of tasks this finish unblocked. */
  unblocked?: string[];
  /** finish of a recurring task: the next due date. */
  next_due?: string | null;
  /** Existing, nonterminal blockers. Returned by claim and annotated desktop task reads. */
  blocked_by_unsatisfied?: string[];
  warnings?: string[];
  /**
   * `shards_task_list` / `shards_task_get` only (host-derived, never stored): where the task
   * lives. `todoist` is two-way, `todoist_readonly` pull-only. Absent on an older host and on
   * every write reply, so refetch after a write.
   */
  source?: TaskSource;
  /** `null` for a local task; see `docs/spec/features/todoist-sync/tech.md` for the rules. */
  sync_state?: TaskSyncState | null;
}

export type TaskSource = "local" | "todoist" | "todoist_readonly";
export type TaskSyncState = "synced" | "pending" | "diverged" | "conflict" | "unknown";

/* ------------------------------------------------------------------ notes */

export type NoteType = "note" | "log" | "decision" | "reference" | "project";
export const NOTE_TYPES: readonly NoteType[] = ["note", "log", "decision", "reference", "project"];

export interface Note {
  id: string;
  type: NoteType | (string & {});
  title: string;
  tags: string[];
  owner: string | null;
  claimed_by?: string | null;
  created: string | null;
  updated: string | null;
  related?: string[];
  body?: string;
  path?: string;
  /** Project notes may carry these (unknown keys round-trip). */
  slug?: string | null;
  color?: string | null;
  warnings?: string[];
}

/* --------------------------------------------------------------- memories */

export type MemoryKind = "fact" | "preference" | "procedure" | "insight" | "episode";
export const MEMORY_KINDS: readonly MemoryKind[] = ["fact", "preference", "procedure", "insight", "episode"];
export type MemoryScope = "shared" | "private";
export const MEMORY_SCOPES: readonly MemoryScope[] = ["shared", "private"];

export interface Memory {
  id: string;
  type: "memory";
  title: string;
  tags: string[];
  owner: string | null;
  created: string | null;
  updated: string | null;
  related?: string[];
  kind: MemoryKind | (string & {});
  scope: MemoryScope | (string & {});
  project: string | null;
  importance: number | null;
  source: string | null;
  expires: string | null;
  superseded_by: string | null;
  body?: string;
  path?: string;
  /** recall extras */
  score?: number;
  snippet?: string;
}

/* ---------------------------------------------------------------- scratch */

export interface Scratch {
  type: "scratch";
  name: string;
  agent: string;
  tags: string[];
  created: string | null;
  updated: string | null;
  bytes?: number;
  body?: string;
  path?: string;
}

/* ----------------------------------------------------------------- assets */

export interface Asset {
  id: string;
  type: "asset";
  title: string;
  tags: string[];
  owner: string | null;
  created: string | null;
  updated: string | null;
  related?: string[];
  filename: string;
  media_type: string;
  bytes: number;
  sha256: string;
  blob: string;
  path?: string;
}

/* ----------------------------------------------------------------- search */

export type SpaceName = "notes" | "tasks" | "memories" | "scratch" | "assets";
export const SPACES: readonly SpaceName[] = ["notes", "tasks", "memories", "scratch", "assets"];

export interface SearchHit {
  id: string;
  type: string;
  title: string;
  score: number;
  path: string;
  tags?: string[];
  owner?: string;
  updated?: string;
  snippet?: string;
  space?: SpaceName;
}

/* ---------------------------------------------------------------- graph */

/** One node in a `shards_graph` result: an entity's frontmatter plus its path. */
export interface GraphNode {
  id: string;
  type: string;
  title?: string;
  path?: string;
  related?: string[];
  kind?: string;
  status?: string;
}

/** `{"seed","nodes","edges"}`; edges are `[from, to]` in link direction. */
export interface GraphResult {
  seed: string;
  nodes: GraphNode[];
  edges: [string, string][];
}

export interface ActivityRow {
  id: string | null;
  type: string | null;
  title: string | null;
  path: string;
  /** seconds since epoch */
  mtime: number;
  owner: string | null;
  claimed_by: string | null;
}

/* ------------------------------------------------------------------- host */

export type MemberKind = "human" | "agent";

export interface Member {
  id: string;
  kind: MemberKind;
  name: string;
  color?: string | null;
  /** `data:` URL of the `[[members]].avatar` PNG, served by `host_members`. */
  avatar?: string | null;
}

export interface Project {
  id: string;
  title: string;
  slug?: string | null;
  color?: string | null;
  /** Optional shard icon (`whole`…`chip`); absent or invalid → the hash default. */
  icon?: ProjectIcon | null;
  sections: string[];
  /**
   * The part of `sections` the project note stores (`sections:`); the rest is placed by task
   * order. Absent on hosts that predate it.
   */
  stored_sections?: string[];
  open_count: number;
  /** Frontmatter `archived: true`: hidden from the sidebar and pickers unless shown. */
  archived?: boolean;
  /**
   * Frontmatter `order: <number>`: the sidebar position a drag writes (`host_project_update`).
   * Absent or null on a project nobody has dragged; those sort after the ranked ones by title.
   */
  order?: number | null;
  /**
   * `host_projects` only: false for an id no project note exists for, which a task still names.
   * Such a row cannot carry an `order`, so a sidebar drag must not plan a write for it.
   */
  from_note?: boolean;
  /** `host_project_update` only: ids of tasks whose `section` a rename rewrote. */
  renamed_tasks?: string[];
}

export interface HostStatus {
  vault: string;
  /** Desktop-only identity of the selected vault folder, stable across reconnects. */
  desktop_workspace?: string;
  /** Desktop-only admission generation, renewed on reconnect or rebind. */
  desktop_session?: string;
  /** Effective agent directory; absent on an older host, null when disabled. */
  agents_dir?: string | null;
  /** Discovered role names and role-relative skill paths. Older hosts omit this field. */
  agent_roles?: AgentRole[];
  config_path: string | null;
  me: string | null;
  version: string;
  spaces: Partial<Record<SpaceName, string | null>>;
  counts: Partial<Record<SpaceName, number>>;
  /** Nearest folder at or above the vault holding `.obsidian/`; absent on an older host. */
  obsidian_vault?: string | null;
}

export interface AgentRole {
  name: string;
  skills: string[];
}

/** One Markdown file in the notes space (`host_notes_browse`): Shards notes and foreign files. */
export interface NoteFile {
  /** Vault-relative (absolute when the notes root sits outside the vault). */
  path: string;
  abs_path: string;
  /** Notes-root-relative parent folder, `""` at the root. */
  folder: string;
  title: string;
  /** The Shards id, or `null` for a file another editor wrote. */
  id: string | null;
  tags: string[];
  modified: string | null;
  /** `host_note_read` only. */
  body?: string;
}

/** What every host_*_delete / forget / clear returns: the raw bytes needed to undo. */
export interface DeletedFile {
  id?: string;
  path: string;
  content: string;
}

export interface BodyUpdate {
  id: string;
  updated: string;
  /** `host_task_set_body` only: hash of the body the write left, the next write's baseline. */
  body_sha256?: string;
}

/** The core's JSON error envelope (`message` of a domain error). */
export interface ErrorEnvelope {
  kind: string;
  message: string;
  next_action?: string;
  [k: string]: unknown;
}

/* ----------------------------------------------------------- agent states */

/** D4: the session state an agent-owned/claimed task shows. */
export type AgentSessionState = "queued" | "working" | "awaiting" | "done" | "error" | "idle";

export type JsonObject = Record<string, unknown>;

/* ---------------------------------------------------------------- todoist */

export type TodoistSyncState = "idle" | "running" | "error" | "no_token" | "off";
export type TodoistTokenSource = "env" | "keychain" | "file" | "dotenv" | "none";

/** What a sync did, as counts only. */
export interface TodoistReport {
  pulled: number;
  pushed: number;
  conflicts: number;
  failed: number;
}

/** `host_todoist_status`: the shared status file plus the token fact and the `[todoist]` config. */
export interface TodoistStatus {
  state: TodoistSyncState;
  last_started: string | null;
  last_ok: string | null;
  last_error: string | null;
  next_due: string | null;
  consecutive_failures: number;
  last_report: TodoistReport | null;
  /** `hub`: the vault is linked, and its hub holds the token and syncs. */
  source: "watch" | "cli" | "host" | "connect" | "hub" | null;
  /** Linked vaults only: the hub has mirrored a Todoist run, so it does sync Todoist. */
  hub_reported?: boolean;
  /** Never the value. */
  token: { present: boolean; source: TodoistTokenSource };
  config: { configured: boolean; interval_secs: number; background: boolean; allow_list: string[] };
}

/**
 * `host_todoist_sync`: `busy` means another sync (watch, CLI) holds the lock. A linked vault's
 * hub was only asked to run, so there is no report yet.
 */
export type TodoistSyncResult = { busy: false; report: TodoistReport | null } | { busy: true; report: null };

/** `host_todoist_connect`: the token fact, the settings now in effect and the one sync it ran. */
export interface TodoistConnectOutcome {
  token: { present: boolean; source: TodoistTokenSource };
  config: { configured: boolean; interval_secs: number; background: boolean; allow_list: string[] };
  first_sync: { busy: boolean; report: TodoistReport | null; error: string | null };
}
