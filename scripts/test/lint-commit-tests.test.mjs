// Tests for scripts/lint-commit-tests.mjs (code commits carry tests). CI runs: node --test "scripts/test/*.test.mjs"
import test from 'node:test';
import assert from 'node:assert/strict';
import { checkCommitDiffHasTests } from '../lint-commit-tests.mjs';

test('per-commit test gate rejects production src edits without test coverage', () => {
  const res = checkCommitDiffHasTests({
    subject: 'feat(pty): add spawn',
    files: ['crates/pty/src/lib.rs'],
    addedLines: ['pub fn spawn() {}'],
    removedLines: [],
  });
  assert.equal(res.ok, false);
  assert.match(res.errors.join('\n'), /without accompanying tests/i);
});

test('per-commit test gate accepts production src edits paired with test files or inline #[test]', () => {
  const withTestFile = checkCommitDiffHasTests({
    subject: 'feat(pty): add spawn',
    files: ['crates/pty/src/lib.rs', 'crates/pty/tests/spawn.rs'],
    addedLines: ['pub fn spawn() {}', '#[test] fn spawns() {}'],
    removedLines: [],
  });
  assert.equal(withTestFile.ok, true);

  const withInlineTest = checkCommitDiffHasTests({
    subject: 'feat(pty): add spawn',
    files: ['crates/pty/src/lib.rs'],
    addedLines: ['pub fn spawn() {}', '#[test]', 'fn spawns() {}'],
    removedLines: [],
  });
  assert.equal(withInlineTest.ok, true);
});

test('per-commit test gate allows pure docs or ci commits with no src changes', () => {
  const docsOnly = checkCommitDiffHasTests({
    subject: 'docs: update readme',
    files: ['README.md'],
    addedLines: ['# arvine'],
    removedLines: [],
  });
  assert.equal(docsOnly.ok, true);
});

test('per-commit test gate rejects newly added #[ignore] or .skip() unless explicitly justified', () => {
  const ignored = checkCommitDiffHasTests({
    subject: 'fix(proxy): flaky test',
    files: ['crates/proxy/tests/proxy.rs'],
    addedLines: ['#[ignore]', 'fn something() {}'],
    removedLines: [],
  });
  assert.equal(ignored.ok, false);
  assert.match(ignored.errors.join('\n'), /skipped|ignore/i);

  const justified = checkCommitDiffHasTests({
    subject: 'fix(proxy): gate live test\n\nAllow-Skip-Test: requires live network',
    files: ['crates/proxy/tests/proxy.rs'],
    addedLines: ['#[ignore]', 'fn live_check() {}'],
    removedLines: [],
  });
  assert.equal(justified.ok, true);
});
