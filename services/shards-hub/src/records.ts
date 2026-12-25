/** The record table: which vault files sync, the revision each one has, and the text of deleted
 *  ones. Keys mirror `Key` in src/sync/record.rs. */

const NAME = '(?!\\.)[A-Za-z0-9._-]{1,200}';
const TASK = /^tasks\/(?:open|done)\/(t-[A-Za-z0-9_-]{1,200})\.md$/;
const CONFLICT = new RegExp(`^tasks/\\.conflicts/(?=[^/]{1,200}$)(${NAME}\\.md)$`);
const TODOIST = new RegExp(`^\\.shards/todoist/((?:deleted/)?${NAME})\\.json$`);

/** What follows `todoist/` in a key: a plain file name, or one in `deleted/`. */
export const todoistStem = (stem: string): boolean => new RegExp(`^(?:deleted/)?${NAME}$`).test(stem);

/** The record a vault file belongs to, or `null` for a file that does not sync. */
export function recordKey(path: string): string | null {
  const task = TASK.exec(path)?.[1];
  if (task) return task;
  const conflict = CONFLICT.exec(path)?.[1];
  if (conflict) return `conflict/${conflict}`;
  const stem = TODOIST.exec(path)?.[1];
  return stem ? `todoist/${stem}` : null;
}

/** Where a record's file can be. A task moves between folders and stays one record. */
export function recordPaths(key: string): string[] {
  if (key.startsWith('conflict/')) return [`tasks/.conflicts/${key.slice('conflict/'.length)}`];
  if (key.startsWith('todoist/')) return [`.shards/todoist/${key.slice('todoist/'.length)}.json`];
  return [`tasks/open/${key}.md`, `tasks/done/${key}.md`];
}

/** How long a deleted record's text and a request's verdicts are kept. */
export const KEPT_MS = 30 * 86_400_000;
const PAGE_RECORDS = 500;
const PAGE_BYTES = 2 * 1024 * 1024;

export interface SyncRecord {
  key: string;
  rev: number;
  text: string | null;
}

export interface Page {
  rev: number;
  records: SyncRecord[];
  more: boolean;
}

export class Records {
  private readonly sql: SqlStorage;

  constructor(sql: SqlStorage) {
    this.sql = sql;
    sql.exec(`
      CREATE TABLE IF NOT EXISTS records (key TEXT PRIMARY KEY, rev INTEGER NOT NULL, path TEXT NOT NULL, last BLOB, deleted_at INTEGER) WITHOUT ROWID;
      CREATE INDEX IF NOT EXISTS records_rev ON records (rev);
      CREATE INDEX IF NOT EXISTS records_kept ON records (deleted_at) WHERE last IS NOT NULL;
    `);
  }

  head(): number {
    return this.sql.exec<{ rev: number }>('SELECT COALESCE(MAX(rev), 0) AS rev FROM records').one().rev;
  }

  /**
   * Give every record behind these file changes the next revision. Call it inside the transaction
   * that stores the files and before it stores them: a deleted record's text is read from there.
   * `exists` looks at the vault as it is after the change. Returns whether anything was revised.
   */
  revise(written: string[], removed: string[], exists: (path: string) => boolean): boolean {
    const changed = new Map<string, { written?: string; removed?: string }>();
    for (const [list, side] of [[written, 'written'], [removed, 'removed']] as const) {
      for (const path of list) {
        const key = recordKey(path);
        if (key) changed.set(key, { ...changed.get(key), [side]: path });
      }
    }
    let rev = this.head();
    for (const [key, paths] of changed) {
      const path = paths.written ?? recordPaths(key).find(exists);
      if (path) this.sql.exec('INSERT OR REPLACE INTO records (key, rev, path) VALUES (?, ?, ?)', key, ++rev, path);
      else this.sql.exec('INSERT OR REPLACE INTO records (key, rev, path, last, deleted_at) VALUES (?, ?, ?, (SELECT body FROM files WHERE path = ?), ?)', key, ++rev, paths.removed, paths.removed, Date.now());
    }
    this.sql.exec('UPDATE records SET last = NULL WHERE last IS NOT NULL AND deleted_at <= ?', Date.now() - KEPT_MS);
    return changed.size > 0;
  }

  /**
   * Give a record a new revision when the hub holds another text than the one a laptop sent and
   * the change did not already revise it, so that the laptop hears what the hub kept. Call it
   * after the files are stored. `before` is the head before the change.
   */
  restate(key: string, sent: string | null, before: number): boolean {
    const row = this.sql
      .exec<{ rev: number; body: ArrayBuffer | null }>('SELECT r.rev, f.body FROM records r LEFT JOIN files f ON f.path = r.path AND r.deleted_at IS NULL WHERE r.key = ?', key)
      .toArray()[0];
    if (!row || row.rev > before || (row.body === null ? null : new TextDecoder().decode(row.body)) === sent) return false;
    this.sql.exec('UPDATE records SET rev = ? WHERE key = ?', this.head() + 1, key);
    return true;
  }

  /** A deleted record whose last text is still kept. */
  tombstone(key: string): { path: string; last: Uint8Array } | null {
    const row = this.sql
      .exec<{ path: string; last: ArrayBuffer }>('SELECT path, last FROM records WHERE key = ? AND last IS NOT NULL AND deleted_at > ?', key, Date.now() - KEPT_MS)
      .toArray()[0];
    return row ? { path: row.path, last: new Uint8Array(row.last) } : null;
  }

  /** The records after `since`, oldest revision first, as many as one reply may carry. */
  page(since: number): Page {
    const rows = this.sql.exec<{ key: string; rev: number; body: ArrayBuffer | null }>(
      `SELECT r.key, r.rev, f.body FROM records r LEFT JOIN files f ON f.path = r.path AND r.deleted_at IS NULL
       WHERE r.rev > ? ORDER BY r.rev LIMIT ?`,
      since,
      PAGE_RECORDS + 1,
    );
    const utf8 = new TextEncoder();
    const records: SyncRecord[] = [];
    let bytes = 0;
    let more = false;
    for (const { key, rev, body } of rows) {
      const record = { key, rev, text: body === null ? null : new TextDecoder().decode(body) };
      bytes += utf8.encode(JSON.stringify(record)).length;
      // One record always fits, or a large one would stop the sync for good.
      if (records.length === PAGE_RECORDS || (records.length && bytes > PAGE_BYTES)) {
        more = true;
        break;
      }
      records.push(record);
    }
    return { rev: more ? (records.at(-1) as SyncRecord).rev : this.head(), records, more };
  }
}
