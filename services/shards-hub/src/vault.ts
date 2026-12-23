import { DurableObject } from 'cloudflare:workers';
import { createMcpHandler, Server } from '@modelcontextprotocol/server';
import { runCore, type CoreReply, type CoreRequest, type Principal } from './core.ts';
import { MemoryVault } from './memory-vault.ts';
import { Records } from './records.ts';
import { parseRestore, parseSync, parseTodoist, parseTodoistFiles, type Change, type TodoistSettings } from './sync-body.ts';
import { bearer, hash, newSecret, parseNewToken, type NewToken } from './tokens.ts';

const CALLS_PER_MINUTE = 300;
const MAX_SYNC_BODY = 2 * 1024 * 1024;

/** The core's requests, plus the merge that only the hub asks for. */
export type HubRequest = CoreRequest | { op: 'sync'; changes: Change[] };

interface Settings {
  owner: string;
  timezone: string;
  /** Identities the laptop's tasks already use. Tasks may name them; they hold no token. */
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
  protected memory: MemoryVault;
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
    `);
    this.records = new Records(this.sql);
    this.memory = this.load();
    // Answers a keepalive without waking the object.
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('ping', 'pong'));
  }

  private load(): MemoryVault {
    const rows = this.sql.exec<{ path: string; body: ArrayBuffer }>('SELECT path, body FROM files');
    return new MemoryVault(rows.toArray().map((row) => [row.path, new Uint8Array(row.body)]));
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
  protected execute(request: HubRequest, config: string): CoreReply {
    return runCore(this.memory.root, config, request as CoreRequest);
  }

  private run(request: HubRequest): CoreReply {
    return this.apply(request.op, () => this.execute(request, this.config()));
  }

  /** Make one change to the vault in memory and store it, or store nothing at all. */
  private apply(what: string, change: () => CoreReply): CoreReply {
    try {
      const reply = change();
      if ('error' in reply) this.memory = this.load();
      else this.commit();
      return reply;
    } catch (error) {
      // Memory may hold half a change. SQLite is the truth.
      this.memory = this.load();
      console.error('core call failed', what, error instanceof Error ? error.name : 'unknown');
      return { error: 'The hub failed while running this call. Nothing was stored.' };
    }
  }

  /**
   * Store what changed in memory, with a revision for every changed record, in one transaction.
   * When it throws, nothing was stored and the caller must reload memory.
   */
  protected commit(): void {
    const changes = this.memory.changes();
    if (!changes.written.length && !changes.removed.length) return;
    let revised = false;
    this.ctx.storage.transactionSync(() => {
      // First, while the files table still holds the text of what is being deleted.
      revised = this.records.revise(changes.written.map(([path]) => path), changes.removed, (path) => this.memory.has(path));
      for (const [path, body] of changes.written) this.sql.exec('INSERT OR REPLACE INTO files (path, body) VALUES (?, ?)', path, body);
      for (const path of changes.removed) this.sql.exec('DELETE FROM files WHERE path = ?', path);
    });
    changes.commit();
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
        return this.sync(await request.arrayBuffer());
      case 'POST /sync/restore':
        return this.restore(await json(request));
      case 'PUT /sync/todoist/files':
        return this.uploadTodoist(await json(request));
      case 'PUT /sync/todoist':
        return this.setTodoist(await json(request));
      case 'POST /sync/todoist/run':
        await this.startTodoist();
        return new Response(null, { status: 202 });
      default:
        return problem(404, 'not found');
    }
  }

  private sync(raw: ArrayBuffer): Response {
    if (raw.byteLength > MAX_SYNC_BODY) return problem(413, 'a sync request is at most 2 MiB');
    const body = parseSync(parseJson(new TextDecoder().decode(raw)));
    if (typeof body === 'string') return problem(400, body);
    const { since, changes } = body;
    if (since > this.records.head()) {
      return Response.json({ error: 'the hub is behind this cursor, so it has lost data; link this vault again', kind: 'cursor_ahead' }, { status: 409 });
    }
    let results: unknown[] = [];
    if (changes.length) {
      for (const change of changes) {
        const gone = this.records.tombstone(change.key);
        if (gone) change.deleted = new TextDecoder().decode(gone.last);
      }
      const reply = this.run({ op: 'sync', changes });
      if ('error' in reply) return problem(500, reply.error);
      results = reply.ok.results;
    }
    const { rev, records, more } = this.records.page(since);
    return Response.json({ rev, results, records, more });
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
    return 'error' in reply ? problem(500, reply.error) : Response.json({ rev: this.records.head() });
  }

  protected todoist(): TodoistSettings | null {
    const row = this.sql.exec<{ value: string }>("SELECT value FROM settings WHERE name = 'todoist'").toArray()[0];
    return row ? JSON.parse(row.value) : null;
  }

  private setTodoist(input: unknown): Response {
    const settings = parseTodoist(input);
    if (typeof settings === 'string') return problem(400, settings);
    this.sql.exec("INSERT OR REPLACE INTO settings (name, value) VALUES ('todoist', ?)", JSON.stringify(settings));
    return Response.json(settings);
  }

  /** The Todoist run itself is not built yet. */
  protected startTodoist(): void | Promise<void> {}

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

  private config(settings = this.settings(), agents = this.agents()): string {
    // A JSON string is also a valid TOML basic string.
    return `[core]
vault_path = "/vault"
timezone = ${JSON.stringify(settings?.timezone ?? 'UTC')}
[search]
engine = "builtin"
[tasks]
collections = ${JSON.stringify([...new Set([settings?.owner ?? '', ...agents, ...(settings?.members ?? [])])])}
`;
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

function failure(kind: string, message: string) {
  return { isError: true, content: [{ type: 'text' as const, text: JSON.stringify({ kind, message }) }] };
}

function unauthorized(): Response {
  return new Response('Unauthorized', { status: 401, headers: { 'www-authenticate': 'Bearer realm="shards"' } });
}

function tooMany(): Response {
  return new Response('Too many requests', { status: 429, headers: { 'retry-after': '60' } });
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
