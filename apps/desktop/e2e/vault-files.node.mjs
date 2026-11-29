/**
 * The e2e vault reader must count documents, not locks (see `vault-files.mjs`).
 *
 * These are the cases that cost run 46239889775 on `main`, plus the negative control that keeps
 * the duplicate assertion honest.
 *
 * Run with `node --test apps/desktop/e2e/vault-files.node.mjs` (the e2e job does). It is named
 * `.node.mjs`, not `.test.mjs`, because vitest collects `**\/*.test.*` under `apps/desktop` and
 * this file belongs to node's runner.
 */
import assert from "node:assert/strict";
import test from "node:test";
import { documentsNaming } from "./vault-files.mjs";

test("a write lock naming the task is not a document — the red case from run 46239889775", () => {
  const paths = ["tasks/open/t-1B5P.md", "tasks/.locks/t-1B5P.lock"];
  assert.deepEqual(documentsNaming(paths, "t-1B5P"), ["tasks/open/t-1B5P.md"]);
});

test("the lock on its own names no document at all", () => {
  assert.deepEqual(documentsNaming(["tasks/.locks/t-1B5P.lock"], "t-1B5P"), []);
});

test("two task files with one id still both come back, so the caller still refuses them", () => {
  const paths = ["tasks/open/t-1B5P.md", "tasks/done/t-1B5P.md"];
  assert.deepEqual(documentsNaming(paths, "t-1B5P"), paths);
});

test("a file that merely mentions another id in its name is not that task", () => {
  assert.deepEqual(documentsNaming(["tasks/open/t-AAAA.md"], "t-1B5P"), []);
});
