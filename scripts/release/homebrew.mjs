import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { ROOT, invariant, main, output, repository } from './common.mjs';
import { loadConfig } from './config.mjs';
import { validateManifest, verifyManifest } from './manifest.mjs';

// The only tap files shards owns. The tap is shared by every LennardZuendorf project, so
// the tap-level README, workflow and packages.json belong to the tap, not to this renderer.
export const TAP_PACKAGES = [
  { file: 'Formula/shards-cli.rb', token: 'shards-cli', template: 'Formula/shards-cli.rb.in' },
  { file: 'Casks/shards.rb', token: 'shards', template: 'Casks/shards.rb.in' },
];

// The formula's `test do` must prove the resident core is installed *and* runnable: `shards`
// finds `shards-daemon` beside itself, so a formula that installs two binaries turns every
// one-daemon surface back into the in-process fallback, which no assertion would otherwise
// notice. The legacy upgrade baseline renders the previous release, which predates the daemon,
// so this stanza travels with `bin.install` and is omitted together with it.
export const DAEMON_TEST = [
  '',
  '    # The resident core is a public command, not an implementation detail: `shards` finds',
  '    # `shards-daemon` beside itself, so a two-binary formula leaves every one-daemon surface',
  '    # on the in-process fallback notice. `--version` also proves the shipped binary runs.',
  '    assert_path_exists bin/"shards-daemon"',
  '    assert_equal version.to_s, shell_output("#{bin}/shards-daemon --version").strip',
].join('\n');

export function renderTap({ manifest, releaseRepository, tapRepository, outputDir, mode = 'stable', baseUrl, requireLinux = false, previousWithoutDaemon = false }) {
  validateManifest(manifest); repository(releaseRepository); repository(tapRepository);
  invariant(['stable', 'candidate-local'].includes(mode), 'unknown tap mode');
  invariant(mode !== 'stable' || !manifest.version.includes('-'), 'stable tap rejects prerelease');
  invariant(mode !== 'stable' || manifest.draft !== true, 'stable tap rejects draft release');
  invariant(mode !== 'stable' || !baseUrl, 'local baseUrl requires candidate-local mode');
  let base = `https://github.com/${releaseRepository}/releases/download/${manifest.tag}`;
  if (mode === 'candidate-local') {
    invariant(typeof baseUrl === 'string', 'candidate-local requires local baseUrl');
    const url = new URL(baseUrl);
    invariant((url.protocol === 'file:' && !url.host) || (url.protocol === 'http:' && ['127.0.0.1', '[::1]', 'localhost'].includes(url.hostname)), 'candidate-local requires file or loopback HTTP URL');
    invariant(!url.username && !url.password && !url.search && !url.hash && !/["\\\n\r]/.test(baseUrl), 'unsafe local URL');
    base = url.href.replace(/\/$/, '');
  }
  invariant(!previousWithoutDaemon || mode === 'candidate-local', 'legacy packages are only valid as a local upgrade baseline');
  const values = { DAEMON_INSTALL: previousWithoutDaemon ? '' : ', "bin/shards-daemon"', DAEMON_TEST: previousWithoutDaemon ? '' : DAEMON_TEST, VERSION: manifest.version, RELEASE_REPOSITORY: releaseRepository, TAP_NAME: tapRepository.replace('/homebrew-', '/') };
  for (const [variant, prefix] of [['cli', 'CLI'], ['desktop', 'DESKTOP']]) {
    invariant(manifest.variants?.[variant]?.state === 'verified', `${variant} variant is not verified`);
    for (const [target, arch] of [['aarch64-apple-darwin', 'ARM'], ['x86_64-apple-darwin', 'INTEL']]) {
      const artifact = manifest.artifacts.find(a => a.variant === variant && a.target === target);
      invariant(artifact, `missing ${variant}/${target} artifact`);
      invariant(artifact.evidence.includes('cli-smoke') && (variant !== 'desktop' || artifact.evidence.includes('desktop-bundle')), `unverified ${variant}/${target} artifact`);
      values[`${prefix}_${arch}_URL`] = `${base}/${artifact.filename}`;
      values[`${prefix}_${arch}_SHA`] = artifact.sha256;
    }
  }
  // Interpolate the cask's own version so `brew audit --strict` sees a versioned URL. The manifest
  // pins the tag to `v${version}`, so this resolves to the same release asset.
  const desktopBase = mode === 'stable' ? `https://github.com/${releaseRepository}/releases/download/v#{version}` : base;
  values.DESKTOP_URL = `${desktopBase}/Shards-#{version}-#{arch}.dmg`;
  // The CLI formula used to be macOS-only, which made it unloadable on Linux ("formula requires at
  // least a URL") even though the release ships a linux artifact. The stanza is rendered only when
  // that artifact exists and carries the same smoke evidence as the macOS ones, so a release that
  // somehow lacks Linux still produces a valid macOS-only formula rather than a broken one.
  const linuxStanza = (() => {
    const arches = [];
    for (const [target, arch] of [['aarch64-unknown-linux-gnu', 'on_arm'], ['x86_64-unknown-linux-gnu', 'on_intel']]) {
      const artifact = manifest.artifacts.find(a => a.variant === 'cli' && a.target === target);
      // Fail closed for a tap we publish: a formula without a Linux arch leaves that arch with no
      // URL, which every gate passes and which then breaks tap load on Linux. Historical manifests
      // (the upgrade fixture renders the previous release) legitimately predate the target, so the
      // requirement is opt-in rather than unconditional.
      if (requireLinux) invariant(artifact, `missing cli/${target} artifact: the formula needs a URL for that arch`);
      if (!artifact || !artifact.evidence.includes('cli-smoke')) return '';
      arches.push([`    ${arch} do`, `      url "${base}/${artifact.filename}"`, `      sha256 "${artifact.sha256}"`, '    end']);
    }
    return arches.length ? ['  on_linux do', ...arches.flat(), '  end'].join('\n') : '';
  })();
  values.CLI_LINUX_STANZA = linuxStanza;
  const directory = output(outputDir);
  for (const { file, template } of TAP_PACKAGES) {
    const content = readFileSync(join(ROOT, 'packaging/homebrew', template), 'utf8').replace(/\{\{([A-Z_]+)\}\}/g, (_, key) => { invariant(key in values, `missing template value ${key}`); return values[key]; });
    const path = join(directory, file);
    mkdirSync(join(path, '..'), { recursive: true }); writeFileSync(path, content);
  }
  return { directory, files: TAP_PACKAGES.map(pkg => pkg.file) };
}
main(import.meta.url, () => {
  const [dist, outputDir, mode = 'stable', baseUrl] = process.argv.slice(2);
  invariant(dist && outputDir, 'usage: homebrew.mjs DIST OUTPUT [stable|candidate-local] [LOCAL_BASE_URL]');
  const config = loadConfig();
  console.log(JSON.stringify(renderTap({ manifest: verifyManifest(dist), releaseRepository: config.release_repository, tapRepository: config.tap_repository, outputDir, mode, baseUrl, requireLinux: true })));
});
