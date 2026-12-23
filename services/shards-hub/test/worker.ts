import type { CoreReply } from '../src/core.ts';
import hub, { Vault } from '../src/index.ts';
import type { HubRequest } from '../src/vault.ts';
import { standInSync } from './stand-in-sync.ts';

/** The real vault, plus switches that make one call fail and a look at what is stored. */
export class FaultyVault extends Vault {
  private trap = false;
  private lastConfig = '';

  protected override execute(request: HubRequest, config: string): CoreReply {
    this.lastConfig = config;
    // Delete this branch, and stand-in-sync.ts, once the core has `op: sync`.
    const reply = request.op === 'sync' ? standInSync(this.memory, request.changes) : super.execute(request, config);
    if (this.trap && request.op !== 'describe') {
      this.trap = false;
      throw new WebAssembly.RuntimeError('unreachable');
    }
    return reply;
  }

  override async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const sql = this.ctx.storage.sql;
    if (url.pathname === '/admin/test/trap') this.trap = true;
    else if (url.pathname === '/admin/test/full') sql.exec("CREATE TRIGGER full BEFORE INSERT ON files BEGIN SELECT RAISE(ABORT, 'full'); END");
    else if (url.pathname === '/admin/test/free') sql.exec('DROP TRIGGER full');
    else if (url.pathname === '/admin/test/config') return new Response(this.lastConfig);
    else if (url.pathname === '/admin/test/expire') sql.exec('UPDATE tokens SET expires = ? WHERE id = ?', Date.now() - 1, url.searchParams.get('id'));
    else if (url.pathname === '/admin/test/age') sql.exec('UPDATE records SET deleted_at = ? WHERE key = ?', Date.now() - 31 * 86_400_000, url.searchParams.get('key'));
    else if (url.pathname === '/admin/test/seed') {
      for (let i = 0; i < Number(url.searchParams.get('n')); i++) {
        const id = `t-${100_000 + i}`;
        const text = `---\nid: ${id}\ntype: task\ntitle: Seeded ${i}\nstatus: open\npriority: normal\ntags: []\ncreated: 2026-12-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\n---\nSome text about task ${i}.\n`;
        sql.exec('INSERT INTO files (path, body) VALUES (?, ?)', `tasks/open/${id}.md`, new TextEncoder().encode(text));
      }
      await this.ctx.storage.sync();
      this.ctx.abort('reload the seeded files');
    } else if (url.pathname === '/admin/test/files') {
      const rows = sql.exec<{ path: string; body: ArrayBuffer }>('SELECT path, body FROM files ORDER BY path').toArray();
      return Response.json(Object.fromEntries(rows.map((row) => [row.path, new TextDecoder().decode(row.body)])));
    } else return super.fetch(request);
    return new Response('ok');
  }
}

export default hub;
