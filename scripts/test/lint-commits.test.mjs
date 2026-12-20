// Tests for scripts/lint-commits.mjs (commit message rules). CI runs: node --test "scripts/test/*.test.mjs"
import test from 'node:test';
import assert from 'node:assert/strict';
import { validateCommitMessage } from '../lint-commits.mjs';

test('commit linter accepts valid conventional commits', () => {
  for (const msg of [
    'feat(pty): add ConPTY session resize handling',
    'fix(proxy): retry next healthy login on 429',
    'test(inspector): add regression tests',
    'ci: add commit, quality, and test-per-commit gates',
    'refactor(sidebar)!: simplify workspace card state',
  ]) {
    assert.deepEqual(validateCommitMessage(msg), []);
  }
});

test('commit linter rejects non-conventional, WIP, trailing period, and long subjects', () => {
  assert.ok(validateCommitMessage('added some stuff').length > 0);
  assert.ok(validateCommitMessage('feat(ui): WIP stuff').length > 0);
  assert.ok(validateCommitMessage('fix(core): trailing period.').length > 0);
  assert.ok(
    validateCommitMessage('feat(ui): ' + 'a'.repeat(80)).length > 0,
  );
  assert.ok(validateCommitMessage('fixup! feat(ui): something').length > 0);
});
