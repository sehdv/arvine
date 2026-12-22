// Tests for scripts/gate-files.mjs (each changed file parses or formats clean). CI runs: node --test "scripts/test/*.test.mjs"
import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { lintFile, lintFiles, rustEdition } from '../gate-files.mjs';
import { changedFiles } from '../lib/git-range.mjs';
const GATE = join(dirname(fileURLToPath(import.meta.url)), '..', 'gate-files.mjs');

test('lintFile picks the right tool per extension and fails open when a tool is missing', () => {
  const calls = [];
  const run = (cmd, args) => { calls.push([cmd, ...args]); return { status: 0, output: '' }; };
  assert.equal(lintFile('x.rs', tmpdir(), run), null);
  assert.deepEqual(calls[0].slice(0, 5), ['rustfmt', '--check', '--color', 'never', '--edition']);
  for (const f of ['a.mjs', 'a.js', 'a.cjs']) assert.equal(lintFile(f, tmpdir(), run), null);
  assert.deepEqual(calls.slice(1).map((c) => c.slice(0, 2)), [['node', '--check'], ['node', '--check'], ['node', '--check']]);
  const boom = () => { throw new Error('must not run a tool for this file'); };
  assert.equal(lintFile('README.md', tmpdir(), boom), null);
  assert.equal(lintFile('Makefile', tmpdir(), boom), null);
  const bad = () => ({ status: 1, output: Array.from({ length: 50 }, (_, i) => 'line' + i).join('\n') });
  assert.equal(lintFile('x.rs', tmpdir(), bad).split('\n').length, 20);
  assert.equal(lintFile('x.rs', tmpdir(), () => ({ status: null, error: { code: 'ENOENT' }, output: '' })), null);
  assert.deepEqual(lintFiles(['a.mjs', 'b.md'], tmpdir(), bad), ['a.mjs: ' + bad().output.split('\n').slice(0, 20).join('\n')]);
});

test('lintFile parses JSON and rustEdition follows the nearest Cargo.toml', () => {
  const d = mkdtempSync(join(tmpdir(), 'gate-'));
  try {
    writeFileSync(join(d, 'ok.json'), '{"a":1}');
    writeFileSync(join(d, 'bad.json'), '{"a":');
    assert.equal(lintFile('ok.json', d), null);
    assert.equal(typeof lintFile('bad.json', d), 'string');
    mkdirSync(join(d, 'crates', 'a', 'src'), { recursive: true });
    mkdirSync(join(d, 'crates', 'b', 'src'), { recursive: true });
    writeFileSync(join(d, 'Cargo.toml'), '[workspace.package]\nedition = "2021"\n');
    writeFileSync(join(d, 'crates', 'a', 'Cargo.toml'), '[package]\nedition = "2024"\n');
    writeFileSync(join(d, 'crates', 'b', 'Cargo.toml'), '[package]\nedition.workspace = true\n');
    assert.equal(rustEdition('crates/a/src/lib.rs', d), '2024');
    assert.equal(rustEdition('crates/b/src/lib.rs', d), '2021');
    assert.equal(rustEdition('loose.rs', mkdtempSync(join(tmpdir(), 'gate-empty-'))), '2021');
  } finally { rmSync(d, { recursive: true, force: true }); }
});

const git = (cwd, ...args) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim();
function repo(files) {
  const d = mkdtempSync(join(tmpdir(), 'gate-git-'));
  git(d, 'init', '-q', '-b', 'main');
  git(d, 'config', 'user.email', 't@example.com');
  git(d, 'config', 'user.name', 't');
  writeFileSync(join(d, 'seed.txt'), 'seed\n');
  git(d, 'add', '-A'); git(d, 'commit', '-q', '-m', 'seed');
  const base = git(d, 'rev-parse', 'HEAD');
  for (const [name, text] of Object.entries(files)) { mkdirSync(dirname(join(d, name)), { recursive: true }); writeFileSync(join(d, name), text); }
  git(d, 'add', '-A'); git(d, 'commit', '-q', '-m', 'change');
  return { d, base };
}
const gate = (cwd) => spawnSync('node', [GATE], { cwd, encoding: 'utf8' });

test('real git: clean commits pass, broken JSON and broken JS block the push', () => {
  const clean = repo({ 'ok.json': '{"a":1}', 'ok.mjs': 'export const a = 1;\n' });
  const badJson = repo({ 'broken.json': '{"a":' });
  const badJs = repo({ 'broken.mjs': 'const x = ;\n' });
  try {
    assert.equal(gate(clean.d).status, 0);
    for (const [r, name] of [[badJson, 'broken.json'], [badJs, 'broken.mjs']]) {
      const out = gate(r.d);
      assert.equal(out.status, 1);
      assert.ok(out.stderr.includes(name));
    }
  } finally { for (const r of [clean, badJson, badJs]) rmSync(r.d, { recursive: true, force: true }); }
});

test('every broken file is caught whatever its path: non-ASCII name or directory, spaces', () => {
  const files = { 'café.json': '{"a":', 'dir ü/ok.json': '{"a":1}', 'dir ü/bad.json': '{"a":', '日本.mjs': 'const x = ;\n', 'a b.json': '{"a":' };
  const { d, base } = repo(files);
  try {
    assert.deepEqual(changedFiles(base, d).sort(), Object.keys(files).sort());
    const out = gate(d);
    assert.equal(out.status, 1);
    for (const n of ['café.json', 'dir ü/bad.json', '日本.mjs', 'a b.json']) assert.ok(out.stderr.includes(n), n + ' not reported: ' + out.stderr);
  } finally { rmSync(d, { recursive: true, force: true }); }
});


// Moved from lints.test.mjs.
const GATE_FILES = GATE;
const mk = (p) => mkdtempSync(join(tmpdir(), p));
function gitRepo2(files1, files2) {
  const dir = mk('arvine-gate-');
  const g = (...a) => execFileSync('git', a, { cwd: dir, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
  g('init', '-q');
  g('config', 'user.name', 't');
  g('config', 'user.email', 't@example.com');
  g('config', 'commit.gpgsign', 'false');
  g('config', 'core.autocrlf', 'false');
  const commit = (files, msg) => {
    for (const [f, c] of Object.entries(files)) writeFileSync(join(dir, f), c);
    g('add', '-A');
    g('commit', '-q', '-m', msg);
  };
  commit(files1, 'one');
  const sha1 = g('rev-parse', 'HEAD');
  commit(files2, 'two');
  return { dir, sha1 };
}
const runGate = (dir) => spawnSync('node', [GATE_FILES], { cwd: dir, encoding: 'utf8' });

test('lintFile calls the right tool per extension and maps results', () => {
  const calls = [];
  const ok = (cmd, args, cwd) => { calls.push([cmd, args]); return { status: 0, output: '' }; };
  const dir = mk('arvine-lint-rs-');
  assert.equal(lintFile('a.rs', dir, ok), null);
  assert.deepEqual(calls[0], ['rustfmt', ['--check', '--color', 'never', '--edition', '2021', 'a.rs']]);
  for (const f of ['a.mjs', 'a.js', 'a.cjs']) assert.equal(lintFile(f, dir, ok), null);
  assert.deepEqual(calls.slice(1), ['a.mjs', 'a.js', 'a.cjs'].map((f) => ['node', ['--check', f]]));
  const bad = () => ({ status: 1, output: Array.from({ length: 50 }, (_, i) => 'l' + i).join('\n') });
  const msg = lintFile('a.mjs', dir, bad);
  assert.equal(typeof msg, 'string');
  assert.ok(msg.split('\n').length <= 20);
  assert.equal(lintFile('a.rs', dir, () => ({ status: null, error: { code: 'ENOENT' }, output: '' })), null);
  assert.equal(lintFiles(['a.mjs', 'b.mjs'], dir, bad).length, 2);
  assert.ok(lintFiles(['a.mjs'], dir, bad)[0].startsWith('a.mjs: '));
});

test('lintFile validates json and skips other files without running tools', () => {
  const dir = mk('arvine-lint-json-');
  writeFileSync(join(dir, 'bad.json'), '{ nope');
  writeFileSync(join(dir, 'good.json'), '{"a":1}');
  const boom = () => { throw new Error('run must not be called'); };
  assert.equal(typeof lintFile('bad.json', dir, boom), 'string');
  assert.equal(lintFile('good.json', dir, boom), null);
  assert.equal(lintFile('README.md', dir, boom), null);
  assert.equal(lintFile('Makefile', dir, boom), null);
});

test('rustEdition reads the crate, then the parent, then defaults to 2021', () => {
  const dir = mk('arvine-edition-');
  mkdirSync(join(dir, 'crates', 'a', 'src'), { recursive: true });
  mkdirSync(join(dir, 'crates', 'b', 'src'), { recursive: true });
  writeFileSync(join(dir, 'crates', 'a', 'Cargo.toml'), '[package]\nedition = "2024"\n');
  writeFileSync(join(dir, 'crates', 'b', 'Cargo.toml'), '[package]\nedition.workspace = true\n');
  writeFileSync(join(dir, 'Cargo.toml'), '[workspace.package]\nedition = "2018"\n');
  assert.equal(rustEdition('crates/a/src/lib.rs', dir), '2024');
  assert.equal(rustEdition('crates/b/src/lib.rs', dir), '2018');
  assert.equal(rustEdition('x.rs', mk('arvine-edition-none-')), '2021');
});

test('gate exits 1 on bad json and on a broken mjs, naming the file', () => {
  const j = gitRepo2({ 'a.txt': 'hi\n' }, { 'broken.json': '{ nope' });
  const rj = runGate(j.dir);
  assert.equal(rj.status, 1);
  assert.ok(rj.stderr.includes('broken.json'));
  const m = gitRepo2({ 'a.txt': 'hi\n' }, { 'broken.mjs': 'const = ;\n' });
  const rm = runGate(m.dir);
  assert.equal(rm.status, 1);
  assert.ok(rm.stderr.includes('broken.mjs'));
});
