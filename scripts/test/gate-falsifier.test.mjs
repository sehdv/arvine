// Regression tests: gates must see files whatever their names, and every CI gate must also run before push.
import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { changedFiles } from '../lib/git-range.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const g = (d, ...a) => execFileSync('git', a, { cwd: d, encoding: 'utf8' });

function repo(files) {
  const d = mkdtempSync(join(tmpdir(), 'gatef-'));
  g(d, 'init', '-q', '-b', 'main');
  g(d, 'config', 'user.email', 't@t'); g(d, 'config', 'user.name', 't'); g(d, 'config', 'core.autocrlf', 'false');
  writeFileSync(join(d, 'seed.txt'), 'x\n'); g(d, 'add', '-A'); g(d, 'commit', '-qm', 'chore: seed');
  const base = g(d, 'rev-parse', 'HEAD').trim();
  for (const [f, c] of Object.entries(files)) writeFileSync(join(d, f), c);
  g(d, 'add', '-A'); g(d, 'commit', '-qm', 'chore: add');
  return { d, base };
}

test('narrow: gate-files blocks broken JSON in a file with a non-ASCII name', () => {
  const { d, base } = repo({ 'caf\u00e9.json': '{"a":' });
  try {
    const r = spawnSync(process.execPath, [join(ROOT, 'scripts', 'gate-files.mjs'), '--range', base + '..HEAD'], { cwd: d, encoding: 'utf8' });
    assert.equal(r.status, 1, r.stdout + r.stderr);
  } finally { rmSync(d, { recursive: true, force: true }); }
});

test('wide: changedFiles lists every changed file whatever its name (space, non-ASCII)', () => {
  const names = ['a b.json', 'caf\u00e9.json', '\u65e5\u672c.mjs'];
  const { d, base } = repo(Object.fromEntries(names.map((n) => [n, '{}'])));
  try {
    assert.deepEqual(changedFiles(base, d).sort(), [...names].sort());
  } finally { rmSync(d, { recursive: true, force: true }); }
});

test('narrow: the commit-message gate also runs before push', () => {
  const hooks = readdirSync(join(ROOT, '.githooks', 'pre-push.d')).map((f) => readFileSync(join(ROOT, '.githooks', 'pre-push.d', f), 'utf8')).join('\n');
  assert.match(hooks, /scripts\/lint-commits\.mjs/);
});

test('wide: every range gate CI runs has a pre-push.d hook', () => {
  const ci = readFileSync(join(ROOT, '.github', 'workflows', 'ci.yml'), 'utf8');
  const gates = [...new Set([...ci.matchAll(/node (scripts\/[\w-]+\.mjs) --range/g)].map((m) => m[1]))];
  assert.ok(gates.length >= 4);
  const hooks = readdirSync(join(ROOT, '.githooks', 'pre-push.d')).map((f) => readFileSync(join(ROOT, '.githooks', 'pre-push.d', f), 'utf8')).join('\n');
  for (const s of gates) assert.ok(hooks.includes(s), s + ' runs in CI but not before push');
});
