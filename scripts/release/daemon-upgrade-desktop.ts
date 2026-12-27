// Verification of an actual packaged macOS webview. The runner needs an interactive login
// session and permission to control System Events through Accessibility and Automation.
import assert from "node:assert/strict";
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { createReadStream } from "node:fs";
import { mkdtemp, readFile, realpath, rmdir } from "node:fs/promises";
import { tmpdir, userInfo } from "node:os";
import { basename, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";

const exec = promisify(execFile);

export interface DesktopEvidence {
  sha256: string;
  target: string;
  version: string;
  oldPid: number;
  newPid: number;
  appPid: number;
  commonRead: true;
  commonWrite: true;
  reconnect: true;
}

interface Options {
  dmg: string;
  sha256: string;
  target: string;
  version: string;
  env: NodeJS.ProcessEnv;
  oldPid: number;
  oldVersion: string;
}

// These bindings are provided by macOS JavaScript for Automation. Node strips the types before
// passing this fixed function to osascript. Only argv carries process IDs and fixture text.
interface Element {
  role(): string;
  name(): unknown;
  description(): unknown;
  value(): unknown;
  entireContents(): Element[];
  exists(): boolean;
}
interface GuiProcess {
  frontmost: boolean;
  exists(): boolean;
  windows: Element[];
  unixId(): number;
}
declare function Application(name: string): {
  applicationProcesses: { whose(query: { unixId: number } | { frontmost: boolean }): GuiProcess[] };
  keystroke(text: string): void;
  keyCode(code: number): void;
};
declare function delayJxa(seconds: number): void;

function guiAction(argv: string[]) {
  const pid = Number(argv[0]);
  const action = argv[1];
  const text = argv[2];
  const events = Application("System Events");
  const owner = events.applicationProcesses.whose({ unixId: pid })[0];
  if (!owner || !owner.exists() || !owner.windows[0].exists()) return "waiting";
  if (action === "visible") {
    const elements = owner.windows[0].entireContents();
    for (const element of elements) {
      // Only text actually exposed by the window counts as a UI read.
      for (const field of ["name", "description", "value"] as const) {
        try {
          const content = element[field]();
          if (typeof content === "string" && content.includes(text)) return "visible";
        } catch { /* Many accessibility roles expose only one of these attributes. */ }
      }
    }
    return "waiting";
  }
  owner.frontmost = true;
  const front = events.applicationProcesses.whose({ frontmost: true })[0];
  if (!front || front.unixId() !== pid) return "waiting";
  if (action === "inbox") {
    events.keyCode(53);
    events.keystroke("g");
    delayJxa(0.1);
    events.keystroke("i");
  } else if (action === "quick-add") {
    events.keystroke("q");
  } else if (action === "type") {
    events.keystroke(text);
  } else if (action === "submit") {
    events.keyCode(36);
  } else if (action === "dismiss") {
    events.keyCode(53);
  } else {
    throw new Error("Unknown accessibility action");
  }
  return "done";
}

export function nativeAutomationScript(): string {
  // macOS supplies a global delay() whereas Node's delay is an imported function.
  return "var delayJxa = delay; var run = " + guiAction.toString();
}

async function until(check: () => Promise<boolean>, description: string) {
  const end = Date.now() + 30_000;
  do {
    if (await check()) return;
    await delay(250);
  } while (Date.now() < end);
  throw new Error("Timed out waiting for " + description);
}

export async function startDesktopUpgrade({ dmg, sha256, target, version, env, oldPid, oldVersion }: Options) {
  assert.equal(process.platform, "darwin", "native desktop evidence requires macOS");
  assert.match(sha256, /^[0-9a-f]{64}$/);
  assert(env.HOME && env.SHARDS_CONFIG_PATH && !env.SHARDS_HOST_URL, "expected an isolated, unpinned vault fixture");
  const image = await realpath(dmg);
  assert.equal(basename(image), `Shards-${version}-${target}.dmg`);
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(image)) hash.update(chunk);
  assert.equal(hash.digest("hex"), sha256, "DMG digest mismatch");
  const verify = await import(new URL("./verify.mjs", import.meta.url).href) as {
    assertNativeTarget(target: string): void;
    verifyArchitecture(path: string, target: string): void;
  };
  verify.assertNativeTarget(target);
  const mount = await mkdtemp(join(tmpdir(), "shards-native-accept-"));
  let mounted = false;
  let child: ChildProcess | undefined;
  async function close() {
    if (child && child.exitCode === null && child.signalCode === null) {
      const current = child;
      const exit = new Promise<void>(resolve => current.once("exit", () => resolve()));
      current.kill("SIGTERM");
      await Promise.race([exit, delay(4_000, undefined, { ref: false })]);
      if (current.exitCode === null && current.signalCode === null) {
        current.kill("SIGKILL");
        await exit;
      }
    }
    if (mounted) {
      await exec("hdiutil", ["detach", mount], { timeout: 20_000 });
      mounted = false;
    }
    await rmdir(mount).catch(error => {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    });
  }
  try {
    await exec("hdiutil", ["attach", "-readonly", "-nobrowse", "-mountpoint", mount, image], { timeout: 60_000 });
    mounted = true;
    const bundle = join(mount, "Shards.app");
    const macos = join(bundle, "Contents/MacOS");
    const executable = join(macos, "shards-desktop");
    verify.verifyArchitecture(executable, target);
    await exec("codesign", ["--verify", "--deep", "--strict", bundle]);
    const plist = await exec("/usr/libexec/PlistBuddy", ["-c", "Print :CFBundleShortVersionString", join(bundle, "Contents/Info.plist")]);
    assert.equal(plist.stdout.trim(), version);
    const vault = await realpath(join(env.HOME, "vault"));
    const fixture = { ...env, SHARDS_VAULT: vault };
    const cli = async (...args: string[]) => JSON.parse((await exec(join(macos, "shards"), ["--json", ...args], { env: fixture, timeout: 12_000 })).stdout);
    async function owner(pid: number, expected: string) {
      const status = await cli("daemon", "status");
      assert.equal(status.pid, pid, "desktop fixture changed daemon owners");
      const key = createHash("sha256").update(vault).digest("hex").slice(0, 16);
      const manifest = JSON.parse(await readFile(join(userInfo().homedir, ".shards/run", key, "core.json"), "utf8"));
      assert.equal(manifest.pid, pid);
      assert.equal(manifest.version, expected);
    }
    await owner(oldPid, oldVersion);
    child = spawn(executable, [], { env: fixture, stdio: "ignore" });
    await new Promise<void>((ok, fail) => {
      child!.once("spawn", ok);
      child!.once("error", fail);
    });
    const app = child;
    const appPid = app.pid;
    assert(appPid);
    const script = nativeAutomationScript();
    async function action(name: string, text = "") {
      assert(app.exitCode === null && app.signalCode === null, "packaged desktop exited before acceptance");
      const result = await exec("/usr/bin/osascript", ["-l", "JavaScript", "-e", script, String(appPid), name, text], { timeout: 25_000 });
      return result.stdout.trim();
    }
    async function verifyRound(pid: number, expected: string) {
      await owner(pid, expected);
      const nonce = randomBytes(8).toString("hex");
      const incoming = "Native read " + nonce;
      const outgoing = "Native write " + nonce;
      const seeded = await cli("task", "new", incoming);
      assert.match(seeded.id, /^t-/);
      await until(async () => await action("visible", "Inbox") === "visible", "the native navigation controls");
      await until(async () => await action("inbox") === "done", "native Inbox focus");
      await until(async () => await action("visible", incoming) === "visible", "the CLI fixture title in the native window");
      assert.equal(await action("quick-add"), "done");
      await until(async () => await action("visible", "Task name") === "visible", "the native Quick Add input");
      assert.equal(await action("type", outgoing), "done");
      await until(async () => await action("visible", outgoing) === "visible", "the draft in the native input");
      assert.equal(await action("submit"), "done");
      await until(async () => {
        const listing = await cli("task", "list");
        // `task list --json` returns {tasks, total} since the 0.7.0 output change
        // (docs/compatibility.md). Accept the bare list too so an older candidate still verifies.
        const tasks = Array.isArray(listing) ? listing : listing?.tasks;
        assert(Array.isArray(tasks), "task list returned no tasks array");
        const matches = tasks.filter((task: { title: string }) => task.title === outgoing);
        assert(matches.length <= 1, "duplicate native write");
        return matches.length === 1;
      }, "the native write in the daemon's task listing");
      assert.equal(await action("dismiss"), "done");
      await owner(pid, expected);
    }
    await verifyRound(oldPid, oldVersion);
    return {
      async afterRestart(newPid: number): Promise<DesktopEvidence> {
        assert.notEqual(newPid, oldPid);
        await verifyRound(newPid, version);
        return { sha256, target, version, oldPid, newPid, appPid, commonRead: true, commonWrite: true, reconnect: true };
      },
      close,
    };
  } catch (error) {
    await close();
    throw error;
  }
}
