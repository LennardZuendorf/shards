// Local macOS builds only. The release identity and Homebrew installation stay untouched.
import { existsSync, lstatSync, mkdirSync, realpathSync, renameSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { invariant, json, main, output, ROOT, run } from './common.mjs';
import { DESKTOP_BUILD_TIMEOUT_MS, desktopBuildEnv } from './desktop.mjs';
import { executable, LOCAL_BINARIES } from './verify.mjs';

const name = 'Shards Preview';
const identifier = 'app.shards.preview';
const bundle = name + '.app';

export function previewOverlay() {
  const stable = json(join(ROOT, 'apps/desktop/src-tauri/tauri.conf.json'));
  // Tauri merge patches replace arrays, including all of the window settings.
  return {
    productName: name, identifier,
    app: { windows: stable.app.windows.map(w => w.label === 'main' ? { ...w, title: name } : w) },
    bundle: { icon: ['icons/preview/icon.png', 'icons/preview/icon.icns'] },
  };
}

export function buildPreview(target, execute = run) {
  invariant(['aarch64-apple-darwin', 'x86_64-apple-darwin'].includes(target), 'expected a native macOS Rust toolchain');
  const env = { ...desktopBuildEnv(target), CARGO_TARGET_DIR: join(ROOT, 'target') };
  const options = { env, stdio: 'inherit', timeout: DESKTOP_BUILD_TIMEOUT_MS };
  execute('pnpm', ['-C', 'apps/desktop', 'install', '--frozen-lockfile'], options);
  execute('pnpm', ['-C', 'apps/desktop', 'exec', 'tauri', 'build', '--target', target,
    '--bundles', 'app', '--config', JSON.stringify(previewOverlay()), '--', '--locked'], options);
  execute('cargo', ['build', '--locked', '--release', '--target', target, '--example', 'ollama_acp'], options);
  return join(env.CARGO_TARGET_DIR, target, 'release/bundle/macos', bundle);
}

// The executable name is shared with stable. Ask AppKit about the Preview ID only.
export function runningPreviews(execute = run) {
  const probe = `ObjC.import('AppKit');
    var apps = $.NSRunningApplication.runningApplicationsWithBundleIdentifier('${identifier}');
    var running = [];
    for (var i = 0; i < apps.count; i++) {
      var app = apps.objectAtIndex(i);
      running.push({ path: ObjC.unwrap(app.bundleURL.path), pid: app.processIdentifier });
    }
    JSON.stringify(running)`;
  return JSON.parse(execute('osascript', ['-l', 'JavaScript', '-e', probe]));
}

function requireClosed(execute) {
  invariant(runningPreviews(execute).length === 0,
    'Save your work, quit Shards Preview and rerun task preview. Stable Shards can stay open.');
}

function launch(dest, execute) {
  execute('open', ['-n', dest]);
  // Launch Services acknowledges the request before the app has finished starting.
  const path = realpathSync(dest);
  let previous;
  for (let attempt = 0; attempt < 8; attempt++) {
    execute('sleep', [attempt === 0 ? '3' : '1']);
    const active = runningPreviews(execute).find(app => existsSync(app.path) && realpathSync(app.path) === path);
    if (active && active.pid === previous) return active.pid;
    previous = active?.pid;
  }
  throw new Error(`Shards Preview did not stay running at ${dest}`);
}

function verifyIdentity(app, execute) {
  const actual = execute('/usr/libexec/PlistBuddy', ['-c', 'Print :CFBundleIdentifier', join(app, 'Contents/Info.plist')]);
  invariant(actual.trim() === identifier, `Unexpected app identity at ${app}`);
}

function refreshDaemon(bin, home, execute) {
  const root = join(home, '.shards-preview');
  const config = join(root, 'config.toml');
  const dir = lstatSync(root, { throwIfNoEntry: false });
  if (!dir) return;
  invariant(dir.isDirectory(), `Expected a Preview configuration directory at ${root}`);
  const file = lstatSync(config, { throwIfNoEntry: false });
  if (!file) return;
  invariant(file.isFile(), `Expected a regular Preview configuration at ${config}`);
  // Daemon management checks the canonical config as well as the vault before stopping.
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^(SHARDS|MESH)_/.test(key)));
  execute(join(bin, 'shards'), ['--config', config, 'daemon', 'stop'], { env, stdio: 'inherit' });
}

export function installPreview(build, home, execute = run) {
  const apps = output(join(home, 'Applications'));
  const dest = join(apps, bundle);
  const stage = join(apps, '.shards-preview-install');
  // An exclusive staging directory serializes swaps and protects an interrupted backup.
  try {
    mkdirSync(stage, { mode: 0o700 });
  } catch (error) {
    if (error.code === 'EEXIST') {
      error.message = `Another Preview build is running or was interrupted. If no build is active, move ${stage} aside and check it for previous.app before retrying.`;
    }
    throw error;
  }
  const next = join(stage, bundle);
  const backup = join(stage, 'previous.app');
  let backedUp = false;
  let installed = false;
  try {
    requireClosed(execute);
    execute('ditto', [build(), next]);
    verifyIdentity(next, execute);
    const bin = join(next, 'Contents/MacOS');
    for (const tool of ['shards-desktop', ...LOCAL_BINARIES]) executable(join(bin, tool));
    execute('codesign', ['--verify', '--deep', '--strict', next]);
    const existing = lstatSync(dest, { throwIfNoEntry: false });
    if (existing) {
      invariant(existing.isDirectory(), `Refusing to replace ${dest}`);
      verifyIdentity(dest, execute);
    }
    requireClosed(execute);
    refreshDaemon(bin, home, execute);
    requireClosed(execute);
    if (existing) {
      renameSync(dest, backup);
      backedUp = true;
    }
    renameSync(next, dest);
    installed = true;
    const pid = launch(dest, execute);
    backedUp = false;
    return pid;
  } catch (error) {
    if (installed) renameSync(dest, next);
    if (backedUp) {
      renameSync(backup, dest);
      backedUp = false;
    }
    throw error;
  } finally {
    if (backedUp) console.error(`Previous Preview preserved at ${backup}`);
    else rmSync(stage, { recursive: true, force: true });
  }
}

main(import.meta.url, () => {
  invariant(process.platform === 'darwin', 'task preview requires macOS 13.3 or later');
  const target = run('rustc', ['--print', 'host-tuple']).trim();
  installPreview(() => buildPreview(target), homedir());
  console.log(`Optional local Ollama adapter: ${join(ROOT, 'target', target, 'release/examples/ollama_acp')}`);
  console.log(`Launched ${join(homedir(), 'Applications', bundle)}`);
});
