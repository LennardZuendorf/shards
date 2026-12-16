// Release archive naming, derived from the target list instead of a hand-written alternation.
// Kept dependency-free so both the .ts acceptance runner and node:test can load it.
//
// The hand-written list in daemon-upgrade.ts named three targets and silently left out
// aarch64-unknown-linux-gnu, so the first arm64 Linux release archive was rejected as
// "unrecognized" — after the tag had already been cut.

export function escapeTarget(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function archiveNamePattern(targets: readonly string[]): RegExp {
  if (targets.length === 0) throw new Error('archive naming needs at least one target');
  return new RegExp(`^shards-cli-(.+)-(${targets.map(escapeTarget).join('|')})\\.tar\\.gz$`);
}

export function parseArchiveName(name: string, targets: readonly string[]): { version: string, target: string } {
  const match = archiveNamePattern(targets).exec(name);
  if (!match) throw new Error(`unrecognized release archive name: ${name}`);
  return { version: match[1], target: match[2] };
}
