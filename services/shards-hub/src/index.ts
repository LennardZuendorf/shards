import { bearer, sameSecret } from './tokens.ts';
import { problem, Vault } from './vault.ts';

export { Vault };

const MAX_BODY = 4 * 1024 * 1024;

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
  if (Number(request.headers.get('content-length') ?? 0) > MAX_BODY) return problem(413, 'request body is over 4 MiB');
  const token = bearer(request);
  if (pathname === '/mcp' || pathname === '/sync' || pathname.startsWith('/sync/')) return token?.startsWith('shards_') ? null : new Response('Unauthorized', { status: 401, headers: { 'www-authenticate': 'Bearer realm="shards"' } });
  if (!pathname.startsWith('/admin/')) return problem(404, 'not found');
  if (!env.ADMIN_SECRET || env.ADMIN_SECRET.length < 32) return problem(503, 'ADMIN_SECRET must be set to at least 32 characters');
  return token && (await sameSecret(token, env.ADMIN_SECRET)) ? null : problem(401, 'the admin secret is missing or wrong');
}

export default {
  async fetch(request, env) {
    const refused = await refuse(request, env, new URL(request.url).pathname);
    if (refused) return refused;
    const vaults = env.VAULT_JURISDICTION ? env.VAULT.jurisdiction(env.VAULT_JURISDICTION as DurableObjectJurisdiction) : env.VAULT;
    return vaults.get(vaults.idFromName('vault')).fetch(request);
  },
} satisfies ExportedHandler<Env>;
