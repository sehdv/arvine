// Every gate CI runs on a commit range must also run from a .githooks/pre-push.d file, so a failure shows up before the push, not in CI.
import test from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');

test('every range gate in ci.yml has a pre-push.d hook, and every hook calls a script that exists', () => {
  const ci = readFileSync(join(root, '.github', 'workflows', 'ci.yml'), 'utf8');
  const gates = [...new Set([...ci.matchAll(/node (scripts\/[\w.-]+\.mjs) --range/g)].map((m) => m[1]))];
  assert.ok(gates.length > 0, 'no range gates found in ci.yml');
  const dir = join(root, '.githooks', 'pre-push.d');
  const hooks = readdirSync(dir).map((f) => readFileSync(join(dir, f), 'utf8'));
  for (const g of gates) assert.ok(hooks.some((h) => h.includes(g)), g + ' runs in CI but not before push');
  for (const h of hooks) {
    const m = /node (scripts\/[\w.-]+\.mjs)/.exec(h);
    assert.ok(m && existsSync(join(root, m[1])), 'a pre-push.d hook calls a missing script');
  }
});
