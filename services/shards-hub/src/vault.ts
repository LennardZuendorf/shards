import { DurableObject } from 'cloudflare:workers';
import { createMcpHandler, Server } from '@modelcontextprotocol/server';
import { runCore, runCorePaused, type CoreReply, type CoreRequest, type Principal } from './core.ts';
import { HttpFile, Stopped, todoistSend } from './http-file.ts';
import { MemoryVault } from './memory-vault.ts';
import { KEPT_MS, Records } from './records.ts';
import { parseRestore, parseSync, parseTodoist, parseTodoistFiles, type Change, type TodoistSettings } from './sync-body.ts';
import { bearer, hash, HUB_DEVICE, newSecret, parseNewToken, type NewToken } from './tokens.ts';

const CALLS_PER_MINUTE = 300;
const MAX_SYNC_BODY = 2 * 1024 * 1024;
const STORAGE_FULL = "the hub's storage limit of 40 MiB is reached";
/** Small and replaced by each run, so a full hub can still say why its Todoist sync stopped. */
const TODOIST_STATUS = '.shards/todoist/status.json';

class StorageFull extends Error {}

interface Settings {
  owner: string;
  timezone: string;
  /** Identities the laptop's tasks already use. Synced tasks may name them; agents cannot assign to them. */
  members: string[];
}

interface Grant {
  id: string;
  principal: Principal;
}

/**
 * One person's vault. Markdown is stored in SQLite and mirrored in memory. A core call runs
 * without yielding, so calls never overlap and a claim has exactly one winner.
 */
export class Vault extends DurableObject<Env> {
  private readonly sql: SqlStorage;
  private readonly records: Records;
  /** Names this storage, so a laptop notices when the hub is not the one it synced with. */
  private readonly epoch: string;
  protected memory: MemoryVault;
  /** Every file is loaded into the object's memory, so a vault that grows too far never starts
   *  again. Tests lower this. */
  protected storageLimit = 40 * 1024 * 1024;
  /** The bytes of all stored files, counted on load and kept up to date by `commit`. */
  private storedBytes = 0;
  private readonly calls = new Map<string, { minute: number; count: number }>();

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS files (path TEXT PRIMARY KEY, body BLOB NOT NULL) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS tokens (
        id TEXT PRIMARY KEY, hash TEXT NOT NULL UNIQUE, kind TEXT NOT NULL, agent TEXT NOT NULL, scopes TEXT NOT NULL,
        created INTEGER NOT NULL, expires INTEGER, revoked INTEGER
      ) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS requests (device TEXT NOT NULL, id TEXT NOT NULL, at INTEGER NOT NULL, results TEXT NOT NULL, PRIMARY KEY (device, id)) WITHOUT ROWID;
      CREATE INDEX IF NOT EXISTS requests_at ON requests (at);
    `);
    this.sql.exec("INSERT OR IGNORE INTO settings (name, value) VALUES ('epoch', ?)", crypto.randomUUID());
    this.epoch = this.sql.exec<{ value: string }>("SELECT value FROM settings WHERE name = 'epoch'").one().value;
    this.records = new Records(this.sql);
    this.memory = this.load();
    // Answers a keepalive without waking the object.
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('ping', 'pong'));
  }

  private load(): MemoryVault {
    const rows = this.sql.exec<{ path: string; body: ArrayBuffer }>('SELECT path, body FROM files').toArray();
    this.storedBytes = rows.reduce((total, row) => total + row.body.byteLength, 0);
    return new MemoryVault(rows.map((row) => [row.path, new Uint8Array(row.body)]));
  }

  override async fetch(request: Request): Promise<Response> {
    const { pathname } = new URL(request.url);
    if (pathname === '/mcp') return this.serveMcp(request);
    if (pathname === '/sync' || pathname.startsWith('/sync/')) return this.serveSync(request, pathname);
    return this.serveAdmin(request, pathname);
  }

  // --- agents ---------------------------------------------------------------------------------

  private readonly mcp = createMcpHandler(
    ({ authInfo }) => {
      const { principal } = authInfo?.extra as unknown as Grant;
      const about = this.run({ op: 'describe', principal });
      if ('error' in about) throw new Error(about.error);
      const server = new Server({ name: 'shards', version: '0.1.0' }, { capabilities: { tools: {} }, instructions: about.ok.instructions });
      server.setRequestHandler('tools/list', () => ({ tools: about.ok.tools }));
      server.setRequestHandler('tools/call', ({ params }) => {
        const reply = this.run({ op: 'call', principal, tool: params.name, args: params.arguments ?? {} });
        return 'ok' in reply ? reply.ok : failure('hub_error', reply.error);
      });
      return server;
    },
    { responseMode: 'json', maxSubscriptions: 1 },
  );

  private async serveMcp(request: Request): Promise<Response> {
    const token = bearer(request);
    const row = token ? this.token(await hash(token), 'agent') : null;
    if (!row) return unauthorized();
    if (!this.admit(row.id)) return tooMany();
    if (request.method === 'POST') {
      // One batch would carry a hundred calls past the limit for one.
      const body = await request.arrayBuffer();
      if (new TextDecoder().decode(body).trimStart().startsWith('[')) return problem(400, 'send one message per request; batches are not accepted');
      request = new Request(request, { body });
    }
    const grant: Grant = { id: row.id, principal: this.principal(row.agent, JSON.parse(row.scopes)) };
    const { principal } = grant;
    return this.mcp.fetch(request, { authInfo: { token: '', clientId: grant.id, scopes: principal.scopes, extra: { principal } } });
  }

  /** The live token of this kind with this hash. A kind never passes for another. */
  private token(tokenHash: string, kind: NewToken['kind']) {
    return (
      this.sql
        .exec<{ id: string; agent: string; scopes: string }>(
          'SELECT id, agent, scopes FROM tokens WHERE hash = ? AND kind = ? AND revoked IS NULL AND (expires IS NULL OR expires > ?)',
          tokenHash,
          kind,
          Date.now(),
        )
        .toArray()[0] ?? null
    );
  }

  private admit(id: string): boolean {
    const minute = Math.floor(Date.now() / 60_000);
    const seen = this.calls.get(id);
    if (seen?.minute !== minute) this.calls.set(id, { minute, count: 1 });
    else if (++seen.count > CALLS_PER_MINUTE) return false;
    return true;
  }

  // --- the core -------------------------------------------------------------------------------

  /** Overridden in tests to make the core fail part-way. */
  protected execute(request: CoreRequest, config: string): CoreReply {
    return runCore(this.memory.root, config, request);
  }

  /** `alongside` is stored in the same transaction as the changes. It returns whether it revised. */
  private run(request: CoreRequest, alongside?: (ok: any) => boolean): CoreReply {
    return this.apply(request.op, () => this.execute(request, this.config()), alongside);
  }

  /** Make one change to the vault in memory and store it, or store nothing at all. */
  private apply(what: string, change: () => CoreReply, alongside?: (ok: any) => boolean): CoreReply {
    try {
      const reply = change();
      if ('error' in reply) {
        // A reload stops a Todoist run that is paused, so a refused call that wrote nothing must not cause one.
        const { written, removed } = this.memory.changes();
        if (written.length || removed.length) this.memory = this.load();
      } else this.commit(alongside && (() => alongside(reply.ok)));
      return reply;
    } catch (error) {
      // Memory may hold half a change. SQLite is the truth.
      this.memory = this.load();
      console.error('core call failed', what, error instanceof Error ? error.name : 'unknown');
      return { error: error instanceof StorageFull ? STORAGE_FULL : 'The hub failed while running this call. Nothing was stored.' };
    }
  }

  /**
   * Store what changed in memory, with a revision for every changed record, in one transaction.
   * When it throws, nothing was stored and the caller must reload memory. A change that would
   * leave the vault over its storage limit throws, unless it makes the vault smaller.
   */
  protected commit(alongside?: () => boolean): void {
    const changes = this.memory.changes();
    if (!changes.written.length && !changes.removed.length && !alongside) return;
    let bytes = this.storedBytes;
    for (const path of [...changes.written.map(([path]) => path), ...changes.removed]) {
      bytes -= this.sql.exec<{ size: number }>('SELECT length(body) AS size FROM files WHERE path = ?', path).toArray()[0]?.size ?? 0;
    }
    for (const [, body] of changes.written) bytes += body.byteLength;
    const statusOnly = !changes.removed.length && changes.written.every(([path]) => path === TODOIST_STATUS);
    if (bytes > this.storageLimit && bytes >= this.storedBytes && !statusOnly) throw new StorageFull(STORAGE_FULL);
    let revised = false;
    this.ctx.storage.transactionSync(() => {
      // First, while the files table still holds the text of what is being deleted.
      revised = this.records.revise(changes.written.map(([path]) => path), changes.removed, (path) => this.memory.has(path));
      for (const [path, body] of changes.written) this.sql.exec('INSERT OR REPLACE INTO files (path, body) VALUES (?, ?)', path, body);
      for (const path of changes.removed) this.sql.exec('DELETE FROM files WHERE path = ?', path);
      revised = (alongside?.() ?? false) || revised;
    });
    changes.commit();
    this.storedBytes = bytes;
    if (revised) this.announce();
  }

  /** Tell every listening laptop the newest revision. It never fails a change already stored. */
  private announce(): void {
    try {
      const sockets = this.ctx.getWebSockets();
      if (!sockets.length) return;
      const rows = this.sql.exec<{ id: string }>('SELECT id FROM tokens WHERE revoked IS NULL AND (expires IS NULL OR expires > ?)', Date.now()).toArray();
      const live = new Set(rows.map((row) => row.id));
      const message = JSON.stringify({ rev: this.records.head() });
      for (const socket of sockets) {
        if (socket.readyState !== WebSocket.READY_STATE_OPEN) continue;
        if (this.ctx.getTags(socket).some((id) => live.has(id))) socket.send(message);
        else socket.close(1008, 'token expired');
      }
    } catch (error) {
      console.error('announce failed', error instanceof Error ? error.name : 'unknown');
    }
  }

  // --- sync, reached only with a device token ---------------------------------------------------

  private async serveSync(request: Request, pathname: string): Promise<Response> {
    const token = bearer(request);
    const device = token ? this.token(await hash(token), 'device') : null;
    if (!device) return unauthorized();
    if (!this.admit(device.id)) return tooMany();
    switch (`${request.method} ${pathname}`) {
      case 'GET /sync/stream':
        return this.stream(request, device.id);
      case 'POST /sync':
        return this.sync(await request.arrayBuffer(), device.agent);
      case 'POST /sync/restore':
        return this.restore(await json(request));
      case 'PUT /sync/todoist/files':
        return this.uploadTodoist(await json(request));
      case 'PUT /sync/todoist':
        return this.setTodoist(await json(request), device.agent);
      case 'POST /sync/todoist/run':
        if (!this.todoist()?.enabled) return problem(409, 'Todoist is off');
        await this.startTodoist();
        return new Response(null, { status: 202 });
      default:
        return problem(404, 'not found');
    }
  }

  private sync(raw: ArrayBuffer, device: string): Response {
    if (raw.byteLength > MAX_SYNC_BODY) return problem(413, 'a sync request is at most 2 MiB');
    const body = parseSync(parseJson(new TextDecoder().decode(raw)));
    if (typeof body === 'string') return problem(400, body);
    const { since, epoch, request, changes } = body;
    if (epoch !== null && epoch !== this.epoch) return lost('other_hub', 'this is not the hub this laptop synced with');
    if (since > this.records.head()) return lost('cursor_ahead', 'the hub is behind this cursor, so it has lost data');
    let results: unknown[] = [];
    if (request !== null) {
      const last = this.sql.exec<{ results: string }>('SELECT results FROM requests WHERE device = ? AND id = ?', device, request).toArray()[0];
      // A repeat of a request whose reply was lost is answered, never applied again.
      if (last) results = JSON.parse(last.results);
      else {
        const reply = this.merge(device, request, changes);
        if ('error' in reply) return failed(reply.error);
        results = reply.ok.results;
      }
    }
    const { rev, records, more } = this.records.page(since);
    return Response.json({ rev, epoch: this.epoch, results, records, more });
  }

  private merge(device: string, request: string, changes: Change[]): CoreReply {
    for (const change of changes) {
      const gone = this.records.tombstone(change.key);
      if (gone) change.deleted = new TextDecoder().decode(gone.last);
    }
    const before = this.records.head();
    return this.run({ op: 'sync', changes }, ({ results }: { results: { key: string; status: string }[] }) => {
      let revised = false;
      for (const { key, status } of results) {
        // `accepted` too: the core stores its own form, such as a removed task line put back.
        if (status === 'invalid' || status === 'renamed') continue;
        const sent = changes.find((change) => change.key === key);
        if (sent) revised = this.records.restate(key, sent.text, before) || revised;
      }
      this.sql.exec('INSERT INTO requests (device, id, at, results) VALUES (?, ?, ?, ?)', device, request, Date.now(), JSON.stringify(results));
      this.sql.exec('DELETE FROM requests WHERE at <= ?', Date.now() - KEPT_MS);
      return revised;
    });
  }

  private restore(input: unknown): Response {
    const body = parseRestore(input);
    if (typeof body === 'string') return problem(400, body);
    const gone = this.records.tombstone(body.key);
    if (!gone) return problem(404, 'no deleted record with this key is kept');
    return this.write('restore', [[gone.path, gone.last]]);
  }

  private uploadTodoist(input: unknown): Response {
    const files = parseTodoistFiles(input);
    if (typeof files === 'string') return problem(400, files);
    if (this.todoist()?.enabled) return problem(409, 'disable Todoist on the hub before uploading its files');
    const utf8 = new TextEncoder();
    return this.write('todoist upload', files.map(([stem, text]) => [`.shards/todoist/${stem}.json`, utf8.encode(text)]));
  }

  private write(what: string, files: [path: string, body: Uint8Array][]): Response {
    const reply = this.apply(what, () => {
      for (const [path, body] of files) this.memory.write(path, body);
      return { ok: null };
    });
    return 'error' in reply ? failed(reply.error) : Response.json({ rev: this.records.head() });
  }

  /** `device` is the one that turned it on; only that one may change it while it is on. */
  protected todoist(): (TodoistSettings & { device?: string }) | null {
    const row = this.sql.exec<{ value: string }>("SELECT value FROM settings WHERE name = 'todoist'").toArray()[0];
    return row ? JSON.parse(row.value) : null;
  }

  /** Whether this device still has a working token. A lost laptop must not hold Todoist for good. */
  private connected(device: string): boolean {
    return this.sql.exec("SELECT 1 FROM tokens WHERE kind = 'device' AND agent = ? AND revoked IS NULL AND (expires IS NULL OR expires > ?)", device, Date.now()).toArray().length > 0;
  }

  private async setTodoist(input: unknown, device: string): Promise<Response> {
    const settings = parseTodoist(input);
    if (typeof settings === 'string') return problem(400, settings);
    const now = this.todoist();
    if (now?.enabled && now.device && now.device !== device && this.connected(now.device)) return problem(409, 'another device turned Todoist on; only it can change it');
    const owner = this.settings()?.owner ?? '';
    const check = this.probe(this.principal(owner, []), this.config(this.settings(), this.agents(), settings));
    if (check) return problem(400, check);
    this.sql.exec("INSERT OR REPLACE INTO settings (name, value) VALUES ('todoist', ?)", JSON.stringify({ ...settings, device }));
    if (settings.enabled) await this.startTodoist();
    else {
      await this.ctx.storage.deleteAlarm();
      // The laptop takes over next, so nothing may still be running here.
      await this.todoistRun;
      // After the run, which records its own outcome. Another request may have turned it on again.
      if (!this.todoist()?.enabled) this.run({ op: 'todoist_off' });
    }
    return Response.json(settings);
  }

  /** An alarm outlives this request and never runs twice at once. */
  private async startTodoist(): Promise<void> {
    if (this.todoist()?.enabled) await this.ctx.storage.setAlarm(Date.now());
  }

  private todoistRun: Promise<void> | null = null;

  override async alarm(): Promise<void> {
    // Set before anything is awaited, so switching Todoist off always finds the run to wait for.
    this.todoistRun = this.scheduledRun();
    try {
      await this.todoistRun;
    } finally {
      this.todoistRun = null;
    }
  }

  private async scheduledRun(): Promise<void> {
    const settings = this.todoist();
    if (!settings?.enabled) return;
    const next = settings.interval_secs ? Date.now() + Math.max(settings.interval_secs, 60) * 1000 : null;
    // Before the run: whatever ends it, the next one is already planned.
    if (next) await this.ctx.storage.setAlarm(next);
    await this.runTodoist(next ? new Date(next).toISOString() : undefined);
  }

  /** One Todoist sync. It pauses at every request, and what it finished before is stored then. */
  private async runTodoist(next_due: string | undefined): Promise<void> {
    const token = this.env.TODOIST_TOKEN;
    if (!token) return this.todoistFailed('Todoist: set the TODOIST_TOKEN secret on the hub', next_due);
    if (!WebAssembly.Suspending) return this.todoistFailed('Todoist: this Workers runtime cannot pause WebAssembly', next_due);
    const send = todoistSend(this.env.TODOIST_URL || 'https://api.todoist.com', token);
    const memory = this.memory;
    const unchanged = () => {
      if (this.memory !== memory) throw new Stopped('the vault was reloaded');
    };
    const http = new HttpFile(async (request) => {
      unchanged();
      this.commit();
      // Checked only here: a request already sent always gets its reply recorded.
      if (!this.todoist()?.enabled) throw new Stopped('Todoist was switched off');
      const reply = await send(request);
      unchanged();
      return reply;
    });
    try {
      await runCorePaused(memory.root, this.config(), { op: 'todoist', next_due }, http);
      unchanged();
      // A run that failed as a whole reports it in the status file, which is stored here too.
      this.commit();
    } catch (error) {
      if (this.memory === memory) this.memory = this.load();
      // Switched off is not a failure, and whoever switched it off records that.
      if (!this.todoist()?.enabled) return;
      const reason = stopReason(error);
      console.error('todoist run stopped', reason);
      this.todoistFailed(error instanceof StorageFull ? `Todoist: ${STORAGE_FULL}` : `Todoist: the run stopped early (${reason}); the next run continues`, next_due);
    }
  }

  private todoistFailed(message: string, next_due: string | undefined): void {
    this.run({ op: 'todoist_failed', message, next_due });
  }

  private stream(request: Request, tokenId: string): Response {
    if (request.headers.get('upgrade')?.toLowerCase() !== 'websocket') return problem(426, 'this route is a WebSocket');
    const { 0: client, 1: server } = new WebSocketPair();
    this.ctx.acceptWebSocket(server, [tokenId]);
    server.send(JSON.stringify({ rev: this.records.head() }));
    return new Response(null, { status: 101, webSocket: client });
  }

  private settings(): Settings | null {
    const rows = this.sql.exec<{ name: string; value: string }>('SELECT name, value FROM settings').toArray();
    const { owner, timezone, members } = Object.fromEntries(rows.map((row) => [row.name, row.value]));
    return owner && timezone ? { owner, timezone, members: JSON.parse(members ?? '[]') } : null;
  }

  /** Agents whose token was revoked stay members: their tasks still name them. */
  private agents(): string[] {
    return this.sql.exec<{ agent: string }>("SELECT DISTINCT agent FROM tokens WHERE kind = 'agent' ORDER BY agent").toArray().map((row) => row.agent);
  }

  private principal(actor: string, scopes: string[], agents = this.agents()): Principal {
    const owner = this.settings()?.owner ?? '';
    return {
      actor,
      scopes,
      members: [{ id: owner, kind: 'human', sponsor: null }, ...agents.map((id) => ({ id, kind: 'agent' as const, sponsor: owner }))],
    };
  }

  private config(settings = this.settings(), agents = this.agents(), todoist = this.todoist()): string {
    // A JSON string is a TOML basic string, except with U+007F or a lone surrogate. So
    // whatever a caller sends is probed before it is saved.
    return `[core]
vault_path = "/vault"
timezone = ${JSON.stringify(settings?.timezone ?? 'UTC')}
[search]
engine = "builtin"
# A device and no hub: ids are as long as in any synced vault, and this is not a linked one.
[sync]
device = "${HUB_DEVICE}"
[tasks]
collections = ${JSON.stringify([...new Set([settings?.owner ?? '', ...agents, ...(settings?.members ?? [])])])}
${todoist ? `[todoist]\nprojects = ${JSON.stringify(todoist.projects)}\n` : ''}`;
  }

  // --- administration, reached only with the admin secret -------------------------------------

  private async serveAdmin(request: Request, pathname: string): Promise<Response> {
    const route = `${request.method} ${pathname}`;
    if (route === 'GET /admin/vault') return Response.json(this.settings());
    if (route === 'PUT /admin/vault') return this.configure(await json(request));
    if (route === 'GET /admin/tokens') {
      const rows = this.sql.exec('SELECT id, kind, agent, scopes, created, expires, revoked FROM tokens ORDER BY created').toArray();
      return Response.json(rows.map(({ id, kind, agent, scopes, ...rest }) => ({ id, [kind as string]: agent, scopes: JSON.parse(scopes as string), ...rest })));
    }
    if (route === 'POST /admin/tokens') return this.issue(await json(request));
    const id = route.match(/^DELETE \/admin\/tokens\/([\w-]+)$/)?.[1];
    if (id) {
      const { rowsWritten } = this.sql.exec('UPDATE tokens SET revoked = ? WHERE id = ? AND revoked IS NULL', Date.now(), id);
      if (!rowsWritten) return problem(404, 'no active token has this id');
      for (const socket of this.ctx.getWebSockets(id)) socket.close(1008, 'token revoked');
      return new Response(null, { status: 204 });
    }
    return problem(404, 'not found');
  }

  private configure(body: any): Response {
    const { owner, timezone, members = this.settings()?.members ?? [] } = body ?? {};
    if (typeof owner !== 'string' || typeof timezone !== 'string') return problem(400, 'owner and timezone are required');
    if (!Array.isArray(members) || members.length > 100 || !members.every((id) => typeof id === 'string' && id.length <= 64)) return problem(400, 'members must be a list of at most 100 names');
    const now = this.settings();
    if (now && now.owner !== owner && this.agents().length) return problem(409, 'the owner cannot change once tokens exist');
    const agents = this.agents();
    const identities = [...new Set([...agents, ...members])].filter((id) => id !== owner);
    const check = this.probe(
      { actor: owner, scopes: [], members: [{ id: owner, kind: 'human', sponsor: null }, ...identities.map((id) => ({ id, kind: 'agent' as const, sponsor: owner }))] },
      this.config({ owner, timezone, members }, agents),
    );
    if (check) return problem(400, check);
    for (const [name, value] of Object.entries({ owner, timezone, members: JSON.stringify(members) })) this.sql.exec('INSERT OR REPLACE INTO settings (name, value) VALUES (?, ?)', name, value);
    return Response.json({ owner, timezone, members });
  }

  private async issue(body: any): Promise<Response> {
    const settings = this.settings();
    if (!settings) return problem(409, 'set the owner and timezone with PUT /admin/vault first');
    const token = parseNewToken(body, Date.now());
    if (typeof token === 'string') return problem(400, token);
    const secret = newSecret();
    const digest = await hash(secret);
    const { kind, name, scopes, expires } = token;
    if (kind === 'agent') {
      // A name may repeat one the laptop's tasks use, but not the owner or a look-alike.
      const others = settings.members.filter((id) => id !== settings.owner);
      const identities = [...new Set([...this.agents(), ...others, name])];
      const check = this.probe(this.principal(name, scopes, identities), this.config(settings, identities));
      if (check) return problem(400, 'this agent name is not usable: it matches the owner or another agent');
    }
    const id = crypto.randomUUID();
    this.sql.exec(
      'INSERT INTO tokens (id, hash, kind, agent, scopes, created, expires) VALUES (?, ?, ?, ?, ?, ?, ?)',
      id, digest, kind, name, JSON.stringify(scopes), Date.now(), expires,
    );
    return Response.json({ id, [kind]: name, scopes, expires, token: secret }, { status: 201, headers: { 'cache-control': 'no-store' } });
  }

  /** Ask the core whether these identities and settings are valid. It changes nothing. */
  private probe(principal: Principal, config: string): string | null {
    const reply = runCore(this.memory.root, config, { op: 'describe', principal });
    return 'error' in reply ? reply.error : null;
  }
}

/** An unknown error keeps only its name: its message could quote a request or a task. */
function stopReason(error: unknown): string {
  if (error instanceof Stopped) return error.message;
  if (!(error instanceof Error)) return 'unknown';
  return error.name === 'TimeoutError' ? 'a request timed out' : error.name;
}

function failure(kind: string, message: string) {
  return { isError: true, content: [{ type: 'text' as const, text: JSON.stringify({ kind, message }) }] };
}

function unauthorized(): Response {
  return new Response('Unauthorized', { status: 401, headers: { 'www-authenticate': 'Bearer realm="shards"' } });
}

function tooMany(): Response {
  return new Response('Too many requests', { status: 429, headers: { 'retry-after': '60' } });
}

/** A change the vault could not take. Every such failure stored nothing, and says so: without
 *  that a laptop keeps the request, since the change may have been applied. */
function failed(error: string): Response {
  return error === STORAGE_FULL ? problem(507, error) : Response.json({ error, kind: 'nothing_stored' }, { status: 500 });
}

/** The laptop answers either kind by forgetting its bases and uploading everything again. */
function lost(kind: 'other_hub' | 'cursor_ahead', message: string): Response {
  return Response.json({ error: message, kind }, { status: 409 });
}

export function problem(status: number, message: string): Response {
  return Response.json({ error: message }, { status });
}

function parseJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

async function json(request: Request): Promise<unknown> {
  return request.json().catch(() => null);
}
