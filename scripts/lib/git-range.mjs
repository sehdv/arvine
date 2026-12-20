// Shared by the gate scripts: which commits a gate looks at, and which files they changed.
// A gate takes `--range BASE..HEAD` (the part before `..` is the base) or defaults to the commits not yet on origin/main.
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { execFileSync } from 'node:child_process';

export const EMPTY_TREE = '4b825dc642cb6eb9a060e54bf8d69288fbee4904';

export function git(args, cwd = process.cwd()) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], maxBuffer: 64 * 1024 * 1024 }).trim();
}

export function diffBase(cwd = process.cwd(), run = git) {
  for (const args of [['merge-base', 'origin/main', 'HEAD'], ['rev-parse', 'HEAD~1']]) {
    try {
      const r = run(args, cwd);
      if (r) return args[0] === 'rev-parse' ? 'HEAD~1' : r;
    } catch { /* try next */ }
  }
  return EMPTY_TREE;
}

// A base that does not exist (a repo's first commit has no HEAD~1) means "everything".
export function rangeBase(argv, cwd = process.cwd()) {
  const i = argv.indexOf('--range');
  if (i < 0 || !argv[i + 1]) return diffBase(cwd);
  const base = argv[i + 1].split('..')[0];
  try { git(['rev-parse', '--verify', '--quiet', base + '^{commit}'], cwd); return base; } catch { return EMPTY_TREE; }
}

export function changedFiles(base, cwd = process.cwd()) {
  // quotePath=false and -z: git otherwise quotes and octal-escapes non-ASCII names, existsSync then fails and the file is silently skipped.
  return git(['-c', 'core.quotePath=false', 'diff', '--name-only', '-z', '--diff-filter=AMR', base, 'HEAD'], cwd)
    .split('\0').filter((f) => f && existsSync(join(cwd, f)));
}
