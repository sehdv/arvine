import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { scanSourceText, scanDirectory } from '../lint-quality.mjs';

test('quality linter catches dbg!, todo!, unimplemented!, unwrap in prod, and leaked secrets', () => {
  const badRust = [
    'pub fn run() {',
    '  dbg!(42);',
    '  let x: Option<i32> = None;',
    '  let _ = x.unwrap();',
    '  todo!();',
    '}',
  ].join('\n');
  const findings = scanSourceText('crates/core/src/lib.rs', badRust);
  assert.ok(findings.some((f) => /dbg!/.test(f)));
  assert.ok(findings.some((f) => /todo!/.test(f)));
  assert.ok(findings.some((f) => /unwrap/.test(f)));

  const secretFindings = scanSourceText(
    'crates/core/src/auth.rs',
    'const KEY: &str = "sk-ant-api03-1234567890abcdef";',
  );
  assert.ok(secretFindings.some((f) => /secret/i.test(f)));
});

test('quality linter allows unwrap inside #[cfg(test)] and clean prod code passes', () => {
  const cleanRust = [
    'pub fn add(a: i32, b: i32) -> i32 { a + b }',
    '#[cfg(test)]',
    'mod tests {',
    '  #[test]',
    '  fn works() { assert_eq!(Some(1).unwrap(), 1); }',
    '}',
  ].join('\n');
  assert.deepEqual(scanSourceText('crates/core/src/math.rs', cleanRust), []);

  const dir = mkdtempSync(join(tmpdir(), 'arvine-lint-'));
  mkdirSync(join(dir, 'crates', 'core', 'src'), { recursive: true });
  writeFileSync(join(dir, 'crates', 'core', 'src', 'lib.rs'), cleanRust);
  assert.deepEqual(scanDirectory(dir), []);
});

test('quality linter catches leaked Anthropic OAuth access and refresh tokens across prod, scripts, and tests', () => {
  const oauthAccess = 'sk-ant-' + 'oat01-9f8e7d6c5b4a3210fedcba9876543210';
  const oauthRefresh = 'sk-ant-' + 'ort01-0123456789abcdef0123456789abcdef';
  const apiKey = 'sk-ant-' + 'api03-abcdef0123456789abcdef0123456789';

  const cases = [
    ['crates/creds/src/credentials.rs', `const TOKEN: &str = "${oauthAccess}";`],
    ['crates/creds/src/refresh.rs', `const REFRESH: &str = "${oauthRefresh}";`],
    ['crates/proxy/src/server.rs', `#[cfg(test)]\nmod t { const K: &str = "${oauthAccess}"; }`],
    ['crates/proxy/tests/proxy.rs', `const LEAKED: &str = "${oauthAccess}";`],
    ['scripts/gate-secrets.mjs', `const token = '${oauthRefresh}';`],
    ['crates/creds/src/lib.rs', `const KEY: &str = "${apiKey}";`],
  ];

  for (const [relPath, source] of cases) {
    const findings = scanSourceText(relPath, source);
    assert.ok(
      findings.some((f) => /secret/i.test(f)),
      `expected secret finding for ${relPath}, got: ${JSON.stringify(findings)}`,
    );
  }

  // Non-secret dummy test strings must remain allowed.
  assert.deepEqual(
    scanSourceText(
      'crates/creds/tests/credentials.rs',
      'const TOKEN: &str = "test-oauth-access-token-fixture";',
    ),
    [],
  );

  // End-to-end scanDirectory must catch leaked OAuth tokens on disk.
  const dir = mkdtempSync(join(tmpdir(), 'arvine-oauth-leak-'));
  mkdirSync(join(dir, 'crates', 'creds', 'src'), { recursive: true });
  writeFileSync(
    join(dir, 'crates', 'creds', 'src', 'leak.rs'),
    `pub const ACCESS: &str = "${oauthAccess}";\npub const REFRESH: &str = "${oauthRefresh}";\n`,
  );
  const dirFindings = scanDirectory(dir);
  assert.ok(
    dirFindings.length >= 2 && dirFindings.every((f) => /secret/i.test(f)),
    `expected scanDirectory to catch both OAuth tokens, got: ${JSON.stringify(dirFindings)}`,
  );
});
