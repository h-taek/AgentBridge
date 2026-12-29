// Hermes 플러그인(crates/core/src/install/hermes/)의 동작 시험. 플러그인이 Python이라 시험도 Python으로 돌린다.
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

test('Hermes 플러그인', () => {
  const file = fileURLToPath(new URL('./hermes_plugin_test.py', import.meta.url));
  execFileSync('python3', ['-B', file], { stdio: ['ignore', 'inherit', 'pipe'] });
});
