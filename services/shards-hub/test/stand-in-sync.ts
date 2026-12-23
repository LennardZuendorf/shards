/**
 * Stands in for the core's `op: sync` until it exists: the last write wins. Like the core, it
 * ignores an edit that is exactly the deleted text, and leaves removed files in the vault trash.
 */
import type { CoreReply } from '../src/core.ts';
import type { MemoryVault } from '../src/memory-vault.ts';
import { recordPaths } from '../src/records.ts';
import type { Change } from '../src/sync-body.ts';

export function standInSync(memory: MemoryVault, changes: Change[]): CoreReply {
  const utf8 = new TextEncoder();
  for (const { key, text, deleted } of changes) {
    if (text !== null && text === deleted) continue;
    const paths = recordPaths(key);
    const done = /^status: (done|cancelled)$/m.test(text ?? '');
    const target = text === null ? undefined : (paths[done ? 1 : 0] ?? paths[0]);
    for (const path of paths) {
      if (path === target || !memory.has(path)) continue;
      memory.remove(path);
      memory.write(`.shards/trash/${path}`, utf8.encode('trashed'));
      memory.write(`tasks/.locks/${key}.lock`, utf8.encode('lock'));
    }
    if (target) memory.write(target, utf8.encode(text as string));
    // A failure after files were already changed.
    if (text?.includes('FAIL')) return { error: 'stand-in failure' };
  }
  return { ok: { results: changes.map(({ key }) => ({ key, status: 'accepted' })) } };
}
