// The desktop app's startup size budget: the gzip size of everything `index.html` loads before
// the first view (entry script, preloaded chunks, stylesheets). Lazy views are not counted.
//
//   node scripts/bundle-size.ts [DIST]      after `pnpm -C apps/desktop build`
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { gzipSync } from 'node:zlib';

/** desktop-app/21: at most 400 KB gzip. */
const BUDGET = 400 * 1024;

const dist = resolve(process.argv[2] ?? join(import.meta.dirname, '../apps/desktop/dist'));
const html = readFileSync(join(dist, 'index.html'), 'utf8');
const files = [...html.matchAll(/(?:src|href)="\/([^"]+\.(?:js|css))"/g)].map(match => match[1] ?? '');
if (!files.some(file => file.startsWith('assets/'))) throw new Error(`no built assets in ${dist}/index.html`);

let total = 0;
for (const file of files) {
  const size = gzipSync(readFileSync(join(dist, file)), { level: 9 }).length;
  total += size;
  console.log(`${(size / 1024).toFixed(1).padStart(7)} KB  ${file}`);
}
console.log(`${(total / 1024).toFixed(1).padStart(7)} KB  startup total (budget ${BUDGET / 1024} KB gzip)`);
if (total > BUDGET) {
  console.error('bundle-size: over budget');
  process.exit(1);
}
