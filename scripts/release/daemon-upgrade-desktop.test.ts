import assert from "node:assert/strict";
import { test } from "node:test";
import { runInNewContext } from "node:vm";
import { nativeAutomationScript } from "./daemon-upgrade-desktop.ts";

// These cases exercise the actual serialized automation commands. Native release evidence is
// produced separately by a real DMG and connection on its matching macOS runner.
function fixture(frontPid: number) {
  const keys: string[] = [];
  const visible = { name: () => undefined, description: () => "Task name", value: () => "Native read example" };
  const window = { exists: () => true, entireContents: () => [visible] };
  const owner = { exists: () => true, windows: [window], frontmost: false };
  const events = {
    applicationProcesses: { whose(query: { unixId?: number; frontmost?: true }) {
      return query.frontmost ? [{ unixId: () => frontPid }] : query.unixId === 42 ? [owner] : [];
    } },
    keystroke(key: string) { keys.push(key); },
    keyCode(key: number) { keys.push(String(key)); },
  };
  const run = runInNewContext(nativeAutomationScript() + "; run", { Application: () => events, delay: () => {} }) as (argv: string[]) => string;
  return { keys, act: (action: string, text = "") => run(["42", action, text]) };
}

test("native commands observe exposed window content and distinguish an absent title", () => {
  const app = fixture(42);
  assert.equal(app.act("visible", "Native read example"), "visible");
  assert.equal(app.act("visible", "Missing"), "waiting");
  assert.deepEqual(app.keys, []);
});

test("native keyboard actions target only the frontmost verified PID", () => {
  const other = fixture(90);
  assert.equal(other.act("type", "fixture"), "waiting");
  assert.deepEqual(other.keys, []);
  const app = fixture(42);
  for (const action of ["inbox", "quick-add", "type", "submit", "dismiss"]) {
    assert.equal(app.act(action, "fixture"), "done");
  }
  assert.deepEqual(app.keys, ["53", "g", "i", "q", "fixture", "36", "53"]);
});
