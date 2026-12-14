import test from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join, relative } from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { feature, workspace, put } from './test-support.mjs';
import { recordArtifact, writeManifest, verifyManifest } from './manifest.mjs';

function candidate(t, version = '1.2.3') {
  const dir = workspace(t);
  const artifacts = [];
  for (const [variant, targets] of [['cli', ['aarch64-apple-darwin', 'x86_64-apple-darwin', 'x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu']], ['desktop', ['aarch64-apple-darwin', 'x86_64-apple-darwin']]])
  for (const target of targets) {
    const filename = variant === 'cli' ? `shards-cli-${version}-${target}.tar.gz` : `Shards-${version}-${target}.dmg`;
    put(dir, filename, `${variant}/${target}`);
    artifacts.push(recordArtifact(dir, { variant, target, filename, signing: 'none', evidence: variant === 'cli' ? ['cli-smoke'] : ['desktop-bundle', 'cli-smoke'] }));
  }
  writeManifest({ version, tag: `v${version}`, source_sha: 'a'.repeat(40), variants: { cli: { state: 'verified' }, desktop: { state: 'verified' }, server: { state: 'unavailable', reason: 'server_not_implemented' } }, artifacts }, dir);
  const manifest = verifyManifest(dir);
  Object.defineProperty(manifest, 'dir', { value: dir, enumerable: false });
  return manifest;
}
const options = (t, manifest) => ({ manifest, releaseRepository: 'LennardZuendorf/shards', tapRepository: 'LennardZuendorf/homebrew-tap', outputDir: workspace(t) });
function read(result, file) { return readFileSync(join(result.directory, file), 'utf8'); }

test('renders fixed architecture URLs and hashes with one command owner', async t => {
  const { renderTap } = await feature('homebrew');
  const m = candidate(t), opts = options(t, m), result = renderTap(opts);
  const formula = read(result, 'Formula/shards-cli.rb'), cask = read(result, 'Casks/shards.rb');
  for (const a of m.artifacts) assert.ok((a.variant === 'cli' ? formula : cask).includes(a.sha256));
  assert.match(formula, /on_arm/); assert.match(formula, /on_intel/);
  // Linux: the formula must not declare depends_on :macos and must carry a linux stanza, otherwise
  // `brew install …/shards-cli` fails on Linux with "formula requires at least a URL" while the
  // release has shipped a linux artifact all along.
  assert.doesNotMatch(formula, /depends_on :macos/);
  assert.match(formula, /on_linux do/);
  // brew style (Layout/IndentationWidth): the stanza sits at the same two-space depth as on_macos.
  assert.match(formula, /^  on_linux do\n    on_arm do\n      url .+\n      sha256 .+\n    end\n    on_intel do\n      url .+\n      sha256 .+\n    end\n  end\n  conflicts_with /m);
  assert.match(formula, /x86_64-unknown-linux-gnu\.tar\.gz/);
  assert.match(formula, /aarch64-unknown-linux-gnu\.tar\.gz/);
  assert.match(formula, /conflicts_with "crystal"/);
  assert.match(formula, /bin\.install "bin\/shards", "bin\/shards-mcp", "bin\/shards-daemon"/);
  // `shards` resolves `shards-daemon` beside itself. A formula that installs two binaries makes
  // every one-daemon surface fall back in-process, and no existing assertion would notice — so
  // the test block must name the third binary and prove it runs.
  assert.match(formula, /assert_path_exists bin\/"shards-daemon"/);
  assert.match(formula, /assert_equal version\.to_s, shell_output\("#\{bin\}\/shards-daemon --version"\)\.strip/);
  assert.match(formula, /assert_equal version\.to_s, shell_output/);
  assert.match(formula, /bash_completion/); assert.match(formula, /zsh_completion/); assert.match(formula, /fish_completion/);
  assert.match(cask, /depends_on formula: "LennardZuendorf\/tap\/shards-cli"/);
  assert.match(cask, /app "Shards.app"/);
  assert.match(cask, /^  url "https:\/\/github\.com\/LennardZuendorf\/shards\/releases\/download\/v#\{version\}\/Shards-#\{version\}-#\{arch\}\.dmg"$/m);
  assert.doesNotMatch(cask, /\bbinary\b|\bzap\b|\buninstall\b|xattr|quarantine:|spctl/);
  assert.match(formula, /releases\/download\/v1\.2\.3/);
  assert.doesNotMatch(formula + cask, /latest|no_check/);
  const second = renderTap({ ...opts, outputDir: workspace(t) });
  for (const path of result.files) assert.equal(read(result, path), read(second, path));
  for (const path of ['Formula/shards-cli.rb', 'Casks/shards.rb']) assert.equal(execFileSync('ruby', ['-c', join(result.directory, path)], { encoding: 'utf8' }).trim(), 'Syntax OK');

  // Homebrew evaluates a cask body while LOADING the tap, and `brew tap` readall-validates casks
  // across simulated OS/arch — so any `MacOS` reference, even inside `on_macos`, raises
  // `uninitialized constant …MacOS` on Linux and makes the whole shared tap uninstallable there.
  // `ruby -c` cannot see it: that is valid Ruby which explodes on a missing constant.
  const renderedCask = read(result, 'Casks/shards.rb');
  // Comments legitimately name the constant; only executable lines matter for the load.
  const caskCode = renderedCask.split('\n').filter(l => !l.trim().startsWith('#')).join('\n');
  assert.doesNotMatch(caskCode, /\bMacOS\b/, 'no macOS-only constant may appear in cask code');
  assert.match(renderedCask, /depends_on macos: :ventura/);
  // brew style's Cask/StanzaOrder: version/sha256, then url/name/desc/homepage, then depends_on,
  // app, and caveats last. Tap CI runs brew style on every published cask.
  const order = ['  version ', '  sha256 ', '  url ', '  name ', '  desc ', '  homepage ', '  depends_on formula:', '  app ', '  caveats '].map(s => renderedCask.indexOf(s));
  assert.ok(order.every(i => i > -1), 'every expected cask stanza is present');
  assert.deepEqual(order, order.slice().sort((a, b) => a - b), 'cask stanzas follow brew style order');
});
test('a tap we publish requires both Linux arches; a historical one does not', async t => {
  const { renderTap } = await feature('homebrew');
  const m = candidate(t);
  // Drop the arm64 Linux artifact: the shape of a release cut before that target existed.
  m.artifacts = m.artifacts.filter(a => a.target !== 'aarch64-unknown-linux-gnu');
  assert.throws(() => renderTap({ ...options(t, m), requireLinux: true }), /missing cli\/aarch64-unknown-linux-gnu artifact/);
  // The upgrade fixture renders the PREVIOUS release, so it must still work on an older manifest.
  const lenient = renderTap({ ...options(t, m), requireLinux: false });
  assert.doesNotMatch(read(lenient, 'Formula/shards-cli.rb'), /on_linux do/);
});

test('the legacy upgrade baseline drops the daemon from bin.install and from the test block', async t => {
  const { renderTap } = await feature('homebrew');
  // The previous release (0.5.1) has no `shards-daemon` member. Rendering it as the upgrade
  // baseline must therefore drop the install stanza AND its assertion together: a baseline
  // formula whose `brew test` demands a binary that archive never carried cannot install.
  const result = renderTap({ ...options(t, candidate(t)), mode: 'candidate-local', baseUrl: 'http://127.0.0.1:8123', previousWithoutDaemon: true });
  const formula = read(result, 'Formula/shards-cli.rb');
  assert.doesNotMatch(formula, /shards-daemon/);
  assert.match(formula, /bin\.install "bin\/shards", "bin\/shards-mcp"\n/);
  assert.match(formula, /assert_path_exists bin\/"shards-mcp"\n/);
  assert.equal(execFileSync('ruby', ['-c', join(result.directory, 'Formula/shards-cli.rb')], { encoding: 'utf8' }).trim(), 'Syntax OK');
});

test('native brew smoke refuses a non-disposable machine before any command', async () => {
  const { smokeHomebrew } = await feature('brew-smoke');
  await assert.rejects(() => smokeHomebrew({ dist: '/missing', target: 'aarch64-apple-darwin', env: {} }), /SHARDS_BREW_SMOKE_DISPOSABLE=1/);
});
test('rejects prerelease, missing targets, unverified payloads and repository injection', async t => {
  const { renderTap } = await feature('homebrew');
  assert.throws(() => renderTap(options(t, candidate(t, '1.2.3-rc.1'))), /prerelease/);
  for (const mutate of [m => m.artifacts.pop(), m => { m.artifacts[0].evidence = ['build-only']; }, m => { m.artifacts.find(a => a.variant === 'desktop').evidence = ['cli-smoke']; }, m => { m.variants.cli.state = 'unverified'; }, m => { m.draft = true; }]) {
    const m = candidate(t); mutate(m); assert.throws(() => renderTap(options(t, m)));
  }
  assert.throws(() => renderTap({ ...options(t, candidate(t)), releaseRepository: "owner/repo'\n" }), /repository/);
});
test('local candidate URLs require explicit mode and loopback or file transport', async t => {
  const { renderTap } = await feature('homebrew');
  const opts = options(t, candidate(t));
  assert.throws(() => renderTap({ ...opts, baseUrl: 'http://127.0.0.1:8123' }), /candidate-local/);
  assert.throws(() => renderTap({ ...opts, mode: 'candidate-local', baseUrl: 'https://evil.example' }), /local/);
  const result = renderTap({ ...opts, mode: 'candidate-local', baseUrl: 'http://127.0.0.1:8123' });
  assert.match(read(result, 'Formula/shards-cli.rb'), /http:\/\/127\.0\.0\.1:8123\/shards-cli/);
  assert.deepEqual(result.files, ['Formula/shards-cli.rb', 'Casks/shards.rb']);
});

test('the renderer writes only shards-owned package files, never tap-level README or CI', async t => {
  const { renderTap } = await feature('homebrew');
  const result = renderTap(options(t, candidate(t)));
  assert.deepEqual(result.files.slice().sort(), ['Casks/shards.rb', 'Formula/shards-cli.rb']);
  for (const path of ['README.md', '.github', 'packages.json']) assert.equal(existsSync(join(result.directory, path)), false, path);
});
test('render entry point writes the tap files from another cwd with relative arguments', t => {
  const rel = candidate(t).dir;
  const cwd = workspace(t), out = join(cwd, 'out');
  const render = fileURLToPath(new URL('../../packaging/homebrew/render', import.meta.url));
  execFileSync('sh', [render, relative(cwd, rel), 'out'], { cwd, encoding: 'utf8' });
  const files = [];
  for (const dir of ['Formula', 'Casks']) for (const f of readdirSync(join(out, dir))) files.push(`${dir}/${f}`);
  assert.deepEqual(files.sort(), ['Casks/shards.rb', 'Formula/shards-cli.rb']);
  assert.deepEqual(readdirSync(out).sort(), ['Casks', 'Formula']);
  const formula = readFileSync(join(out, 'Formula/shards-cli.rb'), 'utf8');
  assert.match(formula, /bin\.install "bin\/shards", "bin\/shards-mcp", "bin\/shards-daemon"/);
  assert.throws(() => execFileSync('sh', [render, relative(cwd, join(cwd, 'missing')), 'out2'], { cwd, stdio: 'pipe' }));
});
