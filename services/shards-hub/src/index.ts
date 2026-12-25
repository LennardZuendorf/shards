import { bearer, sameSecret } from './tokens.ts';
import { problem, Vault } from './vault.ts';

export { Vault };

const MAX_BODY = 4 * 1024 * 1024;
const TOO_LARGE = 'request body is over 4 MiB';

declare global {
  interface Env {
    VAULT: DurableObjectNamespace<Vault>;
    ADMIN_SECRET: string;
    /** The Todoist API token. Without it the Todoist sync reports an error and does nothing. */
    TODOIST_TOKEN?: string;
    /** Only tests set this. */
    TODOIST_URL?: string;
    /** `eu` keeps the vault in the EU. Empty where the runtime has no jurisdictions (local tests). */
    VAULT_JURISDICTION: string;
  }
}

/** Refuse what needs no vault here, so it never wakes the Durable Object. */
async function refuse(request: Request, env: Env, pathname: string): Promise<Response | null> {
  if (Number(request.headers.get('content-length') ?? 0) > MAX_BODY) return problem(413, TOO_LARGE);
  const token = bearer(request);
  if (pathname === '/mcp' || pathname === '/sync' || pathname.startsWith('/sync/')) return token?.startsWith('shards_') ? null : new Response('Unauthorized', { status: 401, headers: { 'www-authenticate': 'Bearer realm="shards"' } });
  if (!pathname.startsWith('/admin/')) return problem(404, 'not found');
  if (!/^[!-~]{32,512}$/.test(env.ADMIN_SECRET ?? '')) return problem(503, 'ADMIN_SECRET must be set to 32 to 512 letters, digits and symbols, without spaces');
  return token && (await sameSecret(token, env.ADMIN_SECRET)) ? null : problem(401, 'the admin secret is missing or wrong');
}

/** The whole body, or null as soon as it passes the limit: a length header may be missing. */
async function bounded(body: ReadableStream<Uint8Array>): Promise<ArrayBuffer | null> {
  const chunks: Uint8Array[] = [];
  let size = 0;
  for await (const chunk of body) {
    size += chunk.byteLength;
    if (size > MAX_BODY) return null;
    chunks.push(chunk);
  }
  return new Blob(chunks).arrayBuffer();
}

export default {
  async fetch(request, env) {
    const refused = await refuse(request, env, new URL(request.url).pathname);
    if (refused) return refused;
    // Read here, so an oversized body never reaches the object that holds the vault.
    if (request.body && request.method !== 'GET' && request.method !== 'HEAD') {
      const body = await bounded(request.body);
      if (!body) return problem(413, TOO_LARGE);
      request = new Request(request, { body });
    }
    const vaults = env.VAULT_JURISDICTION ? env.VAULT.jurisdiction(env.VAULT_JURISDICTION as DurableObjectJurisdiction) : env.VAULT;
    return vaults.get(vaults.idFromName('vault')).fetch(request);
  },
} satisfies ExportedHandler<Env>;
