import { DurableObject } from 'cloudflare:workers';
import { createMcpHandler, Server } from '@modelcontextprotocol/server';
import { runCore, type CoreReply, type CoreRequest, type Principal } from './core.ts';
import { MemoryVault } from './memory-vault.ts';
import { bearer, hash, newSecret, parseNewToken } from './tokens.ts';

const CALLS_PER_MINUTE = 300;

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
  private memory: MemoryVault;
  private readonly calls = new Map<string, { minute: number; count: number }>();

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS files (path TEXT PRIMARY KEY, body BLOB NOT NULL) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS tokens (
        id TEXT PRIMARY KEY, hash TEXT NOT NULL UNIQUE, agent TEXT NOT NULL, scopes TEXT NOT NULL,
        created INTEGER NOT NULL, expires INTEGER, revoked INTEGER
      ) WITHOUT ROWID;
    `);
    this.memory = this.load();
  }

  private load(): MemoryVault {
    const rows = this.sql.exec<{ path: string; body: ArrayBuffer }>('SELECT path, body FROM files');
    return new MemoryVault(rows.toArray().map((row) => [row.path, new Uint8Array(row.body)]));
  }

  override async fetch(request: Request): Promise<Response> {
    const { pathname } = new URL(request.url);
    return pathname === '/mcp' ? this.serveMcp(request) : this.serveAdmin(request, pathname);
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
    const grant = token && this.grant(await hash(token));
    if (!grant) return new Response('Unauthorized', { status: 401, headers: { 'www-authenticate': 'Bearer realm="shards"' } });
    if (!this.admit(grant.id)) return new Response('Too many requests', { status: 429, headers: { 'retry-after': '60' } });
    const { principal } = grant;
    return this.mcp.fetch(request, { authInfo: { token: '', clientId: grant.id, scopes: principal.scopes, extra: { principal } } });
  }

  private grant(tokenHash: string): Grant | null {
    const row = this.sql
      .exec<{ id: string; agent: string; scopes: string }>(
        'SELECT id, agent, scopes FROM tokens WHERE hash = ? AND revoked IS NULL AND (expires IS NULL OR expires > ?)',
        tokenHash,
        Date.now(),
      )
      .toArray()[0];
    return row ? { id: row.id, principal: this.principal(row.agent, JSON.parse(row.scopes)) } : null;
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

  /** Run one request and store what it changed, or store nothing at all. */
  private run(request: CoreRequest): CoreReply {
    try {
      const reply = this.execute(request, this.config());
      const changes = this.memory.changes();
      if (changes.written.length || changes.removed.length) {
        this.ctx.storage.transactionSync(() => {
          for (const [path, body] of changes.written) this.sql.exec('INSERT OR REPLACE INTO files (path, body) VALUES (?, ?)', path, body);
          for (const path of changes.removed) this.sql.exec('DELETE FROM files WHERE path = ?', path);
        });
        changes.commit();
      }
      return reply;
    } catch (error) {
      // Memory may hold half a change. SQLite is the truth.
      this.memory = this.load();
      console.error('core call failed', request.op, error instanceof Error ? error.name : 'unknown');
      return { error: 'The hub failed while running this call. Nothing was stored.' };
    }
  }

  private settings(): { owner: string; timezone: string } | null {
    const rows = this.sql.exec<{ name: string; value: string }>('SELECT name, value FROM settings').toArray();
    const { owner, timezone } = Object.fromEntries(rows.map((row) => [row.name, row.value]));
    return owner && timezone ? { owner, timezone } : null;
  }

  /** Agents whose token was revoked stay members: their tasks still name them. */
  private agents(): string[] {
    return this.sql.exec<{ agent: string }>('SELECT DISTINCT agent FROM tokens ORDER BY agent').toArray().map((row) => row.agent);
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
collections = ${JSON.stringify([settings?.owner ?? '', ...agents])}
`;
  }

  // --- administration, reached only with the admin secret -------------------------------------

  private async serveAdmin(request: Request, pathname: string): Promise<Response> {
    const route = `${request.method} ${pathname}`;
    if (route === 'GET /admin/vault') return Response.json(this.settings());
    if (route === 'PUT /admin/vault') return this.configure(await json(request));
    if (route === 'GET /admin/tokens') {
      const rows = this.sql.exec('SELECT id, agent, scopes, created, expires, revoked FROM tokens ORDER BY created').toArray();
      return Response.json(rows.map((row) => ({ ...row, scopes: JSON.parse(row.scopes as string) })));
    }
    if (route === 'POST /admin/tokens') return this.issue(await json(request));
    const id = route.match(/^DELETE \/admin\/tokens\/([\w-]+)$/)?.[1];
    if (id) {
      const { rowsWritten } = this.sql.exec('UPDATE tokens SET revoked = ? WHERE id = ? AND revoked IS NULL', Date.now(), id);
      return rowsWritten ? new Response(null, { status: 204 }) : problem(404, 'no active token has this id');
    }
    return problem(404, 'not found');
  }

  private configure(body: any): Response {
    const { owner, timezone } = body ?? {};
    if (typeof owner !== 'string' || typeof timezone !== 'string') return problem(400, 'owner and timezone are required');
    const now = this.settings();
    if (now && now.owner !== owner && this.agents().length) return problem(409, 'the owner cannot change once tokens exist');
    const members: Principal['members'] = [{ id: owner, kind: 'human', sponsor: null }];
    const check = this.probe({ actor: owner, scopes: [], members }, this.config({ owner, timezone }));
    if (check) return problem(400, check);
    for (const [name, value] of Object.entries({ owner, timezone })) this.sql.exec('INSERT OR REPLACE INTO settings (name, value) VALUES (?, ?)', name, value);
    return Response.json({ owner, timezone });
  }

  private async issue(body: any): Promise<Response> {
    if (!this.settings()) return problem(409, 'set the owner and timezone with PUT /admin/vault first');
    const token = parseNewToken(body, Date.now());
    if (typeof token === 'string') return problem(400, token);
    const secret = newSecret();
    const digest = await hash(secret);
    const agents = [...new Set([...this.agents(), token.agent])];
    const check = this.probe(this.principal(token.agent, token.scopes, agents), this.config(this.settings(), agents));
    if (check) return problem(400, 'this agent name is not usable: it matches the owner or another agent');
    const id = crypto.randomUUID();
    this.sql.exec(
      'INSERT INTO tokens (id, hash, agent, scopes, created, expires) VALUES (?, ?, ?, ?, ?, ?)',
      id, digest, token.agent, JSON.stringify(token.scopes), Date.now(), token.expires,
    );
    return Response.json({ id, ...token, token: secret }, { status: 201, headers: { 'cache-control': 'no-store' } });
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

export function problem(status: number, message: string): Response {
  return Response.json({ error: message }, { status });
}

async function json(request: Request): Promise<unknown> {
  return request.json().catch(() => null);
}
