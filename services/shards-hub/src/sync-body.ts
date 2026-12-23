/** Shape checks for the sync API's request bodies. What a record may contain is the core's rule. */
import { todoistStem } from './records.ts';

/** One changed record: `Change` in src/sync/mod.rs. */
export interface Change {
  key: string;
  base: string | null;
  text: string | null;
  edited: string;
  /** Set by the hub only. */
  deleted?: string;
}

export interface TodoistSettings {
  enabled: boolean;
  projects: string[];
  interval_secs: number;
}

const MAX_CHANGES = 200;
const RFC3339 = /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)$/;

/** An object with exactly these fields. */
function has(value: unknown, ...fields: string[]): value is Record<string, unknown> {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return false;
  return Object.keys(value).length === fields.length && fields.every((field) => Object.hasOwn(value, field));
}

const textOrNull = (value: unknown): boolean => value === null || typeof value === 'string';

export interface SyncBody {
  since: number;
  epoch: string | null;
  request: string | null;
  changes: Change[];
}

export function parseSync(body: unknown): SyncBody | string {
  if (!has(body, 'since', 'epoch', 'request', 'changes')) return 'the body must be {since, epoch, request, changes}';
  const { since, epoch, request, changes } = body;
  if (!textOrNull(epoch) || !textOrNull(request)) return 'epoch and request must be text or null';
  if (!Number.isSafeInteger(since) || (since as number) < 0) return 'since must be a revision number';
  if (!Array.isArray(changes) || changes.length > MAX_CHANGES) return `changes must be a list of at most ${MAX_CHANGES}`;
  if (changes.length ? typeof request !== 'string' || !/^[\w-]{1,100}$/.test(request) : request !== null) return 'request must be an id when there are changes, else null';
  for (const change of changes) {
    if (!has(change, 'key', 'base', 'text', 'edited')) return 'a change must be {key, base, text, edited}';
    if (typeof change.key !== 'string' || !textOrNull(change.base) || !textOrNull(change.text)) return 'key must be text, base and text must be text or null';
    if (typeof change.edited !== 'string' || !RFC3339.test(change.edited) || Number.isNaN(Date.parse(change.edited))) return 'edited must be an RFC 3339 time';
  }
  return { since: since as number, epoch: epoch as string | null, request: request as string | null, changes: changes as Change[] };
}

export function parseRestore(body: unknown): { key: string } | string {
  return has(body, 'key') && typeof body.key === 'string' ? { key: body.key } : 'the body must be {key}';
}

export function parseTodoistFiles(body: unknown): [stem: string, text: string][] | string {
  if (!has(body, 'files') || typeof body.files !== 'object' || body.files === null || Array.isArray(body.files)) return 'the body must be {files: {stem: text}}';
  const files = Object.entries(body.files);
  for (const [stem, text] of files) {
    if (!todoistStem(stem)) return 'a file stem must be a plain file name';
    if (typeof text !== 'string') return 'a file must be text';
  }
  return files as [string, string][];
}

/** No URL: the hub only ever talks to the Todoist address it is configured with. */
export function parseTodoist(body: unknown): TodoistSettings | string {
  if (!has(body, 'enabled', 'projects', 'interval_secs')) return 'the body must be {enabled, projects, interval_secs}';
  const { enabled, projects, interval_secs } = body;
  if (typeof enabled !== 'boolean') return 'enabled must be true or false';
  if (!Array.isArray(projects) || !projects.every((name) => typeof name === 'string')) return 'projects must be a list of names';
  if (!Number.isSafeInteger(interval_secs) || (interval_secs as number) < 0) return 'interval_secs must be 0 or more';
  return { enabled, projects, interval_secs: interval_secs as number };
}
