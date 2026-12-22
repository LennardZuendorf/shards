const SPACES = ['tasks', 'notes', 'memories', 'scratch'];

export interface NewToken {
  agent: string;
  scopes: string[];
  expires: number | null;
}

/** Check an admin request for a token. The core checks the agent name and scopes again. */
export function parseNewToken(body: any, now: number): NewToken | string {
  const { agent, spaces = ['tasks'], access = 'write', days = 90, ...rest } = body ?? {};
  if (Object.keys(rest).length) return `unknown field: ${Object.keys(rest)[0]}`;
  if (typeof agent !== 'string' || !/^[a-z0-9][a-z0-9._-]{0,63}$/i.test(agent)) return 'agent must be a short name such as claude-cloud';
  if (!Array.isArray(spaces) || !spaces.length || !spaces.every((s) => SPACES.includes(s))) return `spaces must be a list of ${SPACES.join(', ')}`;
  if (access !== 'read' && access !== 'write') return 'access must be read or write';
  if (days !== null && !(Number.isInteger(days) && days > 0 && days <= 3650)) return 'days must be 1 to 3650, or null for no expiry';
  return { agent, scopes: [...new Set(spaces)].map((s) => `${s}:${access}`), expires: days === null ? null : now + days * 86_400_000 };
}

/** 256 random bits, so a plain hash is enough to store. */
export function newSecret(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return `shards_${btoa(String.fromCharCode(...bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')}`;
}

export async function hash(text: string): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, '0')).join('');
}

export function bearer(request: Request): string | null {
  return request.headers.get('authorization')?.match(/^Bearer ([^\s]{1,512})$/i)?.[1] ?? null;
}

/** Compare digests, so neither the length nor a matching prefix of the secret shows in timing. */
export async function sameSecret(given: string, expected: string): Promise<boolean> {
  const [a, b] = await Promise.all([given, expected].map((s) => crypto.subtle.digest('SHA-256', new TextEncoder().encode(s))));
  return crypto.subtle.timingSafeEqual(a as ArrayBuffer, b as ArrayBuffer);
}
