#!/usr/bin/env node
// Gate: no secret may sit in the added lines of the commits about to leave the machine (a pushed secret cannot be taken back).
// Usage: node scripts/gate-secrets.mjs [--range BASE..HEAD]. Exit 1 lists path:line and the pattern name, never the secret.
import { pathToFileURL } from 'node:url';
import { git, rangeBase } from './lib/git-range.mjs';
import { SECRET_PATTERNS } from './lint-quality.mjs';

export { SECRET_PATTERNS };

export function parseAddedLines(patch) {
  const out = [];
  let path = null;
  let line = 0;
  let inHunk = false;
  for (const raw of patch.split('\n')) {
    if (raw.startsWith('diff ')) { inHunk = false; path = null; continue; }
    if (!inHunk && raw.startsWith('+++ ')) {
      const p = raw.slice(4).replace(/\r$/, '');
      path = p === '/dev/null' ? null : p.replace(/^b\//, '');
      continue;
    }
    const h = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@/.exec(raw);
    if (h) { inHunk = true; line = Number(h[1]); continue; }
    if (!inHunk || path === null) continue;
    if (raw.startsWith('+')) {
      out.push({ path, line, text: raw.slice(1).replace(/\r$/, '') });
      line++;
    }
  }
  return out;
}

export function findSecrets(patch, patterns = SECRET_PATTERNS) {
  const found = [];
  for (const { path, line, text } of parseAddedLines(patch)) {
    if (path.startsWith('scripts/test/') || path === 'scripts/lint-quality.mjs') continue;
    for (const { name, re } of patterns) {
      if (re.test(text)) found.push(path + ':' + line + ': possible leaked secret (' + name + ')');
    }
  }
  return found;
}

// --text: without it git prints only "Binary files differ" for a NUL byte or a binary/-diff attribute, and a token in that file is never scanned.
export function secretsInRange(base, cwd = process.cwd()) {
  return findSecrets(git(['-c', 'core.quotePath=false', 'diff', '--unified=0', '--no-color', '--no-ext-diff', '--no-textconv', '--text', base, 'HEAD'], cwd));
}

function main() {
  const found = secretsInRange(rangeBase(process.argv.slice(2)));
  if (found.length) {
    for (const e of found) console.error('[gate-secrets] ' + e);
    console.error('[gate-secrets] blocked: remove the secret from the commit (rewrite it out of history), then try again');
    process.exit(1);
  }
  console.log('[gate-secrets] OK');
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) main();
