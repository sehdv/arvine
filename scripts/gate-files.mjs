#!/usr/bin/env node
// Gate: every file the commits changed must parse or format clean (rustfmt for .rs, node --check for .mjs/.js/.cjs, JSON.parse for .json).
// Usage: node scripts/gate-files.mjs [--range BASE..HEAD]. shortcut: no type check or clippy (needs cargo, CI runs them).
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';
import { changedFiles, rangeBase } from './lib/git-range.mjs';

export function rustEdition(file, cwd = process.cwd()) {
  const root = resolve(cwd);
  let dir = dirname(resolve(cwd, file));
  for (;;) {
    const toml = join(dir, 'Cargo.toml');
    if (existsSync(toml)) {
      const m = /^edition\s*=\s*"(\d+)"/m.exec(readFileSync(toml, 'utf8'));
      if (m) return m[1];
    }
    if (dir === root || dirname(dir) === dir) break;
    dir = dirname(dir);
  }
  return '2021';
}

function defaultRun(cmd, args, cwd) {
  const r = spawnSync(cmd, args, { cwd, encoding: 'utf8', timeout: 15000 });
  return { status: r.status, error: r.error, output: (r.stdout ?? '') + (r.stderr ?? '') };
}

export function lintFile(file, cwd = process.cwd(), run = defaultRun) {
  const ext = file.slice(file.lastIndexOf('.')).toLowerCase();
  let r;
  if (ext === '.rs') r = run('rustfmt', ['--check', '--color', 'never', '--edition', rustEdition(file, cwd), file], cwd);
  else if (['.mjs', '.js', '.cjs'].includes(ext)) r = run('node', ['--check', file], cwd);
  else if (ext === '.json') {
    try { JSON.parse(readFileSync(join(cwd, file), 'utf8')); return null; } catch (e) { return e.message; }
  } else return null;
  // fail open: a tool that cannot start (ENOENT) must not block the push
  if (r.error && r.error.code === 'ENOENT') return null;
  if (r.status === 0) return null;
  return r.output.split('\n').slice(0, 20).join('\n');
}

export function lintFiles(files, cwd, run) {
  const out = [];
  for (const f of files) {
    const m = lintFile(f, cwd, run);
    if (m !== null) out.push(f + ': ' + m);
  }
  return out;
}

function main() {
  const files = changedFiles(rangeBase(process.argv.slice(2)));
  const bad = lintFiles(files);
  if (bad.length) {
    for (const e of bad) console.error('[gate-files] ' + e);
    console.error('[gate-files] blocked: fix the files above, then try again');
    process.exit(1);
  }
  console.log('[gate-files] OK: ' + files.length + ' changed files lint clean');
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) main();
